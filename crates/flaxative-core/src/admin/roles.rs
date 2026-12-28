//! The Roles tab (spec §3.4, §6.2 "Roles"): the list, create, edit, permissions, reorder,
//! duplicate and delete.
//!
//! As the original (`fluxer_app/src/features/guild/components/modals/guild_tabs/`):
//!
//! - `GuildRolesTab.tsx`: the list by position, highest first; the edits (one
//!   [`RoleEdit`] per role) and the pending order, saved together by the unsaved-changes
//!   bar; "Create role" (`{name: "New role"}`, the new role selected when it arrives);
//!   duplicate (`handleDuplicateRole`: create "{name} copy" with the source's colour and the
//!   permissions the user has, PATCH its hoist and mentionable, then the order placing it
//!   below its source); delete (`handleDeleteRole` asks first, `handleContextMenuDeleteRole`
//!   does not); the toasts and failure texts.
//! - `RoleMoveOperation.ts` (`createRoleMovePreview`) and `RoleReorderStateMachine.ts`
//!   (`getResultBlockedReason`): what a drop may do. A locked role does not move, is not
//!   crossed and nothing is dropped right above it; @everyone stays last.
//! - `feat/guild/utils/GuildRoleOrderUtils.ts` (`createSubmittableRoleOrderIds`,
//!   `createRoleOrderPayload`): the order request leaves out @everyone and the locked roles
//!   and numbers the rest from the top down to 1.
//! - `guild_roles_tab/RoleEditor.tsx`, `RoleItem.tsx` and `fluxer_app/src/features/ui/
//!   action_menu/RoleContextMenu.tsx`: what each field and row allows.
//!
//! Two differences, both noted in the PR: the save sends the roles' PATCHes first and the
//! order after them (the plan's order; the original sends the order first), and a blank name
//! is refused on the bar ([`NAME_REQUIRED_TEXT`]) where the original opens a "Role name is
//! required" modal ([`NAME_REQUIRED`]). A refused order, the role-order lock's 423
//! `GENERAL_ERROR` included (spec §3.4), is not sent again: it fails like any other refusal.
//!
//! Every hierarchy decision is asked of [`perms`](super::perms) and
//! [`perm_spec`](super::perm_spec); nothing here compares role positions.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use fluxer_proto::models::{
    RoleCreateRequest, RolePosition, RoleUpdateRequest, SelfAssignableRoleSectionUpdate,
    SelfAssignableRoleSectionsUpdateRequest, SelfAssignableRoleUpdate,
};
use fluxer_proto::{GatewayEvent, Permissions, Role, Snowflake, errors};

use super::guild::{GuildSettings, GuildTab};
use super::perm_spec::{self, DisabledReason, PermissionScope};
use super::{Admin, AdminAction, AdminCtx, FormAction, perms};
use crate::app::App;
use crate::chat::Confirm;
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, IdKind, UserAction};
use crate::guilds::{GuildRecord, Guilds};
use crate::ids::EffectId;
use crate::menus::{MenuItem, MenuItemId, MenuModel};

/// The name of a created role (`NEW_ROLE_DESCRIPTOR`).
pub const NEW_ROLE: &str = "New role";
/// A role name's `maxLength` (`RoleEditor.tsx`; the server takes 1–100).
pub const NAME_MAX_CHARS: usize = 100;
/// The most roles a community has (`MAX_GUILD_ROLES`,
/// `packages/constants/src/LimitConstants.ts:42`).
pub const MAX_GUILD_ROLES: usize = 250;
/// The toast after "Create role" and "Duplicate role".
pub const ROLE_CREATED: &str = "Role created successfully";
/// The toast after the bar's save.
pub const ROLES_UPDATED: &str = "Roles updated successfully";
/// The toast after a delete.
pub const ROLE_DELETED: &str = "Role deleted successfully";
/// A refused create or duplicate (`RoleCreateFailedModal_FAILED_TO_CREATE_ROLE_DESCRIPTOR`).
pub const CREATE_FAILED: &str = "Couldn't create role";
/// A refused save, on the bar (`RoleUpdateFailedModal_FAILED_TO_UPDATE_ROLES_DESCRIPTOR`).
pub const UPDATE_FAILED: &str = "Couldn't update roles";
/// The title of a refused delete (`RoleDeleteFailedModal_FAILED_TO_DELETE_ROLE_DESCRIPTOR`);
/// its message is [`delete_failed_text`].
pub const DELETE_FAILED: &str = "Couldn't delete role";
/// The body of the original's create and save failure modals
/// (`TRY_AGAIN_IN_A_MOMENT_DESCRIPTOR`).
pub const TRY_AGAIN: &str = "Try again in a moment.";
/// The title of the blank-name refusal (`RoleNameBlankModal_ROLE_NAME_CANNOT_BE_BLANK…`).
pub const NAME_REQUIRED: &str = "Role name is required";
/// The blank-name refusal, on the bar (`RoleNameBlankModal_YOU_CANNOT_SAVE_A_ROLE…`).
pub const NAME_REQUIRED_TEXT: &str = "Give the role a name before saving.";
/// "Delete role": the editor's button, the confirm's title and button, the menu row.
pub const DELETE_ROLE: &str = "Delete role";
/// "Duplicate role" (`AM/RoleContextMenu.tsx`).
pub const DUPLICATE_ROLE: &str = "Duplicate role";
/// "Copy role ID" (`AM/items/CopyMenuItems.tsx`).
pub const COPY_ROLE_ID: &str = "Copy role ID";
/// "Create role" (`RoleSidebar.tsx`).
pub const CREATE_ROLE: &str = "Create role";
/// "Clear permissions" (`RoleEditor.tsx`).
pub const CLEAR_PERMISSIONS: &str = "Clear permissions";
/// The tooltip of a locked row (`RoleItem.tsx`,
/// `YOU_CANNOT_EDIT_THIS_ROLE_BECAUSE_IT_IS_DESCRIPTOR`).
pub const ROLE_LOCKED: &str =
    "You cannot edit this role because it is at or above your highest role";

/// The text of a refused create (`MAX_GUILD_ROLES`: the server's i18n message
/// `channels_and_guilds.max_guild_roles_reached`; anything else: [`CREATE_FAILED`]).
#[must_use]
pub fn create_failed_text(error: &CoreError) -> String {
    match error {
        CoreError::Http {
            code: Some(code), ..
        } if code == errors::MAX_GUILD_ROLES => {
            format!("You've reached the maximum of {MAX_GUILD_ROLES} community roles.")
        }
        _ => CREATE_FAILED.to_owned(),
    }
}

/// The message of a refused delete (`RoleDeleteFailedModal`).
#[must_use]
pub fn delete_failed_text(name: &str) -> String {
    format!("We couldn't delete \"{name}\". Try again.")
}

/// The delete confirm's text (`GuildRolesTab.handleDeleteRole`).
#[must_use]
pub fn delete_confirm_text(name: &str) -> String {
    format!(
        "Are you sure you want to delete the {name} role? Any members with this role will no longer have it."
    )
}

/// The Roles tab's editor (spec §6.1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RolesEditor {
    /// The role open in the editor; `None` shows the first role of the list.
    pub selected: Option<Snowflake>,
    /// The unsaved changes, by role: only the fields that differ from the server's.
    pub edits: BTreeMap<Snowflake, RoleEdit>,
    /// The order after a drag, highest first, @everyone last, until saved.
    pub order: Option<Vec<Snowflake>>,
    /// The permission search of the editor.
    pub search: String,
    /// The order shown after "Duplicate role" until the server's matches it
    /// (`optimisticRoleOrder`): not an unsaved change.
    pub optimistic: Option<Vec<Snowflake>>,
    /// The bar's save is out.
    pub saving: bool,
    /// The last save's failure, on the bar.
    pub error: Option<String>,
    /// A role was created from here: the next one to arrive is selected
    /// (`pendingRoleCreationRef`).
    pub creating: bool,
    /// The replacement self-assignable section list, once a role choice was edited.
    pub self_assignable_sections: Option<Vec<SelfAssignableRoleSectionUpdate>>,
}

impl RolesEditor {
    /// Whether the bar shows: edits or a pending order.
    #[must_use]
    pub fn dirty(&self) -> bool {
        !self.edits.is_empty() || self.order.is_some() || self.self_assignable_sections.is_some()
    }
}

/// Changes to one role: as an action, the fields to change; in
/// [`RolesEditor::edits`], every field changed so far. `None` is unchanged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoleEdit {
    pub name: Option<String>,
    /// `0` is no colour.
    pub color: Option<u32>,
    pub hoist: Option<bool>,
    pub mentionable: Option<bool>,
    pub permissions: Option<Permissions>,
}

impl RoleEdit {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Drops every field equal to `server`'s.
    fn normalise(&mut self, server: &Role) {
        if self.name.as_ref() == Some(&server.name) {
            self.name = None;
        }
        if self.color == Some(server.color) {
            self.color = None;
        }
        if self.hoist == Some(server.hoist) {
            self.hoist = None;
        }
        if self.mentionable == Some(server.mentionable) {
            self.mentionable = None;
        }
        if self.permissions == Some(server.permissions) {
            self.permissions = None;
        }
    }

    /// Drops every field equal to `sent`'s: the server took it.
    fn settle(&mut self, sent: &Self) {
        if self.name.is_some() && self.name == sent.name {
            self.name = None;
        }
        if self.color.is_some() && self.color == sent.color {
            self.color = None;
        }
        if self.hoist.is_some() && self.hoist == sent.hoist {
            self.hoist = None;
        }
        if self.mentionable.is_some() && self.mentionable == sent.mentionable {
            self.mentionable = None;
        }
        if self.permissions.is_some() && self.permissions == sent.permissions {
            self.permissions = None;
        }
    }
}

/// `role` with `edit` applied (`applyRoleUpdate`).
fn edited(role: &Role, edit: Option<&RoleEdit>) -> Role {
    let mut role = role.clone();
    if let Some(edit) = edit {
        if let Some(name) = &edit.name {
            role.name.clone_from(name);
        }
        if let Some(color) = edit.color {
            role.color = color;
        }
        if let Some(hoist) = edit.hoist {
            role.hoist = hoist;
        }
        if let Some(mentionable) = edit.mentionable {
            role.mentionable = mentionable;
        }
        if let Some(permissions) = edit.permissions {
            role.permissions = permissions;
        }
    }
    role
}

/// A role dragged in the list (`GT/RoleMoveOperation.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RoleMove {
    pub role: Snowflake,
    pub target: RoleMoveTarget,
}

/// Where a dragged role lands, next to another role of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RoleMoveTarget {
    Above(Snowflake),
    Below(Snowflake),
}

/// The Roles tab and the role context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoleAction {
    /// "Create role".
    Create,
    /// A role of the list.
    Select(Snowflake),
    /// A display field of the selected role (name, colour, hoist, mentionable).
    Edit(RoleEdit),
    /// A permission switch of the selected role.
    TogglePermission(Permissions),
    /// "Clear permissions" of the selected role.
    ClearPermissions,
    Move(RoleMove),
    /// "Duplicate role".
    Duplicate(Snowflake),
    /// "Delete role": from the editor without `confirmed` it asks first; from the context
    /// menu it is immediate.
    Delete {
        role_id: Snowflake,
        confirmed: bool,
    },
    /// The editor's permission search (the original's role list has none).
    Search(String),
    /// Add or remove the selected role from member-selectable sections.
    SetSelfAssignable(bool),
    /// Replace the staged advanced section configuration.
    SetSelfAssignableSections(Vec<SelfAssignableRoleSectionUpdate>),
}

/// What the Roles tab shows (`GT/GuildRolesTab.tsx`, `GT/guild_roles_tab/*`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RolesModel {
    /// Highest first, @everyone last; a drag or a duplicate shows its order at once.
    pub list: Vec<RoleRow>,
    /// "Create role" is enabled (MANAGE_ROLES).
    pub can_create: bool,
    /// The selected role's editor; `None` only for a guild without roles.
    pub editor: Option<RoleEditorModel>,
}

/// A row of the role list (`RoleItem.tsx`), with its unsaved edits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleRow {
    pub id: Snowflake,
    pub name: String,
    /// `0` is no colour.
    pub color: u32,
    /// At or above the user's highest role: faded, with [`ROLE_LOCKED`] as its tooltip.
    pub locked: bool,
    pub selected: bool,
    /// MANAGE_ROLES, not @everyone, not locked.
    pub draggable: bool,
    pub is_everyone: bool,
}

/// The role editor (`RoleEditor.tsx`), showing the role as edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleEditorModel {
    pub role_id: Snowflake,
    pub name: String,
    pub color: u32,
    pub hoist: bool,
    pub mentionable: bool,
    /// @everyone: no name, hoist, mentionable or delete; colour and permissions only.
    pub is_everyone: bool,
    /// At or above the user's highest role.
    pub locked: bool,
    /// The fields and "Clear permissions" are enabled: MANAGE_ROLES and not locked.
    pub can_edit: bool,
    /// "Delete role" is enabled: [`Self::can_edit`] and not @everyone.
    pub can_delete: bool,
    /// Whether this role is in a configured self-assignable section.
    pub self_assignable: bool,
    /// MANAGE_GUILD, MANAGE_ROLES, rollout feature and role hierarchy all permit editing.
    pub can_edit_self_assignable: bool,
    /// Full advanced configuration, in display order.
    pub self_assignable_sections: Vec<SelfAssignableRoleSectionUpdate>,
    /// Roles available for section visibility conditions.
    pub section_role_options: Vec<(Snowflake, String)>,
    /// MANAGE_GUILD, MANAGE_ROLES and rollout feature permit section editing.
    pub can_edit_self_assignable_sections: bool,
    /// The permission groups, filtered by [`Self::search`].
    pub groups: Vec<PermissionGroupModel>,
    pub search: String,
}

/// A group of permission switches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionGroupModel {
    pub title: &'static str,
    pub rows: Vec<PermissionSwitchRow>,
}

/// One permission switch of the role editor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionSwitchRow {
    pub permission: Permissions,
    pub title: &'static str,
    pub description: &'static str,
    pub on: bool,
    /// Why it cannot be flipped; its tooltip is `reason.text(PermissionScope::Guild)`.
    pub disabled: Option<DisabledReason>,
}

impl PermissionSwitchRow {
    /// The disabled switch's tooltip, in the role editor's words.
    #[must_use]
    pub fn disabled_text(&self) -> Option<&'static str> {
        self.disabled
            .map(|reason| reason.text(PermissionScope::Guild))
    }
}

/// The roles requests on their way, by request.
#[derive(Clone, Debug, Default)]
pub(crate) struct RoleWrites {
    writes: BTreeMap<EffectId, RoleWrite>,
    /// The bar's save: the role PATCHes not answered yet, and whether one failed.
    save: Option<SaveRun>,
}

#[derive(Clone, Copy, Debug)]
struct SaveRun {
    guild_id: Snowflake,
    outstanding: usize,
    failed: bool,
}

/// Why an order request was sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OrderPurpose {
    /// The bar's save.
    Save,
    /// The last step of "Duplicate role".
    Duplicate,
}

#[derive(Clone, Debug)]
enum RoleWrite {
    /// "Create role".
    Create { guild_id: Snowflake },
    /// One role's PATCH of the bar's save, with the edit as sent.
    Save {
        guild_id: Snowflake,
        role_id: Snowflake,
        sent: RoleEdit,
    },
    /// `PATCH /guilds/{id}/roles`.
    Order {
        guild_id: Snowflake,
        purpose: OrderPurpose,
    },
    /// "Duplicate role", step 1: the create.
    DuplicateCreate {
        guild_id: Snowflake,
        source: Snowflake,
        hoist: bool,
        mentionable: bool,
    },
    /// "Duplicate role", step 2: hoist and mentionable, then the order.
    DuplicateUpdate {
        guild_id: Snowflake,
        role_id: Snowflake,
        order: Vec<Snowflake>,
    },
    Delete {
        guild_id: Snowflake,
        role_id: Snowflake,
        name: String,
        /// The role selected after it (`roles[currentIndex + 1] ?? roles[0]`).
        next: Option<Snowflake>,
    },
    SaveSections { guild_id: Snowflake },
}

impl RoleWrite {
    fn guild_id(&self) -> Snowflake {
        match self {
            Self::Create { guild_id }
            | Self::Save { guild_id, .. }
            | Self::Order { guild_id, .. }
            | Self::DuplicateCreate { guild_id, .. }
            | Self::DuplicateUpdate { guild_id, .. }
            | Self::Delete { guild_id, .. }
            | Self::SaveSections { guild_id } => *guild_id,
        }
    }
}

impl RoleWrites {
    /// Removes and returns the oldest write of `guild_id` that `matches`.
    fn take(
        &mut self,
        guild_id: Snowflake,
        matches: impl Fn(&RoleWrite) -> bool,
    ) -> Option<RoleWrite> {
        let id = self
            .writes
            .iter()
            .find(|(_, write)| write.guild_id() == guild_id && matches(write))
            .map(|(id, _)| *id)?;
        self.writes.remove(&id)
    }
}

// ---------------------------------------------------------------------------------------
// The list.

/// The guild's roles by position, highest first (`sortRolesByPosition`, through
/// [`perms::is_role_higher`]), @everyone last.
fn sorted_ids(record: &GuildRecord, guild_id: Snowflake) -> Vec<Snowflake> {
    let mut roles: Vec<&Role> = record
        .roles
        .values()
        .filter(|role| role.id != guild_id)
        .collect();
    roles.sort_by(|a, b| {
        if perms::is_role_higher(a, b) {
            Ordering::Less
        } else if perms::is_role_higher(b, a) {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    });
    let mut ids: Vec<Snowflake> = roles.into_iter().map(|role| role.id).collect();
    if record.roles.contains_key(&guild_id) {
        ids.push(guild_id);
    }
    ids
}

/// `order` made to hold exactly the guild's roles: unknown and repeated ids dropped, a role
/// it lacks added above @everyone, @everyone last.
fn valid_order(order: &[Snowflake], record: &GuildRecord, guild_id: Snowflake) -> Vec<Snowflake> {
    let mut out: Vec<Snowflake> = Vec::with_capacity(record.roles.len());
    for id in order {
        if *id != guild_id && record.roles.contains_key(id) && !out.contains(id) {
            out.push(*id);
        }
    }
    for id in sorted_ids(record, guild_id) {
        if id != guild_id && !out.contains(&id) {
            out.push(id);
        }
    }
    if record.roles.contains_key(&guild_id) {
        out.push(guild_id);
    }
    out
}

/// The list as shown: the pending order, else the duplicate's, else the server's.
fn displayed(editor: &RolesEditor, record: &GuildRecord, guild_id: Snowflake) -> Vec<Snowflake> {
    match editor.order.as_ref().or(editor.optimistic.as_ref()) {
        Some(order) => valid_order(order, record, guild_id),
        None => sorted_ids(record, guild_id),
    }
}

/// The role the editor shows: the selected one, else the first of the list.
fn effective_selection(editor: &RolesEditor, list: &[Snowflake]) -> Option<Snowflake> {
    editor
        .selected
        .filter(|id| list.contains(id))
        .or_else(|| list.first().copied())
}

// ---------------------------------------------------------------------------------------
// Selectors.

fn me_of(app: &App) -> Option<Snowflake> {
    app.session.user().map(|user| user.id)
}

fn can_manage_roles(guilds: &Guilds, me: Option<Snowflake>, guild_id: Snowflake) -> bool {
    me.is_some_and(|me| {
        guilds
            .guild_permissions(me, guild_id)
            .contains(Permissions::MANAGE_ROLES)
    })
}

/// The Roles tab of the open community settings; `None` while they are closed.
#[must_use]
pub fn model(app: &App) -> Option<RolesModel> {
    let settings = app.admin.guild_settings.as_ref()?;
    let guild_id = settings.guild_id;
    let record = app.guilds.by_id.get(&guild_id)?;
    let editor = &settings.roles;
    let me = me_of(app);
    let manage = can_manage_roles(&app.guilds, me, guild_id);
    let ids = displayed(editor, record, guild_id);
    let selected = effective_selection(editor, &ids);
    let list = ids
        .iter()
        .filter_map(|id| record.roles.get(id))
        .map(|role| {
            let shown = edited(role, editor.edits.get(&role.id));
            let locked = perms::is_role_locked(app, guild_id, role);
            let is_everyone = role.id == guild_id;
            RoleRow {
                id: role.id,
                name: shown.name,
                color: shown.color,
                locked,
                selected: Some(role.id) == selected,
                draggable: manage && !is_everyone && !locked,
                is_everyone,
            }
        })
        .collect();
    let editor_model = selected
        .and_then(|id| record.roles.get(&id))
        .map(|role| editor_model(app, guild_id, role, editor, manage));
    Some(RolesModel {
        list,
        can_create: manage,
        editor: editor_model,
    })
}

fn editor_model(
    app: &App,
    guild_id: Snowflake,
    role: &Role,
    editor: &RolesEditor,
    manage: bool,
) -> RoleEditorModel {
    let shown = edited(role, editor.edits.get(&role.id));
    let locked = perms::is_role_locked(app, guild_id, role);
    let is_everyone = role.id == guild_id;
    let can_edit = manage && !locked;
    let guild_has_self_assignable_roles = app.guilds.by_id.get(&guild_id).is_some_and(|record| {
        record.guild.has_feature(fluxer_proto::models::guild_features::SELF_ASSIGNABLE_ROLES)
    });
    let can_edit_self_assignable = can_edit
        && !is_everyone
        && !role.managed
        && app
            .guilds
            .guild_permissions(me_of(app).unwrap_or(Snowflake(0)), guild_id)
            .contains(Permissions::MANAGE_GUILD)
        && app.session.self_assignable_roles_admin_active(guild_has_self_assignable_roles);
    let sections = app
        .guilds
        .by_id
        .get(&guild_id)
        .map(|record| editable_sections(editor, record))
        .unwrap_or_default();
    let self_assignable = sections
        .iter()
        .any(|section| section.roles.iter().any(|choice| choice.id == role.id));
    let can_edit_self_assignable_sections = manage
        && app.guilds.guild_permissions(me_of(app).unwrap_or(Snowflake(0)), guild_id)
            .contains(Permissions::MANAGE_GUILD)
        && app.session.self_assignable_roles_admin_active(guild_has_self_assignable_roles);
    let mut section_role_options = app.guilds.by_id.get(&guild_id).map_or_else(Vec::new, |record| {
        record.roles.values().filter(|role| role.id != guild_id)
            .map(|role| (role.id, role.name.clone())).collect::<Vec<_>>()
    });
    section_role_options.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then(a.0.cmp(&b.0)));
    let groups = perm_spec::search(&perm_spec::guild(app, guild_id), &editor.search)
        .into_iter()
        .map(|group| PermissionGroupModel {
            title: group.title,
            rows: group
                .permissions
                .into_iter()
                .map(|row| {
                    let switch = perm_spec::role_switch(app, guild_id, &shown, row.permission);
                    PermissionSwitchRow {
                        permission: row.permission,
                        title: row.title,
                        description: row.description,
                        on: switch.on,
                        disabled: switch.disabled,
                    }
                })
                .collect(),
        })
        .collect();
    RoleEditorModel {
        role_id: role.id,
        name: shown.name,
        color: shown.color,
        hoist: shown.hoist,
        mentionable: shown.mentionable,
        is_everyone,
        locked,
        can_edit,
        can_delete: can_edit && !is_everyone,
        self_assignable,
        can_edit_self_assignable,
        self_assignable_sections: sections,
        section_role_options,
        can_edit_self_assignable_sections,
        groups,
        search: editor.search.clone(),
    }
}

fn editable_sections(
    editor: &RolesEditor,
    record: &GuildRecord,
) -> Vec<SelfAssignableRoleSectionUpdate> {
    editor.self_assignable_sections.clone().unwrap_or_else(|| {
        record
            .guild
            .self_assignable_role_sections
            .iter()
            .map(|section| SelfAssignableRoleSectionUpdate {
                id: Some(section.id),
                content: section.content.clone(),
                roles: section
                    .roles
                    .iter()
                    .map(|role| SelfAssignableRoleUpdate {
                        id: role.id,
                        description: role.description.clone(),
                    })
                    .collect(),
                max_roles: section.max_roles,
                required_role_ids: section.required_role_ids.clone(),
            })
            .collect()
    })
}

/// Remove a choice and keep any remaining selection cap within the section's choices.
fn remove_self_assignable_role(
    sections: &mut Vec<SelfAssignableRoleSectionUpdate>,
    role_id: Snowflake,
) {
    for section in sections.iter_mut() {
        let previous_len = section.roles.len();
        section.roles.retain(|choice| choice.id != role_id);
        if section.roles.len() != previous_len && !section.roles.is_empty() {
            if let Some(limit) = section.max_roles {
                section.max_roles = Some(limit.min(section.roles.len() as u32));
            }
        }
    }
    sections.retain(|section| !section.roles.is_empty());
}

/// Canonical request bounds for the verified Fluxer section editor.
fn valid_self_assignable_sections(sections: &[SelfAssignableRoleSectionUpdate]) -> bool {
    let all_role_ids = sections
        .iter()
        .flat_map(|section| section.roles.iter().map(|role| role.id))
        .collect::<std::collections::BTreeSet<_>>();
    sections.len() <= 10
        && all_role_ids.len() == sections.iter().map(|section| section.roles.len()).sum::<usize>()
        && sections.iter().all(|section| {
            section.content.chars().count() <= 1000
                && (1..=25).contains(&section.roles.len())
                && section.max_roles.is_none_or(|limit| {
                    limit > 0 && usize::try_from(limit).is_ok_and(|n| n <= section.roles.len())
                })
                && section.required_role_ids.len() <= 25
                && section.roles.iter().map(|role| role.id).collect::<std::collections::BTreeSet<_>>().len()
                    == section.roles.len()
                && section.required_role_ids.iter().copied().collect::<std::collections::BTreeSet<_>>().len()
                    == section.required_role_ids.len()
        })
}

/// The role context menu of the Roles tab (`AM/RoleContextMenu.tsx`, with `RoleItem.tsx`'s
/// conditions): "Copy role ID" and, with MANAGE_ROLES, "Duplicate role"; then, for a role
/// the user may manage that is not @everyone, "Delete role", which deletes at once. Empty
/// while the community settings are closed or for an unknown role.
#[must_use]
pub fn context_menu(app: &App, role_id: Snowflake) -> MenuModel {
    let Some(settings) = app.admin.guild_settings.as_ref() else {
        return MenuModel::default();
    };
    let guild_id = settings.guild_id;
    let Some(role) = app
        .guilds
        .by_id
        .get(&guild_id)
        .and_then(|record| record.roles.get(&role_id))
    else {
        return MenuModel::default();
    };
    let manage = can_manage_roles(&app.guilds, me_of(app), guild_id);
    let role_action = |action| UserAction::Admin(AdminAction::Role(action));
    let mut first = vec![MenuItem::action(
        MenuItemId::COPY_ROLE_ID,
        COPY_ROLE_ID,
        UserAction::CopyId(IdKind::Role, role_id),
    )];
    if manage {
        first.push(MenuItem::action(
            MenuItemId::DUPLICATE_ROLE,
            DUPLICATE_ROLE,
            role_action(RoleAction::Duplicate(role_id)),
        ));
    }
    let mut danger = Vec::new();
    if manage && role_id != guild_id && !perms::is_role_locked(app, guild_id, role) {
        danger.push(
            MenuItem::action(
                MenuItemId::DELETE_ROLE,
                DELETE_ROLE,
                role_action(RoleAction::Delete {
                    role_id,
                    confirmed: true,
                }),
            )
            .with_danger(),
        );
    }
    MenuModel {
        groups: vec![first, danger],
    }
}

// ---------------------------------------------------------------------------------------
// The reducer.

fn me(ctx: &AdminCtx<'_>) -> Option<Snowflake> {
    ctx.session.user().map(|user| user.id)
}

/// The open Roles editor of `guild_id`, if the community settings show that guild.
fn editor_of(
    settings: &mut Option<GuildSettings>,
    guild_id: Snowflake,
) -> Option<&mut RolesEditor> {
    settings
        .as_mut()
        .filter(|settings| settings.guild_id == guild_id)
        .map(|settings| &mut settings.roles)
}

/// Every Roles tab event: the actions, the answers, the role events.
pub(crate) fn reduce(
    admin: &mut Admin,
    event: &CoreEvent,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::User(UserAction::Admin(AdminAction::Role(action))) => {
            on_action(admin, action, ctx, confirm, effects);
        }
        CoreEvent::User(UserAction::Admin(AdminAction::Form(form))) => {
            on_form(admin, form, ctx, effects);
        }
        CoreEvent::Api(ApiResult::RoleCreated { guild_id, role }) => {
            on_created(admin, *guild_id, role, ctx, effects);
        }
        CoreEvent::Api(ApiResult::RoleUpdated { guild_id, role }) => {
            on_updated(admin, *guild_id, role, ctx, effects);
        }
        CoreEvent::Api(ApiResult::RolePositionsUpdated { guild_id }) => {
            on_positions(admin, *guild_id);
        }
        CoreEvent::Api(ApiResult::RoleDeleted { guild_id, role_id }) => {
            on_deleted(admin, *guild_id, *role_id);
        }
        CoreEvent::Api(ApiResult::SelfAssignableRoleSectionsUpdated { guild_id, .. }) => {
            on_sections_updated(admin, *guild_id, ctx, effects);
        }
        CoreEvent::EffectFailed { id, error } => on_failure(admin, *id, error, ctx, effects),
        CoreEvent::Gateway(GatewayEvent::GuildRoleCreate { guild_id, role }) => {
            if let Some(editor) = editor_of(&mut admin.guild_settings, *guild_id)
                && editor.creating
            {
                editor.selected = Some(role.id);
                editor.creating = false;
            }
        }
        CoreEvent::Gateway(GatewayEvent::GuildRoleDelete { guild_id, role_id }) => {
            let next = admin
                .role_writes
                .writes
                .values()
                .find_map(|write| match write {
                    RoleWrite::Delete {
                        guild_id: of,
                        role_id: deleted,
                        next,
                        ..
                    } if of == guild_id && deleted == role_id => *next,
                    _ => None,
                });
            if let Some(editor) = editor_of(&mut admin.guild_settings, *guild_id)
                && editor.selected == Some(*role_id)
            {
                editor.selected = next.filter(|next| next != role_id);
            }
        }
        CoreEvent::Gateway(GatewayEvent::GuildRoleUpdateBulk { guild_id, .. }) => {
            // A reorder arrived: the server's order is the one to show.
            if let Some(editor) = editor_of(&mut admin.guild_settings, *guild_id) {
                editor.optimistic = None;
            }
        }
        _ => {}
    }
    tidy(admin, ctx.guilds);
}

/// Keeps the editor consistent with the store: edits of deleted roles and fields equal to
/// the server's are dropped, a deleted selection is cleared, the orders hold exactly the
/// guild's roles and go when they are the server's.
fn tidy(admin: &mut Admin, guilds: &Guilds) {
    let Some(settings) = admin.guild_settings.as_mut() else {
        return;
    };
    let guild_id = settings.guild_id;
    let Some(record) = guilds.by_id.get(&guild_id) else {
        return;
    };
    let editor = &mut settings.roles;
    editor.edits.retain(|id, edit| {
        let Some(server) = record.roles.get(id) else {
            return false;
        };
        edit.normalise(server);
        !edit.is_empty()
    });
    if editor
        .selected
        .is_some_and(|id| !record.roles.contains_key(&id))
    {
        editor.selected = None;
    }
    let server = sorted_ids(record, guild_id);
    if let Some(ids) = editor.order.as_mut() {
        *ids = valid_order(ids, record, guild_id);
        if *ids == server {
            editor.order = None;
        }
    }
    // The duplicate's order names the copy before its `GUILD_ROLE_CREATE` arrives: it goes
    // once every role it names is known and the server's order matches it.
    if editor.optimistic.as_ref().is_some_and(|ids| {
        ids.iter().all(|id| record.roles.contains_key(id))
            && valid_order(ids, record, guild_id) == server
    }) {
        editor.optimistic = None;
    }
}

fn on_action(
    admin: &mut Admin,
    action: &RoleAction,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    let Some(settings) = admin.guild_settings.as_mut() else {
        return;
    };
    let guild_id = settings.guild_id;
    let Some(record) = ctx.guilds.by_id.get(&guild_id) else {
        return;
    };
    let me = me(ctx);
    let manage = can_manage_roles(ctx.guilds, me, guild_id);
    let editor = &mut settings.roles;
    match action {
        RoleAction::Select(id) => {
            if record.roles.contains_key(id) {
                editor.selected = Some(*id);
            }
        }
        RoleAction::Search(query) => editor.search.clone_from(query),
        RoleAction::SetSelfAssignable(allow) => {
            let list = displayed(editor, record, guild_id);
            let Some(role) = effective_selection(editor, &list)
                .and_then(|id| record.roles.get(&id))
            else {
                return;
            };
            if !manage
                || role.id == guild_id
                || role.managed
                || perms::is_role_locked_with(ctx.guilds, me, guild_id, role)
                || !ctx
                    .guilds
                    .guild_permissions(me.unwrap_or(Snowflake(0)), guild_id)
                    .contains(Permissions::MANAGE_GUILD)
                || !ctx.session.self_assignable_roles_admin_active(record.guild.has_feature(
                    fluxer_proto::models::guild_features::SELF_ASSIGNABLE_ROLES,
                ))
            {
                return;
            }
            let mut sections = editable_sections(editor, record);
            let currently_added = sections
                .iter()
                .any(|section| section.roles.iter().any(|choice| choice.id == role.id));
            if currently_added == *allow {
                return;
            }
            if currently_added {
                remove_self_assignable_role(&mut sections, role.id);
            } else if let Some(section) = sections.iter_mut().find(|section| section.roles.len() < 25) {
                section.roles.push(SelfAssignableRoleUpdate {
                    id: role.id,
                    description: String::new(),
                });
            } else if sections.len() < 10 {
                sections.push(SelfAssignableRoleSectionUpdate {
                    id: None,
                    content: String::new(),
                    roles: vec![SelfAssignableRoleUpdate {
                        id: role.id,
                        description: String::new(),
                    }],
                    max_roles: None,
                    required_role_ids: Vec::new(),
                });
            } else {
                return;
            }
            editor.self_assignable_sections = Some(sections);
            editor.error = None;
        }
        RoleAction::SetSelfAssignableSections(sections) => {
            let can_edit = manage
                && ctx.guilds.guild_permissions(me.unwrap_or(Snowflake(0)), guild_id)
                    .contains(Permissions::MANAGE_GUILD)
                && ctx.session.self_assignable_roles_admin_active(record.guild.has_feature(
                    fluxer_proto::models::guild_features::SELF_ASSIGNABLE_ROLES,
                ));
            if !can_edit || !valid_self_assignable_sections(sections) {
                return;
            }
            if editable_sections(editor, record) != *sections {
                editor.self_assignable_sections = Some(sections.clone());
                editor.error = None;
            }
        }
        RoleAction::Create => {
            if !manage {
                return;
            }
            let id = effects.api(ApiRequest::CreateRole {
                guild_id,
                request: RoleCreateRequest::named(NEW_ROLE.to_owned()),
            });
            editor.creating = true;
            admin
                .role_writes
                .writes
                .insert(id, RoleWrite::Create { guild_id });
        }
        RoleAction::Edit(_) | RoleAction::TogglePermission(_) | RoleAction::ClearPermissions => {
            let list = displayed(editor, record, guild_id);
            let Some(role) =
                effective_selection(editor, &list).and_then(|id| record.roles.get(&id))
            else {
                return;
            };
            if !manage || perms::is_role_locked_with(ctx.guilds, me, guild_id, role) {
                return;
            }
            let entry = editor.edits.entry(role.id).or_default();
            apply_edit(entry, action, role, guild_id, ctx);
            entry.normalise(role);
            if entry.is_empty() {
                editor.edits.remove(&role.id);
            }
        }
        RoleAction::Move(mv) => {
            if !manage {
                return;
            }
            let list = displayed(editor, record, guild_id);
            let owner = me == Some(record.guild.owner_id);
            let locked = |id: Snowflake| {
                record
                    .roles
                    .get(&id)
                    .is_none_or(|role| perms::is_role_locked_with(ctx.guilds, me, guild_id, role))
            };
            if let Some(order) = move_preview(&list, *mv, guild_id, owner, locked) {
                editor.order = Some(order);
            }
        }
        RoleAction::Duplicate(source) => {
            let Some(source) = record.roles.get(source) else {
                return;
            };
            if !manage {
                return;
            }
            let mine = me.map_or(Permissions::empty(), |me| {
                ctx.guilds.guild_permissions(me, guild_id)
            });
            let name: String = format!("{} copy", source.name)
                .chars()
                .take(NAME_MAX_CHARS)
                .collect();
            let has_icon = source.icon.is_some() || source.unicode_emoji.is_some();
            let id = effects.api(ApiRequest::CreateRole {
                guild_id,
                request: RoleCreateRequest {
                    name,
                    color: Some(source.color),
                    permissions: Some(source.permissions & mine),
                    icon_source_role_id: has_icon.then_some(source.id),
                },
            });
            editor.creating = true;
            admin.role_writes.writes.insert(
                id,
                RoleWrite::DuplicateCreate {
                    guild_id,
                    source: source.id,
                    hoist: source.hoist,
                    mentionable: source.mentionable,
                },
            );
        }
        RoleAction::Delete { role_id, confirmed } => {
            let Some(role) = record.roles.get(role_id) else {
                return;
            };
            if !manage
                || *role_id == guild_id
                || perms::is_role_locked_with(ctx.guilds, me, guild_id, role)
            {
                return;
            }
            if !confirmed {
                *confirm = Some(Confirm::DeleteRole {
                    guild_id,
                    role_id: *role_id,
                });
                return;
            }
            if matches!(confirm, Some(Confirm::DeleteRole { role_id: asked, .. }) if asked == role_id)
            {
                *confirm = None;
            }
            let list = displayed(editor, record, guild_id);
            let next = list
                .iter()
                .position(|id| id == role_id)
                .and_then(|index| list.get(index + 1))
                .or_else(|| list.first())
                .copied();
            let id = effects.api(ApiRequest::DeleteRole {
                guild_id,
                role_id: *role_id,
            });
            admin.role_writes.writes.insert(
                id,
                RoleWrite::Delete {
                    guild_id,
                    role_id: *role_id,
                    name: role.name.clone(),
                    next,
                },
            );
        }
    }
}

/// Applies one field action to `entry`, the selected `role`'s edit. @everyone keeps its
/// name, hoist and mentionable (the server ignores them); a permission switch the user may
/// not flip changes nothing.
fn apply_edit(
    entry: &mut RoleEdit,
    action: &RoleAction,
    role: &Role,
    guild_id: Snowflake,
    ctx: &AdminCtx<'_>,
) {
    let everyone = role.id == guild_id;
    match action {
        RoleAction::Edit(edit) => {
            if let Some(name) = &edit.name
                && !everyone
            {
                entry.name = Some(name.chars().take(NAME_MAX_CHARS).collect());
            }
            if let Some(color) = edit.color {
                entry.color = Some(color);
            }
            if let Some(hoist) = edit.hoist
                && !everyone
            {
                entry.hoist = Some(hoist);
            }
            if let Some(mentionable) = edit.mentionable
                && !everyone
            {
                entry.mentionable = Some(mentionable);
            }
        }
        RoleAction::TogglePermission(permission) => {
            if permission.is_empty() {
                return;
            }
            let shown = edited(role, Some(entry));
            let switch =
                perm_spec::role_switch_with(ctx.guilds, me(ctx), guild_id, &shown, *permission);
            if switch.disabled.is_some() {
                return;
            }
            let mut permissions = shown.permissions;
            permissions.set(*permission, !switch.on);
            entry.permissions = Some(permissions);
        }
        // Only what the editor lists: a bit the administrator cannot see (the soundboard's on
        // an instance without it, #1407, or one this client does not know) stays.
        RoleAction::ClearPermissions => {
            let listed = perm_spec::guild_listed(
                ctx.thread_guilds.contains(&guild_id),
                ctx.session.soundboard.is_supported(),
            );
            let shown = edited(role, Some(entry));
            entry.permissions = Some(shown.permissions.difference(listed));
        }
        _ => {}
    }
}

/// `createRoleMovePreview` with `RoleReorderStateMachine`'s checks: the new list, or `None`
/// when the drop is refused or changes nothing.
fn move_preview(
    list: &[Snowflake],
    mv: RoleMove,
    guild_id: Snowflake,
    owner: bool,
    locked: impl Fn(Snowflake) -> bool,
) -> Option<Vec<Snowflake>> {
    let (target, after) = match mv.target {
        RoleMoveTarget::Above(target) => (target, false),
        RoleMoveTarget::Below(target) => (target, true),
    };
    if mv.role == target || mv.role == guild_id || locked(mv.role) {
        return None;
    }
    // `target-before-locked-role`; @everyone is never locked.
    if !after && target != guild_id && !owner && locked(target) {
        return None;
    }
    // Nothing goes below @everyone.
    if target == guild_id && after {
        return None;
    }
    let dragged = list.iter().position(|id| *id == mv.role)?;
    let target_index = list.iter().position(|id| *id == target)?;
    let destination = if after {
        target_index + 1
    } else {
        target_index
    };
    let normalised = if destination > dragged {
        destination - 1
    } else {
        destination
    };
    if normalised == dragged {
        return None;
    }
    if normalised < dragged
        && list[normalised..dragged]
            .iter()
            .any(|id| *id != mv.role && locked(*id))
    {
        return None;
    }
    let mut order: Vec<Snowflake> = list.iter().copied().filter(|id| *id != mv.role).collect();
    order.insert(normalised.min(order.len()), mv.role);
    Some(order)
}

/// The order request's body (`createSubmittableRoleOrderIds`, `createRoleOrderPayload`):
/// without @everyone and the locked roles (`created` never counts as locked), numbered from
/// the top down to 1.
fn submittable(
    order: &[Snowflake],
    guild_id: Snowflake,
    ctx: &AdminCtx<'_>,
    created: Option<Snowflake>,
) -> Vec<RolePosition> {
    let record = ctx.guilds.by_id.get(&guild_id);
    let mut ids: Vec<Snowflake> = Vec::new();
    for id in order {
        if *id == guild_id || ids.contains(id) {
            continue;
        }
        let locked = Some(*id) != created
            && record
                .and_then(|record| record.roles.get(id))
                .is_none_or(|role| perms::is_role_locked_with(ctx.guilds, me(ctx), guild_id, role));
        if !locked {
            ids.push(*id);
        }
    }
    let count = ids.len();
    ids.into_iter()
        .enumerate()
        .map(|(index, id)| RolePosition {
            id,
            position: i32::try_from(count - index).unwrap_or(i32::MAX),
        })
        .collect()
}

fn send_order(
    writes: &mut RoleWrites,
    guild_id: Snowflake,
    positions: Vec<RolePosition>,
    purpose: OrderPurpose,
    effects: &mut Effects<'_>,
) {
    let id = effects.api(ApiRequest::UpdateRolePositions {
        guild_id,
        positions,
    });
    writes
        .writes
        .insert(id, RoleWrite::Order { guild_id, purpose });
}

/// "Reset" and "Save changes" while the Roles tab is open.
fn on_form(admin: &mut Admin, action: &FormAction, ctx: &AdminCtx<'_>, effects: &mut Effects<'_>) {
    let Some(settings) = admin.guild_settings.as_mut() else {
        return;
    };
    if settings.tab != GuildTab::Roles {
        return;
    }
    let guild_id = settings.guild_id;
    let editor = &mut settings.roles;
    match action {
        FormAction::Reset => {
            editor.edits.clear();
            editor.order = None;
            editor.self_assignable_sections = None;
            editor.error = None;
        }
        FormAction::Save => save(admin, guild_id, ctx, effects),
        FormAction::Edit(_) => {}
    }
}

/// The bar's save (`GuildRolesTab.handleSave`): a blank name is refused first; then one
/// PATCH per changed role with only its changed fields, the permissions masked; the order
/// once they are all answered.
fn save(admin: &mut Admin, guild_id: Snowflake, ctx: &AdminCtx<'_>, effects: &mut Effects<'_>) {
    let Some(record) = ctx.guilds.by_id.get(&guild_id) else {
        return;
    };
    if !can_manage_roles(ctx.guilds, me(ctx), guild_id) || admin.role_writes.save.is_some() {
        return;
    }
    let Some(editor) = editor_of(&mut admin.guild_settings, guild_id) else {
        return;
    };
    if editor.saving || !editor.dirty() {
        return;
    }
    if editor.edits.values().any(|edit| {
        edit.name
            .as_ref()
            .is_some_and(|name| name.trim().is_empty())
    }) {
        editor.error = Some(NAME_REQUIRED_TEXT.to_owned());
        return;
    }
    editor.error = None;
    editor.saving = true;
    let edits: Vec<(Snowflake, RoleEdit)> = editor
        .edits
        .iter()
        .map(|(id, edit)| (*id, edit.clone()))
        .collect();
    let mut outstanding = 0;
    for (role_id, edit) in edits {
        let Some(server) = record.roles.get(&role_id) else {
            continue;
        };
        let request = update_request(&edit, server, guild_id, ctx);
        if request == RoleUpdateRequest::default() {
            continue;
        }
        let id = effects.api(ApiRequest::UpdateRole {
            guild_id,
            role_id,
            request,
        });
        admin.role_writes.writes.insert(
            id,
            RoleWrite::Save {
                guild_id,
                role_id,
                sent: edit,
            },
        );
        outstanding += 1;
    }
    if let Some(sections) = editor.self_assignable_sections.clone() {
        let id = effects.api(ApiRequest::UpdateSelfAssignableRoleSections {
            guild_id,
            request: SelfAssignableRoleSectionsUpdateRequest { sections },
        });
        admin
            .role_writes
            .writes
            .insert(id, RoleWrite::SaveSections { guild_id });
        outstanding += 1;
    }
    admin.role_writes.save = Some(SaveRun {
        guild_id,
        outstanding,
        failed: false,
    });
    if outstanding == 0 {
        finish_save(admin, guild_id, ctx, effects);
    }
}

/// One role's PATCH: the changed fields, the permissions without the bits retired for the
/// guild; @everyone's without name, hoist and mentionable.
fn update_request(
    edit: &RoleEdit,
    server: &Role,
    guild_id: Snowflake,
    ctx: &AdminCtx<'_>,
) -> RoleUpdateRequest {
    let everyone = server.id == guild_id;
    RoleUpdateRequest {
        name: if everyone {
            None
        } else {
            edit.name.clone().filter(|name| *name != server.name)
        },
        color: changed(edit.color, server.color),
        permissions: changed(edit.permissions, server.permissions).map(|permissions| {
            perm_spec::mask_for_save_with(ctx.thread_guilds, guild_id, permissions)
        }),
        hoist: if everyone {
            None
        } else {
            changed(edit.hoist, server.hoist)
        },
        mentionable: if everyone {
            None
        } else {
            changed(edit.mentionable, server.mentionable)
        },
    }
}

/// `value` when it differs from `current`.
fn changed<T: PartialEq>(value: Option<T>, current: T) -> Option<T> {
    value.filter(|value| *value != current)
}

/// Every role PATCH of the save is answered: after a failure the bar shows it and the order
/// waits; otherwise the order goes, or the save is done.
fn finish_save(
    admin: &mut Admin,
    guild_id: Snowflake,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    let Some(run) = admin.role_writes.save.take() else {
        return;
    };
    let Some(editor) = editor_of(&mut admin.guild_settings, guild_id) else {
        return;
    };
    if run.failed {
        editor.saving = false;
        editor.error = Some(UPDATE_FAILED.to_owned());
        return;
    }
    if let Some(order) = editor.order.clone() {
        let positions = submittable(&order, guild_id, ctx, None);
        if !positions.is_empty() {
            send_order(
                &mut admin.role_writes,
                guild_id,
                positions,
                OrderPurpose::Save,
                effects,
            );
            return;
        }
        editor.order = None;
    }
    editor.saving = false;
    admin.toast = Some(ROLES_UPDATED.to_owned());
}

fn on_created(
    admin: &mut Admin,
    guild_id: Snowflake,
    role: &Role,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    let Some(write) = admin.role_writes.take(guild_id, |write| {
        matches!(
            write,
            RoleWrite::Create { .. } | RoleWrite::DuplicateCreate { .. }
        )
    }) else {
        return;
    };
    match write {
        RoleWrite::Create { .. } => admin.toast = Some(ROLE_CREATED.to_owned()),
        RoleWrite::DuplicateCreate {
            source,
            hoist,
            mentionable,
            ..
        } => {
            // Shown below its source at once (`setOptimisticRoleOrder`).
            let mut order = match (
                editor_of(&mut admin.guild_settings, guild_id),
                ctx.guilds.by_id.get(&guild_id),
            ) {
                (Some(editor), Some(record)) => displayed(editor, record, guild_id),
                (None, Some(record)) => sorted_ids(record, guild_id),
                _ => Vec::new(),
            };
            order.retain(|id| *id != role.id);
            let at = order
                .iter()
                .position(|id| *id == source)
                .map(|index| index + 1)
                .or_else(|| order.iter().position(|id| *id == guild_id))
                .unwrap_or(order.len());
            order.insert(at, role.id);
            if let Some(editor) = editor_of(&mut admin.guild_settings, guild_id) {
                editor.optimistic = Some(order.clone());
            }
            let id = effects.api(ApiRequest::UpdateRole {
                guild_id,
                role_id: role.id,
                request: RoleUpdateRequest {
                    hoist: Some(hoist),
                    mentionable: Some(mentionable),
                    ..RoleUpdateRequest::default()
                },
            });
            admin.role_writes.writes.insert(
                id,
                RoleWrite::DuplicateUpdate {
                    guild_id,
                    role_id: role.id,
                    order,
                },
            );
        }
        _ => {}
    }
}

fn on_updated(
    admin: &mut Admin,
    guild_id: Snowflake,
    role: &Role,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    let Some(write) = admin.role_writes.take(guild_id, |write| {
        matches!(write, RoleWrite::Save { role_id, .. } | RoleWrite::DuplicateUpdate { role_id, .. } if *role_id == role.id)
    }) else {
        return;
    };
    match write {
        RoleWrite::Save { role_id, sent, .. } => {
            if let Some(editor) = editor_of(&mut admin.guild_settings, guild_id)
                && let Some(edit) = editor.edits.get_mut(&role_id)
            {
                edit.settle(&sent);
                if edit.is_empty() {
                    editor.edits.remove(&role_id);
                }
            }
            save_answered(admin, guild_id, false, ctx, effects);
        }
        RoleWrite::DuplicateUpdate { role_id, order, .. } => {
            let positions = submittable(&order, guild_id, ctx, Some(role_id));
            if positions.is_empty() {
                admin.toast = Some(ROLE_CREATED.to_owned());
            } else {
                send_order(
                    &mut admin.role_writes,
                    guild_id,
                    positions,
                    OrderPurpose::Duplicate,
                    effects,
                );
            }
        }
        _ => {}
    }
}

fn on_sections_updated(
    admin: &mut Admin,
    guild_id: Snowflake,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    if admin
        .role_writes
        .take(guild_id, |write| matches!(write, RoleWrite::SaveSections { .. }))
        .is_none()
    {
        return;
    }
    if let Some(editor) = editor_of(&mut admin.guild_settings, guild_id) {
        editor.self_assignable_sections = None;
    }
    save_answered(admin, guild_id, false, ctx, effects);
}

/// One role PATCH of the save is answered (`failed`: refused).
fn save_answered(
    admin: &mut Admin,
    guild_id: Snowflake,
    failed: bool,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    let Some(run) = admin
        .role_writes
        .save
        .as_mut()
        .filter(|run| run.guild_id == guild_id)
    else {
        return;
    };
    run.outstanding = run.outstanding.saturating_sub(1);
    run.failed |= failed;
    if run.outstanding == 0 {
        finish_save(admin, guild_id, ctx, effects);
    }
}

fn on_positions(admin: &mut Admin, guild_id: Snowflake) {
    let Some(RoleWrite::Order { purpose, .. }) = admin
        .role_writes
        .take(guild_id, |write| matches!(write, RoleWrite::Order { .. }))
    else {
        return;
    };
    match purpose {
        OrderPurpose::Save => {
            if let Some(editor) = editor_of(&mut admin.guild_settings, guild_id) {
                editor.order = None;
                editor.saving = false;
            }
            admin.toast = Some(ROLES_UPDATED.to_owned());
        }
        OrderPurpose::Duplicate => admin.toast = Some(ROLE_CREATED.to_owned()),
    }
}

fn on_deleted(admin: &mut Admin, guild_id: Snowflake, role_id: Snowflake) {
    let Some(RoleWrite::Delete { next, .. }) = admin.role_writes.take(
        guild_id,
        |write| matches!(write, RoleWrite::Delete { role_id: deleted, .. } if *deleted == role_id),
    ) else {
        return;
    };
    admin.toast = Some(ROLE_DELETED.to_owned());
    if let Some(editor) = editor_of(&mut admin.guild_settings, guild_id)
        && editor.selected == Some(role_id)
    {
        editor.selected = next.filter(|next| *next != role_id);
    }
}

fn on_failure(
    admin: &mut Admin,
    id: EffectId,
    error: &CoreError,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    let Some(write) = admin.role_writes.writes.remove(&id) else {
        return;
    };
    let guild_id = write.guild_id();
    match write {
        RoleWrite::Create { .. } | RoleWrite::DuplicateCreate { .. } => {
            if let Some(editor) = editor_of(&mut admin.guild_settings, guild_id) {
                editor.creating = false;
            }
            admin.error = Some(create_failed_text(error));
        }
        RoleWrite::DuplicateUpdate { .. } => {
            if let Some(editor) = editor_of(&mut admin.guild_settings, guild_id) {
                editor.creating = false;
                editor.optimistic = None;
            }
            admin.error = Some(CREATE_FAILED.to_owned());
        }
        RoleWrite::Save { .. } | RoleWrite::SaveSections { .. } => {
            save_answered(admin, guild_id, true, ctx, effects)
        }
        RoleWrite::Order { purpose, .. } => match purpose {
            OrderPurpose::Save => {
                if let Some(editor) = editor_of(&mut admin.guild_settings, guild_id) {
                    editor.saving = false;
                    editor.error = Some(UPDATE_FAILED.to_owned());
                }
            }
            // The copy exists; only its place failed (`logger.error`, then the toast).
            OrderPurpose::Duplicate => {
                if let Some(editor) = editor_of(&mut admin.guild_settings, guild_id) {
                    editor.optimistic = None;
                }
                admin.toast = Some(ROLE_CREATED.to_owned());
            }
        },
        RoleWrite::Delete { name, .. } => admin.error = Some(delete_failed_text(&name)),
    }
}

#[cfg(test)]
mod self_assignable_section_tests {
    use super::*;

    fn section() -> SelfAssignableRoleSectionUpdate {
        SelfAssignableRoleSectionUpdate {
            id: None,
            content: "Choose roles".to_owned(),
            roles: vec![SelfAssignableRoleUpdate { id: Snowflake(1), description: String::new() }],
            max_roles: None,
            required_role_ids: Vec::new(),
        }
    }

    #[test]
    fn accepts_canonical_section_bounds_and_ordered_lists() {
        let mut sections = vec![section(); 10];
        // Roles must be globally unique across the whole replacement configuration.
        for (index, section) in sections.iter_mut().enumerate() {
            section.roles[0].id = Snowflake(index as u64 + 1);
        }
        sections[0].content = "x".repeat(1000);
        sections[0].max_roles = Some(1);
        assert!(valid_self_assignable_sections(&sections));
    }

    #[test]
    fn removing_choice_clamps_cap_and_drops_empty_sections() {
        let choice = |id| SelfAssignableRoleUpdate { id: Snowflake(id), description: String::new() };
        let mut capped = section();
        capped.roles = vec![choice(1), choice(2), choice(3)];
        capped.max_roles = Some(3);
        let mut unlimited = section();
        unlimited.roles = vec![choice(3), choice(4)];
        let mut untouched = section();
        untouched.roles = vec![choice(5), choice(6)];
        untouched.max_roles = Some(2);
        let mut preserved = section();
        preserved.roles = vec![choice(3), choice(7), choice(8)];
        preserved.max_roles = Some(1);
        let mut emptied = section();
        emptied.roles = vec![choice(3)];
        emptied.max_roles = Some(1);
        let mut sections = vec![capped, unlimited, untouched, preserved, emptied];

        remove_self_assignable_role(&mut sections, Snowflake(3));

        assert_eq!(sections.len(), 4, "the last-choice section is removed");
        assert_eq!(sections[0].roles.iter().map(|role| role.id).collect::<Vec<_>>(), vec![Snowflake(1), Snowflake(2)]);
        assert_eq!(sections[0].max_roles, Some(2));
        assert_eq!(sections[1].max_roles, None, "unlimited remains unlimited");
        assert_eq!(sections[2].roles.iter().map(|role| role.id).collect::<Vec<_>>(), vec![Snowflake(5), Snowflake(6)]);
        assert_eq!(sections[2].max_roles, Some(2), "unaffected valid caps remain unchanged");
        assert_eq!(sections[3].roles.iter().map(|role| role.id).collect::<Vec<_>>(), vec![Snowflake(7), Snowflake(8)]);
        assert_eq!(sections[3].max_roles, Some(1), "a still-valid cap is preserved after removal");
        assert!(valid_self_assignable_sections(&sections));
    }

    #[test]
    fn rejects_out_of_bounds_and_duplicate_choices() {
        let mut invalid = vec![section(); 11];
        assert!(!valid_self_assignable_sections(&invalid));
        invalid.truncate(1);
        invalid[0].content = "x".repeat(1001);
        assert!(!valid_self_assignable_sections(&invalid));
        invalid[0] = section();
        let duplicate = invalid[0].roles[0].clone();
        invalid[0].roles.push(duplicate);
        assert!(!valid_self_assignable_sections(&invalid));
        invalid[0] = section();
        invalid[0].max_roles = Some(2);
        assert!(!valid_self_assignable_sections(&invalid));
        let repeated_across_sections = vec![section(), section()];
        assert!(!valid_self_assignable_sections(&repeated_across_sections));
    }
}

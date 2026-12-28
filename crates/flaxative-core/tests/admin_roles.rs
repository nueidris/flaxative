//! The Roles tab (Server administration plan, Task 12; spec §3.4, §6.2 "Roles"): the list,
//! create, edit, permissions, reorder, duplicate and delete.
//!
//! The original is `GT/GuildRolesTab.tsx` (state, save, create, duplicate, delete),
//! `GT/RoleMoveOperation.ts` and `GT/RoleReorderStateMachine.ts` (what a drop may do),
//! `feat/guild/utils/GuildRoleOrderUtils.ts` (the order request), `AM/RoleContextMenu.tsx`
//! and `GT/guild_roles_tab/{RoleItem,RoleEditor}.tsx` (what each row and field allows).

use std::time::Duration;

use flaxative_core::admin::roles::{self, RolesModel};
use flaxative_core::admin::{
    AdminAction, FormAction, GuildTab, RoleAction, RoleEdit, RoleMove, RoleMoveTarget, guild,
};
use flaxative_core::chat::Confirm;
use flaxative_core::ids::{EffectId, TimerId};
use flaxative_core::menus::{MenuItemId, MenuItemKind};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect};
use flaxative_core::{IdKind, UserAction};
use fluxer_proto::models::{RoleCreateRequest, RolePosition, RoleUpdateRequest, SelfAssignableRole, SelfAssignableRoleSection};
use fluxer_proto::{
    GatewayEvent, GuildReadyData, LoginResponse, Permissions, ReadyPayload, Role, Snowflake,
    Timestamp, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The logged-in user (Charlie).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The test guild, and its @everyone role.
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
/// Its owner when the user is not.
const OWNER: Snowflake = Snowflake(1_533_492_756_723_935_786);

/// Position 3: above the user's role.
const ABOVE: Snowflake = Snowflake(1_533_500_000_000_000_003);
/// Position 2: the user's highest role.
const ACTOR: Snowflake = Snowflake(1_533_504_967_690_694_662);
/// Position 1.
const BELOW: Snowflake = Snowflake(1_533_771_692_336_222_211);
/// Position 1 too, with a higher id: listed after [`BELOW`].
const LOW2: Snowflake = Snowflake(1_533_771_692_336_222_299);
/// Position 0 like @everyone, with a higher id: still listed before @everyone.
const ZERO: Snowflake = Snowflake(1_533_800_000_000_000_000);
/// A role created during a test.
const NEW: Snowflake = Snowflake(1_540_000_000_000_000_001);

const NOW: &str = "2026-11-15T12:00:00.000Z";

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

fn frame(text: &str) -> Value {
    serde_json::from_str::<Value>(text).expect("fixture")["d"].clone()
}

/// A store that is logged in and has received `READY`.
fn ready_app() -> App {
    ready_app_on(true)
}

/// [`ready_app`] on an instance whose discovery document says whether it has the
/// soundboard (#1407).
fn ready_app_on(soundboard: bool) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let mut well_known: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    well_known["features"]["soundboard"] = json!(soundboard);
    let well_known: WellKnown = serde_json::from_value(well_known).expect("well_known");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.notif_settings.set_clock(Clock::Fixed(at(NOW)));
    let ready: ReadyPayload = serde_json::from_value(frame(READY)).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

/// A role as the server sends it (`GuildRoleResponse`).
fn role_json(id: Snowflake, position: i32, permissions: Permissions) -> Value {
    json!({
        "id": id.0.to_string(),
        "name": format!("role-{}", id.0 % 1000),
        "color": 0,
        "position": position,
        "hoist_position": null,
        "permissions": permissions.bits().to_string(),
        "hoist": false,
        "mentionable": false,
        "icon": null,
        "unicode_emoji": null
    })
}

fn role(id: Snowflake, position: i32, permissions: Permissions) -> Role {
    serde_json::from_value(role_json(id, position, permissions)).expect("role")
}

fn member(id: Snowflake, roles: &[Snowflake]) -> Value {
    json!({
        "user": {
            "id": id.0.to_string(),
            "username": format!("user{}", id.0 % 1000),
            "discriminator": "0000",
            "global_name": null,
            "avatar": null,
            "avatar_color": null,
            "bot": false,
            "system": false,
            "flags": 0
        },
        "nick": null,
        "avatar": null,
        "roles": roles.iter().map(|role| role.0.to_string()).collect::<Vec<_>>(),
        "joined_at": "2026-10-02T18:04:11.000Z",
        "mute": false,
        "deaf": false,
        "communication_disabled_until": null
    })
}

/// Who the user is in the test guild.
#[derive(Clone, Debug)]
struct Setup {
    owner: bool,
    /// [`ACTOR`]'s permissions; the user holds it unless they own the guild.
    actor: Permissions,
    /// [`BELOW`] as the server has it.
    below: Value,
    /// The instance has the soundboard (#1407).
    soundboard: bool,
}

impl Setup {
    /// A moderator: MANAGE_ROLES, KICK_MEMBERS, SEND_MESSAGES and CREATE_PUBLIC_THREADS.
    fn member() -> Self {
        Self {
            owner: false,
            actor: Permissions::MANAGE_ROLES
                | Permissions::KICK_MEMBERS
                | Permissions::SEND_MESSAGES
                | Permissions::CREATE_PUBLIC_THREADS,
            below: role_json(
                BELOW,
                1,
                Permissions::KICK_MEMBERS | Permissions::SEND_MESSAGES,
            ),
            soundboard: true,
        }
    }

    fn owner() -> Self {
        Self {
            owner: true,
            ..Self::member()
        }
    }

    fn snapshot(&self) -> GuildReadyData {
        let owner = if self.owner { ME } else { OWNER };
        let mine: Vec<Snowflake> = if self.owner { Vec::new() } else { vec![ACTOR] };
        let snapshot = json!({
            "id": GUILD.0.to_string(),
            "properties": {
                "id": GUILD.0.to_string(),
                "name": "Forked",
                "icon": null,
                "banner": null,
                "owner_id": owner.0.to_string(),
                "system_channel_id": null,
                "system_channel_flags": 0,
                "afk_channel_id": null,
                "afk_timeout": 300,
                "features": [],
                "verification_level": 0,
                "mfa_level": 0,
                "explicit_content_filter": 0,
                "default_message_notifications": 0
            },
            "roles": [
                role_json(GUILD, 0, Permissions::SEND_MESSAGES),
                role_json(ZERO, 0, Permissions::empty()),
                role_json(ACTOR, 2, self.actor),
                role_json(ABOVE, 3, Permissions::empty()),
                self.below.clone(),
                role_json(LOW2, 1, Permissions::empty()),
            ],
            "members": [member(ME, &mine), member(OWNER, &[])],
            "channels": [],
            "member_count": 2
        });
        serde_json::from_value(snapshot).expect("guild snapshot")
    }

    /// The store with the guild and its Roles tab open.
    fn app(&self) -> App {
        let mut app = ready_app_on(self.soundboard);
        app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
            self.snapshot(),
        ))));
        admin(
            &mut app,
            AdminAction::OpenGuildSettings {
                guild_id: GUILD,
                tab: Some(GuildTab::Roles),
            },
        );
        assert_eq!(
            app.admin
                .guild_settings
                .as_ref()
                .map(|settings| settings.tab),
            Some(GuildTab::Roles)
        );
        app
    }
}

fn admin(app: &mut App, action: AdminAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(action)))
}

fn act(app: &mut App, action: RoleAction) -> Vec<Effect> {
    admin(app, AdminAction::Role(action))
}

fn select(app: &mut App, id: Snowflake) {
    assert!(act(app, RoleAction::Select(id)).is_empty());
}

fn edit(app: &mut App, edit: RoleEdit) -> Vec<Effect> {
    act(app, RoleAction::Edit(edit))
}

fn mv(app: &mut App, role: Snowflake, target: RoleMoveTarget) -> Vec<Effect> {
    act(app, RoleAction::Move(RoleMove { role, target }))
}

fn save(app: &mut App) -> Vec<Effect> {
    admin(app, AdminAction::Form(FormAction::Save))
}

fn model(app: &App) -> RolesModel {
    roles::model(app).expect("roles model")
}

fn list_ids(app: &App) -> Vec<Snowflake> {
    model(app).list.iter().map(|row| row.id).collect()
}

fn editor(app: &App) -> &flaxative_core::admin::RolesEditor {
    &app.admin.guild_settings.as_ref().expect("settings").roles
}

fn store_role(app: &App, id: Snowflake) -> Role {
    app.guilds.by_id[&GUILD].roles[&id].clone()
}

fn bar_shown(app: &App) -> bool {
    guild::settings_model(app)
        .expect("settings model")
        .bar
        .is_some()
}

fn creates(effects: &[Effect]) -> Vec<(EffectId, RoleCreateRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::CreateRole { guild_id, request },
            } if *guild_id == GUILD => Some((*id, request.clone())),
            _ => None,
        })
        .collect()
}

fn updates(effects: &[Effect]) -> Vec<(EffectId, Snowflake, RoleUpdateRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req:
                    ApiRequest::UpdateRole {
                        guild_id,
                        role_id,
                        request,
                    },
            } if *guild_id == GUILD => Some((*id, *role_id, request.clone())),
            _ => None,
        })
        .collect()
}

fn orders(effects: &[Effect]) -> Vec<(EffectId, Vec<RolePosition>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req:
                    ApiRequest::UpdateRolePositions {
                        guild_id,
                        positions,
                    },
            } if *guild_id == GUILD => Some((*id, positions.clone())),
            _ => None,
        })
        .collect()
}

fn deletes(effects: &[Effect]) -> Vec<(EffectId, Snowflake)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::DeleteRole { guild_id, role_id },
            } if *guild_id == GUILD => Some((*id, *role_id)),
            _ => None,
        })
        .collect()
}

fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn positions(ids: &[Snowflake]) -> Vec<RolePosition> {
    let n = ids.len();
    ids.iter()
        .enumerate()
        .map(|(index, id)| RolePosition {
            id: *id,
            position: i32::try_from(n - index).expect("small"),
        })
        .collect()
}

fn refuse(app: &mut App, id: EffectId, code: &str) -> Vec<Effect> {
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some(code.to_owned()),
            message: String::new(),
        },
    })
}

fn answer(app: &mut App, result: ApiResult) -> Vec<Effect> {
    app.apply(CoreEvent::Api(result))
}

fn gateway(app: &mut App, event: GatewayEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Gateway(event))
}

/// The server's answer to an `UpdateRole`, and the `GUILD_ROLE_UPDATE` that follows.
fn role_updated(app: &mut App, role: Role) -> Vec<Effect> {
    let mut effects = answer(
        app,
        ApiResult::RoleUpdated {
            guild_id: GUILD,
            role: Box::new(role.clone()),
        },
    );
    effects.extend(gateway(
        app,
        GatewayEvent::GuildRoleUpdate {
            guild_id: GUILD,
            role,
        },
    ));
    effects
}

fn with_edit(mut role: Role, edit: &RoleEdit) -> Role {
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
    role
}

fn name(text: &str) -> RoleEdit {
    RoleEdit {
        name: Some(text.to_owned()),
        ..RoleEdit::default()
    }
}

#[test]
fn list_order_and_everyone_last() {
    let app = Setup::member().app();
    let model = model(&app);
    assert_eq!(
        list_ids(&app),
        vec![ABOVE, ACTOR, BELOW, LOW2, ZERO, GUILD],
        "by position, the lower id first at equal positions, @everyone last"
    );
    let locked: Vec<bool> = model.list.iter().map(|row| row.locked).collect();
    assert_eq!(locked, [true, true, false, false, false, false]);
    let draggable: Vec<bool> = model.list.iter().map(|row| row.draggable).collect();
    assert_eq!(draggable, [false, false, true, true, true, false]);
    assert!(model.can_create);
    // Nothing chosen yet: the first role is shown, as the original's desktop layout.
    assert!(model.list[0].selected);
    let editor = model.editor.expect("editor");
    assert_eq!(editor.role_id, ABOVE);
    assert!(editor.locked);
    assert_eq!(model.list[0].name, "role-3");

    // The owner locks nothing.
    let app = Setup::owner().app();
    assert!(model_of(&app).list.iter().all(|row| !row.locked));
    // Without MANAGE_ROLES the tab is not offered at all.
    let mut setup = Setup::member();
    setup.actor = Permissions::KICK_MEMBERS;
    let mut app = ready_app();
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        setup.snapshot(),
    ))));
    admin(
        &mut app,
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Roles),
        },
    );
    assert!(roles::model(&app).is_none());
}

fn model_of(app: &App) -> RolesModel {
    model(app)
}

#[test]
fn create_selects_on_event() {
    let mut app = Setup::member().app();
    let effects = act(&mut app, RoleAction::Create);
    let created = creates(&effects);
    assert_eq!(created.len(), 1);
    assert_eq!(
        created[0].1,
        RoleCreateRequest::named("New role".to_owned())
    );
    // The answer alone does not select: the role is not in the store yet.
    answer(
        &mut app,
        ApiResult::RoleCreated {
            guild_id: GUILD,
            role: Box::new(role(NEW, 1, Permissions::empty())),
        },
    );
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("Role created successfully")
    );
    assert_ne!(editor(&app).selected, Some(NEW));
    gateway(
        &mut app,
        GatewayEvent::GuildRoleCreate {
            guild_id: GUILD,
            role: role(NEW, 1, Permissions::empty()),
        },
    );
    assert_eq!(editor(&app).selected, Some(NEW));
    assert_eq!(model(&app).editor.expect("editor").role_id, NEW);
    // A role created elsewhere afterwards is not selected.
    let other = Snowflake(NEW.0 + 1);
    gateway(
        &mut app,
        GatewayEvent::GuildRoleCreate {
            guild_id: GUILD,
            role: role(other, 1, Permissions::empty()),
        },
    );
    assert_eq!(editor(&app).selected, Some(NEW));
}

#[test]
fn max_roles_error_text() {
    let mut app = Setup::member().app();
    let effects = act(&mut app, RoleAction::Create);
    let (id, _) = creates(&effects)[0].clone();
    refuse(&mut app, id, "MAX_GUILD_ROLES");
    assert_eq!(
        app.admin.error.as_deref(),
        Some("You've reached the maximum of 250 community roles.")
    );
    // Any other refusal: the original's title.
    let effects = act(&mut app, RoleAction::Create);
    let (id, _) = creates(&effects)[0].clone();
    refuse(&mut app, id, "MISSING_PERMISSIONS");
    assert_eq!(app.admin.error.as_deref(), Some("Couldn't create role"));
    // The failed create selects nothing that arrives later.
    gateway(
        &mut app,
        GatewayEvent::GuildRoleCreate {
            guild_id: GUILD,
            role: role(NEW, 1, Permissions::empty()),
        },
    );
    assert_ne!(editor(&app).selected, Some(NEW));
}

#[test]
fn edits_accumulate_per_role() {
    let mut app = Setup::member().app();
    select(&mut app, BELOW);
    assert!(edit(&mut app, name("Mods")).is_empty());
    edit(
        &mut app,
        RoleEdit {
            color: Some(0x00ff_0000),
            ..RoleEdit::default()
        },
    );
    select(&mut app, LOW2);
    edit(
        &mut app,
        RoleEdit {
            hoist: Some(true),
            ..RoleEdit::default()
        },
    );
    let edits = &editor(&app).edits;
    assert_eq!(
        edits[&BELOW],
        RoleEdit {
            name: Some("Mods".to_owned()),
            color: Some(0x00ff_0000),
            ..RoleEdit::default()
        }
    );
    assert_eq!(
        edits[&LOW2],
        RoleEdit {
            hoist: Some(true),
            ..RoleEdit::default()
        }
    );
    // The list shows the edits; the bar shows; nothing was sent.
    let row = model(&app).list.into_iter().find(|row| row.id == BELOW);
    let row = row.expect("row");
    assert_eq!((row.name.as_str(), row.color), ("Mods", 0x00ff_0000));
    assert!(bar_shown(&app));
    // Back to the server's value: that field is no longer an edit.
    select(&mut app, BELOW);
    edit(&mut app, name("role-211"));
    assert_eq!(
        editor(&app).edits[&BELOW],
        RoleEdit {
            color: Some(0x00ff_0000),
            ..RoleEdit::default()
        }
    );
    select(&mut app, LOW2);
    edit(
        &mut app,
        RoleEdit {
            hoist: Some(false),
            ..RoleEdit::default()
        },
    );
    assert!(!editor(&app).edits.contains_key(&LOW2));
    // The name is cut to 100 characters (`maxLength={100}`).
    select(&mut app, BELOW);
    edit(&mut app, name(&"x".repeat(120)));
    assert_eq!(
        editor(&app).edits[&BELOW].name.as_deref(),
        Some("x".repeat(100).as_str())
    );
    // "Reset" drops every edit.
    admin(&mut app, AdminAction::Form(FormAction::Reset));
    assert!(editor(&app).edits.is_empty());
    assert!(!bar_shown(&app));
}

#[test]
fn blocked_switch_changes_nothing() {
    let mut app = Setup::member().app();
    select(&mut app, BELOW);
    // The user lacks BAN_MEMBERS: cannot grant it.
    assert!(
        act(
            &mut app,
            RoleAction::TogglePermission(Permissions::BAN_MEMBERS)
        )
        .is_empty()
    );
    assert!(editor(&app).edits.is_empty());
    let switch = |app: &App, permission: Permissions| {
        model(app)
            .editor
            .expect("editor")
            .groups
            .iter()
            .flat_map(|group| group.rows.iter())
            .find(|row| row.permission == permission)
            .cloned()
            .expect("row")
    };
    assert!(switch(&app, Permissions::BAN_MEMBERS).disabled.is_some());
    // One they have: flipped in the edits.
    act(
        &mut app,
        RoleAction::TogglePermission(Permissions::MANAGE_ROLES),
    );
    assert_eq!(
        editor(&app).edits[&BELOW].permissions,
        Some(Permissions::KICK_MEMBERS | Permissions::SEND_MESSAGES | Permissions::MANAGE_ROLES)
    );
    assert!(switch(&app, Permissions::MANAGE_ROLES).on);
    // A locked role: nothing can be changed.
    select(&mut app, ABOVE);
    act(
        &mut app,
        RoleAction::TogglePermission(Permissions::KICK_MEMBERS),
    );
    edit(&mut app, name("Taken"));
    act(&mut app, RoleAction::ClearPermissions);
    assert!(!editor(&app).edits.contains_key(&ABOVE));
    let model = model(&app).editor.expect("editor");
    assert!(model.locked && !model.can_edit);
}

/// "Clear permissions" clears what the editor lists. The bits it does not list stay: the
/// soundboard's on an instance without the soundboard (or not known to have it, #1407), and
/// any bit this client does not know, so that an administrator cannot wipe what they never
/// saw.
#[test]
fn clear_permissions_keeps_the_bits_the_editor_does_not_list() {
    let unknown = Permissions::from_bits_retain(1 << 62);
    let soundboard = Permissions::USE_SOUNDBOARD | Permissions::USE_EXTERNAL_SOUNDS;
    let held = Permissions::KICK_MEMBERS | Permissions::SEND_MESSAGES | soundboard | unknown;
    for (supported, kept) in [(true, unknown), (false, soundboard | unknown)] {
        let setup = Setup {
            owner: true,
            below: role_json(BELOW, 1, held),
            soundboard: supported,
            ..Setup::member()
        };
        let mut app = setup.app();
        select(&mut app, BELOW);
        act(&mut app, RoleAction::ClearPermissions);
        assert_eq!(
            editor(&app).edits[&BELOW].permissions,
            Some(kept),
            "soundboard supported: {supported}"
        );
    }
}

#[test]
fn clear_permissions() {
    let mut app = Setup::member().app();
    select(&mut app, BELOW);
    act(&mut app, RoleAction::ClearPermissions);
    assert_eq!(
        editor(&app).edits[&BELOW].permissions,
        Some(Permissions::empty())
    );
    let editor_model = model(&app).editor.expect("editor");
    assert!(
        editor_model
            .groups
            .iter()
            .flat_map(|group| group.rows.iter())
            .all(|row| !row.on)
    );
}

#[test]
fn move_within_manageable_roles() {
    let mut app = Setup::member().app();
    assert!(mv(&mut app, LOW2, RoleMoveTarget::Above(BELOW)).is_empty());
    assert_eq!(
        editor(&app).order,
        Some(vec![ABOVE, ACTOR, LOW2, BELOW, ZERO, GUILD])
    );
    assert_eq!(list_ids(&app), vec![ABOVE, ACTOR, LOW2, BELOW, ZERO, GUILD]);
    assert!(bar_shown(&app));
    mv(&mut app, ZERO, RoleMoveTarget::Above(LOW2));
    assert_eq!(list_ids(&app), vec![ABOVE, ACTOR, ZERO, LOW2, BELOW, GUILD]);
    // Back where the server has them: nothing pending.
    mv(&mut app, ZERO, RoleMoveTarget::Above(GUILD));
    mv(&mut app, LOW2, RoleMoveTarget::Below(BELOW));
    assert_eq!(editor(&app).order, None);
    assert!(!bar_shown(&app));
}

#[test]
fn locked_role_cannot_move_or_be_crossed() {
    let mut app = Setup::member().app();
    for (role, target) in [
        // A locked role does not move.
        (ACTOR, RoleMoveTarget::Below(LOW2)),
        (ABOVE, RoleMoveTarget::Below(ZERO)),
        // Nor is a role dropped above or across one.
        (BELOW, RoleMoveTarget::Above(ACTOR)),
        (BELOW, RoleMoveTarget::Above(ABOVE)),
        (LOW2, RoleMoveTarget::Below(ABOVE)),
        // @everyone stays last and never moves.
        (BELOW, RoleMoveTarget::Below(GUILD)),
        (GUILD, RoleMoveTarget::Above(BELOW)),
        // Onto itself.
        (BELOW, RoleMoveTarget::Above(BELOW)),
    ] {
        mv(&mut app, role, target);
        assert_eq!(editor(&app).order, None, "{role:?} {target:?}");
    }
    // The owner may put anything anywhere above @everyone.
    let mut app = Setup::owner().app();
    mv(&mut app, BELOW, RoleMoveTarget::Above(ABOVE));
    assert_eq!(list_ids(&app), vec![BELOW, ABOVE, ACTOR, LOW2, ZERO, GUILD]);
    mv(&mut app, ABOVE, RoleMoveTarget::Below(GUILD));
    assert_eq!(list_ids(&app), vec![BELOW, ABOVE, ACTOR, LOW2, ZERO, GUILD]);
}

#[test]
fn removing_self_assignable_role_saves_normalized_section_without_membership_changes() {
    let mut app = Setup::owner().app();
    app.guilds.by_id.get_mut(&GUILD).expect("guild").guild.features.push(
        fluxer_proto::models::guild_features::SELF_ASSIGNABLE_ROLES.to_owned(),
    );
    // This reducer fixture models an enabled experiment with guild-specific eligibility.
    // READY alone leaves the authenticated rollout loading; a guild feature is not enough.
    let owner_id = app.session.user().expect("synthetic signed-in owner").id;
    app.session.self_assignable_roles =
        flaxative_core::SelfAssignableRolesEligibility::Enabled {
            owner_id,
            user_assigned: false,
        };
    assert!(app.session.self_assignable_roles_admin_active(true));
    app.guilds.by_id.get_mut(&GUILD).expect("guild").guild.self_assignable_role_sections = vec![
        SelfAssignableRoleSection {
            id: Snowflake(1_533_500_000_000_000_020),
            content: "Choose roles".to_owned(),
            roles: vec![BELOW, LOW2, ZERO].into_iter().map(|id| SelfAssignableRole {
                id, description: String::new(),
            }).collect(),
            max_roles: Some(3),
            required_role_ids: Vec::new(),
        },
    ];

    select(&mut app, BELOW);
    assert!(act(&mut app, RoleAction::SetSelfAssignable(false)).is_empty());
    let staged = editor(&app).self_assignable_sections.as_ref().expect("staged sections");
    assert_eq!(staged[0].max_roles, Some(2));
    let expected_sections = staged.to_vec();

    let effects = save(&mut app);
    let saved = effects.iter().filter_map(|effect| match effect {
        Effect::Api { req: ApiRequest::UpdateSelfAssignableRoleSections { guild_id, request }, .. }
            if *guild_id == GUILD => Some(request.sections.clone()),
        _ => None,
    }).collect::<Vec<_>>();
    assert_eq!(saved, vec![expected_sections]);
    assert!(!effects.iter().any(|effect| matches!(effect, Effect::Api { req:
        ApiRequest::AddMemberRole { .. } | ApiRequest::RemoveMemberRole { .. }
        | ApiRequest::AddOwnMemberRole { .. } | ApiRequest::RemoveOwnMemberRole { .. }, ..
    })), "editing the configuration never changes a member's roles");
}

#[test]
fn save_sends_changed_roles_then_order_without_everyone_and_locked() {
    let mut app = Setup::member().app();
    select(&mut app, BELOW);
    edit(&mut app, name("Mods"));
    // A thread bit, saved without it while threads are not active for the guild.
    act(
        &mut app,
        RoleAction::TogglePermission(Permissions::CREATE_PUBLIC_THREADS),
    );
    select(&mut app, GUILD);
    act(
        &mut app,
        RoleAction::TogglePermission(Permissions::KICK_MEMBERS),
    );
    mv(&mut app, LOW2, RoleMoveTarget::Above(BELOW));

    let effects = save(&mut app);
    let mut sent = updates(&effects);
    sent.sort_by_key(|(_, role, _)| *role);
    assert_eq!(sent.len(), 2, "one PATCH per changed role: {effects:?}");
    assert!(
        orders(&effects).is_empty(),
        "the order goes after the roles"
    );
    let (_, everyone_id, everyone_request) = &sent[0];
    assert_eq!(*everyone_id, GUILD);
    assert_eq!(
        *everyone_request,
        RoleUpdateRequest {
            permissions: Some(Permissions::SEND_MESSAGES | Permissions::KICK_MEMBERS),
            ..RoleUpdateRequest::default()
        }
    );
    let (_, below_id, below_request) = &sent[1];
    assert_eq!(*below_id, BELOW);
    assert_eq!(
        *below_request,
        RoleUpdateRequest {
            name: Some("Mods".to_owned()),
            permissions: Some(Permissions::KICK_MEMBERS | Permissions::SEND_MESSAGES),
            ..RoleUpdateRequest::default()
        }
    );
    let bar = guild::settings_model(&app)
        .expect("model")
        .bar
        .expect("bar");
    assert!(bar.saving);

    // Each answer settles its role; the last one sends the order.
    let everyone = with_edit(
        store_role(&app, GUILD),
        &RoleEdit {
            permissions: everyone_request.permissions,
            ..RoleEdit::default()
        },
    );
    assert!(orders(&role_updated(&mut app, everyone)).is_empty());
    let below = with_edit(
        store_role(&app, BELOW),
        &RoleEdit {
            name: Some("Mods".to_owned()),
            ..RoleEdit::default()
        },
    );
    let effects = role_updated(&mut app, below);
    let sent = orders(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].1, positions(&[LOW2, BELOW, ZERO]));

    answer(
        &mut app,
        ApiResult::RolePositionsUpdated { guild_id: GUILD },
    );
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("Roles updated successfully")
    );
    assert!(!bar_shown(&app));
    assert_eq!(editor(&app).order, None);
    // Every answered field leaves the edits: the form is clean.
    assert!(editor(&app).edits.is_empty(), "{:?}", editor(&app).edits);

    // Only an order: sent at once. A blank name is refused before anything is sent.
    let mut app = Setup::member().app();
    mv(&mut app, LOW2, RoleMoveTarget::Above(BELOW));
    assert_eq!(orders(&save(&mut app)).len(), 1);
    let mut app = Setup::member().app();
    select(&mut app, BELOW);
    edit(&mut app, name("  "));
    assert!(save(&mut app).is_empty());
    assert_eq!(
        editor(&app).error.as_deref(),
        Some("Give the role a name before saving.")
    );
}

#[test]
fn partial_failure_keeps_remaining_edits() {
    let mut app = Setup::member().app();
    select(&mut app, BELOW);
    edit(&mut app, name("Mods"));
    select(&mut app, LOW2);
    edit(&mut app, name("Helpers"));
    mv(&mut app, LOW2, RoleMoveTarget::Above(BELOW));
    let effects = save(&mut app);
    let sent = updates(&effects);
    assert_eq!(sent.len(), 2);
    let (low2_id, _, _) = sent
        .iter()
        .find(|(_, role, _)| *role == LOW2)
        .cloned()
        .expect("LOW2");
    let below = with_edit(store_role(&app, BELOW), &name("Mods"));
    role_updated(&mut app, below);
    let effects = refuse(&mut app, low2_id, "MISSING_PERMISSIONS");
    assert!(orders(&effects).is_empty(), "no order after a failure");
    let editor = editor(&app);
    assert!(!editor.edits.contains_key(&BELOW));
    assert_eq!(editor.edits[&LOW2], name("Helpers"));
    assert!(editor.order.is_some());
    let bar = guild::settings_model(&app)
        .expect("model")
        .bar
        .expect("bar");
    assert!(!bar.saving);
    assert_eq!(bar.error.as_deref(), Some("Couldn't update roles"));
}

/// The role-order lock answers 423 `GENERAL_ERROR` with `Retry-After: 2` (spec §3.4); the
/// original does not send the order again, and neither does a `RESOURCE_LOCKED` refusal.
#[test]
fn locked_reorder_is_not_sent_again() {
    for (status, code) in [(423, "GENERAL_ERROR"), (423, "RESOURCE_LOCKED")] {
        let mut app = Setup::member().app();
        mv(&mut app, LOW2, RoleMoveTarget::Above(BELOW));
        let pending = editor(&app).order.clone();
        assert!(pending.is_some());
        let effects = save(&mut app);
        let (first, _) = orders(&effects)[0].clone();
        let effects = app.apply(CoreEvent::EffectFailed {
            id: first,
            error: CoreError::Http {
                status,
                code: Some(code.to_owned()),
                message: String::new(),
            },
        });
        assert!(timers(&effects).is_empty(), "{code}: no timer");
        assert!(orders(&effects).is_empty(), "{code}: not sent again");
        let bar = guild::settings_model(&app)
            .expect("model")
            .bar
            .expect("bar");
        assert_eq!(
            bar.error.as_deref(),
            Some("Couldn't update roles"),
            "{code}"
        );
        assert_eq!(
            editor(&app).order,
            pending,
            "{code}: the pending order is kept"
        );
        assert!(!editor(&app).saving, "{code}");
    }
}

#[test]
fn duplicate_three_requests_in_order() {
    let mut setup = Setup::member();
    let mut below = role_json(
        BELOW,
        1,
        Permissions::KICK_MEMBERS | Permissions::BAN_MEMBERS,
    );
    below["color"] = json!(0x0012_3456);
    below["hoist"] = json!(true);
    below["mentionable"] = json!(true);
    setup.below = below;
    let mut app = setup.app();
    let effects = act(&mut app, RoleAction::Duplicate(BELOW));
    let created = creates(&effects);
    assert_eq!(created.len(), 1);
    assert_eq!(
        created[0].1,
        RoleCreateRequest {
            name: "role-211 copy".to_owned(),
            color: Some(0x0012_3456),
            // Only what the user has: BAN_MEMBERS is dropped.
            permissions: Some(Permissions::KICK_MEMBERS),
            icon_source_role_id: None,
        }
    );
    assert!(updates(&effects).is_empty() && orders(&effects).is_empty());

    let new_role = role(NEW, 1, Permissions::KICK_MEMBERS);
    let effects = answer(
        &mut app,
        ApiResult::RoleCreated {
            guild_id: GUILD,
            role: Box::new(new_role.clone()),
        },
    );
    let sent = updates(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        (sent[0].1, sent[0].2.clone()),
        (
            NEW,
            RoleUpdateRequest {
                hoist: Some(true),
                mentionable: Some(true),
                ..RoleUpdateRequest::default()
            }
        )
    );
    assert!(orders(&effects).is_empty());
    gateway(
        &mut app,
        GatewayEvent::GuildRoleCreate {
            guild_id: GUILD,
            role: new_role.clone(),
        },
    );
    // Shown below its source at once; not an unsaved change.
    assert_eq!(
        list_ids(&app),
        vec![ABOVE, ACTOR, BELOW, NEW, LOW2, ZERO, GUILD]
    );
    assert!(!bar_shown(&app));
    assert_eq!(editor(&app).selected, Some(NEW));

    let mut updated = new_role;
    updated.hoist = true;
    updated.mentionable = true;
    let effects = role_updated(&mut app, updated);
    let sent = orders(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1, positions(&[BELOW, NEW, LOW2, ZERO]));
    answer(
        &mut app,
        ApiResult::RolePositionsUpdated { guild_id: GUILD },
    );
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("Role created successfully")
    );

    // The copy's name is cut to 100 characters.
    let mut long = store_role(&app, LOW2);
    long.name = "y".repeat(98);
    gateway(
        &mut app,
        GatewayEvent::GuildRoleUpdate {
            guild_id: GUILD,
            role: long,
        },
    );
    let effects = act(&mut app, RoleAction::Duplicate(LOW2));
    let name = creates(&effects)[0].1.name.clone();
    assert_eq!(name.chars().count(), 100);
    assert_eq!(name, format!("{} c", "y".repeat(98)));
}

#[test]
fn delete_confirms_in_editor_not_in_menu() {
    let mut app = Setup::member().app();
    select(&mut app, BELOW);
    let effects = act(
        &mut app,
        RoleAction::Delete {
            role_id: BELOW,
            confirmed: false,
        },
    );
    assert!(effects.is_empty());
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::DeleteRole {
            guild_id: GUILD,
            role_id: BELOW,
        })
    );
    let effects = act(
        &mut app,
        RoleAction::Delete {
            role_id: BELOW,
            confirmed: true,
        },
    );
    assert_eq!(deletes(&effects), vec![(deletes(&effects)[0].0, BELOW)]);
    assert_eq!(app.chat.confirm, None);
    answer(
        &mut app,
        ApiResult::RoleDeleted {
            guild_id: GUILD,
            role_id: BELOW,
        },
    );
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("Role deleted successfully")
    );
    assert_eq!(editor(&app).selected, Some(LOW2), "the next role");

    // The context menu: copy, duplicate, then delete apart, which acts at once.
    let menu = roles::context_menu(&app, LOW2);
    let ids: Vec<Vec<MenuItemId>> = menu
        .groups
        .iter()
        .map(|group| group.iter().map(|item| item.id.clone()).collect())
        .collect();
    assert_eq!(
        ids,
        vec![
            vec![MenuItemId::COPY_ROLE_ID, MenuItemId::DUPLICATE_ROLE],
            vec![MenuItemId::DELETE_ROLE],
        ]
    );
    let labels: Vec<&str> = menu
        .groups
        .iter()
        .flatten()
        .map(|item| item.label.as_str())
        .collect();
    assert_eq!(labels, ["Copy role ID", "Duplicate role", "Delete role"]);
    let delete = &menu.groups[1][0];
    assert!(delete.danger);
    let MenuItemKind::Action(action) = &delete.kind else {
        panic!("not an action: {:?}", delete.kind);
    };
    let effects = app.apply(CoreEvent::User(action.clone()));
    assert_eq!(deletes(&effects).len(), 1);
    assert_eq!(app.chat.confirm, None);
    let MenuItemKind::Action(copy) = &menu.groups[0][0].kind else {
        panic!("not an action");
    };
    assert!(matches!(copy, UserAction::CopyId(IdKind::Role, id) if *id == LOW2));
    let effects = app.apply(CoreEvent::User(copy.clone()));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Clipboard(_))),
        "{effects:?}"
    );

    // No delete for @everyone or a locked role; a failed delete names the role.
    let rows = |app: &App, id| -> Vec<MenuItemId> {
        roles::context_menu(app, id)
            .groups
            .iter()
            .flatten()
            .map(|item| item.id.clone())
            .collect()
    };
    assert!(!rows(&app, GUILD).contains(&MenuItemId::DELETE_ROLE));
    assert!(!rows(&app, ABOVE).contains(&MenuItemId::DELETE_ROLE));
    assert!(
        act(
            &mut app,
            RoleAction::Delete {
                role_id: ABOVE,
                confirmed: true
            }
        )
        .is_empty()
    );
    let effects = act(
        &mut app,
        RoleAction::Delete {
            role_id: ZERO,
            confirmed: true,
        },
    );
    refuse(&mut app, deletes(&effects)[0].0, "MISSING_PERMISSIONS");
    assert_eq!(
        app.admin.error.as_deref(),
        Some("We couldn't delete \"role-0\". Try again.")
    );
}

/// @everyone: the server ignores its name, hoist and mentionable, and the editor hides
/// them; its permissions (and, as the original's `RoleEditor.tsx`, its colour) are edited.
#[test]
fn everyone_shows_permissions_only() {
    let mut app = Setup::member().app();
    select(&mut app, GUILD);
    let model = model(&app).editor.expect("editor");
    assert!(model.is_everyone && !model.locked && model.can_edit && !model.can_delete);
    edit(&mut app, name("everyone else"));
    edit(
        &mut app,
        RoleEdit {
            hoist: Some(true),
            mentionable: Some(true),
            ..RoleEdit::default()
        },
    );
    assert!(editor(&app).edits.is_empty());
    act(
        &mut app,
        RoleAction::TogglePermission(Permissions::KICK_MEMBERS),
    );
    assert_eq!(
        editor(&app).edits[&GUILD].permissions,
        Some(Permissions::SEND_MESSAGES | Permissions::KICK_MEMBERS)
    );
    assert!(
        act(
            &mut app,
            RoleAction::Delete {
                role_id: GUILD,
                confirmed: false
            }
        )
        .is_empty()
    );
    assert_eq!(app.chat.confirm, None);
}

#[test]
fn role_deleted_elsewhere_drops_its_edits_and_selection() {
    let mut app = Setup::member().app();
    select(&mut app, BELOW);
    edit(&mut app, name("Mods"));
    mv(&mut app, BELOW, RoleMoveTarget::Above(ZERO));
    assert!(editor(&app).order.is_some());
    gateway(
        &mut app,
        GatewayEvent::GuildRoleDelete {
            guild_id: GUILD,
            role_id: BELOW,
        },
    );
    let editor = editor(&app);
    assert!(editor.edits.is_empty());
    assert_eq!(editor.selected, None);
    // Without BELOW, the pending order is the server's: nothing left to save.
    assert_eq!(editor.order, None);
    assert!(!bar_shown(&app));
    assert_eq!(list_ids(&app), vec![ABOVE, ACTOR, LOW2, ZERO, GUILD]);
    assert_eq!(model(&app).editor.expect("editor").role_id, ABOVE);
}

#[test]
fn bulk_event_while_dragging_keeps_pending_order_valid() {
    let mut app = Setup::member().app();
    mv(&mut app, ZERO, RoleMoveTarget::Above(BELOW));
    assert_eq!(list_ids(&app), vec![ABOVE, ACTOR, ZERO, BELOW, LOW2, GUILD]);
    // Another client creates a role and reorders: LOW2 above BELOW.
    gateway(
        &mut app,
        GatewayEvent::GuildRoleCreate {
            guild_id: GUILD,
            role: role(NEW, 1, Permissions::empty()),
        },
    );
    gateway(
        &mut app,
        GatewayEvent::GuildRoleUpdateBulk {
            guild_id: GUILD,
            roles: vec![
                role(LOW2, 4, Permissions::empty()),
                role(ABOVE, 5, Permissions::empty()),
            ],
        },
    );
    let order = editor(&app).order.clone().expect("still pending");
    let mut sorted = order.clone();
    sorted.sort_unstable();
    let mut current: Vec<Snowflake> = app.guilds.by_id[&GUILD].roles.keys().copied().collect();
    current.sort_unstable();
    assert_eq!(sorted, current, "every role once: {order:?}");
    assert_eq!(order.last(), Some(&GUILD), "@everyone last");
    let index = |id| {
        order
            .iter()
            .position(|other| *other == id)
            .expect("present")
    };
    assert!(index(ZERO) < index(BELOW), "the user's move is kept");
    assert_eq!(list_ids(&app), order);
    // What the save sends leaves out the locked roles, which now include LOW2.
    let effects = save(&mut app);
    let sent = orders(&effects);
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0]
            .1
            .iter()
            .all(|position| ![GUILD, ABOVE, ACTOR, LOW2].contains(&position.id)),
        "{:?}",
        sent[0].1
    );
}

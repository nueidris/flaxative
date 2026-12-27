//! Member moderation (spec §3.5, §6.2 "Member actions"): nickname, roles, timeout, kick, ban,
//! transfer, and the members page.
//!
//! Server administration 13 fills the moderation, 15 the members page; 9a landed the state,
//! the actions and stubs. Transfer is Server administration 19's, the ban details 14's.
//!
//! Each action is the original's:
//!
//! - "Roles ▸" (`fluxer_app/src/features/ui/action_menu/items/GuildMemberMenuItems.tsx`
//!   `ManageRolesMenuItem`): every role but @everyone, highest first, a checkbox enabled with
//!   MANAGE_ROLES and [`perms::can_manage_role`]; a click sends `PUT`/`DELETE
//!   /guilds/{g}/members/{u}/roles/{r}` at once (`GuildMemberCommands.addRole`/`removeRole`).
//!   The box shows the change at once and goes back on a failure; the member's roles in the
//!   store change only with `GUILD_MEMBER_UPDATE`.
//! - "Change nickname" (`feat/user/components/modals/{BaseChangeNicknameModal,
//!   ChangeNicknameModal}.tsx`): at most 32 characters, trimmed, empty clears; one's own goes
//!   to `…/members/@me`.
//! - "Timeout" (`feat/moderation/components/modals/{TimeoutMemberModal,
//!   TimeoutMemberOptions}.ts*`): six durations, 1 hour by default; the end is the store's
//!   clock plus the duration; the trimmed reason only when not empty.
//! - "Remove timeout" (`RemoveTimeoutModal.tsx`) and "Kick member" (`KickMemberModal.tsx`):
//!   the store's confirm, open until the answer; kick has no reason.
//! - "Ban member" (`BanMemberModal.tsx`, `feat/moderation/constants/BanDeleteMessageOptions.ts`,
//!   `GuildCommands.banMemberRequest`).
//!
//! A modal closes on its answer with the original's toast; a failure keeps it open with the
//! text of [`failure_text`]. The member leaves the store through `GUILD_MEMBER_REMOVE`, never
//! through an answer. A member the store does not know is fetched first, with the request
//! the profile popout makes; the modal opens once it is in.
//!
//! The members page (`feat/channel/components/GuildMembersPage.tsx`,
//! `guild_members_page/*`) is what the main area shows for a guild in place of a channel. It
//! searches the server (`POST /guilds/{id}/members-search`) once per change of the search
//! field (300 ms after the last edit), a filter, the sort, the page or its size; a late
//! answer is dropped by its `seq`; while the server indexes it asks again every 5 seconds.
//! Divergences: the "Joined Fluxer" and "Join method" filters are not built (the plan's
//! actions carry the "Member since" and roles filters), and the rows are not checked against
//! the member cache (`ensureMembersLoaded`).

use std::time::Duration;

use fluxer_proto::models::guild_admin::guild_features;
use fluxer_proto::models::{
    BanCreateRequest, JoinSourceType, MemberSearchRequest, MemberSearchResponse,
    MemberSearchResult, MemberSort, MemberUpdateRequest, SortOrder,
};
use fluxer_proto::{GatewayEvent, Permissions, Role, Snowflake, Timestamp};

use super::perms::{self, ModerationCaps};
use super::{Admin, AdminAction, AdminCtx, Loadable};
use crate::app::App;
use crate::channel_create::UNEXPECTED_ERROR;
use crate::chat::Confirm;
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::guilds::{GuildRecord, Guilds};
use crate::ids::{EffectId, TimerId};
use crate::menus::{self, MenuModel, UserMenuContext};
use crate::selectors::members::UNKNOWN_USER_NAME;
use crate::selectors::profile::user_tag;
use crate::social::ConfirmText;
use crate::users::Users;

/// The member menu rows and the moderation modals. The `Open*` rows name the member; the
/// modal's own actions act on the member of the open modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberAction {
    /// "Change nickname".
    OpenNickname {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    /// "Save" in the nickname modal; empty clears it.
    SetNickname(String),
    /// A checkbox of "Roles ▸": sent at once.
    ToggleRole {
        guild_id: Snowflake,
        user_id: Snowflake,
        role_id: Snowflake,
    },
    /// A checkbox in the signed-in member's self-assignable role picker.
    ToggleSelfAssignableRole {
        guild_id: Snowflake,
        role_id: Snowflake,
    },
    /// "Timeout".
    OpenTimeout {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    /// "Timeout" in the timeout modal.
    Timeout { duration: Duration, reason: String },
    /// "Remove timeout"; without `confirmed` it asks first.
    RemoveTimeout {
        guild_id: Snowflake,
        user_id: Snowflake,
        confirmed: bool,
    },
    /// "Kick member"; without `confirmed` it asks first.
    Kick {
        guild_id: Snowflake,
        user_id: Snowflake,
        confirmed: bool,
    },
    /// "Ban member".
    OpenBan {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    /// "Ban" in the ban modal.
    Ban(BanForm),
    /// "Transfer ownership".
    OpenTransfer {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    /// "Transfer ownership" in its modal; without `confirmed` it asks first.
    Transfer { confirmed: bool },
}

/// What the ban modal submits (`BanMemberModal.tsx`). Its default is the modal's: a
/// permanent ban deleting the last 24 hours of messages, no reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BanForm {
    /// How long the ban lasts, in seconds; 0 is permanent.
    pub duration_seconds: u64,
    /// "Delete message history", in seconds.
    pub delete_message_seconds: u32,
    /// The reason; empty sends none.
    pub reason: String,
}

impl Default for BanForm {
    fn default() -> Self {
        Self {
            duration_seconds: 0,
            delete_message_seconds: DEFAULT_BAN_HISTORY_SECONDS,
            reason: String::new(),
        }
    }
}

/// The moderation modal that is open (spec §6.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModerationModal {
    Nickname {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    Timeout {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    RemoveTimeout {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    Kick {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    Ban {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    Transfer {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    BanDetails {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
}

/// The longest nickname (`BaseChangeNicknameModal.tsx`), in characters.
pub const NICKNAME_MAX: usize = MemberUpdateRequest::NICK_MAX;
/// The longest timeout or ban reason, in characters.
pub const REASON_MAX: usize = MemberUpdateRequest::TIMEOUT_REASON_MAX;
/// A nickname over [`NICKNAME_MAX`] (`NICKNAME_MUST_NOT_EXCEED_32_CHARACTERS_DESCRIPTOR`).
pub const NICKNAME_TOO_LONG: &str = "Nickname must not exceed 32 characters";

/// One choice of a duration list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DurationChoice {
    pub seconds: u64,
    pub label: &'static str,
}

/// The timeout durations (`TimeoutMemberOptions.ts`), in order.
pub const TIMEOUT_DURATIONS: [DurationChoice; 6] = [
    DurationChoice {
        seconds: 60,
        label: "60 seconds",
    },
    DurationChoice {
        seconds: 5 * 60,
        label: "5 minutes",
    },
    DurationChoice {
        seconds: 10 * 60,
        label: "10 minutes",
    },
    DurationChoice {
        seconds: 60 * 60,
        label: "1 hour",
    },
    DurationChoice {
        seconds: 24 * 60 * 60,
        label: "1 day",
    },
    DurationChoice {
        seconds: 7 * 24 * 60 * 60,
        label: "1 week",
    },
];

/// The timeout modal's preselected duration (`durationOptions[3]`): 1 hour.
pub const DEFAULT_TIMEOUT_SECONDS: u64 = 60 * 60;

/// A choice of the ban modal's "Ban duration".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BanDuration {
    /// This many seconds; 0 is permanent.
    Seconds(u64),
    /// "Custom…": a number field from [`BanCreateRequest::MIN_TEMP_BAN_SECONDS`] to
    /// [`BanCreateRequest::MAX_TEMP_BAN_SECONDS`].
    Custom,
}

/// One entry of [`BAN_DURATIONS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BanDurationChoice {
    pub value: BanDuration,
    pub label: &'static str,
}

const DAY: u64 = 24 * 60 * 60;

/// The ban durations (`BanMemberModal.getBanDurationOptions`), in order; the first is the
/// default.
pub const BAN_DURATIONS: [BanDurationChoice; 10] = [
    BanDurationChoice {
        value: BanDuration::Seconds(0),
        label: "Permanent",
    },
    BanDurationChoice {
        value: BanDuration::Seconds(60 * 60),
        label: "1 hour",
    },
    BanDurationChoice {
        value: BanDuration::Seconds(12 * 60 * 60),
        label: "12 hours",
    },
    BanDurationChoice {
        value: BanDuration::Seconds(DAY),
        label: "1 day",
    },
    BanDurationChoice {
        value: BanDuration::Seconds(3 * DAY),
        label: "3 days",
    },
    BanDurationChoice {
        value: BanDuration::Seconds(5 * DAY),
        label: "5 days",
    },
    BanDurationChoice {
        value: BanDuration::Seconds(7 * DAY),
        label: "1 week",
    },
    BanDurationChoice {
        value: BanDuration::Seconds(14 * DAY),
        label: "2 weeks",
    },
    BanDurationChoice {
        value: BanDuration::Seconds(30 * DAY),
        label: "1 month",
    },
    BanDurationChoice {
        value: BanDuration::Custom,
        label: "Custom…",
    },
];

/// The custom ban duration field's label and helper text.
pub const CUSTOM_BAN_DURATION_LABEL: &str = "Custom ban duration (seconds)";
pub const CUSTOM_BAN_DURATION_HELP: &str = "Any value from 60 to 63072000 seconds.";

/// One choice of "Delete message history".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryChoice {
    pub seconds: u32,
    pub label: &'static str,
}

/// "Delete message history" (`BAN_DELETE_MESSAGE_OPTIONS`), in order.
pub const BAN_HISTORY: [HistoryChoice; 7] = [
    HistoryChoice {
        seconds: 0,
        label: "Don't delete any",
    },
    HistoryChoice {
        seconds: 3600,
        label: "Previous hour",
    },
    HistoryChoice {
        seconds: 21_600,
        label: "Previous 6 hours",
    },
    HistoryChoice {
        seconds: 43_200,
        label: "Previous 12 hours",
    },
    HistoryChoice {
        seconds: 86_400,
        label: "Previous 24 hours",
    },
    HistoryChoice {
        seconds: 259_200,
        label: "Previous 3 days",
    },
    HistoryChoice {
        seconds: 604_800,
        label: "Previous 7 days",
    },
];

/// `DEFAULT_BAN_DELETE_MESSAGE_SECONDS`: 24 hours.
pub const DEFAULT_BAN_HISTORY_SECONDS: u32 = 86_400;

/// What a moderation modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModerationModalModel {
    pub guild_id: Snowflake,
    pub user_id: Snowflake,
    /// "Change nickname", "Time out {tag}", "Ban {tag}".
    pub title: String,
    pub body: ModerationModalBody,
    /// The request is on its way: the buttons and fields are disabled.
    pub submitting: bool,
    /// Why the last attempt failed, in the original's words.
    pub error: Option<String>,
}

/// The fields of a moderation modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModerationModalBody {
    /// The field starts with `current`; `placeholder` is the user's display name. At most
    /// [`NICKNAME_MAX`] characters; "Save".
    Nickname {
        current: String,
        placeholder: String,
    },
    /// "Prevent {tag} from sending …", "Timeout duration" from [`TIMEOUT_DURATIONS`] with
    /// `default_seconds` chosen, "Reason (optional)" (at most [`REASON_MAX`]); "Timeout".
    Timeout {
        description: String,
        default_seconds: u64,
    },
    /// "Ban duration" from [`BAN_DURATIONS`], "Delete message history" from
    /// [`BAN_HISTORY`], "Reason (optional)" (at most [`REASON_MAX`]), as
    /// [`BanForm::default`] starts them; "Ban member".
    Ban,
}

/// The open nickname, timeout or ban modal; `None` when none is (Transfer is Server
/// administration 19's, the ban details 14's).
#[must_use]
pub fn modal(app: &App) -> Option<ModerationModalModel> {
    let modal = app.admin.moderation.as_ref()?;
    let (guild_id, user_id, kind) = modal_target(modal)?;
    let tag = tag(
        &app.users,
        &app.guilds,
        app.session.unique_usernames,
        guild_id,
        user_id,
    );
    let (title, body) = match kind {
        ModerationRequest::Nickname => {
            let member = app
                .guilds
                .by_id
                .get(&guild_id)
                .and_then(|record| record.members.get(&user_id));
            let user = app
                .users
                .get(user_id)
                .or_else(|| member.and_then(|member| member.user.full()));
            let placeholder = user
                .map(|user| {
                    user.global_name
                        .as_deref()
                        .filter(|name| !name.is_empty())
                        .unwrap_or(&user.username)
                        .to_owned()
                })
                .unwrap_or_else(|| UNKNOWN_USER_NAME.to_owned());
            (
                "Change nickname".to_owned(),
                ModerationModalBody::Nickname {
                    current: member
                        .and_then(|member| member.nick.clone())
                        .unwrap_or_default(),
                    placeholder,
                },
            )
        }
        ModerationRequest::Timeout => (
            format!("Time out {tag}"),
            ModerationModalBody::Timeout {
                description: format!(
                    "Prevent {tag} from sending messages, reacting, and joining voice channels for the specified duration."
                ),
                default_seconds: DEFAULT_TIMEOUT_SECONDS,
            },
        ),
        ModerationRequest::Ban => (format!("Ban {tag}"), ModerationModalBody::Ban),
        ModerationRequest::RemoveTimeout | ModerationRequest::Kick | ModerationRequest::Role => {
            return None;
        }
    };
    let state = &app.admin.member_moderation;
    Some(ModerationModalModel {
        guild_id,
        user_id,
        title,
        body,
        submitting: state
            .request
            .as_ref()
            .is_some_and(|request| request.is(kind, guild_id, user_id)),
        error: state.error.clone(),
    })
}

/// What the member menu may offer for `user_id`: [`perms::moderation_caps`] once the member
/// is in the store, `None` until then (a member the store does not know is fetched when a
/// moderation row is chosen).
#[must_use]
pub fn caps(app: &App, guild_id: Snowflake, user_id: Snowflake) -> Option<ModerationCaps> {
    app.guilds
        .by_id
        .get(&guild_id)?
        .members
        .contains_key(&user_id)
        .then(|| perms::moderation_caps(app, guild_id, user_id))
}

/// One checkbox of "Roles ▸".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleCheck {
    pub role: Snowflake,
    pub name: String,
    /// The role's colour, `0xRRGGBB`; 0 is none.
    pub color: u32,
    /// Whether the member has the role, or will once the request sent is through.
    pub checked: bool,
    /// MANAGE_ROLES and [`perms::can_manage_role`].
    pub enabled: bool,
}

/// A role offered by one server-configured self-assignable section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelfAssignableRoleCheck {
    pub section_id: Snowflake,
    pub content: String,
    pub role: Snowflake,
    pub name: String,
    pub description: String,
    pub color: u32,
    pub checked: bool,
    pub enabled: bool,
}

/// The checkboxes of "Roles ▸" for `user_id` in `guild_id` (`ManageRolesMenuItem`): every
/// role but @everyone, highest first; empty for a member or guild the store does not know.
/// Without MANAGE_ROLES every box is disabled (the menus show the read-only list then).
#[must_use]
pub fn roles_menu(app: &App, guild_id: Snowflake, user_id: Snowflake) -> Vec<RoleCheck> {
    let Some(record) = app.guilds.by_id.get(&guild_id) else {
        return Vec::new();
    };
    let Some(member) = record.members.get(&user_id) else {
        return Vec::new();
    };
    let manage_roles = app.session.user().is_some_and(|me| {
        app.guilds
            .guild_permissions(me.id, guild_id)
            .contains(Permissions::MANAGE_ROLES)
    });
    let mut roles: Vec<_> = record
        .roles
        .values()
        .filter(|role| role.id != guild_id)
        .collect();
    roles.sort_by(|a, b| {
        if perms::is_role_higher(a, b) {
            std::cmp::Ordering::Less
        } else if perms::is_role_higher(b, a) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    let pending = &app.admin.member_moderation.roles;
    roles
        .into_iter()
        .map(|role| RoleCheck {
            role: role.id,
            name: role.name.clone(),
            color: role.color,
            checked: has_role(pending, guild_id, user_id, role.id, &member.roles),
            enabled: manage_roles && perms::can_manage_role(app, guild_id, role),
        })
        .collect()
}

/// The signed-in member's available choices. Sections remain visible when their required-role
/// gate is unmet, but their choices are disabled. The server remains authoritative for limits.
#[must_use]
pub fn self_assignable_roles_menu(
    app: &App,
    guild_id: Snowflake,
    user_id: Snowflake,
) -> Vec<Vec<SelfAssignableRoleCheck>> {
    let Some(_) = app.session.user().filter(|me| me.id == user_id) else {
        return Vec::new();
    };
    let Some(record) = app.guilds.by_id.get(&guild_id) else {
        return Vec::new();
    };
    if !record.guild.has_feature(guild_features::SELF_ASSIGNABLE_ROLES_ENABLED) {
        return Vec::new();
    }
    let Some(member) = record.members.get(&user_id) else {
        return Vec::new();
    };
    let pending = &app.admin.member_moderation.roles;
    record
        .guild
        .self_assignable_role_sections
        .iter()
        .map(|section| {
            let eligible = section.required_role_ids.is_empty()
                || section
                    .required_role_ids
                    .iter()
                    .any(|required| member.roles.contains(required));
            let pending_choice = (section.max_roles == Some(1))
                .then(|| pending_for_section(pending, guild_id, user_id, section))
                .flatten();
            let single_choice_pending = pending_choice.is_some();
            let pending_selection = pending_choice.filter(|p| p.add).map(|p| p.role_id);
            let is_checked = |role_id| {
                pending_selection.map_or_else(
                    || has_role(pending, guild_id, user_id, role_id, &member.roles),
                    |selected| selected == role_id,
                )
            };
            let held = section
                .roles
                .iter()
                .filter(|choice| is_checked(choice.id))
                .count();
            section
                .roles
                .iter()
                .filter_map(|choice| {
                    let role = record.roles.get(&choice.id)?;
                    let checked = is_checked(choice.id);
                    let under_limit =
                        self_assignable_choice_under_limit(checked, section.max_roles, held);
                    Some(SelfAssignableRoleCheck {
                        section_id: section.id,
                        content: section.content.clone(),
                        role: choice.id,
                        name: role.name.clone(),
                        description: choice.description.clone(),
                        color: role.color,
                        checked,
                        // A member must be able to remove a role they already hold even
                        // after losing a section's required role.
                        enabled: (eligible || checked)
                            && under_limit
                            && !role.managed
                            && !single_choice_pending,
                    })
                })
                .collect()
        })
        .filter(|choices: &Vec<SelfAssignableRoleCheck>| !choices.is_empty())
        .collect()
}

fn pending_for_section<'a>(
    pending: &'a [PendingRole],
    guild_id: Snowflake,
    user_id: Snowflake,
    section: &fluxer_proto::models::SelfAssignableRoleSection,
) -> Option<&'a PendingRole> {
    pending.iter().rev().find(|p| {
        p.guild_id == guild_id && p.user_id == user_id
            && section.roles.iter().any(|choice| choice.id == p.role_id)
    })
}

fn self_assignable_choice_under_limit(checked: bool, max_roles: Option<u32>, held: usize) -> bool {
    checked || max_roles.is_none_or(|max| max == 1 || held < max as usize)
}

#[cfg(test)]
mod self_assignable_role_limit_tests {
    use super::self_assignable_choice_under_limit;

    #[test]
    fn single_role_sections_allow_replacement_and_multi_role_sections_keep_the_cap() {
        assert!(self_assignable_choice_under_limit(false, Some(1), 1));
        assert!(self_assignable_choice_under_limit(true, Some(1), 1));
        assert!(self_assignable_choice_under_limit(false, Some(2), 1));
        assert!(!self_assignable_choice_under_limit(false, Some(2), 2));
        assert!(self_assignable_choice_under_limit(true, Some(2), 2));
        assert!(self_assignable_choice_under_limit(false, None, usize::MAX));
    }


}

/// The texts of the "Kick member" and "Remove timeout" confirms (`KickMemberModal.tsx`,
/// `RemoveTimeoutModal.tsx`); `None` for the confirms of other tasks.
#[must_use]
pub fn confirm_text(app: &App, confirm: &Confirm) -> Option<ConfirmText> {
    let (guild_id, user_id) = match confirm {
        Confirm::KickMember { guild_id, user_id }
        | Confirm::RemoveTimeout { guild_id, user_id } => (*guild_id, *user_id),
        _ => return None,
    };
    let tag = tag(
        &app.users,
        &app.guilds,
        app.session.unique_usernames,
        guild_id,
        user_id,
    );
    let (title, body, button) = match confirm {
        Confirm::KickMember { .. } => (
            "Kick member",
            format!(
                "Are you sure you want to kick {tag} from the community? They will be able to rejoin with a new invite."
            ),
            "Kick",
        ),
        _ => (
            "Remove timeout",
            format!(
                "Removing the timeout will allow {tag} to send messages, react, and join voice channels again."
            ),
            "Remove timeout",
        ),
    };
    Some(ConfirmText {
        title: title.to_owned(),
        body,
        confirm: button.to_owned(),
        cancel: "Cancel".to_owned(),
        danger: true,
        switch: None,
    })
}

/// The action the confirm's primary button sends: the kick or the timeout removal,
/// confirmed; `None` for the confirms of other tasks.
#[must_use]
pub fn confirm_accept(confirm: &Confirm) -> Option<UserAction> {
    let action = match *confirm {
        Confirm::KickMember { guild_id, user_id } => MemberAction::Kick {
            guild_id,
            user_id,
            confirmed: true,
        },
        Confirm::RemoveTimeout { guild_id, user_id } => MemberAction::RemoveTimeout {
            guild_id,
            user_id,
            confirmed: true,
        },
        _ => return None,
    };
    Some(UserAction::Admin(AdminAction::Member(action)))
}

/// The original's text for a refused moderation request: the server's message for the
/// codes it names (`packages/errors/src/i18n/weblate/messages.json`), else the action's own
/// "Failed to … Try again." (`showGenericErrorModal` in each modal). The nickname shows the
/// server's message as its form does (`FormUtils.handleError`), the role checkboxes the
/// generic form error.
#[must_use]
pub fn failure_text(action: ModerationRequest, error: &CoreError) -> String {
    if let CoreError::Http {
        code: Some(code), ..
    } = error
    {
        let known = match code.as_str() {
            "MISSING_PERMISSIONS" => {
                Some("You don't have the permissions required to perform this action.")
            }
            "UNKNOWN_MEMBER" => Some("Member wasn't found in this community."),
            "TIMEOUT_CANNOT_EXCEED_365_DAYS" => {
                Some("Timeout can't be longer than 365 days from now.")
            }
            "TWO_FACTOR_REQUIRED" => Some("Two-factor authentication is required."),
            _ => None,
        };
        if let Some(text) = known {
            return text.to_owned();
        }
    }
    match action {
        ModerationRequest::Nickname => match error {
            CoreError::Http {
                code: Some(_),
                message,
                ..
            } if !message.trim().is_empty() => message.clone(),
            _ => UNEXPECTED_ERROR.to_owned(),
        },
        ModerationRequest::Role => UNEXPECTED_ERROR.to_owned(),
        ModerationRequest::Timeout => "Failed to time out member. Try again.".to_owned(),
        ModerationRequest::RemoveTimeout => "Failed to remove timeout. Try again.".to_owned(),
        ModerationRequest::Kick => "Failed to kick member. Try again.".to_owned(),
        ModerationRequest::Ban => "Failed to ban member. Try again.".to_owned(),
    }
}

/// What a member moderation request does (for [`failure_text`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModerationRequest {
    Nickname,
    Role,
    Timeout,
    RemoveTimeout,
    Kick,
    Ban,
}

/// What member moderation has on its way (`app.admin.member_moderation`).
#[derive(Clone, Debug, Default)]
pub struct MemberModeration {
    /// Role checkboxes sent and not yet seen in the store.
    roles: Vec<PendingRole>,
    /// The request of the open modal or confirm.
    request: Option<InFlight>,
    /// Why the open modal's last attempt failed.
    pub error: Option<String>,
    /// The modal waiting for its member to be fetched.
    awaiting: Option<(EffectId, ModerationModal)>,
}

impl MemberModeration {
    /// Whether a modal's or a confirm's request is on its way (its buttons are disabled).
    #[must_use]
    pub fn busy(&self) -> bool {
        self.request.is_some()
    }

    /// Whether a modal waits for its member to be fetched.
    #[must_use]
    pub fn fetching(&self) -> bool {
        self.awaiting.is_some()
    }
}

#[derive(Clone, Debug)]
struct PendingRole {
    id: EffectId,
    guild_id: Snowflake,
    user_id: Snowflake,
    role_id: Snowflake,
    /// Added (`PUT`) or removed (`DELETE`).
    add: bool,
    /// The server accepted it; it stays until the store agrees.
    answered: bool,
}

#[derive(Clone, Debug)]
struct InFlight {
    id: EffectId,
    kind: ModerationRequest,
    guild_id: Snowflake,
    user_id: Snowflake,
    /// The user's tag when it was sent, for the toast (the member may be gone by the
    /// answer).
    tag: String,
}

impl InFlight {
    fn is(&self, kind: ModerationRequest, guild_id: Snowflake, user_id: Snowflake) -> bool {
        self.kind == kind && self.guild_id == guild_id && self.user_id == user_id
    }
}

/// The member and modal kind of the nickname, timeout and ban modals.
fn modal_target(modal: &ModerationModal) -> Option<(Snowflake, Snowflake, ModerationRequest)> {
    match *modal {
        ModerationModal::Nickname { guild_id, user_id } => {
            Some((guild_id, user_id, ModerationRequest::Nickname))
        }
        ModerationModal::Timeout { guild_id, user_id } => {
            Some((guild_id, user_id, ModerationRequest::Timeout))
        }
        ModerationModal::Ban { guild_id, user_id } => {
            Some((guild_id, user_id, ModerationRequest::Ban))
        }
        _ => None,
    }
}

/// Whether the member has `role_id`, counting the checkbox sent last.
fn has_role(
    pending: &[PendingRole],
    guild_id: Snowflake,
    user_id: Snowflake,
    role_id: Snowflake,
    held: &[Snowflake],
) -> bool {
    pending
        .iter()
        .find(|p| p.guild_id == guild_id && p.user_id == user_id && p.role_id == role_id)
        .map_or_else(|| held.contains(&role_id), |p| p.add)
}

/// The user's tag (`formatUserTag`), from the user store or the member record.
fn tag(
    users: &Users,
    guilds: &Guilds,
    unique_usernames: bool,
    guild_id: Snowflake,
    user_id: Snowflake,
) -> String {
    users
        .get(user_id)
        .or_else(|| {
            guilds
                .by_id
                .get(&guild_id)
                .and_then(|record| record.members.get(&user_id))
                .and_then(|member| member.user.full())
        })
        .map_or_else(
            || UNKNOWN_USER_NAME.to_owned(),
            |user| user_tag(user, unique_usernames),
        )
}

/// The body of `PUT /guilds/{g}/bans/{u}` from the modal's form: a temporary ban clamped to
/// the server's range, the history to seven days, the reason cut to [`REASON_MAX`] and
/// `null` when empty (`reason || undefined`).
fn ban_request(form: &BanForm) -> BanCreateRequest {
    let ban_duration_seconds = if form.duration_seconds == 0 {
        0
    } else {
        form.duration_seconds.clamp(
            BanCreateRequest::MIN_TEMP_BAN_SECONDS,
            BanCreateRequest::MAX_TEMP_BAN_SECONDS,
        )
    };
    BanCreateRequest {
        delete_message_seconds: form
            .delete_message_seconds
            .min(BanCreateRequest::MAX_DELETE_MESSAGE_SECONDS),
        reason: (!form.reason.is_empty()).then(|| form.reason.chars().take(REASON_MAX).collect()),
        ban_duration_seconds,
    }
}
// ---------------------------------------------------------------------------------------
// The members page (Server administration 15).
// ---------------------------------------------------------------------------------------

/// Any of these opens the members page: the permissions `POST /guilds/{id}/members-search`
/// asks for (`api/guild/controllers/GuildMemberSearchController.ts`).
pub const MEMBERS_PAGE_PERMISSIONS: Permissions = Permissions::MANAGE_GUILD
    .union(Permissions::MANAGE_ROLES)
    .union(Permissions::MANAGE_NICKNAMES)
    .union(Permissions::BAN_MEMBERS)
    .union(Permissions::MODERATE_MEMBERS)
    .union(Permissions::KICK_MEMBERS);

/// The search field is sent this long after the last edit (`SEARCH_DEBOUNCE_MS`).
pub const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);
/// While the server indexes the community, the search is asked again this often
/// (`INDEXING_POLL_INTERVAL_MS`).
pub const INDEXING_POLL: Duration = Duration::from_secs(5);
/// The rows-per-page choices (`PAGE_SIZE_OPTIONS`); [`DEFAULT_PAGE_SIZE`] at first.
pub const PAGE_SIZES: [u32; 4] = [12, 25, 50, 100];
/// `DEFAULT_PAGE_SIZE`.
pub const DEFAULT_PAGE_SIZE: u32 = MemberSearchRequest::DEFAULT_LIMIT;
/// At most this many page buttons, the first and last included (`MAX_VISIBLE_PAGES`).
pub const MAX_VISIBLE_PAGES: u32 = 7;

/// The page's heading (`MembersTableToolbar.tsx`).
pub const MEMBERS_PAGE_TITLE: &str = "Recent members";
/// The search field's placeholder.
pub const SEARCH_PLACEHOLDER: &str = "Search by username or ID";
/// The sort button.
pub const SORT_LABEL: &str = "Sort";
/// The footer's page-size label (`MembersTableFooter.tsx`).
pub const ROWS_PER_PAGE: &str = "Rows per page";
/// The roles filter's first row (`RolesFilterMenuContent.tsx`).
pub const CLEAR_ALL: &str = "Clear all";
/// The last choice of the date filter, which opens the date range modal.
pub const CUSTOM_RANGE: &str = "Custom range...";
/// The date range modal (`GuildMembersDateRangeModal.tsx`).
pub const CUSTOM_RANGE_TITLE: &str = "Custom date range";
pub const CUSTOM_RANGE_AFTER: &str = "After date";
pub const CUSTOM_RANGE_BEFORE: &str = "Before date";
/// The owner's crown tooltip (`MemberTableRow.tsx`).
pub const COMMUNITY_OWNER: &str = "Community owner";
/// The "+N" tooltip.
pub const VIEW_ALL_ROLES: &str = "View all roles";
/// A failed search (`MembersTableEmptyState.tsx`).
pub const SEARCH_FAILED: &str = "Something went wrong loading members. Try again later.";
/// A search with no match.
pub const NO_MATCH: &str = "Nobody matches that search.";

/// The sort menu (`handleSortMenuOpen`), in order.
pub const SORT_OPTIONS: [(MemberPageSort, &str); 2] = [
    (MemberPageSort::Newest, "Newest first"),
    (MemberPageSort::Oldest, "Oldest first"),
];

/// The "Member since" filter's presets (`openDateRangeFilter`), in order; [`CUSTOM_RANGE`]
/// follows them.
pub const JOINED_FILTERS: [(DateFilter, &str); 8] = [
    (DateFilter::Any, "All"),
    (DateFilter::PastHour, "Past 1 hour"),
    (DateFilter::Past24h, "Past 24 hours"),
    (DateFilter::Past7d, "Past 7 days"),
    (DateFilter::Past2w, "Past 2 weeks"),
    (DateFilter::Past3w, "Past 3 weeks"),
    (DateFilter::Past4w, "Past 4 weeks"),
    (DateFilter::Past3m, "Past 3 months"),
];

const HOUR_SECONDS: i64 = 3600;
const DAY_SECONDS: i64 = 24 * HOUR_SECONDS;

/// The members page (spec §3.5, §6.1; `feat/channel/components/guild_members_page/*`).
#[derive(Clone, Debug, PartialEq)]
pub struct MembersPage {
    pub guild_id: Snowflake,
    /// The search field as typed; it reaches the server [`SEARCH_DEBOUNCE`] after the last
    /// edit.
    pub query: String,
    pub filters: MemberFilters,
    pub sort: MemberPageSort,
    /// From 0.
    pub page: u32,
    /// Rows per page: 12, 25, 50 or 100.
    pub size: u32,
    pub result: Loadable<MemberSearchResponse>,
    /// The query the searches carry (`searchQuery`, the field once the debounce ran out).
    pub(crate) applied_query: String,
    /// The debounce of the search field.
    pub(crate) debounce: Option<TimerId>,
    /// The next poll while the server indexes.
    pub(crate) retry: Option<TimerId>,
    /// The search on its way: its effect id and `seq`.
    pub(crate) in_flight: Option<(EffectId, u64)>,
    /// The last answer said the server is still indexing.
    pub(crate) indexing: bool,
}

impl MembersPage {
    /// The page of `guild_id` with the original's defaults: no filter, newest first, 25 rows.
    /// Its first search goes out with the event that opened it.
    #[must_use]
    pub fn new(guild_id: Snowflake) -> Self {
        Self {
            guild_id,
            query: String::new(),
            filters: MemberFilters::default(),
            sort: MemberPageSort::Newest,
            page: 0,
            size: DEFAULT_PAGE_SIZE,
            result: Loadable::Idle,
            applied_query: String::new(),
            debounce: None,
            retry: None,
            in_flight: None,
            indexing: false,
        }
    }

    /// Pages of [`size`](Self::size) rows over the last answer's total; 1 before any.
    #[must_use]
    pub fn total_pages(&self) -> u32 {
        match &self.result {
            Loadable::Loaded(response) => total_pages(response.total_result_count, self.size),
            _ => 1,
        }
    }
}

fn total_pages(total: u32, size: u32) -> u32 {
    total.div_ceil(size.max(1)).max(1)
}

/// The members page's filters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemberFilters {
    pub roles: Vec<Snowflake>,
    pub joined: DateFilter,
}

/// The "Member since" filter (`GuildMembersPageShared.ts`, `openDateRangeFilter`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DateFilter {
    #[default]
    Any,
    PastHour,
    Past24h,
    Past7d,
    Past2w,
    Past3w,
    Past4w,
    Past3m,
    /// Unix seconds, either bound open.
    Custom {
        from: Option<i64>,
        to: Option<i64>,
    },
}

/// `joined_at_gte` and `joined_at_lte` of a search: a preset is "since `now` minus its
/// length" (`Math.floor((Date.now() - duration) / 1000)`), with no upper bound; a custom
/// range is its two dates.
#[must_use]
pub fn date_bounds(filter: DateFilter, now: Timestamp) -> (Option<i64>, Option<i64>) {
    let length = match filter {
        DateFilter::Any => return (None, None),
        DateFilter::Custom { from, to } => return (from, to),
        DateFilter::PastHour => HOUR_SECONDS,
        DateFilter::Past24h => DAY_SECONDS,
        DateFilter::Past7d => 7 * DAY_SECONDS,
        DateFilter::Past2w => 14 * DAY_SECONDS,
        DateFilter::Past3w => 21 * DAY_SECONDS,
        DateFilter::Past4w => 28 * DAY_SECONDS,
        DateFilter::Past3m => 90 * DAY_SECONDS,
    };
    let since = now
        .unix_millis()
        .saturating_sub(length.saturating_mul(1000))
        .div_euclid(1000);
    (Some(since), None)
}

/// The members page's sort.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MemberPageSort {
    #[default]
    Newest,
    Oldest,
}

/// The members page's toolbar and pager.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MembersPageAction {
    /// Shows the page in the main area (the guild selected, no channel).
    Open {
        guild_id: Snowflake,
    },
    /// The search field (sent 300 ms after the last edit).
    Query(String),
    /// The roles filter: members with all of these (at most ten reach the server).
    SetRoles(Vec<Snowflake>),
    SetJoined(DateFilter),
    Sort(MemberPageSort),
    /// From 0.
    Page(u32),
    /// 12, 25, 50 or 100.
    PageSize(u32),
    /// Back to the channel the guild had open.
    Close,
}

/// The body of the page's search (`buildMemberSearchParams`): `limit`, `offset`, `sort_by`
/// and `sort_order` always, each filter only when set.
#[must_use]
pub fn search_request(page: &MembersPage, now: Timestamp) -> MemberSearchRequest {
    let (joined_at_gte, joined_at_lte) = date_bounds(page.filters.joined, now);
    MemberSearchRequest {
        query: (!page.applied_query.is_empty()).then(|| {
            page.applied_query
                .chars()
                .take(MemberSearchRequest::QUERY_MAX)
                .collect()
        }),
        limit: page.size,
        offset: page.page.saturating_mul(page.size),
        role_ids: page.filters.roles.clone(),
        joined_at_gte,
        joined_at_lte,
        sort_by: MemberSort::JoinedAt,
        sort_order: match page.sort {
            MemberPageSort::Newest => SortOrder::Desc,
            MemberPageSort::Oldest => SortOrder::Asc,
        },
        ..MemberSearchRequest::default()
    }
}

/// What the members page shows (`MembersTableView.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MembersPageModel {
    pub guild_id: Snowflake,
    pub toolbar: MembersToolbar,
    /// Name, Member since, Joined Fluxer, Join method, Roles; then the row's "…" column.
    pub columns: Vec<MembersColumn>,
    /// The rows of [`MembersPageState::Rows`]; empty otherwise.
    pub rows: Vec<MemberRow>,
    /// The pager, when the footer shows and there is more than one page.
    pub pages: Vec<PageButton>,
    /// Rows per page, one of [`PAGE_SIZES`].
    pub page_size: u32,
    /// Members matching over every page.
    pub total: u32,
    pub state: MembersPageState,
    /// The footer (rows per page, the pager) and the toolbar's count show.
    pub footer: bool,
    /// The page buttons are disabled while a search is on its way.
    pub searching: bool,
    pub sort: MemberPageSort,
    /// The "Member since" filter; a preset of [`JOINED_FILTERS`] or a custom range.
    pub joined: DateFilter,
    /// The roles filter's checkboxes, highest role first, @everyone left out.
    pub role_filter: Vec<RoleFilterRow>,
}

/// The toolbar above the table (`MembersTableToolbar.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MembersToolbar {
    /// [`MEMBERS_PAGE_TITLE`].
    pub title: &'static str,
    /// "Showing 3 of 28 total members", when the footer shows.
    pub subtitle: Option<String>,
    /// The search field's text.
    pub query: String,
    /// [`SEARCH_PLACEHOLDER`].
    pub placeholder: &'static str,
    /// [`SORT_LABEL`].
    pub sort_label: &'static str,
    /// The search field and the sort button are disabled while the server indexes.
    pub disabled: bool,
}

/// A column header (`MembersTableHeaderRow.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MembersColumn {
    pub label: String,
    /// The funnel button, on the columns that filter.
    pub filter: Option<ColumnFilter>,
}

/// A column's funnel button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnFilter {
    pub kind: MembersFilter,
    /// Its accessible label ("Filter by member since").
    pub label: &'static str,
    /// Drawn filled while the filter is set.
    pub active: bool,
}

/// The filters the page offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MembersFilter {
    /// [`JOINED_FILTERS`] and [`CUSTOM_RANGE`].
    MemberSince,
    /// [`MembersPageModel::role_filter`].
    Roles,
}

/// A checkbox of the roles filter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleFilterRow {
    pub role: Snowflake,
    pub name: String,
    /// `0xRRGGBB`; 0 is none.
    pub color: u32,
    pub checked: bool,
}

/// What the table shows instead of rows, or that it shows them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MembersPageState {
    /// The progress bar: a search is on its way.
    Loading,
    /// The progress bar: the server is indexing the community; it is asked again every 5 s.
    Indexing,
    /// [`SEARCH_FAILED`].
    Failed(String),
    /// [`NO_MATCH`].
    Empty(String),
    Rows,
}

/// One member of the table (`MemberTableRow.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    pub user: Snowflake,
    /// The member's nickname, else the search's nickname, global name or username.
    pub name: String,
    /// The colour of the member's highest coloured role, when the store has the member.
    pub name_color: Option<u32>,
    /// The user's tag (`formatUserTag`).
    pub tag: String,
    /// The crown ([`COMMUNITY_OWNER`]), unless the guild hides it.
    pub owner: bool,
    pub bot: bool,
    /// "Member since": "5 minutes ago", "3 days ago" ([`recent_or_relative`]).
    pub joined: String,
    /// For the tooltip's absolute date.
    pub joined_at: Timestamp,
    /// "Joined Fluxer": the account's creation, from its id.
    pub created: String,
    pub created_at: Timestamp,
    /// [`join_method_text`].
    pub join_method: String,
    /// "Invited by {name}" for an invite with its inviter; the platform admin's text.
    pub join_method_tooltip: Option<String>,
    /// The member's roles, highest first; the row shows the first and "+[`more`]".
    ///
    /// [`more`]: Self::more
    pub roles: Vec<RoleChip>,
    /// How many roles the "+N" button stands for.
    pub more: usize,
}

/// A role of a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleChip {
    pub role: Snowflake,
    pub name: String,
    /// `0xRRGGBB`; 0 is none.
    pub color: u32,
}

/// A button of the pager (`Pagination.tsx` `buildPaginationRange`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageButton {
    /// The page `index` (from 0; it reads `index + 1`).
    Page { index: u32, current: bool },
    /// "…": the original opens a page-number field there.
    Ellipsis,
}

/// The pager for page `current` (from 0) of `total` pages: every page up to
/// [`MAX_VISIBLE_PAGES`], else the first, a window around the current one, the last, and an
/// ellipsis for each gap. Nothing for a single page.
#[must_use]
pub fn page_buttons(current: u32, total: u32) -> Vec<PageButton> {
    if total <= 1 {
        return Vec::new();
    }
    let button = |number: u32| PageButton::Page {
        index: number - 1,
        current: number == current + 1,
    };
    if total <= MAX_VISIBLE_PAGES {
        return (1..=total).map(button).collect();
    }
    let current = i64::from(current) + 1;
    let total_i = i64::from(total);
    let inner = i64::from(MAX_VISIBLE_PAGES) - 2;
    let mut start = (current - inner / 2).max(2);
    let mut end = (current + (inner + 1) / 2 - 1).min(total_i - 1);
    while end - start + 1 < inner {
        if start > 2 {
            start -= 1;
        } else if end < total_i - 1 {
            end += 1;
        } else {
            break;
        }
    }
    let mut buttons = vec![button(1)];
    if start > 2 {
        buttons.push(PageButton::Ellipsis);
    }
    for number in start..=end {
        buttons.push(button(u32::try_from(number).unwrap_or(1)));
    }
    if end < total_i - 1 {
        buttons.push(PageButton::Ellipsis);
    }
    buttons.push(button(total));
    buttons
}

/// The "Join method" cell (`MemberTableRow.tsx` `joinMethodLabel`): a source this client does
/// not know, or none (the server sends `null` without MANAGE_GUILD), reads "Invite" as there.
#[must_use]
pub fn join_method_text(source: Option<JoinSourceType>, invite_code: Option<&str>) -> String {
    match source {
        Some(JoinSourceType::Creator) => "Community creator".to_owned(),
        Some(JoinSourceType::InstantInvite) => match invite_code.filter(|code| !code.is_empty()) {
            Some(code) => format!("Invite ({code})"),
            None => "Invite".to_owned(),
        },
        Some(JoinSourceType::VanityUrl) => "Vanity URL".to_owned(),
        Some(JoinSourceType::BotInvite) => "Bot invite".to_owned(),
        Some(JoinSourceType::AdminForceAdd) => "Platform admin".to_owned(),
        Some(JoinSourceType::Discovery) => "Explore".to_owned(),
        Some(JoinSourceType::Unknown(_)) | None => "Invite".to_owned(),
    }
}

/// `formatRecentOrFallback`: within a day, "N minutes ago" (at least 1) or "N hours ago";
/// else the relative time of a `<t:…:R>` timestamp ("3 days ago", "2 months ago").
#[must_use]
pub fn recent_or_relative(at: Timestamp, now: Timestamp) -> String {
    let ago = now.unix_millis().saturating_sub(at.unix_millis()).max(0) / 1000;
    if ago < DAY_SECONDS {
        let minutes = (ago / 60).max(1);
        if minutes < 60 {
            return plural(minutes, "minute");
        }
        return plural(minutes / 60, "hour");
    }
    let days = ago / DAY_SECONDS;
    let (count, unit) = if days >= 365 {
        (days / 365, "year")
    } else if days >= 30 {
        (days / 30, "month")
    } else if days >= 7 {
        (days / 7, "week")
    } else {
        (days, "day")
    };
    plural(count, unit)
}

fn plural(count: i64, unit: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{s} ago")
}

/// `{n, number}` in English: thousands grouped with commas.
fn grouped(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The open members page; `None` when the main area shows a channel.
#[must_use]
pub fn page_model(app: &App) -> Option<MembersPageModel> {
    let page = app.admin.members_page.as_ref()?;
    let record = app.guilds.by_id.get(&page.guild_id)?;
    let now = app.notif_settings.now();
    let state = if page.indexing {
        MembersPageState::Indexing
    } else {
        match &page.result {
            Loadable::Idle | Loadable::Loading => MembersPageState::Loading,
            Loadable::Failed(text) => MembersPageState::Failed(text.clone()),
            Loadable::Loaded(response) if response.members.is_empty() => {
                MembersPageState::Empty(NO_MATCH.to_owned())
            }
            Loadable::Loaded(_) => MembersPageState::Rows,
        }
    };
    let (rows, total) = match (&state, &page.result) {
        (MembersPageState::Rows, Loadable::Loaded(response)) => (
            response
                .members
                .iter()
                .map(|member| row(app, record, member, now))
                .collect::<Vec<_>>(),
            response.total_result_count,
        ),
        (_, Loadable::Loaded(response)) => (Vec::new(), response.total_result_count),
        _ => (Vec::new(), 0),
    };
    let footer = state == MembersPageState::Rows && total > 0;
    let pages = if footer {
        page_buttons(page.page, total_pages(total, page.size))
    } else {
        Vec::new()
    };
    let subtitle = footer.then(|| {
        let members = if total == 1 { "member" } else { "members" };
        format!(
            "Showing {} of {} total {members}",
            grouped(u32::try_from(rows.len()).unwrap_or(u32::MAX)),
            grouped(total)
        )
    });
    let columns = vec![
        MembersColumn {
            label: "Name".to_owned(),
            filter: None,
        },
        MembersColumn {
            label: "Member since".to_owned(),
            filter: Some(ColumnFilter {
                kind: MembersFilter::MemberSince,
                label: "Filter by member since",
                active: page.filters.joined != DateFilter::Any,
            }),
        },
        MembersColumn {
            label: "Joined Fluxer".to_owned(),
            filter: None,
        },
        MembersColumn {
            label: "Join method".to_owned(),
            filter: None,
        },
        MembersColumn {
            label: "Roles".to_owned(),
            filter: Some(ColumnFilter {
                kind: MembersFilter::Roles,
                label: "Filter by roles",
                active: !page.filters.roles.is_empty(),
            }),
        },
    ];
    let role_filter = roles_highest_first(record.roles.values().filter(|r| r.id != page.guild_id))
        .into_iter()
        .map(|role| RoleFilterRow {
            role: role.id,
            name: role.name.clone(),
            color: role.color,
            checked: page.filters.roles.contains(&role.id),
        })
        .collect();
    Some(MembersPageModel {
        guild_id: page.guild_id,
        toolbar: MembersToolbar {
            title: MEMBERS_PAGE_TITLE,
            subtitle,
            query: page.query.clone(),
            placeholder: SEARCH_PLACEHOLDER,
            sort_label: SORT_LABEL,
            disabled: page.indexing,
        },
        columns,
        rows,
        pages,
        page_size: page.size,
        total,
        state,
        footer,
        searching: page.in_flight.is_some(),
        sort: page.sort,
        joined: page.filters.joined,
        role_filter,
    })
}

/// `roles` by the hierarchy, highest first ([`perms::is_role_higher`]).
fn roles_highest_first<'a>(roles: impl Iterator<Item = &'a Role>) -> Vec<&'a Role> {
    let mut roles: Vec<&Role> = roles.collect();
    roles.sort_by(|a, b| {
        if perms::is_role_higher(a, b) {
            std::cmp::Ordering::Less
        } else if perms::is_role_higher(b, a) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
    roles
}

/// A row: the store's member and user where it has them (`MemberTableRow.tsx`), the search's
/// fields otherwise.
fn row(app: &App, record: &GuildRecord, found: &MemberSearchResult, now: Timestamp) -> MemberRow {
    let member = record.members.get(&found.user_id);
    let user = app
        .users
        .get(found.user_id)
        .or_else(|| member.and_then(|member| member.user.full()));
    let name = [
        member.and_then(|member| member.nick.as_deref()),
        found.nickname.as_deref(),
        found.global_name.as_deref(),
    ]
    .into_iter()
    .flatten()
    .find(|name| !name.is_empty())
    .unwrap_or(&found.username)
    .to_owned();
    let tag = match user {
        Some(user) => user_tag(user, app.session.unique_usernames),
        None => search_tag(found, app.session.unique_usernames),
    };
    let role_ids = member.map_or(found.role_ids.as_slice(), |member| member.roles.as_slice());
    let roles = roles_highest_first(
        role_ids
            .iter()
            .filter(|id| **id != record.guild.id)
            .filter_map(|id| record.roles.get(id)),
    );
    let name_color =
        member.and_then(|_| roles.iter().find(|role| role.color != 0).map(|r| r.color));
    let joined_at = member.map_or_else(
        || {
            Timestamp::from_unix_millis(found.joined_at.saturating_mul(1000))
                .unwrap_or_else(|| found.user_created_at())
        },
        |member| member.joined_at,
    );
    let created_at = found.user_created_at();
    let source = found.supplemental.join_source_type;
    let join_method_tooltip = match source {
        Some(JoinSourceType::InstantInvite) => found
            .supplemental
            .inviter_id
            .map(|inviter| format!("Invited by {}", inviter_name(app, record, inviter))),
        Some(JoinSourceType::AdminForceAdd) => Some(
            "This user was force-added to this community by a platform administrator.".to_owned(),
        ),
        _ => None,
    };
    let hide_crown = record
        .guild
        .features
        .iter()
        .any(|feature| feature == guild_features::HIDE_OWNER_CROWN);
    MemberRow {
        user: found.user_id,
        name,
        name_color,
        tag,
        owner: record.guild.owner_id == found.user_id && !hide_crown,
        bot: found.is_bot || user.is_some_and(|user| user.bot),
        joined: recent_or_relative(joined_at, now),
        joined_at,
        created: recent_or_relative(created_at, now),
        created_at,
        join_method: join_method_text(source, found.supplemental.source_invite_code.as_deref()),
        join_method_tooltip,
        more: roles.len().saturating_sub(1),
        roles: roles
            .into_iter()
            .map(|role| RoleChip {
                role: role.id,
                name: role.name.clone(),
                color: role.color,
            })
            .collect(),
    }
}

/// `formatUserTag({username, discriminator, bot})` for a user the store does not have.
fn search_tag(found: &MemberSearchResult, unique_usernames: bool) -> String {
    let zeros = !found.discriminator.is_empty() && found.discriminator.bytes().all(|b| b == b'0');
    if unique_usernames && !found.is_bot && zeros {
        found.username.clone()
    } else {
        format!("{}#{}", found.username, found.discriminator)
    }
}

/// `NicknameUtils.getNickname(inviter, guild)`, or "Unknown user".
fn inviter_name(app: &App, record: &GuildRecord, inviter: Snowflake) -> String {
    let member = record.members.get(&inviter);
    let Some(user) = app
        .users
        .get(inviter)
        .or_else(|| member.and_then(|member| member.user.full()))
    else {
        return "Unknown user".to_owned();
    };
    member
        .and_then(|member| member.nick.as_deref())
        .or(user.global_name.as_deref())
        .filter(|name| !name.is_empty())
        .unwrap_or(&user.username)
        .to_owned()
}

/// The menu of a row (its "…" and right-click): the member menu of the page's guild.
#[must_use]
pub fn row_menu(app: &App, user_id: Snowflake) -> MenuModel {
    let Some(page) = app.admin.members_page.as_ref() else {
        return MenuModel::default();
    };
    menus::user(
        app,
        UserMenuContext {
            user_id,
            guild_id: Some(page.guild_id),
            channel_id: None,
            message: None,
        },
    )
}

/// Whether the user may open the members page of `guild_id`.
fn may_open(ctx: &AdminCtx<'_>, guild_id: Snowflake) -> bool {
    ctx.session.user().is_some_and(|me| {
        ctx.guilds
            .guild_permissions(me.id, guild_id)
            .intersects(MEMBERS_PAGE_PERMISSIONS)
    })
}

/// The members page reducer: the toolbar and pager, the debounce and the indexing poll, the
/// answers, the gateway's member events; it closes the page when the user goes to a channel
/// or loses the permissions, and sends the first search of a page just opened (from here or
/// from the community settings' Members row).
fn reduce_page(
    admin: &mut Admin,
    event: &CoreEvent,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    let Admin {
        members_page,
        members_search_seq,
        ..
    } = admin;
    match event {
        CoreEvent::User(UserAction::Admin(AdminAction::MembersPage(action))) => {
            page_action(members_page, members_search_seq, action, ctx, effects);
        }
        CoreEvent::User(UserAction::SelectChannel(_) | UserAction::SelectGuild(_)) => {
            *members_page = None;
        }
        CoreEvent::Timer(id) => {
            if let Some(page) = members_page.as_mut() {
                if page.debounce == Some(*id) {
                    page.debounce = None;
                    if page.query != page.applied_query {
                        page.applied_query.clone_from(&page.query);
                        page.page = 0;
                        search(page, members_search_seq, ctx.now, effects);
                    }
                } else if page.retry == Some(*id) {
                    page.retry = None;
                    search(page, members_search_seq, ctx.now, effects);
                }
            }
        }
        CoreEvent::Api(ApiResult::MembersFound {
            guild_id,
            seq,
            response,
        }) => {
            if let Some(page) = members_page.as_mut()
                && page.guild_id == *guild_id
                && page.in_flight.is_some_and(|(_, sent)| sent == *seq)
            {
                page.in_flight = None;
                page.indexing = response.indexing;
                page.retry = response.indexing.then(|| effects.schedule(INDEXING_POLL));
                let last = total_pages(response.total_result_count, page.size) - 1;
                page.result = Loadable::Loaded((**response).clone());
                // `if (page > totalPages) setCurrentPage(totalPages)`.
                if !response.indexing && page.page > last {
                    page.page = last;
                    search(page, members_search_seq, ctx.now, effects);
                }
            }
        }
        CoreEvent::EffectFailed { id, .. } => {
            if let Some(page) = members_page.as_mut()
                && page.in_flight.is_some_and(|(sent, _)| sent == *id)
            {
                page.in_flight = None;
                page.result = Loadable::Failed(SEARCH_FAILED.to_owned());
            }
        }
        CoreEvent::Gateway(GatewayEvent::GuildMemberRemove { guild_id, user }) => {
            if let Some(page) = members_page.as_mut()
                && page.guild_id == *guild_id
                && let Loadable::Loaded(response) = &mut page.result
            {
                let user_id = user.id();
                response.members.retain(|member| member.user_id != user_id);
            }
        }
        CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate { guild_id, member }) => {
            if let Some(page) = members_page.as_mut()
                && page.guild_id == *guild_id
                && let Loadable::Loaded(response) = &mut page.result
            {
                let user_id = member.user.id();
                for found in response
                    .members
                    .iter_mut()
                    .filter(|found| found.user_id == user_id)
                {
                    found.nickname.clone_from(&member.nick);
                    found.role_ids.clone_from(&member.roles);
                }
            }
        }
        _ => {}
    }
    if members_page.as_ref().is_some_and(|page| {
        !ctx.guilds.by_id.contains_key(&page.guild_id) || !may_open(ctx, page.guild_id)
    }) {
        *members_page = None;
    }
    if let Some(page) = members_page.as_mut()
        && matches!(page.result, Loadable::Idle)
        && page.in_flight.is_none()
    {
        search(page, members_search_seq, ctx.now, effects);
    }
}

fn page_action(
    members_page: &mut Option<MembersPage>,
    seq: &mut u64,
    action: &MembersPageAction,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    if let MembersPageAction::Open { guild_id } = action {
        if members_page
            .as_ref()
            .is_some_and(|page| page.guild_id == *guild_id)
            || !ctx.guilds.by_id.contains_key(guild_id)
            || !may_open(ctx, *guild_id)
        {
            return;
        }
        *members_page = Some(MembersPage::new(*guild_id));
        return;
    }
    if *action == MembersPageAction::Close {
        *members_page = None;
        return;
    }
    let Some(page) = members_page.as_mut() else {
        return;
    };
    match action {
        MembersPageAction::Query(text) => {
            page.query.clone_from(text);
            page.debounce = Some(effects.schedule(SEARCH_DEBOUNCE));
            return;
        }
        MembersPageAction::SetRoles(roles) => {
            let mut chosen: Vec<Snowflake> = Vec::new();
            for role in roles {
                if !chosen.contains(role) && chosen.len() < MemberSearchRequest::ROLE_IDS_MAX {
                    chosen.push(*role);
                }
            }
            if chosen == page.filters.roles {
                return;
            }
            page.filters.roles = chosen;
        }
        MembersPageAction::SetJoined(filter) => {
            let filter = match *filter {
                DateFilter::Custom {
                    from: None,
                    to: None,
                } => DateFilter::Any,
                other => other,
            };
            if filter == page.filters.joined {
                return;
            }
            page.filters.joined = filter;
        }
        MembersPageAction::Sort(sort) => {
            if *sort == page.sort {
                return;
            }
            page.sort = *sort;
        }
        MembersPageAction::PageSize(size) => {
            if *size == page.size || !PAGE_SIZES.contains(size) {
                return;
            }
            page.size = *size;
        }
        MembersPageAction::Page(index) => {
            // `handlePageSelect`: not while searching, not the page shown, not past the last.
            if page.in_flight.is_some() || *index == page.page || *index >= page.total_pages() {
                return;
            }
            page.page = *index;
            search(page, seq, ctx.now, effects);
            return;
        }
        MembersPageAction::Open { .. } | MembersPageAction::Close => return,
    }
    // A filter, the sort or the size: back to the first page.
    page.page = 0;
    search(page, seq, ctx.now, effects);
}

/// Sends the page's search; an answer to an earlier one is dropped by its `seq`.
fn search(page: &mut MembersPage, seq: &mut u64, now: Timestamp, effects: &mut Effects<'_>) {
    *seq = seq.wrapping_add(1);
    let request = search_request(page, now);
    let id = effects.api(ApiRequest::SearchMembers {
        guild_id: page.guild_id,
        seq: *seq,
        request: Box::new(request),
    });
    page.in_flight = Some((id, *seq));
    page.result = Loadable::Loading;
}

/// The moderation reducer (Server administration 13) and the members page's (15).
pub(crate) fn reduce(
    admin: &mut Admin,
    event: &CoreEvent,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::User(UserAction::Admin(AdminAction::Member(action))) => {
            on_action(admin, action, ctx, confirm, effects);
        }
        CoreEvent::User(UserAction::Admin(AdminAction::CloseModal)) => {
            admin.moderation = None;
            admin.member_moderation.error = None;
            admin.member_moderation.awaiting = None;
        }
        CoreEvent::User(UserAction::Admin(AdminAction::DismissError)) => admin.error = None,
        CoreEvent::Api(result) => on_answer(admin, result, ctx, confirm),
        CoreEvent::EffectFailed { id, error } => on_failure(admin, *id, error, confirm),
        CoreEvent::Gateway(GatewayEvent::GuildMemberRemove { guild_id, user }) => {
            // The nickname and timeout modals act on a member; a ban does not need one.
            let user_id = user.id();
            if admin
                .moderation
                .as_ref()
                .and_then(modal_target)
                .is_some_and(|(guild, user, kind)| {
                    guild == *guild_id && user == user_id && kind != ModerationRequest::Ban
                })
            {
                close_modal(admin);
            }
        }
        CoreEvent::Gateway(GatewayEvent::GuildDelete {
            id,
            unavailable: false,
        }) if admin
            .moderation
            .as_ref()
            .and_then(modal_target)
            .is_some_and(|(guild, _, _)| guild == *id) =>
        {
            close_modal(admin);
        }
        _ => {}
    }
    prune_roles(&mut admin.member_moderation, ctx.guilds);
    reduce_page(admin, event, ctx, effects);
}

fn close_modal(admin: &mut Admin) {
    admin.moderation = None;
    admin.member_moderation.error = None;
}

fn on_action(
    admin: &mut Admin,
    action: &MemberAction,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
    effects: &mut Effects<'_>,
) {
    match action {
        MemberAction::OpenNickname { guild_id, user_id } => open(
            admin,
            ModerationModal::Nickname {
                guild_id: *guild_id,
                user_id: *user_id,
            },
            ctx,
            effects,
        ),
        MemberAction::OpenTimeout { guild_id, user_id } => open(
            admin,
            ModerationModal::Timeout {
                guild_id: *guild_id,
                user_id: *user_id,
            },
            ctx,
            effects,
        ),
        MemberAction::OpenBan { guild_id, user_id } => open(
            admin,
            ModerationModal::Ban {
                guild_id: *guild_id,
                user_id: *user_id,
            },
            ctx,
            effects,
        ),
        MemberAction::SetNickname(nick) => {
            let Some((guild_id, user_id)) = submittable(admin, ModerationRequest::Nickname) else {
                return;
            };
            if nick.chars().count() > NICKNAME_MAX {
                admin.member_moderation.error = Some(NICKNAME_TOO_LONG.to_owned());
                return;
            }
            let request = Box::new(MemberUpdateRequest::nick(nick));
            let me = ctx.session.user().map(|user| user.id);
            let api = if me == Some(user_id) {
                ApiRequest::UpdateOwnMember { guild_id, request }
            } else {
                ApiRequest::UpdateMember {
                    guild_id,
                    user_id,
                    request,
                }
            };
            send(
                admin,
                ModerationRequest::Nickname,
                guild_id,
                user_id,
                api,
                ctx,
                effects,
            );
        }
        MemberAction::Timeout { duration, reason } => {
            let Some((guild_id, user_id)) = submittable(admin, ModerationRequest::Timeout) else {
                return;
            };
            let Some(until) = timeout_end(ctx.now, *duration) else {
                admin.member_moderation.error = Some(failure_text(
                    ModerationRequest::Timeout,
                    &CoreError::Other("timeout out of range".to_owned()),
                ));
                return;
            };
            let reason: String = reason.trim().chars().take(REASON_MAX).collect();
            let request = MemberUpdateRequest::timeout(until, Some(reason));
            let api = ApiRequest::UpdateMember {
                guild_id,
                user_id,
                request: Box::new(request),
            };
            send(
                admin,
                ModerationRequest::Timeout,
                guild_id,
                user_id,
                api,
                ctx,
                effects,
            );
        }
        MemberAction::RemoveTimeout {
            guild_id,
            user_id,
            confirmed,
        } => {
            if !confirmed {
                *confirm = Some(Confirm::RemoveTimeout {
                    guild_id: *guild_id,
                    user_id: *user_id,
                });
                return;
            }
            if admin.member_moderation.request.is_some() {
                return;
            }
            let api = ApiRequest::UpdateMember {
                guild_id: *guild_id,
                user_id: *user_id,
                request: Box::new(MemberUpdateRequest::remove_timeout()),
            };
            send(
                admin,
                ModerationRequest::RemoveTimeout,
                *guild_id,
                *user_id,
                api,
                ctx,
                effects,
            );
        }
        MemberAction::Kick {
            guild_id,
            user_id,
            confirmed,
        } => {
            if !confirmed {
                *confirm = Some(Confirm::KickMember {
                    guild_id: *guild_id,
                    user_id: *user_id,
                });
                return;
            }
            if admin.member_moderation.request.is_some() {
                return;
            }
            let api = ApiRequest::KickMember {
                guild_id: *guild_id,
                user_id: *user_id,
            };
            send(
                admin,
                ModerationRequest::Kick,
                *guild_id,
                *user_id,
                api,
                ctx,
                effects,
            );
        }
        MemberAction::Ban(form) => {
            let Some((guild_id, user_id)) = submittable(admin, ModerationRequest::Ban) else {
                return;
            };
            let api = ApiRequest::BanMember {
                guild_id,
                user_id,
                request: ban_request(form),
            };
            send(
                admin,
                ModerationRequest::Ban,
                guild_id,
                user_id,
                api,
                ctx,
                effects,
            );
        }
        MemberAction::ToggleRole {
            guild_id,
            user_id,
            role_id,
        } => toggle_role(admin, *guild_id, *user_id, *role_id, false, ctx, effects),
        MemberAction::ToggleSelfAssignableRole { guild_id, role_id } => {
            let Some(user_id) = ctx.session.user().map(|user| user.id) else {
                return;
            };
            let Some(record) = ctx.guilds.by_id.get(guild_id) else {
                return;
            };
            let Some(member) = record.members.get(&user_id) else {
                return;
            };
            let adding = !has_role(
                &admin.member_moderation.roles,
                *guild_id,
                user_id,
                *role_id,
                &member.roles,
            );
            let eligible = record.guild.has_feature(guild_features::SELF_ASSIGNABLE_ROLES_ENABLED)
                && record.roles.get(role_id).is_some_and(|role| !role.managed)
                && record.guild.self_assignable_role_sections.iter().any(|section| {
                    section.roles.iter().any(|choice| choice.id == *role_id)
                        && (!adding
                            || section.required_role_ids.is_empty()
                            || section
                                .required_role_ids
                                .iter()
                                .any(|required| member.roles.contains(required)))
                });
            let single_choice_pending = record.guild.self_assignable_role_sections.iter().any(|section| {
                section.max_roles == Some(1)
                    && section.roles.iter().any(|choice| choice.id == *role_id)
                    && pending_for_section(&admin.member_moderation.roles, *guild_id, user_id, section).is_some()
            });
            if eligible && !single_choice_pending {
                toggle_role(admin, *guild_id, user_id, *role_id, true, ctx, effects);
            }
        }
        // Server administration 19.
        MemberAction::OpenTransfer { .. } | MemberAction::Transfer { .. } => {}
    }
}

/// Opens `modal` when its member is in the store, else fetches the member first.
fn open(admin: &mut Admin, modal: ModerationModal, ctx: &AdminCtx<'_>, effects: &mut Effects<'_>) {
    let Some((guild_id, user_id, _)) = modal_target(&modal) else {
        return;
    };
    let Some(record) = ctx.guilds.by_id.get(&guild_id) else {
        return;
    };
    admin.member_moderation.error = None;
    if record.members.contains_key(&user_id) {
        admin.member_moderation.awaiting = None;
        admin.moderation = Some(modal);
        return;
    }
    let id = effects.api(ApiRequest::FetchProfile {
        user_id,
        guild_id: Some(guild_id),
    });
    admin.member_moderation.awaiting = Some((id, modal));
}

/// The member of the open modal of `kind`, when nothing is on its way.
fn submittable(admin: &Admin, kind: ModerationRequest) -> Option<(Snowflake, Snowflake)> {
    if admin.member_moderation.request.is_some() {
        return None;
    }
    let (guild_id, user_id, open) = admin.moderation.as_ref().and_then(modal_target)?;
    (open == kind).then_some((guild_id, user_id))
}

fn send(
    admin: &mut Admin,
    kind: ModerationRequest,
    guild_id: Snowflake,
    user_id: Snowflake,
    api: ApiRequest,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    let tag = tag(
        ctx.users,
        ctx.guilds,
        ctx.session.unique_usernames,
        guild_id,
        user_id,
    );
    let id = effects.api(api);
    admin.member_moderation.error = None;
    admin.error = None;
    admin.member_moderation.request = Some(InFlight {
        id,
        kind,
        guild_id,
        user_id,
        tag,
    });
}

/// `now + duration`, `None` past what a timestamp holds.
fn timeout_end(now: Timestamp, duration: Duration) -> Option<Timestamp> {
    let millis = i64::try_from(duration.as_millis()).ok()?;
    Timestamp::from_unix_millis(now.unix_millis().checked_add(millis)?)
}

fn toggle_role(
    admin: &mut Admin,
    guild_id: Snowflake,
    user_id: Snowflake,
    role_id: Snowflake,
    self_assignable: bool,
    ctx: &AdminCtx<'_>,
    effects: &mut Effects<'_>,
) {
    let Some(record) = ctx.guilds.by_id.get(&guild_id) else {
        return;
    };
    let Some(member) = record.members.get(&user_id) else {
        return;
    };
    if role_id == guild_id || !record.roles.contains_key(&role_id) {
        return;
    }
    let state = &mut admin.member_moderation;
    let add = !has_role(&state.roles, guild_id, user_id, role_id, &member.roles);
    let request = if self_assignable && add {
        ApiRequest::AddOwnMemberRole {
            guild_id,
            user_id,
            role_id,
        }
    } else if self_assignable {
        ApiRequest::RemoveOwnMemberRole {
            guild_id,
            user_id,
            role_id,
        }
    } else if add {
        ApiRequest::AddMemberRole { guild_id, user_id, role_id }
    } else {
        ApiRequest::RemoveMemberRole { guild_id, user_id, role_id }
    };
    let id = effects.api(request);
    admin.error = None;
    state
        .roles
        .retain(|p| !(p.guild_id == guild_id && p.user_id == user_id && p.role_id == role_id));
    state.roles.push(PendingRole {
        id,
        guild_id,
        user_id,
        role_id,
        add,
        answered: false,
    });
}

fn on_answer(
    admin: &mut Admin,
    result: &ApiResult,
    ctx: &AdminCtx<'_>,
    confirm: &mut Option<Confirm>,
) {
    let done = match result {
        ApiResult::MemberUpdated { guild_id, member } => Some((
            [
                ModerationRequest::Nickname,
                ModerationRequest::Timeout,
                ModerationRequest::RemoveTimeout,
            ]
            .as_slice(),
            *guild_id,
            member.user.id(),
        )),
        ApiResult::OwnMemberUpdated { guild_id, member } => Some((
            [ModerationRequest::Nickname].as_slice(),
            *guild_id,
            member.user.id(),
        )),
        ApiResult::MemberKicked { guild_id, user_id } => {
            Some(([ModerationRequest::Kick].as_slice(), *guild_id, *user_id))
        }
        ApiResult::MemberBanned { guild_id, user_id } => {
            Some(([ModerationRequest::Ban].as_slice(), *guild_id, *user_id))
        }
        ApiResult::MemberRoleAdded {
            guild_id,
            user_id,
            role_id,
        } => {
            role_answered(admin, *guild_id, *user_id, *role_id, true);
            None
        }
        ApiResult::MemberRoleRemoved {
            guild_id,
            user_id,
            role_id,
        } => {
            role_answered(admin, *guild_id, *user_id, *role_id, false);
            None
        }
        ApiResult::Profile {
            user_id,
            guild_id: Some(guild_id),
            ..
        } => {
            fetched(admin, *guild_id, *user_id, ctx);
            None
        }
        _ => None,
    };
    let Some((kinds, guild_id, user_id)) = done else {
        return;
    };
    let Some(request) = admin.member_moderation.request.take_if(|request| {
        request.guild_id == guild_id && request.user_id == user_id && kinds.contains(&request.kind)
    }) else {
        return;
    };
    admin.toast = Some(match request.kind {
        ModerationRequest::Nickname => "Nickname updated".to_owned(),
        ModerationRequest::Timeout => format!("Timed out {}", request.tag),
        ModerationRequest::RemoveTimeout => format!("Removed timeout from {}", request.tag),
        ModerationRequest::Kick => format!("Kicked {} from the community", request.tag),
        ModerationRequest::Ban => format!("Banned {} from the community", request.tag),
        ModerationRequest::Role => return,
    });
    finish(admin, &request, confirm);
}

/// Closes the modal or the confirm `request` was sent from, if it is still the open one.
fn finish(admin: &mut Admin, request: &InFlight, confirm: &mut Option<Confirm>) {
    let modal_open = admin
        .moderation
        .as_ref()
        .and_then(modal_target)
        .is_some_and(|(guild, user, kind)| request.is(kind, guild, user));
    if modal_open {
        close_modal(admin);
    }
    let asked = match request.kind {
        ModerationRequest::Kick => Some(Confirm::KickMember {
            guild_id: request.guild_id,
            user_id: request.user_id,
        }),
        ModerationRequest::RemoveTimeout => Some(Confirm::RemoveTimeout {
            guild_id: request.guild_id,
            user_id: request.user_id,
        }),
        _ => None,
    };
    if asked.is_some() && *confirm == asked {
        *confirm = None;
    }
}

fn role_answered(
    admin: &mut Admin,
    guild_id: Snowflake,
    user_id: Snowflake,
    role_id: Snowflake,
    add: bool,
) {
    if let Some(pending) = admin.member_moderation.roles.iter_mut().find(|p| {
        p.guild_id == guild_id && p.user_id == user_id && p.role_id == role_id && p.add == add
    }) {
        pending.answered = true;
    }
}

/// The member a modal waited for arrived (the store took it from the profile before this
/// reducer runs): open the modal; a ban opens for someone who is not a member too.
fn fetched(admin: &mut Admin, guild_id: Snowflake, user_id: Snowflake, ctx: &AdminCtx<'_>) {
    let state = &mut admin.member_moderation;
    let Some((_, modal)) = state.awaiting.take_if(|(_, modal)| {
        modal_target(modal).is_some_and(|(guild, user, _)| guild == guild_id && user == user_id)
    }) else {
        return;
    };
    let member = ctx
        .guilds
        .by_id
        .get(&guild_id)
        .is_some_and(|record| record.members.contains_key(&user_id));
    if member || matches!(modal, ModerationModal::Ban { .. }) {
        state.error = None;
        admin.moderation = Some(modal);
    } else {
        admin.error = Some(failure_text(
            ModerationRequest::Nickname,
            &CoreError::Http {
                status: 404,
                code: Some("UNKNOWN_MEMBER".to_owned()),
                message: String::new(),
            },
        ));
    }
}

fn on_failure(admin: &mut Admin, id: EffectId, error: &CoreError, confirm: &mut Option<Confirm>) {
    let state = &mut admin.member_moderation;
    if state
        .awaiting
        .take_if(|(awaited, _)| *awaited == id)
        .is_some()
    {
        admin.error = Some(failure_text(ModerationRequest::Role, error));
        return;
    }
    if let Some(index) = state.roles.iter().position(|p| p.id == id) {
        state.roles.remove(index);
        admin.error = Some(failure_text(ModerationRequest::Role, error));
        return;
    }
    let Some(request) = state.request.take_if(|request| request.id == id) else {
        return;
    };
    let text = failure_text(request.kind, error);
    let modal_open = admin
        .moderation
        .as_ref()
        .and_then(modal_target)
        .is_some_and(|(guild, user, kind)| request.is(kind, guild, user));
    if modal_open {
        // The modal stays for another try.
        admin.member_moderation.error = Some(text);
    } else {
        finish(admin, &request, confirm);
        admin.error = Some(text);
    }
}

/// Drops the checkboxes the store now agrees with, and those of members or guilds gone.
fn prune_roles(state: &mut MemberModeration, guilds: &Guilds) {
    state.roles.retain(|pending| {
        let Some(member) = guilds
            .by_id
            .get(&pending.guild_id)
            .and_then(|record| record.members.get(&pending.user_id))
        else {
            return false;
        };
        !(pending.answered && member.roles.contains(&pending.role_id) == pending.add)
    });
}

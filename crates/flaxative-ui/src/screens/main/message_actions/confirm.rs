//! The confirm modals of the message actions (`fork:fluxer_app/src/features/app/components/dialogs/ConfirmModal.{tsx,module.css}`,
//! `Modal.module.css` `.root.small`): "Delete message", "Pin message", "Unpin message" and
//! "Suppress embeds" and "Publish this message?" (Text chat 48), which the store asks for
//! (`app.chat.confirm`), and "Remove all reactions", which this view asks for itself.
//! Delete, pin, unpin and publish show the message under
//! their question and the "Pro tip" that Shift skips them.
//!
//! Daily use 33 makes it the generic confirm of every other confirm the store asks for
//! (Daily use 11a's `Confirm` variants), with the original's strings: the relationship
//! confirms (`RelationshipActionUtils.tsx`, texts from `social::confirm_text`), "Close DM"
//! (`CloseDMConfirmation.tsx`), "Open DM" with a blocked user (`DMActionUtils.tsx:23-38`) and
//! "Delete attachment" (`useDeleteAttachment.tsx:33-50`), the "Pro tip" only where Shift
//! skips the confirm (`social::confirm_rule`), and a failed relationship request's alert
//! (`GenericErrorModal`: the message and "Close"). "Leave group" and "Leave community" have
//! their switch and are [`modals::leave`](crate::screens::main::modals::leave)'s.
//!
//! Server administration 27 draws four of the administration confirms the store asks for
//! with the original's strings: "Kick member" (`KickMemberModal.tsx`, no reason field),
//! "Remove timeout" (`RemoveTimeoutModal.tsx`), whose texts are the store's
//! (`admin::members::confirm_text`) and whose buttons wait while the request is on its way
//! (the store closes the confirm on the answer); "Delete channel" / "Delete category"
//! (`ChannelDeleteModalUtils.ts`, `CategoryMenuData.tsx`; `admin::channel::delete_confirm`)
//! and "Stop being an announcement channel?" with "Convert" (`ChannelOverviewTab.tsx`), all
//! with the red primary button. An administration request refused outside a settings screen
//! or a modal that shows it (a role checkbox, a kick or a timeout removal whose confirm
//! closed) puts up the original's generic error modal ("Something went wrong", the store's
//! text, "Close").
//! Server administration 24 adds the community settings' confirms, drawn over that screen:
//! "Revoke ban" (`GuildBansTab.tsx` `handleUnban`), "Delete invite"
//! (`ChannelInvitesTab.tsx`) and "Pause invites for this community" / "Enable invites for
//! this community" (`DisableInvitesButton.tsx`).
//! Server administration 25 adds "Delete role" from the role editor, which the community
//! settings draw over themselves ([`settings_model`], [`settings_update`]).
//!
//! Server administration 33 adds "Delete community" (`GuildDeleteModal.tsx`: "I changed my
//! mind" and the red "Delete community"), the store's "Transfer community ownership" confirm
//! (`TransferOwnershipModal.tsx`'s strings) and the title of a refused transfer's alert,
//! "Failed to transfer ownership" (`GroupOwnershipTransferFailedModal.tsx`).
//!
//! The token warning (fluxerapp/fluxer#4879) says that the text has a token, never which: the
//! text itself is not shown. Its wording is this client's.
//!
//! "End poll now?" (`PollCommands.tsx`) shows neither the message nor the tip.
//!
//! "Override mention preference?" (`ChannelReplyBar.tsx`) asks before a reply goes against what
//! its author prefers; it sends nothing.
//!
//! [`model`] is the testable half; [`over`] draws the modal over the screen: a 27.5 rem card
//! on a dimmed backdrop, the title, the question, the preview, the tip, then Cancel and the
//! primary button. Cancel, Escape and a click on the backdrop close it.

use flaxative_core::admin::roles::{DELETE_ROLE, delete_confirm_text};
use flaxative_core::admin::{
    AdminAction, BanListAction, ChannelAdminAction, InviteListAction, MemberAction, RoleAction,
    bans, channel as admin_channel, guild as admin_guild, invites, members,
};
use flaxative_core::chat::{Confirm, RelationshipConfirm, held_forward_is_current};
use flaxative_core::social::{
    ConfirmRule, confirm_accept, confirm_rule, confirm_text, friend_name,
};
use flaxative_core::theme_css::{Part, States};
use flaxative_core::{App, UserAction};
use fluxer_proto::Snowflake;
use iced::widget::text::LineHeight;
use iced::widget::{
    Column, column, container, mouse_area, opaque, rich_text, row, space, span, stack, text,
};
use iced::{Fill, Padding, Pixels, border};

use super::State;
use crate::Element;
use crate::screens::main::announcements::publish;
use crate::screens::main::screenshare::picker::on_escape;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_SEMIBOLD};
use crate::theme::{Theme, palette, skin};
use crate::widgets::glass::OnGlass as _;
use crate::widgets::{button, modal};

/// `.root.small { width: 27.5rem }`.
pub const WIDTH: f32 = 440.0;
/// `.root { border-radius: 0.5rem; border: 0.0625rem }`.
const RADIUS: f32 = 8.0;
/// `.layout { padding: 1rem }`, `.content { padding: 0 1rem 1rem }`.
const PADDING: f32 = 16.0;
/// `.contentLayout { gap: 1rem }`, `.footer { gap: 0.5rem }`.
const CONTENT_GAP: f32 = 16.0;
const FOOTER_GAP: f32 = 8.0;
/// `.headerText h3 { font-size: 1.125rem; line-height: 1.25rem }`.
const TITLE_SIZE: f32 = 18.0;
const TITLE_LINE: f32 = 20.0;
/// `.description { font-size: 0.875rem; line-height: 1.4 }`.
const BODY_SIZE: f32 = 14.0;
/// `.shiftBypassTip { font-size: 0.8125rem; line-height: 1.4 }`.
const TIP_SIZE: f32 = 13.0;
/// `.messagePreview { max-height: min(13.75rem, 40vh); border-radius: 0.375rem;
/// padding: 0.5rem 0 }`.
const PREVIEW_MAX_HEIGHT: f32 = 220.0;
const PREVIEW_RADIUS: f32 = 6.0;
const PREVIEW_PADDING_Y: f32 = 8.0;

/// `PRO_TIP_LABEL_DESCRIPTOR`.
pub const SHIFT_TIP_LABEL: &str = "Pro tip:";
/// `HOLD_SHIFT_TO_SKIP_CONFIRMATION_BODY_DESCRIPTOR` with `SHIFT_KEY_DESCRIPTOR`.
pub const SHIFT_TIP: &str = "Hold Shift while choosing this action to skip this confirmation.";
/// `CANCEL_DESCRIPTOR`.
pub const CANCEL: &str = "Cancel";
/// `CLOSE_DESCRIPTOR`: the only button of an alert (`Modal.DismissFooter`).
pub const CLOSE: &str = "Close";

/// `DO_YOU_WANT_TO_SEND_THIS_PIN_BACK_DESCRIPTOR`: the pins popout's unpin question.
pub const PINS_UNPIN_BODY: &str = "Send this pin back in time?";
/// `UNPIN_IT_DESCRIPTOR`: the pins popout's unpin button.
pub const PINS_UNPIN_PRIMARY: &str = "Unpin it";

/// Which confirm is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Delete,
    Pin,
    Unpin,
    SuppressEmbeds,
    /// This view's own.
    RemoveAllReactions,
    /// What is about to be sent has a Fluxer token.
    AuthToken,
    /// The reply goes against its author's mention preference.
    ReplyMention,
    /// "Publish this message?" (Text chat 40).
    Crosspost,
    /// "End poll now?".
    EndPoll,
    /// A relationship action (Daily use 15).
    Relationship(RelationshipConfirm),
    /// "Open DM" with a blocked user.
    OpenBlockedDm,
    /// "Close DM".
    CloseDm,
    /// "Delete attachment".
    DeleteAttachment,
    /// A failed relationship request (`social.error`): an alert.
    Error,
    /// "Delete role" from the role editor (Server administration 25).
    DeleteRole,
    /// A server administration confirm (Server administration 24).
    Admin,
    /// "Kick member" (Server administration 27).
    KickMember,
    /// "Remove timeout".
    RemoveTimeout,
    /// "Delete channel" or "Delete category".
    DeleteChannel,
    /// Turning the announcement switch off.
    AnnouncementOff,
    /// A refused administration request (`admin.error`): an alert.
    AdminError,
    /// "Delete community" (Server administration 33).
    DeleteGuild,
    /// "Transfer community ownership", when the store asks for it.
    TransferOwnership,
    /// "Join voice channel" before a voice channel is joined, with "Confirm before joining
    /// voice channels" on (Settings plan Task 20); the main view asks it itself.
    JoinVoice,
    /// "Start voice call", which "Confirm before starting calls" asks (Settings plan Task
    /// 19; `screens::main::calls::start_confirm`, which answers it itself).
    StartCall,
    /// "Block this banner here" or "Reset banner and font" of the member menu, which the
    /// menus ask and answer themselves (`menus::cosmetics`).
    Cosmetics,
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmModel {
    pub kind: Kind,
    /// The message it is about (channel, message), for the preview.
    pub message: Option<(Snowflake, Snowflake)>,
    pub title: String,
    pub body: String,
    /// The primary button.
    pub primary: String,
    /// The primary button is red.
    pub danger: bool,
    /// The "Pro tip" about Shift.
    pub shift_tip: bool,
    /// The message is shown under the question.
    pub preview: bool,
    /// An alert: no primary button, and "Close" in place of Cancel.
    pub alert: bool,
    /// The request the confirm sent is on its way: its buttons wait.
    pub waiting: bool,
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// Cancel, Escape, the backdrop.
    Cancel,
    /// The primary button.
    Confirm,
    /// Something in the message preview, which does nothing.
    Preview,
}

/// The confirm that shows: this view's "Remove all reactions", else the store's (its
/// `@everyone` confirm is the composer's popup, not a modal; the thread, notes and leave
/// confirms have their own), else a failed relationship request's alert.
#[must_use]
pub fn model(app: &App, state: &State) -> Option<ConfirmModel> {
    let (kind, channel_id, message_id) = match (state.remove_all, &app.chat.confirm) {
        (Some((channel_id, message_id)), _) => (Kind::RemoveAllReactions, channel_id, message_id),
        (None, Some(confirm)) => match confirm {
            Confirm::Delete {
                channel_id,
                message_id,
            } => (Kind::Delete, *channel_id, *message_id),
            Confirm::Pin {
                channel_id,
                message_id,
            } => (Kind::Pin, *channel_id, *message_id),
            Confirm::Unpin {
                channel_id,
                message_id,
            } => (Kind::Unpin, *channel_id, *message_id),
            Confirm::SuppressEmbeds {
                channel_id,
                message_id,
            } => (Kind::SuppressEmbeds, *channel_id, *message_id),
            Confirm::Crosspost {
                channel_id,
                message_id,
            } => (Kind::Crosspost, *channel_id, *message_id),
            Confirm::EndPoll {
                channel_id,
                message_id,
            } => (Kind::EndPoll, *channel_id, *message_id),
            Confirm::AuthToken(_)
            | Confirm::ReplyMention { .. }
            | Confirm::Relationship { .. }
            | Confirm::OpenBlockedDm { .. }
            | Confirm::CloseDm { .. }
            | Confirm::DeleteAttachment { .. } => return daily_use(app, confirm),
            // The thread and notes confirms are Text chat 41+'s modals, the leave confirms
            // `modals::leave`.
            Confirm::Everyone { .. }
            | Confirm::DeleteThread { .. }
            | Confirm::LeaveThread { .. }
            | Confirm::PurgeNotes { .. }
            | Confirm::LeaveGroup { .. }
            | Confirm::LeaveGuild { .. } => return None,
            Confirm::DeleteRole { .. } => return role_confirm(app, confirm),
            // Server administration 24's and 27's confirms.
            Confirm::RevokeBan { .. }
            | Confirm::RevokeInvite { .. }
            | Confirm::PauseInvites { .. } => return guild_admin(app, confirm),
            Confirm::DeleteChannel { .. }
            | Confirm::KickMember { .. }
            | Confirm::RemoveTimeout { .. }
            | Confirm::AnnouncementOff { .. } => return admin(app, confirm),
            // Server administration 33's.
            Confirm::DeleteGuild { .. } | Confirm::TransferOwnership { .. } => {
                return admin(app, confirm);
            }
        },
        (None, None) => return error_alert(app).or_else(|| admin_error(app)),
    };
    // `MessageCommands.tsx:119-123`, `MessageActionUtils.tsx:57-88`, `EmbedLink.tsx:59-78`.
    let (title, body, primary, danger, shift_tip) = match kind {
        Kind::Delete => (
            "Delete message",
            "Delete this message? Can't be undone.",
            "Delete",
            true,
            true,
        ),
        Kind::Pin => (
            "Pin message",
            "Pin this message to the channel for everyone to see.",
            "Pin",
            false,
            true,
        ),
        // The pins popout's X asks its own (`ChannelPinsContent.tsx:36-46,112-128`), with no
        // tip (Shift skips it there too).
        Kind::Unpin if state.pins_unpin == Some((channel_id, message_id)) => (
            "Unpin message",
            PINS_UNPIN_BODY,
            PINS_UNPIN_PRIMARY,
            false,
            false,
        ),
        Kind::Unpin => ("Unpin message", "Unpin this message?", "Unpin", false, true),
        Kind::SuppressEmbeds => (
            "Suppress embeds",
            "Are you sure you want to suppress all link embeds on this message? This action \
             will hide all embeds from this message.",
            "Suppress embeds",
            true,
            false,
        ),
        // `MessageCrosspostConfirmModal.tsx`.
        Kind::Crosspost => (
            publish::CONFIRM_TITLE,
            publish::CONFIRM_BODY,
            publish::CONFIRM_PRIMARY,
            false,
            true,
        ),
        // `PollCommands.tsx:294-307`.
        Kind::EndPoll => (
            "End poll now?",
            "Voting stops right away and everyone sees the final results.",
            "End poll",
            false,
            false,
        ),
        Kind::RemoveAllReactions => (
            "Remove all reactions",
            "Clear every reaction from this message?",
            "Remove all",
            true,
            false,
        ),
        Kind::AuthToken
        | Kind::ReplyMention
        | Kind::Relationship(_)
        | Kind::OpenBlockedDm
        | Kind::CloseDm
        | Kind::DeleteAttachment
        | Kind::Error
        | Kind::KickMember
        | Kind::RemoveTimeout
        | Kind::DeleteChannel
        | Kind::AnnouncementOff
        | Kind::AdminError
        | Kind::DeleteGuild
        | Kind::TransferOwnership
        | Kind::DeleteRole
        | Kind::JoinVoice
        | Kind::Admin
        | Kind::StartCall
        | Kind::Cosmetics => return None,
    };
    Some(ConfirmModel {
        kind,
        message: Some((channel_id, message_id)),
        title: title.to_owned(),
        body: body.to_owned(),
        primary: primary.to_owned(),
        danger,
        shift_tip,
        preview: !matches!(kind, Kind::SuppressEmbeds | Kind::EndPoll),
        alert: false,
        waiting: false,
    })
}

/// The start of a refused transfer's message (`GroupOwnershipTransferFailedModal.tsx`).
const TRANSFER_FAILED_PREFIX: &str = "Ownership could not be transferred to ";

/// `SOMETHING_WENT_WRONG_DESCRIPTOR`: the generic error modal's title.
pub const SOMETHING_WENT_WRONG: &str = "Something went wrong";

/// Server administration 27's confirms, with the store's texts.
fn admin(app: &App, confirm: &Confirm) -> Option<ConfirmModel> {
    let plain = |kind, title: String, body: String, primary: String, waiting| {
        Some(ConfirmModel {
            kind,
            message: None,
            title,
            body,
            primary,
            danger: true,
            shift_tip: false,
            preview: false,
            alert: false,
            waiting,
        })
    };
    match confirm {
        Confirm::KickMember { .. } | Confirm::RemoveTimeout { .. } => {
            let text = members::confirm_text(app, confirm)?;
            let kind = if matches!(confirm, Confirm::KickMember { .. }) {
                Kind::KickMember
            } else {
                Kind::RemoveTimeout
            };
            plain(
                kind,
                text.title,
                text.body,
                text.confirm,
                app.admin.member_moderation.busy(),
            )
        }
        Confirm::DeleteChannel { channel_id } => {
            let text = admin_channel::delete_confirm(app, *channel_id)?;
            plain(
                Kind::DeleteChannel,
                text.title.to_owned(),
                text.body,
                text.button.to_owned(),
                false,
            )
        }
        Confirm::AnnouncementOff { followers, .. } => plain(
            Kind::AnnouncementOff,
            admin_channel::STOP_BEING_ANNOUNCEMENT.to_owned(),
            admin_channel::announcement_off_text(*followers),
            admin_channel::CONVERT.to_owned(),
            false,
        ),
        // `GuildDeleteModal.tsx`: "I changed my mind" and the red "Delete community" (the
        // secondary label is drawn by `view` for this kind).
        Confirm::DeleteGuild { .. } => plain(
            Kind::DeleteGuild,
            admin_guild::DELETE_COMMUNITY.to_owned(),
            admin_guild::DELETE_COMMUNITY_BODY.to_owned(),
            admin_guild::DELETE_COMMUNITY.to_owned(),
            false,
        ),
        // `TransferOwnershipModal.tsx`'s strings, when the store asks before the transfer.
        Confirm::TransferOwnership { guild_id, user_id } => {
            let name =
                flaxative_core::selectors::members::display_name(app, *user_id, Some(*guild_id));
            plain(
                Kind::TransferOwnership,
                admin_guild::TRANSFER_COMMUNITY_OWNERSHIP.to_owned(),
                format!(
                    "You are about to transfer ownership of this community to {name}. This action is irreversible and you will lose all owner privileges."
                ),
                admin_guild::TRANSFER_OWNERSHIP.to_owned(),
                false,
            )
        }
        _ => None,
    }
}

/// What accepts one of Server administration 27's confirms: the action sent confirmed.
fn admin_accept(confirm: &Confirm) -> Option<UserAction> {
    match confirm {
        Confirm::KickMember { .. } | Confirm::RemoveTimeout { .. } => {
            members::confirm_accept(confirm)
        }
        Confirm::DeleteChannel { channel_id } => Some(UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::Delete {
                channel_id: *channel_id,
                confirmed: true,
            },
        ))),
        Confirm::AnnouncementOff { .. } => Some(UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::SetAnnouncement {
                on: false,
                confirmed: true,
            },
        ))),
        Confirm::DeleteGuild { guild_id } => Some(UserAction::Admin(AdminAction::DeleteGuild {
            guild_id: *guild_id,
            confirmed: true,
        })),
        Confirm::TransferOwnership { .. } => Some(UserAction::Admin(AdminAction::Member(
            MemberAction::Transfer { confirmed: true },
        ))),
        _ => None,
    }
}

/// A refused administration request (`admin.error`) while no settings screen is open, which
/// shows its own: `showGenericErrorModal` with "Something went wrong" and "Close".
fn admin_error(app: &App) -> Option<ConfirmModel> {
    if app.admin.guild_settings.is_some() || app.admin.channel_settings.is_some() {
        return None;
    }
    let error = app.admin.error.as_ref()?;
    // `GroupOwnershipTransferFailedModal.tsx`: its own title.
    let title = if error.starts_with(TRANSFER_FAILED_PREFIX) {
        admin_guild::FAILED_TO_TRANSFER_OWNERSHIP
    } else {
        SOMETHING_WENT_WRONG
    };
    Some(ConfirmModel {
        kind: Kind::AdminError,
        message: None,
        title: title.to_owned(),
        body: error.clone(),
        primary: CLOSE.to_owned(),
        danger: false,
        shift_tip: false,
        preview: false,
        alert: true,
        waiting: false,
    })
}

/// What accepts a daily-use confirm: the action re-sent confirmed.
fn daily_accept(confirm: &Confirm) -> Option<UserAction> {
    match confirm {
        Confirm::AuthToken(_) => Some(UserAction::ConfirmAuthToken),
        Confirm::ReplyMention { .. } => Some(UserAction::ConfirmReplyMention),
        Confirm::Relationship { .. } => confirm_accept(confirm, false),
        Confirm::CloseDm { channel_id } => Some(UserAction::CloseDm {
            channel_id: *channel_id,
            confirmed: true,
        }),
        Confirm::OpenBlockedDm { user_id } => Some(UserAction::MessageUser {
            user_id: *user_id,
            confirmed: true,
        }),
        Confirm::DeleteAttachment {
            channel_id,
            message_id,
            attachment_id,
        } => Some(UserAction::DeleteAttachment {
            channel_id: *channel_id,
            message_id: *message_id,
            attachment_id: *attachment_id,
            confirmed: true,
        }),
        Confirm::DeleteRole { role_id, .. } => {
            Some(UserAction::Admin(AdminAction::Role(RoleAction::Delete {
                role_id: *role_id,
                confirmed: true,
            })))
        }
        Confirm::RevokeBan { user_id, .. } => Some(UserAction::Admin(AdminAction::Bans(
            BanListAction::Revoke {
                user_id: *user_id,
                confirmed: true,
            },
        ))),
        Confirm::RevokeInvite { code } => Some(UserAction::Admin(AdminAction::Invites(
            InviteListAction::Revoke {
                code: code.clone(),
                confirmed: true,
            },
        ))),
        Confirm::PauseInvites { guild_id, paused } => Some(UserAction::Admin(
            AdminAction::Invites(InviteListAction::SetPaused {
                guild_id: *guild_id,
                paused: *paused,
                confirmed: true,
            }),
        )),
        _ => None,
    }
}

/// The server administration confirms this modal draws: "Delete role" from the role
/// editor (`GuildRolesTab.handleDeleteRole`: the role's name, "Delete role" in red).
fn role_confirm(app: &App, confirm: &Confirm) -> Option<ConfirmModel> {
    match confirm {
        Confirm::DeleteRole { guild_id, role_id } => {
            let name = &app.guilds.by_id.get(guild_id)?.roles.get(role_id)?.name;
            Some(ConfirmModel {
                kind: Kind::DeleteRole,
                message: None,
                title: DELETE_ROLE.to_owned(),
                body: delete_confirm_text(name),
                primary: DELETE_ROLE.to_owned(),
                danger: true,
                shift_tip: false,
                preview: false,
                alert: false,
                waiting: false,
            })
        }
        _ => None,
    }
}

/// `DisableInvitesButton.tsx`.
pub const PAUSE_INVITES_TITLE: &str = "Pause invites for this community";
pub const PAUSE_INVITES_BODY: &str = "Pause invites? New users won't be able to join through invite links until you re-enable them. Existing members won't be affected.";
/// `PAUSE_DESCRIPTOR`.
pub const PAUSE: &str = "Pause";
pub const ENABLE_INVITES_TITLE: &str = "Enable invites for this community";
pub const ENABLE_INVITES_BODY: &str =
    "Enable invites? Users will be able to join this community through invite links again.";
pub const ENABLE: &str = "Enable";

/// The server administration confirms this modal draws, with the original's strings; Shift
/// skips none of them.
fn guild_admin(app: &App, confirm: &Confirm) -> Option<ConfirmModel> {
    let (title, body, primary, danger) = match confirm {
        // `GuildBansTab.tsx` `handleUnban`: `primaryVariant="danger"`.
        Confirm::RevokeBan { user_id, .. } => (
            bans::REVOKE_BAN.to_owned(),
            bans::revoke_confirm_text(app, *user_id)?,
            bans::REVOKE_BAN.to_owned(),
            true,
        ),
        // `ChannelInvitesTab.tsx`: the default `primary` variant.
        Confirm::RevokeInvite { .. } => (
            invites::DELETE_INVITE.to_owned(),
            invites::DELETE_INVITE_TEXT.to_owned(),
            invites::DELETE_INVITE.to_owned(),
            false,
        ),
        Confirm::PauseInvites { paused: true, .. } => (
            PAUSE_INVITES_TITLE.to_owned(),
            PAUSE_INVITES_BODY.to_owned(),
            PAUSE.to_owned(),
            true,
        ),
        Confirm::PauseInvites { paused: false, .. } => (
            ENABLE_INVITES_TITLE.to_owned(),
            ENABLE_INVITES_BODY.to_owned(),
            ENABLE.to_owned(),
            false,
        ),
        _ => return None,
    };
    Some(ConfirmModel {
        kind: Kind::Admin,
        message: None,
        title,
        body,
        primary,
        danger,
        shift_tip: false,
        preview: false,
        alert: false,
        waiting: false,
    })
}

/// The daily-use confirms (Daily use 11a's variants but the leave ones).
fn daily_use(app: &App, confirm: &Confirm) -> Option<ConfirmModel> {
    let plain = |kind, title: String, body: String, primary: String, danger, shift_tip| {
        Some(ConfirmModel {
            kind,
            message: None,
            title,
            body,
            primary,
            danger,
            shift_tip,
            preview: false,
            alert: false,
            waiting: false,
        })
    };
    match confirm {
        Confirm::AuthToken(_) => plain(
            Kind::AuthToken,
            TOKEN_WARNING_TITLE.to_owned(),
            TOKEN_WARNING_BODY.to_owned(),
            SEND_ANYWAY.to_owned(),
            true,
            false,
        ),
        Confirm::ReplyMention {
            channel_id,
            mention,
            ..
        } => {
            let name = flaxative_core::selectors::composer(app, *channel_id)
                .reply?
                .author_name;
            let body = if *mention {
                format!("{name} prefers replies without an @mention. Send with the mention anyway?")
            } else {
                format!(
                    "{name} prefers to be @mentioned on replies. Send without the mention anyway?"
                )
            };
            plain(
                Kind::ReplyMention,
                OVERRIDE_MENTION_PREFERENCE.to_owned(),
                body,
                IGNORE_PREFERENCE.to_owned(),
                false,
                false,
            )
        }
        Confirm::Relationship { action: asked, .. } => {
            let text = confirm_text(app, confirm)?;
            let accept = confirm_accept(confirm, false)?;
            // Shift skips it where `confirm_rule` says so for the surface it asks from.
            let shift_tip = match &accept {
                UserAction::Friend {
                    action, surface, ..
                } => confirm_rule(action, *surface) == ConfirmRule::ConfirmShiftSkips,
                _ => false,
            };
            plain(
                Kind::Relationship(*asked),
                text.title,
                text.body,
                text.confirm,
                text.danger,
                shift_tip,
            )
        }
        // `CloseDMConfirmation.tsx`: the DM's name; no Shift bypass.
        Confirm::CloseDm { channel_id } => {
            let name = flaxative_core::selectors::dm_row(app, *channel_id)
                .map(|row| row.name)
                .unwrap_or_default();
            plain(
                Kind::CloseDm,
                CLOSE_DM.to_owned(),
                format!("Close your DM with {name}? You can reopen it anytime."),
                CLOSE_DM.to_owned(),
                true,
                false,
            )
        }
        // `blockedDmConfirmModal`: `NicknameUtils.getNickname(user)`; no Shift bypass.
        Confirm::OpenBlockedDm { user_id } => plain(
            Kind::OpenBlockedDm,
            OPEN_DM.to_owned(),
            format!(
                "You blocked {}. You won't be able to send messages unless you unblock them.",
                friend_name(app, *user_id)
            ),
            OPEN_DM.to_owned(),
            false,
            false,
        ),
        // `useDeleteAttachment.tsx:33-50`: Shift skips it, but the original shows no tip.
        Confirm::DeleteAttachment { .. } => plain(
            Kind::DeleteAttachment,
            DELETE_ATTACHMENT.to_owned(),
            "Are you sure you want to delete this attachment? This action cannot be undone \
             and will remove the attachment from this message."
                .to_owned(),
            DELETE_ATTACHMENT.to_owned(),
            true,
            false,
        ),
        _ => None,
    }
}

/// A failed relationship request (`RelationshipErrorModalUtils.tsx`, `GenericErrorModal`):
/// its title, its message and "Close", which `CloseConfirm` answers.
fn error_alert(app: &App) -> Option<ConfirmModel> {
    let error = app.social.error.as_ref()?;
    Some(ConfirmModel {
        kind: Kind::Error,
        message: None,
        title: error.title.clone(),
        body: error.message.clone(),
        primary: CLOSE.to_owned(),
        danger: false,
        shift_tip: false,
        preview: false,
        alert: true,
        waiting: false,
    })
}

/// `CLOSE_DM_DESCRIPTOR`, `OPEN_DM_DESCRIPTOR`, `DELETE_ATTACHMENT_DESCRIPTOR`.
pub const CLOSE_DM: &str = "Close DM";
pub const OPEN_DM: &str = "Open DM";
pub const DELETE_ATTACHMENT: &str = "Delete attachment";

pub const TOKEN_WARNING_TITLE: &str = "This looks like a Fluxer token";
pub const TOKEN_WARNING_BODY: &str = "What you are sending seems to contain a login, bot or app access token. Anyone who sees it may be able to take over the account or bot it belongs to. Only send it if you are sure.";
pub const SEND_ANYWAY: &str = "Send anyway";

pub const OVERRIDE_MENTION_PREFERENCE: &str = "Override mention preference?";
pub const IGNORE_PREFERENCE: &str = "Ignore preference";

/// Applies `message` to the open confirm and says what the store is told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let Some(shown) = model(app, state) else {
        return Vec::new();
    };
    if shown.alert {
        let close = if shown.kind == Kind::AdminError {
            UserAction::Admin(AdminAction::DismissError)
        } else {
            UserAction::CloseConfirm
        };
        return match message {
            Message::Preview => Vec::new(),
            Message::Cancel | Message::Confirm => vec![close],
        };
    }
    if let Some(accept) = app.chat.confirm.as_ref().and_then(admin_accept) {
        return match message {
            Message::Preview => Vec::new(),
            _ if shown.waiting => Vec::new(),
            Message::Cancel => vec![UserAction::CloseConfirm],
            Message::Confirm => vec![accept],
        };
    }
    if let Some(accept) = app.chat.confirm.as_ref().and_then(daily_accept) {
        return match message {
            Message::Preview => Vec::new(),
            Message::Cancel => vec![UserAction::CloseConfirm],
            Message::Confirm => {
                // The forward modal waited under the token warning. It stays when the message
                // changed meanwhile: nothing is sent then.
                if held_forward_is_current(app) {
                    state.forward = None;
                }
                vec![accept]
            }
        };
    }
    let Some((channel_id, message_id)) = shown.message else {
        return Vec::new();
    };
    match (message, shown.kind) {
        (Message::Preview, _) => Vec::new(),
        (Message::Cancel, Kind::RemoveAllReactions) => {
            state.remove_all = None;
            Vec::new()
        }
        (Message::Cancel, _) => {
            state.pins_unpin = None;
            vec![UserAction::CloseConfirm]
        }
        (Message::Confirm, kind) => vec![match kind {
            Kind::RemoveAllReactions => {
                state.remove_all = None;
                UserAction::RemoveAllReactions {
                    channel_id,
                    message_id,
                    emoji: None,
                }
            }
            Kind::Delete => UserAction::DeleteMessage {
                channel_id,
                message_id,
                confirmed: true,
            },
            Kind::Pin | Kind::Unpin => {
                state.pins_unpin = None;
                UserAction::PinMessage {
                    channel_id,
                    message_id,
                    pin: kind == Kind::Pin,
                    confirmed: true,
                }
            }
            Kind::SuppressEmbeds => UserAction::SuppressEmbeds {
                channel_id,
                message_id,
                confirmed: true,
            },
            Kind::Crosspost => UserAction::Crosspost {
                channel_id,
                message_id,
                confirmed: true,
            },
            Kind::EndPoll => UserAction::EndPoll {
                channel_id,
                message_id,
                confirmed: true,
            },
            // Answered by `accept` above.
            Kind::AuthToken
            | Kind::ReplyMention
            | Kind::Relationship(_)
            | Kind::OpenBlockedDm
            | Kind::CloseDm
            | Kind::DeleteAttachment
            | Kind::Error
            | Kind::KickMember
            | Kind::RemoveTimeout
            | Kind::DeleteChannel
            | Kind::AnnouncementOff
            | Kind::AdminError
            | Kind::DeleteGuild
            | Kind::TransferOwnership
            | Kind::DeleteRole
            | Kind::JoinVoice
            | Kind::Admin
            | Kind::StartCall
            | Kind::Cosmetics => return Vec::new(),
        }],
    }
}

/// `JOIN_VOICE_CHANNEL_DESCRIPTOR` (`usePendingVoiceConnection.tsx:12-15`): the title and
/// the primary button.
pub const JOIN_VOICE_CHANNEL: &str = "Join voice channel";
/// `ARE_YOU_SURE_YOU_WANT_TO_JOIN_THIS_DESCRIPTOR` (`usePendingVoiceConnection.tsx:16-19`).
pub const JOIN_THIS_VOICE_CHANNEL: &str = "Join this voice channel?";

/// "Join voice channel" (`usePendingVoiceConnection.tsx:88-100`, `primaryVariant="primary"`),
/// asked before a voice channel is joined from its row while "Confirm before joining voice
/// channels" is on (Settings plan Task 20).
#[must_use]
pub fn join_voice() -> ConfirmModel {
    ConfirmModel {
        kind: Kind::JoinVoice,
        message: None,
        title: JOIN_VOICE_CHANNEL.to_owned(),
        body: JOIN_THIS_VOICE_CHANNEL.to_owned(),
        primary: JOIN_VOICE_CHANNEL.to_owned(),
        danger: false,
        shift_tip: false,
        preview: false,
        alert: false,
        waiting: false,
    }
}

/// `base` with the modal of `model` over it; `preview` is the message drawn as in the list.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &ConfirmModel,
    preview: Option<Element<'a, Message>>,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Cancel);
    let card = view(model, preview).map(wrap);
    stack![
        base,
        on_escape(backdrop_over(card, close.clone()), Some(close)),
    ]
    .into()
}

/// `card` centred on the dimmed backdrop; a click on the backdrop sends `close`.
pub(crate) fn backdrop_over<'a, M: Clone + 'a>(card: Element<'a, M>, close: M) -> Element<'a, M> {
    stack![
        opaque(
            mouse_area(container(space().width(Fill).height(Fill)).style(modal::backdrop_style))
                .on_press(close)
        ),
        container(opaque(card)).center(Fill),
    ]
    .into()
}

/// `.root`: `--background-secondary` with a `--background-header-secondary` border.
pub(crate) fn card_style(theme: &Theme) -> container::Style {
    let colors = theme.colors();
    let native = container::Style {
        background: Some(colors.background_secondary.into()),
        text_color: Some(colors.text_primary),
        border: border::rounded(RADIUS)
            .width(1)
            .color(colors.background_header_secondary),
        ..container::Style::default()
    };
    skin::dressed(theme, Part::Modal, States::NONE, native)
}

/// The modal's title (`.headerText h3`).
pub(crate) fn title<'a, M: 'a>(label: &str) -> Element<'a, M> {
    text(label.to_owned())
        .size(TITLE_SIZE)
        .line_height(LineHeight::Absolute(Pixels(TITLE_LINE)))
        .font(FONT_SANS_SEMIBOLD)
        .style(palette::text::default)
        .into()
}

/// The card.
pub fn view<'a>(
    model: &ConfirmModel,
    preview: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut content = Column::new().spacing(CONTENT_GAP).push(
        text(model.body.clone())
            .size(BODY_SIZE)
            .line_height(LineHeight::Relative(1.4))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    );
    if let Some(preview) = preview.filter(|_| model.preview) {
        content = content.push(
            container(
                container(preview)
                    .max_height(PREVIEW_MAX_HEIGHT - 2.0 * PREVIEW_PADDING_Y)
                    .clip(true),
            )
            .width(Fill)
            .padding(Padding {
                top: PREVIEW_PADDING_Y,
                bottom: PREVIEW_PADDING_Y,
                ..Padding::ZERO
            })
            .style(|theme: &Theme| {
                let colors = theme.colors();
                container::Style {
                    background: Some(colors.background_secondary.into()),
                    border: border::rounded(PREVIEW_RADIUS)
                        .width(1)
                        .color(colors.background_header_secondary),
                    ..container::Style::default()
                }
            }),
        );
    }
    if model.shift_tip {
        let tip: iced::widget::text::Rich<'a, (), Message, Theme> = rich_text![
            span(SHIFT_TIP_LABEL)
                .font(FONT_SANS_BOLD)
                .color(crate::theme::view_color(|colors| colors.accent_success)),
            span(" "),
            span(SHIFT_TIP),
        ]
        .size(TIP_SIZE)
        .line_height(LineHeight::Relative(1.4))
        .style(tip_style);
        content = content.push(tip);
    }
    let primary = if model.danger {
        button::secondary(&model.primary).style(palette::button::danger)
    } else {
        button::primary(&model.primary)
    };
    // The daily-use confirms' longer labels ("Cancel friend request") take the width they
    // need; the message confirms keep the button's minimum width.
    let primary = if model.message.is_none() {
        primary.width(iced::Length::Shrink)
    } else {
        primary
    };
    // "Delete community" says "I changed my mind", at the width it needs
    // (`GuildDeleteModal.tsx`).
    let secondary = || {
        if model.kind == Kind::DeleteGuild {
            button::secondary(admin_guild::I_CHANGED_MY_MIND).width(iced::Length::Shrink)
        } else {
            button::secondary(CANCEL)
        }
    };
    let footer = if model.alert {
        row![
            space().width(Fill),
            button::secondary(&model.primary).on_press(Message::Cancel),
        ]
    } else if model.waiting {
        row![space().width(Fill), secondary(), primary,]
    } else {
        row![
            space().width(Fill),
            secondary().on_press(Message::Cancel),
            primary.on_press(Message::Confirm),
        ]
    }
    .spacing(FOOTER_GAP);
    // `.root.small:has(.footer)` is at least 12.5 rem high; the three confirms with a
    // preview are higher anyway, and the others are drawn as high as their text needs.
    container(column![
        container(title(&model.title)).padding(PADDING),
        container(content).padding(Padding {
            top: 0.0,
            right: PADDING,
            bottom: PADDING,
            left: PADDING,
        }),
        container(footer).padding(PADDING),
    ])
    .width(WIDTH)
    .style(card_style)
    .on_glass(Part::Modal, RADIUS)
}

/// The tip in `--text-primary-muted`.
fn tip_style(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}

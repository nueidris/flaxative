//! Message actions (Text chat spec §3.6, §6.2 "Message actions"): delete, pin, suppress
//! embeds, mark unread, copy and forward, the confirms in front of some of them, and
//! [`message_actions`], the hover bar and context menu of one message with the original's items
//! and order.
//!
//! Bookmarks live with the inbox ([`pins`](super::pins)); reactions, replies, edits and threads
//! with their own modules, which this one only lists in the menu.

use std::collections::HashMap;
use std::fmt;

use fluxer_proto::models::{EditMessageRequest, MessageReferenceRequest, SendMessageRequest};
use fluxer_proto::{
    Channel, ChannelType, GatewayEvent, Message, MessageFlags, MessageType, Permissions, Snowflake,
};

use super::auth_tokens::{self, Held};
use super::known::{self, Listed};
use super::navigation::Navigation;
use super::port::{ClipboardWrite, CopyWhat};
use super::{ChatCtx, Effects, polls, thread_admin};
use crate::app::App;
use crate::effect::{ApiRequest, Effect};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::EffectId;
use crate::messages::MessageState;

/// `SUPPRESS_EMBEDS` of the message flags (`C/ChannelConstants.ts:116-132`).
pub const SUPPRESS_EMBEDS: u64 = 1 << 2;
/// `SUPPRESS_NOTIFICATIONS`: what an `@silent` comment sends.
pub const SUPPRESS_NOTIFICATIONS: u64 = 1 << 12;
/// How many channels one forward may go to (the forward modal's limit).
pub const MAX_FORWARD_DESTINATIONS: usize = 5;

/// A confirm dialog waiting for the user (`app.chat.confirm`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    /// "Delete message".
    Delete {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// "Pin message".
    Pin {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// "Unpin message".
    Unpin {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// "Suppress embeds".
    SuppressEmbeds {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// "End poll now?" ([`polls`](super::polls)).
    EndPoll {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// The draft of this channel mentions `@everyone` or `@here`.
    Everyone { channel_id: Snowflake },
    /// What is about to be sent has a Fluxer token ([`auth_tokens`](super::auth_tokens)).
    AuthToken(Box<Held>),
    /// "Override mention preference?" (`ChannelReplyBar.tsx`): the user chose `mention` for
    /// their reply to this message, against what its author prefers.
    ReplyMention {
        channel_id: Snowflake,
        message_id: Snowflake,
        mention: bool,
    },
    /// "Publish this message?" (Text chat 40, [`announcements`](super::announcements)).
    Crosspost {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// "Delete thread" (Text chat 40, [`thread_admin`](super::thread_admin)).
    DeleteThread { thread_id: Snowflake },
    /// "Leave private thread".
    LeaveThread { thread_id: Snowflake },
    /// "Purge personal notes" of this notes channel.
    PurgeNotes { channel_id: Snowflake },

    // Daily use (Daily use plan, Task 11a). The tasks named open them and act on the
    // answer; `CloseConfirm` closes them all.
    /// A relationship action that asks first (spec §3.5's table; Daily use 15).
    Relationship {
        action: RelationshipConfirm,
        user_id: Snowflake,
    },
    /// "Open DM" with a blocked user (`MessageUserMenuItem.tsx:40-60`; Daily use 18).
    OpenBlockedDm { user_id: Snowflake },
    /// "Close DM" (`CloseDMConfirmation.tsx`; Daily use 18).
    CloseDm { channel_id: Snowflake },
    /// "Leave group", with its "Leave silently" switch (Daily use 15).
    LeaveGroup { channel_id: Snowflake },
    /// "Leave community" (Daily use 16b).
    LeaveGuild { guild_id: Snowflake },
    /// "Delete attachment" (`useDeleteAttachment.tsx:33`; Daily use 22a).
    DeleteAttachment {
        channel_id: Snowflake,
        message_id: Snowflake,
        attachment_id: Snowflake,
    },

    // Server administration (Server administration plan, Task 9a). The tasks named open
    // them and act on the answer; `CloseConfirm` closes them all.
    /// "Delete channel" / "Delete category" (`ChannelDeleteModalUtils.ts`; Server
    /// administration 16).
    DeleteChannel { channel_id: Snowflake },
    /// "Delete role" from the role editor (Server administration 12).
    DeleteRole {
        guild_id: Snowflake,
        role_id: Snowflake,
    },
    /// "Kick member" (`KickMemberModal.tsx`; Server administration 13).
    KickMember {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    /// "Remove timeout" (`RemoveTimeoutModal.tsx`; Server administration 13).
    RemoveTimeout {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    /// "Revoke ban" (Server administration 14).
    RevokeBan {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
    /// "Revoke" an invite (Server administration 14).
    RevokeInvite { code: String },
    /// "Pause invites" / "Resume invites" (`DisableInvitesButton.tsx`; Server
    /// administration 11).
    PauseInvites { guild_id: Snowflake, paused: bool },
    /// Turning the announcement switch off, with the follower count (Server
    /// administration 16).
    AnnouncementOff {
        channel_id: Snowflake,
        followers: u32,
    },
    /// "Delete community" (`GuildDeleteModal.tsx`; Server administration 19).
    DeleteGuild { guild_id: Snowflake },
    /// "Transfer ownership" (`TransferOwnershipModal.tsx`; Server administration 19).
    TransferOwnership {
        guild_id: Snowflake,
        user_id: Snowflake,
    },
}

/// The relationship actions that can ask first ([`Confirm::Relationship`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RelationshipConfirm {
    /// "Accept friend request".
    Accept,
    /// "Ignore friend request".
    Ignore,
    /// "Cancel friend request".
    Cancel,
    /// "Remove friend".
    Remove,
    /// "Block user".
    Block,
    /// "Unblock user".
    Unblock,
}

impl Confirm {
    /// The message the dialog is about, if it is about one.
    fn message(&self) -> Option<(Snowflake, Snowflake)> {
        match self {
            Self::Delete {
                channel_id,
                message_id,
            }
            | Self::Pin {
                channel_id,
                message_id,
            }
            | Self::Unpin {
                channel_id,
                message_id,
            }
            | Self::SuppressEmbeds {
                channel_id,
                message_id,
            }
            | Self::EndPoll {
                channel_id,
                message_id,
            }
            | Self::Crosspost {
                channel_id,
                message_id,
            }
            | Self::DeleteAttachment {
                channel_id,
                message_id,
                ..
            }
            | Self::ReplyMention {
                channel_id,
                message_id,
                ..
            } => Some((*channel_id, *message_id)),
            Self::Everyone { .. }
            | Self::AuthToken(_)
            | Self::DeleteThread { .. }
            | Self::LeaveThread { .. }
            | Self::PurgeNotes { .. }
            | Self::Relationship { .. }
            | Self::OpenBlockedDm { .. }
            | Self::CloseDm { .. }
            | Self::LeaveGroup { .. }
            | Self::LeaveGuild { .. }
            | Self::DeleteChannel { .. }
            | Self::DeleteRole { .. }
            | Self::KickMember { .. }
            | Self::RemoveTimeout { .. }
            | Self::RevokeBan { .. }
            | Self::RevokeInvite { .. }
            | Self::PauseInvites { .. }
            | Self::AnnouncementOff { .. }
            | Self::DeleteGuild { .. }
            | Self::TransferOwnership { .. } => None,
        }
    }

    /// What waits for the answer to the token warning, if this is one.
    #[must_use]
    pub fn held(&self) -> Option<&Held> {
        match self {
            Self::AuthToken(held) => Some(held),
            _ => None,
        }
    }

    /// Whether this is one of the daily-use or administration confirms that are not about a
    /// message, which only `CloseConfirm` (or their own answer) closes.
    fn is_daily_use(&self) -> bool {
        matches!(
            self,
            Self::Relationship { .. }
                | Self::OpenBlockedDm { .. }
                | Self::CloseDm { .. }
                | Self::LeaveGroup { .. }
                | Self::LeaveGuild { .. }
        ) || self.is_admin()
    }

    /// Whether this is one of the server administration confirms.
    #[must_use]
    pub fn is_admin(&self) -> bool {
        matches!(
            self,
            Self::DeleteChannel { .. }
                | Self::DeleteRole { .. }
                | Self::KickMember { .. }
                | Self::RemoveTimeout { .. }
                | Self::RevokeBan { .. }
                | Self::RevokeInvite { .. }
                | Self::PauseInvites { .. }
                | Self::AnnouncementOff { .. }
                | Self::DeleteGuild { .. }
                | Self::TransferOwnership { .. }
        )
    }
}

/// One forward: the message, or only the attachments and embeds listed here (one item of the
/// media viewer, Daily use 22a: `MediaViewerModal.tsx:462-493`).
#[derive(Clone, PartialEq, Eq)]
pub struct ForwardRequest {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub destinations: Vec<Snowflake>,
    pub comment: String,
    pub attachment_ids: Vec<Snowflake>,
    pub embed_indices: Vec<u32>,
}

impl ForwardRequest {
    /// Whether only some of the message's media goes, without its text.
    pub(super) fn media_only(&self) -> bool {
        !self.attachment_ids.is_empty() || !self.embed_indices.is_empty()
    }
}

impl fmt::Debug for ForwardRequest {
    /// Without the comment, which may hold a token.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForwardRequest")
            .field("channel_id", &self.channel_id)
            .field("message_id", &self.message_id)
            .field("destinations", &self.destinations)
            .field("attachment_ids", &self.attachment_ids)
            .field("embed_indices", &self.embed_indices)
            .finish_non_exhaustive()
    }
}

/// Forwards on their way whose comment follows once they exist (`app.chat.forwards`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Forwards {
    /// By the forward's nonce: where it went and the comment to send after it.
    pending: HashMap<String, PendingForward>,
    /// Which forward each send request is, to drop the comment when it fails.
    requests: HashMap<EffectId, String>,
    /// Makes the nonces of this session unique.
    sequence: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct PendingForward {
    channel_id: Snowflake,
    comment: SendMessageRequest,
}

impl Forwards {
    /// Whether no comment is waiting for its forward.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// A nonce (at most 32 characters) no other send of this client uses: the composer's
    /// nonces are bare numbers.
    fn next_nonce(&mut self, base: u64) -> String {
        self.sequence = self.sequence.wrapping_add(1);
        format!("f{}", base.wrapping_add(self.sequence))
    }

    /// The forward sent with `nonce` exists: its comment goes now.
    fn sent(&mut self, nonce: &str, effects: &mut Effects<'_>) {
        let Some(forward) = self.pending.remove(nonce) else {
            return;
        };
        self.requests.retain(|_, pending| pending != nonce);
        let base = nonce.trim_start_matches('f').parse().unwrap_or(0);
        let mut comment = forward.comment;
        comment.nonce = self.next_nonce(base);
        effects.api(ApiRequest::SendRichMessage {
            channel_id: forward.channel_id,
            request: Box::new(comment),
        });
    }
}

/// What one item of the hover bar or the context menu does. The UI renders its label and icon
/// and maps a click to the matching [`UserAction`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MessageAction {
    /// The first `n` quick-reaction emoji (the expression frecency): 3 in the bar, 4 in the
    /// menu.
    QuickReactions(u8),
    /// "Add reaction": the picker; in the menu a submenu of 16 + "Other reaction…".
    AddReaction,
    /// "View reactions".
    ViewReactions,
    Edit,
    /// "End poll now".
    EndPoll,
    Reply,
    Forward,
    CreateThread,
    /// "Copy text".
    CopyText,
    /// "Speak message" (read aloud Task 14): after "Copy text", when the text is not blank.
    SpeakMessage,
    /// "Stop speaking": in its place while anything speaks or waits.
    StopSpeaking,
    Pin,
    Unpin,
    Bookmark,
    RemoveBookmark,
    MarkUnread,
    CopyLink,
    SuppressEmbeds,
    UnsuppressEmbeds,
    /// "Remove reactions": a submenu of the message's reactions.
    RemoveReactions,
    RemoveAllReactions,
    Delete,
    /// "Copy message ID" (Shift-click copies `{channel}-{message}`).
    CopyId,
    /// The bar's "More": opens the context menu.
    More,
    /// "Try again" on a failed message.
    Retry,
    /// "Publish" an announcement message (Text chat 40,
    /// [`announcement_actions`](super::announcements::announcement_actions)).
    Publish,
    /// "Published": the message went to the followers already; shown disabled.
    Published,
    /// "Report message" (Daily use 18): the last of the danger group, when
    /// [`can_report_message`] allows it.
    ReportMessage,
}

impl MessageAction {
    /// Whether the original draws the item in red.
    #[must_use]
    pub const fn is_danger(self) -> bool {
        matches!(
            self,
            Self::RemoveReactions | Self::RemoveAllReactions | Self::Delete | Self::ReportMessage
        )
    }
}

/// Why an item is disabled. The original hides what a permission denies and shows a blocked
/// edit disabled, with [`text`](Self::text) saying why.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionBlock {
    /// The user lacks this permission in the channel.
    Permission(Permissions),
    /// The message is in a closed (archived) thread, or a forum's `post`.
    ThreadClosed { post: bool },
    /// The message is in a locked thread, or a forum's `post`, the user does not moderate.
    ThreadLocked { post: bool },
}

impl ActionBlock {
    /// What the disabled item says (`ThreadMessageDescriptors.ts`); `None` when the item is
    /// hidden instead.
    #[must_use]
    pub const fn text(self) -> Option<&'static str> {
        match self {
            Self::Permission(_) => None,
            Self::ThreadClosed { post: false } => {
                Some("This thread is closed. Reopen it to edit messages.")
            }
            Self::ThreadClosed { post: true } => {
                Some("This post is closed. Reopen it to edit messages.")
            }
            Self::ThreadLocked { post: false } => Some("This thread is locked."),
            Self::ThreadLocked { post: true } => Some("This post is locked."),
        }
    }

    /// Whether the item is left out rather than shown disabled.
    #[must_use]
    pub const fn hides(self) -> bool {
        self.text().is_none()
    }
}

/// One button of the hover bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BarItem {
    pub action: MessageAction,
    pub enabled: bool,
    pub reason: Option<ActionBlock>,
}

/// One item of the context menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MenuItem {
    pub action: MessageAction,
    pub enabled: bool,
    pub reason: Option<ActionBlock>,
    pub danger: bool,
}

/// A group of the context menu; a line separates groups.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct MenuGroup {
    pub items: Vec<MenuItem>,
}

/// The hover bar and the context menu of one message.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ActionsModel {
    pub bar: Vec<BarItem>,
    /// Without empty groups.
    pub menu: Vec<MenuGroup>,
}

/// What the user may do with one message: `getMessagePermissionsForChannel` of the original
/// (`MessageActionUtils.tsx`), without what this client does not model (blocked authors,
/// disabled guild operations, verification levels, timeouts, guild previews, the thread write
/// rules but the edit's, which [`thread_admin::edit_block`] has).
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per permission check of the original"
)]
struct Rights {
    can_send: bool,
    can_react: bool,
    can_delete: bool,
    can_pin: bool,
    /// The message is one that can be forwarded: not a poll, nor a forward of a poll's result.
    forwardable: bool,
    can_forward: bool,
    can_suppress: bool,
    can_manage: bool,
    can_thread: bool,
    is_dm: bool,
    is_author: bool,
    /// DEFAULT or REPLY: what the original calls a user message.
    user_message: bool,
}

impl Rights {
    fn new(guilds: &Guilds, me: Snowflake, channel: &Channel, message: &Message) -> Self {
        let permissions = guilds.permissions_in(me, channel);
        let is_dm = channel.guild_id.is_none();
        let has = |permission| is_dm || permissions.contains(permission);
        let is_author = message.author.id == me;
        let user_message = is_user_message(message.r#type);
        let can_manage = !is_dm && permissions.contains(Permissions::MANAGE_MESSAGES);
        let can_delete = deletable(message.r#type) && (is_author || can_manage);
        Self {
            can_send: has(Permissions::SEND_MESSAGES),
            can_react: has(Permissions::ADD_REACTIONS),
            can_delete,
            can_pin: has(Permissions::PIN_MESSAGES),
            forwardable: user_message
                && message.poll.is_none()
                && message
                    .message_snapshots
                    .first()
                    .is_none_or(|snapshot| snapshot.r#type != MessageType::PollResult),
            can_forward: has(Permissions::VIEW_CHANNEL),
            can_suppress: user_message && (is_author || (!is_dm && can_delete)),
            can_manage,
            can_thread: !is_dm && permissions.contains(Permissions::CREATE_PUBLIC_THREADS),
            is_dm,
            is_author,
            user_message,
        }
    }
}

/// DEFAULT and REPLY messages: the ones a user wrote.
const fn is_user_message(kind: MessageType) -> bool {
    matches!(kind, MessageType::Default | MessageType::Reply)
}

/// Whether "Report message" is offered for `message_id` (`canReportMessage`,
/// `feat/channel/components/MessageActionUtils.tsx:114-128`): a sent message of another
/// user, not a system user, not a crosspost whose source was deleted, of type DEFAULT or
/// REPLY.
#[must_use]
pub fn can_report_message(app: &App, channel_id: Snowflake, message_id: Snowflake) -> bool {
    let Some(me) = app.session.user() else {
        return false;
    };
    known::message(app, channel_id, message_id)
        .is_some_and(|(state, message)| reportable(&state, message, me.id))
}

fn reportable(state: &MessageState, message: &Message, me: Snowflake) -> bool {
    let crosspost_source_deleted = MessageFlags::from_bits_retain(message.flags)
        .contains(MessageFlags::IS_CROSSPOST | MessageFlags::SOURCE_MESSAGE_DELETED);
    matches!(state, MessageState::Sent)
        && message.author.id != me
        && !message.author.system
        && !crosspost_source_deleted
        && is_user_message(message.r#type)
}

/// `MESSAGE_TYPE_DELETABLE` of the fork's `ChannelConstants.ts`.
const fn deletable(kind: MessageType) -> bool {
    matches!(
        kind,
        MessageType::Default
            | MessageType::Reply
            | MessageType::ChannelPinnedMessage
            | MessageType::UserJoin
            | MessageType::ChannelFollowAdd
            | MessageType::ThreadCreated
    )
}

/// The text "Copy text" copies: the message's, or for a forward its snapshot's
/// (`getEffectiveContent`).
fn effective_content(message: &Message) -> &str {
    if message.content.is_empty() {
        message
            .message_snapshots
            .first()
            .map_or("", |snapshot| snapshot.content.as_str())
    } else {
        &message.content
    }
}

/// Whether the message's embeds are hidden.
const fn suppressed(message: &Message) -> bool {
    message.flags & SUPPRESS_EMBEDS != 0
}

type Gate = (bool, Option<ActionBlock>);

const OPEN: Gate = (true, None);

fn gate(allowed: bool, permission: Permissions) -> Gate {
    if allowed {
        OPEN
    } else {
        (false, Some(ActionBlock::Permission(permission)))
    }
}

/// The hover bar and the context menu of `message_id` in `channel_id`, with Shift held or
/// not (`MessageActionBar.tsx:463-690`, `MessageContextMenu.tsx:423-664`,
/// `MessageActionMenu.tsx`). Items of features this client does not have (Debug) are left
/// out; "Publish"
/// comes from [`announcement_actions`](super::announcements::announcement_actions).
/// Empty for a message the store does not have and for one being sent.
#[must_use]
pub fn message_actions(
    app: &App,
    channel_id: Snowflake,
    message_id: Snowflake,
    shift: bool,
) -> ActionsModel {
    let (Some(me), Some(channel)) = (app.session.user(), app.channels.by_id.get(&channel_id))
    else {
        return ActionsModel::default();
    };
    // A pin, a search result or an inbox entry has its menu too, loaded or not (#849).
    let Some((state, message)) = known::message(app, channel_id, message_id) else {
        return ActionsModel::default();
    };
    match state {
        MessageState::Pending => ActionsModel::default(),
        MessageState::Failed => failed_actions(),
        MessageState::Sent => {
            if message.r#type == MessageType::ClientSystem {
                return ActionsModel::default();
            }
            let rights = Rights::new(&app.guilds, me.id, channel, message);
            let threads = thread_item(app, channel, message);
            let editable = rights.user_message
                && rights.is_author
                && message.message_snapshots.is_empty()
                && message.poll.is_none();
            let edit = editable.then(|| {
                let block = thread_admin::edit_block(
                    &app.chat.threads,
                    &app.channels,
                    &app.guilds,
                    me.id,
                    channel_id,
                );
                (block.is_none(), block)
            });
            let saved = app.chat.inbox.is_saved(message_id);
            let report = reportable(&state, message, me.id);
            let end_poll = polls::can_end(message, me.id, app.notif_settings.now());
            // "Speak message" / "Stop speaking" (read aloud): only for text that is not blank.
            let speak = (!effective_content(message).trim().is_empty())
                .then(|| app.machine.read_aloud.is_busy());
            let mut model = ActionsModel {
                bar: if shift {
                    expanded_bar(message, &rights, threads, saved, edit)
                } else {
                    compact_bar(&rights, edit)
                },
                menu: menu(
                    message, &rights, threads, saved, edit, end_poll, report, speak,
                ),
            };
            // A card of a message the channel has not loaded (a pin, a search result, an
            // inbox entry, #863): what needs the loaded message (the composer's reply and
            // edit, reactions, the read marker, a thread) is left out.
            let loaded = app
                .messages
                .by_channel
                .get(&channel_id)
                .is_some_and(|channel| channel.items.contains_key(&message_id));
            if !loaded {
                model.bar.retain(|item| !needs_loaded(item.action));
                for group in &mut model.menu {
                    group.items.retain(|item| !needs_loaded(item.action));
                }
                model.menu.retain(|group| !group.items.is_empty());
            }
            model
        }
    }
}

/// The actions whose reducers work on the loaded message only (#863).
const fn needs_loaded(action: MessageAction) -> bool {
    matches!(
        action,
        MessageAction::Reply
            | MessageAction::Edit
            | MessageAction::EndPoll
            | MessageAction::QuickReactions(_)
            | MessageAction::AddReaction
            | MessageAction::MarkUnread
            | MessageAction::CreateThread
    )
}

/// "Try again" and "Delete".
fn failed_actions() -> ActionsModel {
    let actions = [MessageAction::Retry, MessageAction::Delete];
    ActionsModel {
        bar: actions
            .into_iter()
            .map(|action| BarItem {
                action,
                enabled: true,
                reason: None,
            })
            .collect(),
        menu: actions
            .into_iter()
            .map(|action| MenuGroup {
                items: vec![MenuItem {
                    action,
                    enabled: true,
                    reason: None,
                    danger: action.is_danger(),
                }],
            })
            .collect(),
    }
}

/// Whether "Create thread" belongs on the message (`canCreateThreadFromMessage`): the guild
/// has threads, the channel is a text or announcement channel, a user wrote the message and it
/// has no thread yet. The permission gates the item.
fn thread_item(app: &App, channel: &Channel, message: &Message) -> bool {
    channel
        .guild_id
        .is_some_and(|guild| app.chat.threads.enabled.contains(&guild))
        && matches!(
            channel.r#type,
            ChannelType::GuildText | ChannelType::GuildAnnouncement
        )
        && is_user_message(message.r#type)
        && message.thread.is_none()
}

fn pin_action(message: &Message) -> MessageAction {
    if message.pinned {
        MessageAction::Unpin
    } else {
        MessageAction::Pin
    }
}

const fn bookmark_action(saved: bool) -> MessageAction {
    if saved {
        MessageAction::RemoveBookmark
    } else {
        MessageAction::Bookmark
    }
}

fn bar_item(action: MessageAction, (enabled, reason): Gate) -> BarItem {
    BarItem {
        action,
        enabled,
        reason,
    }
}

/// The bar without Shift: one of Edit and Reply, a blocked edit only where the user cannot
/// reply either.
fn compact_bar(rights: &Rights, edit: Option<Gate>) -> Vec<BarItem> {
    let mut items = Vec::new();
    if rights.can_react {
        items.push(bar_item(MessageAction::QuickReactions(3), OPEN));
    }
    items.push(bar_item(
        MessageAction::AddReaction,
        gate(rights.can_react, Permissions::ADD_REACTIONS),
    ));
    if rights.user_message {
        items.push(match edit {
            Some(edit) if edit.0 || !rights.can_send => bar_item(MessageAction::Edit, edit),
            _ => bar_item(
                MessageAction::Reply,
                gate(rights.can_send, Permissions::SEND_MESSAGES),
            ),
        });
    }
    if rights.forwardable {
        items.push(bar_item(
            MessageAction::Forward,
            gate(rights.can_forward, Permissions::VIEW_CHANNEL),
        ));
    }
    items.push(bar_item(MessageAction::More, OPEN));
    items
}

/// The bar with Shift held (`showFullActions`).
fn expanded_bar(
    message: &Message,
    rights: &Rights,
    threads: bool,
    saved: bool,
    edit: Option<Gate>,
) -> Vec<BarItem> {
    let mut items = vec![
        bar_item(MessageAction::CopyId, OPEN),
        bar_item(MessageAction::CopyLink, OPEN),
        bar_item(MessageAction::MarkUnread, OPEN),
    ];
    if rights.user_message {
        items.push(bar_item(bookmark_action(saved), OPEN));
        items.push(bar_item(
            pin_action(message),
            gate(rights.can_pin, Permissions::PIN_MESSAGES),
        ));
    }
    if threads {
        items.push(bar_item(
            MessageAction::CreateThread,
            gate(rights.can_thread, Permissions::CREATE_PUBLIC_THREADS),
        ));
    }
    if rights.user_message {
        items.push(bar_item(
            MessageAction::Reply,
            gate(rights.can_send, Permissions::SEND_MESSAGES),
        ));
    }
    items.push(bar_item(
        MessageAction::AddReaction,
        gate(rights.can_react, Permissions::ADD_REACTIONS),
    ));
    if let Some(edit) = edit {
        items.push(bar_item(MessageAction::Edit, edit));
    }
    if rights.forwardable {
        items.push(bar_item(
            MessageAction::Forward,
            gate(rights.can_forward, Permissions::VIEW_CHANNEL),
        ));
    }
    let last = if rights.can_delete {
        MessageAction::Delete
    } else {
        MessageAction::More
    };
    items.push(bar_item(last, OPEN));
    items
}

#[allow(
    clippy::too_many_arguments,
    clippy::fn_params_excessive_bools,
    reason = "what each group of the menu depends on"
)]
fn menu(
    message: &Message,
    rights: &Rights,
    threads: bool,
    saved: bool,
    edit: Option<Gate>,
    end_poll: bool,
    report: bool,
    speak: Option<bool>,
) -> Vec<MenuGroup> {
    let item = |action: MessageAction, (enabled, reason): Gate| MenuItem {
        action,
        enabled,
        reason,
        danger: action.is_danger(),
    };
    let has_reactions = !message.reactions.is_empty();

    let mut reactions = Vec::new();
    if rights.can_react {
        reactions.push(item(MessageAction::QuickReactions(4), OPEN));
    }
    reactions.push(item(
        MessageAction::AddReaction,
        gate(rights.can_react, Permissions::ADD_REACTIONS),
    ));
    if has_reactions {
        reactions.push(item(MessageAction::ViewReactions, OPEN));
    }

    let mut interaction = Vec::new();
    if rights.user_message {
        if let Some(edit) = edit {
            interaction.push(item(MessageAction::Edit, edit));
        }
        if end_poll {
            interaction.push(item(MessageAction::EndPoll, OPEN));
        }
        interaction.push(item(
            MessageAction::Reply,
            gate(rights.can_send, Permissions::SEND_MESSAGES),
        ));
    }
    if rights.forwardable {
        interaction.push(item(
            MessageAction::Forward,
            gate(rights.can_forward, Permissions::VIEW_CHANNEL),
        ));
    }
    if threads {
        interaction.push(item(
            MessageAction::CreateThread,
            gate(rights.can_thread, Permissions::CREATE_PUBLIC_THREADS),
        ));
    }

    let mut utility = Vec::new();
    if !effective_content(message).is_empty() {
        utility.push(item(MessageAction::CopyText, OPEN));
    }
    if let Some(busy) = speak {
        let action = if busy {
            MessageAction::StopSpeaking
        } else {
            MessageAction::SpeakMessage
        };
        utility.push(item(action, OPEN));
    }
    if rights.user_message {
        utility.push(item(
            pin_action(message),
            gate(rights.can_pin, Permissions::PIN_MESSAGES),
        ));
        utility.push(item(bookmark_action(saved), OPEN));
    }
    utility.push(item(MessageAction::MarkUnread, OPEN));
    utility.push(item(MessageAction::CopyLink, OPEN));
    if rights.user_message && (suppressed(message) || !message.embeds.is_empty()) {
        let action = if suppressed(message) {
            MessageAction::UnsuppressEmbeds
        } else {
            MessageAction::SuppressEmbeds
        };
        utility.push(item(
            action,
            gate(rights.can_suppress, Permissions::MANAGE_MESSAGES),
        ));
    }

    let mut danger = Vec::new();
    if has_reactions && !rights.is_dm {
        let manage = gate(rights.can_manage, Permissions::MANAGE_MESSAGES);
        danger.push(item(MessageAction::RemoveReactions, manage));
        danger.push(item(MessageAction::RemoveAllReactions, manage));
    }
    if deletable(message.r#type) {
        danger.push(item(
            MessageAction::Delete,
            gate(rights.can_delete, Permissions::MANAGE_MESSAGES),
        ));
    }
    // Last of the danger group (`MessageContextMenu.tsx:616-640`).
    if report {
        danger.push(item(MessageAction::ReportMessage, OPEN));
    }

    let id = vec![item(MessageAction::CopyId, OPEN)];

    [reactions, interaction, utility, danger, id]
        .into_iter()
        .filter(|items| !items.is_empty())
        .map(|items| MenuGroup { items })
        .collect()
}

/// The link "Copy message link" copies: `{webapp}/channels/{guild|@me}/{channel}/{message}`
/// (`buildMessageJumpLink`). The web app's base URL is the discovery document's, the
/// instance's until that is known.
#[must_use]
pub fn message_link(app: &App, channel_id: Snowflake, message_id: Snowflake) -> Option<String> {
    let channel = app.channels.by_id.get(&channel_id)?;
    Some(link(&app.session, channel.guild_id, channel_id, message_id))
}

fn link(
    session: &crate::session::Session,
    guild_id: Option<Snowflake>,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> String {
    let base = session
        .endpoints
        .as_ref()
        .map_or(session.instance.as_str(), |endpoints| {
            endpoints.webapp.as_str()
        })
        .trim_end_matches('/');
    let guild = guild_id.map_or_else(|| "@me".to_owned(), |guild| guild.to_string());
    format!("{base}/channels/{guild}/{channel_id}/{message_id}")
}

/// A message the server has, loaded or [listed](known), with its channel and what the user
/// may do with it.
fn sent<'a>(
    ctx: &'a ChatCtx<'_>,
    listed: Listed<'a>,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> Option<(&'a Channel, &'a Message, Rights)> {
    let channel = ctx.channels.by_id.get(&channel_id)?;
    let (state, message) = known::find(ctx.messages, listed, channel_id, message_id)?;
    if state != MessageState::Sent || message.r#type == MessageType::ClientSystem {
        return None;
    }
    let rights = Rights::new(ctx.guilds, ctx.me.id, channel, message);
    Some((channel, message, rights))
}

/// Runs the message actions on one event.
pub(crate) fn reduce(
    confirm: &mut Option<Confirm>,
    forwards: &mut Forwards,
    nav: &mut Navigation,
    listed: Listed<'_>,
    event: &CoreEvent,
    ctx: &ChatCtx<'_>,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::User(action) => match action {
            UserAction::DeleteMessage {
                channel_id,
                message_id,
                confirmed,
            } => delete(
                confirm,
                (*channel_id, *message_id),
                *confirmed,
                (ctx, listed),
                effects,
            ),
            UserAction::PinMessage {
                channel_id,
                message_id,
                pin,
                confirmed,
            } => pin_message(
                confirm,
                (*channel_id, *message_id),
                *pin,
                *confirmed,
                (ctx, listed),
                effects,
            ),
            UserAction::SuppressEmbeds {
                channel_id,
                message_id,
                confirmed,
            } => suppress(
                confirm,
                (*channel_id, *message_id),
                *confirmed,
                (ctx, listed),
                effects,
            ),
            UserAction::MarkUnread {
                channel_id,
                message_id,
            } => mark_unread(nav, *channel_id, *message_id, ctx),
            UserAction::CopyMessage(what, channel_id, message_id) => {
                copy(*what, (*channel_id, *message_id), (ctx, listed), effects);
            }
            UserAction::Forward {
                channel_id,
                message_id,
                destinations,
                comment,
            } => {
                let request = ForwardRequest {
                    channel_id: *channel_id,
                    message_id: *message_id,
                    destinations: destinations.clone(),
                    comment: comment.clone(),
                    attachment_ids: Vec::new(),
                    embed_indices: Vec::new(),
                };
                forward(confirm, forwards, request, false, (ctx, listed), effects);
            }
            UserAction::ConfirmAuthToken => {
                forward_accepted(confirm, forwards, (ctx, listed), effects);
            }
            // The `@everyone` confirm is answered with `ConfirmEveryone`.
            UserAction::CloseConfirm
            | UserAction::SelectChannel(_)
            | UserAction::SelectGuild(_)
                if confirm
                    .as_ref()
                    .is_some_and(|c| c.message().is_some() || c.held().is_some()) =>
            {
                *confirm = None;
            }
            UserAction::CloseConfirm if confirm.as_ref().is_some_and(Confirm::is_daily_use) => {
                *confirm = None;
            }
            _ => {}
        },
        CoreEvent::Api(ApiResult::Sent { nonce, .. }) => forwards.sent(nonce, effects),
        CoreEvent::Gateway(GatewayEvent::MessageCreate(message)) => {
            // The forward's echo may come before the REST answer.
            if message.author.id == ctx.me.id
                && let Some(nonce) = message.nonce.as_deref()
            {
                forwards.sent(nonce, effects);
            }
        }
        CoreEvent::EffectFailed { id, .. } => {
            if let Some(nonce) = forwards.requests.remove(id) {
                forwards.pending.remove(&nonce);
            }
        }
        _ => {}
    }
    // A dialog about a message that is gone closes.
    if let Some((channel_id, message_id)) = confirm.as_ref().and_then(Confirm::message)
        && known::find(ctx.messages, listed, channel_id, message_id).is_none()
    {
        *confirm = None;
    }
}

/// The rest of the store and the listed messages (#849), as an action reads them.
type Known<'a, 'b> = (&'a ChatCtx<'b>, Listed<'a>);

fn delete(
    confirm: &mut Option<Confirm>,
    (channel_id, message_id): (Snowflake, Snowflake),
    confirmed: bool,
    (ctx, listed): Known<'_, '_>,
    effects: &mut Effects<'_>,
) {
    // A failed message was forgotten by the messages reducer, which runs first.
    let Some((_, _, rights)) = sent(ctx, listed, channel_id, message_id) else {
        return;
    };
    if !rights.can_delete {
        tracing::debug!(%channel_id, %message_id, "not deleting: author or MANAGE_MESSAGES only");
        return;
    }
    if confirmed {
        *confirm = None;
        effects.api(ApiRequest::DeleteMessage {
            channel_id,
            message_id,
        });
    } else {
        *confirm = Some(Confirm::Delete {
            channel_id,
            message_id,
        });
    }
}

fn pin_message(
    confirm: &mut Option<Confirm>,
    (channel_id, message_id): (Snowflake, Snowflake),
    pin: bool,
    confirmed: bool,
    (ctx, listed): Known<'_, '_>,
    effects: &mut Effects<'_>,
) {
    let Some((_, _, rights)) = sent(ctx, listed, channel_id, message_id) else {
        return;
    };
    // The server pins only DEFAULT and REPLY messages.
    if !rights.user_message || !rights.can_pin {
        tracing::debug!(%channel_id, %message_id, "not pinning: wrong kind or no PIN_MESSAGES");
        return;
    }
    if confirmed {
        *confirm = None;
        effects.api(if pin {
            ApiRequest::Pin {
                channel_id,
                message_id,
            }
        } else {
            ApiRequest::Unpin {
                channel_id,
                message_id,
            }
        });
    } else if pin {
        *confirm = Some(Confirm::Pin {
            channel_id,
            message_id,
        });
    } else {
        *confirm = Some(Confirm::Unpin {
            channel_id,
            message_id,
        });
    }
}

/// Hiding embeds asks first (the X on an embed; the menu item sends it confirmed); showing
/// them again does not (`requestToggleSuppressEmbeds`).
fn suppress(
    confirm: &mut Option<Confirm>,
    (channel_id, message_id): (Snowflake, Snowflake),
    confirmed: bool,
    (ctx, listed): Known<'_, '_>,
    effects: &mut Effects<'_>,
) {
    let Some((_, message, rights)) = sent(ctx, listed, channel_id, message_id) else {
        return;
    };
    if !rights.can_suppress {
        tracing::debug!(%channel_id, %message_id, "not suppressing embeds: author or MANAGE_MESSAGES only");
        return;
    }
    let flags = if suppressed(message) {
        message.flags & !SUPPRESS_EMBEDS
    } else if confirmed {
        message.flags | SUPPRESS_EMBEDS
    } else {
        *confirm = Some(Confirm::SuppressEmbeds {
            channel_id,
            message_id,
        });
        return;
    };
    *confirm = None;
    effects.api(ApiRequest::PatchMessage {
        channel_id,
        message_id,
        request: EditMessageRequest {
            flags: Some(flags),
            ..EditMessageRequest::default()
        },
    });
}

/// Acks the message before it with `manual: true` (`markAsUnread`): the one loaded before
/// it, or for the oldest loaded the id one millisecond earlier (`atPreviousMillisecond`). The
/// new-messages marker moves there.
fn mark_unread(
    nav: &mut Navigation,
    channel_id: Snowflake,
    message_id: Snowflake,
    ctx: &ChatCtx<'_>,
) {
    let Some(messages) = ctx.messages.by_channel.get(&channel_id) else {
        return;
    };
    if !messages.items.contains_key(&message_id) {
        tracing::debug!(%channel_id, %message_id, "not marking unread: message not loaded");
        return;
    }
    // The request, with the mentions after the ack, is the read state's
    // (`read_state::manual_ack`, Daily use 22a, #303).
    let Some(previous) =
        crate::read_state::previous_readable(&messages.items, message_id).filter(|id| id.0 != 0)
    else {
        return;
    };
    nav.markers.insert(channel_id, previous);
}

fn copy(
    what: CopyWhat,
    (channel_id, message_id): (Snowflake, Snowflake),
    (ctx, listed): Known<'_, '_>,
    effects: &mut Effects<'_>,
) {
    let text = match what {
        CopyWhat::Id => message_id.to_string(),
        CopyWhat::IdPair => format!("{channel_id}-{message_id}"),
        CopyWhat::Text => {
            let Some((_, message)) = known::find(ctx.messages, listed, channel_id, message_id)
            else {
                return;
            };
            let content = effective_content(message);
            if content.is_empty() {
                return;
            }
            content.to_owned()
        }
        CopyWhat::Link => {
            let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
                return;
            };
            link(ctx.session, channel.guild_id, channel_id, message_id)
        }
    };
    effects.push(Effect::Clipboard(ClipboardWrite::Text(text)));
}

/// The forward modal's comment as the original sends it (`normalizeMessageContent`): an
/// `@silent` prefix becomes `SUPPRESS_NOTIFICATIONS` (for the forward too), blank text is no
/// comment. Emoticon conversion is the composer's (Text chat 11) and not applied here.
fn normalize_comment(comment: &str) -> (String, u64) {
    let silent = comment
        .trim_start()
        .strip_prefix("@silent")
        .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));
    match silent {
        Some(rest) => (rest.trim().to_owned(), SUPPRESS_NOTIFICATIONS),
        None => (comment.trim().to_owned(), 0),
    }
}

/// Sends the forward held behind the token warning, if one is and its message still has the
/// text the user was asked about.
fn forward_accepted(
    confirm: &mut Option<Confirm>,
    forwards: &mut Forwards,
    (ctx, listed): Known<'_, '_>,
    effects: &mut Effects<'_>,
) {
    let held = confirm.as_ref().and_then(Confirm::held).cloned();
    let Some(Held::Forward { request, content }) = held else {
        return;
    };
    *confirm = None;
    let unchanged = known::find(ctx.messages, listed, request.channel_id, request.message_id)
        .is_some_and(|(_, message)| {
            auth_tokens::forwarded_content(message, request.media_only()) == content
        });
    if unchanged {
        forward(confirm, forwards, request, true, (ctx, listed), effects);
    }
}

/// One send per destination with `message_reference.type = 1`, then the comment in each
/// destination once its forward exists (`MessageCommands.forward`). A token in the forwarded
/// text or the comment asks first, unless `token_accepted`.
pub(super) fn forward(
    confirm: &mut Option<Confirm>,
    forwards: &mut Forwards,
    request: ForwardRequest,
    token_accepted: bool,
    (ctx, listed): Known<'_, '_>,
    effects: &mut Effects<'_>,
) {
    let (channel_id, message_id) = (request.channel_id, request.message_id);
    let mut unique: Vec<Snowflake> = Vec::with_capacity(request.destinations.len());
    for destination in &request.destinations {
        if !unique.contains(destination) {
            unique.push(*destination);
        }
    }
    if unique.is_empty() || unique.len() > MAX_FORWARD_DESTINATIONS {
        tracing::debug!(
            count = unique.len(),
            "not forwarding to this many destinations"
        );
        return;
    }
    let Some((channel, message, rights)) = sent(ctx, listed, channel_id, message_id) else {
        return;
    };
    if !rights.forwardable || !rights.can_forward {
        tracing::debug!(%channel_id, %message_id, "not forwarding this message");
        return;
    }
    let (comment, flags) = normalize_comment(&request.comment);
    if !token_accepted {
        let content = auth_tokens::forwarded_content(message, request.media_only());
        let text = format!("{content}\n{comment}");
        let held = || Held::Forward {
            request: request.clone(),
            content: content.to_owned(),
        };
        if let Some(warning) = auth_tokens::warning(ctx.channels, &unique, &text, held) {
            *confirm = Some(warning);
            return;
        }
    }
    let reference = MessageReferenceRequest {
        message_id,
        channel_id,
        guild_id: channel.guild_id,
        r#type: 1,
        attachment_ids: request.attachment_ids,
        embed_indices: request.embed_indices,
    };
    // Grows with the newest id the store knows, so nonces do not repeat across runs either.
    let base = ctx
        .channels
        .by_id
        .values()
        .filter_map(|channel| channel.last_message_id)
        .fold(message_id.0, |newest, id| newest.max(id.0));
    for destination in unique {
        if !ctx.channels.by_id.contains_key(&destination) {
            tracing::debug!(%destination, "not forwarding to an unknown channel");
            continue;
        }
        let nonce = forwards.next_nonce(base);
        let id = effects.api(ApiRequest::SendRichMessage {
            channel_id: destination,
            request: Box::new(SendMessageRequest {
                nonce: nonce.clone(),
                message_reference: Some(reference.clone()),
                flags: Some(flags),
                ..SendMessageRequest::default()
            }),
        });
        if !comment.is_empty() {
            forwards.requests.insert(id, nonce.clone());
            forwards.pending.insert(
                nonce,
                PendingForward {
                    channel_id: destination,
                    comment: SendMessageRequest {
                        content: comment.clone(),
                        flags: Some(flags),
                        ..SendMessageRequest::default()
                    },
                },
            );
        }
    }
}

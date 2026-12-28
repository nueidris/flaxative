//! Messages (`fork:packages/schema/src/domains/message`).

use serde::{Deserialize, Serialize};

use super::{
    Attachment, AttachmentPayload, Embed, Poll, PollCreate, Reaction, StickerItem, UserPartial,
    is_false, null_to_default, present,
};
use crate::lenient::{lenient_default, lenient_option, lenient_vec};
use crate::{ChannelType, MessageType, Snowflake, Timestamp};

bitflags::bitflags! {
    /// Message flags (`MessageFlags` in the fork's `ChannelConstants.ts:116-132`, plus the
    /// server-set `HAS_THREAD` of `ThreadConstants.ts:39`).
    ///
    /// [`Message::flags`] holds the raw `u64`; compare with [`MessageFlags::bits`]. A client may
    /// send only `SUPPRESS_EMBEDS | SUPPRESS_NOTIFICATIONS | VOICE_MESSAGE`.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct MessageFlags: u64 {
        const CROSSPOSTED = 1 << 0;
        const IS_CROSSPOST = 1 << 1;
        const SUPPRESS_EMBEDS = 1 << 2;
        const SOURCE_MESSAGE_DELETED = 1 << 3;
        const HAS_THREAD = 1 << 5;
        const SUPPRESS_NOTIFICATIONS = 1 << 12;
        const VOICE_MESSAGE = 1 << 13;

        // Keep bits this client does not model instead of truncating them.
        const _ = !0;
    }
}

/// A message (`MessageResponseSchema`). The `users` list is not modelled yet.
///
/// The content lists (`attachments`, `embeds`, `reactions`, `sticker_items`,
/// `message_snapshots`, `mention_channels`) and `thread` are lenient: an entry that does not
/// parse is dropped with a warning, the message is kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: Snowflake,
    pub channel_id: Snowflake,
    pub author: UserPartial,
    /// The webhook that authored this message, when it is a webhook message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webhook_id: Option<Snowflake>,
    #[serde(rename = "type")]
    pub r#type: MessageType,
    /// Message flags bitfield.
    #[serde(default, deserialize_with = "null_to_default")]
    pub flags: u64,
    #[serde(default, deserialize_with = "null_to_default")]
    pub content: String,
    pub timestamp: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_timestamp: Option<Timestamp>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub pinned: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub mention_everyone: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub tts: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub mentions: Vec<UserPartial>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub mention_roles: Vec<Snowflake>,
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub attachments: Vec<Attachment>,
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub embeds: Vec<Embed>,
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub reactions: Vec<Reaction>,
    /// The wire key is `stickers`.
    #[serde(
        rename = "stickers",
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub sticker_items: Vec<StickerItem>,
    /// What a forward carries (`message_reference.type == 1`): one snapshot of the original.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub message_snapshots: Vec<MessageSnapshot>,
    /// The thread started from this message (`flags` has `HAS_THREAD`), when the viewer can see
    /// threads.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub thread: Option<MessageThread>,
    /// Channels mentioned in the content that `@everyone` can see.
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub mention_channels: Vec<MentionChannel>,
    /// Lenient: a reference that does not parse reads as none.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub message_reference: Option<MessageReference>,
    /// The reply target. `None`: the key is absent, this message has no default reference.
    /// `Some(None)`: the key is `null`, the target is gone. `Some(Some(_))`: the target.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub referenced_message: Option<Option<Box<Message>>>,
    /// Echo of the client-chosen value sent with the message, for deduplication.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nonce: Option<String>,
    /// The call a `CALL` (3) message stands for. Lenient: one that does not parse reads as
    /// none.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub call: Option<MessageCall>,
    /// Lenient: a poll that does not parse reads as none.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub poll: Option<Box<Poll>>,
}

/// `call` of a `CALL` message (`MessageCallResponse`, the fork's
/// `MessageResponseSchemas.ts:115-118`): who was in the call, and when it ended.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageCall {
    /// The users who took part. Lenient: an id that does not parse is dropped.
    #[serde(default, deserialize_with = "lenient_vec")]
    pub participants: Vec<Snowflake>,
    /// When the call ended; `None` while it goes on.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub ended_timestamp: Option<Timestamp>,
}

/// A forwarded message as the forward carries it (`MessageSnapshotResponse`). Its mentions are
/// not modelled yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MessageSnapshot {
    #[serde(default, deserialize_with = "null_to_default")]
    pub content: String,
    pub timestamp: Timestamp,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub edited_timestamp: Option<Timestamp>,
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub attachments: Vec<Attachment>,
    #[serde(
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub embeds: Vec<Embed>,
    /// The wire key is `stickers`.
    #[serde(
        rename = "stickers",
        default,
        deserialize_with = "lenient_vec",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub sticker_items: Vec<StickerItem>,
    #[serde(rename = "type")]
    pub r#type: MessageType,
    /// [`MessageFlags`] bits of the original.
    #[serde(default, deserialize_with = "null_to_default")]
    pub flags: u64,
}

/// The thread started from a message, as the message carries it (`ThreadChannelResponse`,
/// built by the fork's `ThreadMappers.ts:58-92`), with the viewer's own membership.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MessageThread {
    /// The thread's channel id; equal to the starter message's id.
    pub id: Snowflake,
    #[serde(rename = "type")]
    pub r#type: ChannelType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_message_id: Option<Snowflake>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub last_pin_timestamp: Option<Timestamp>,
    /// Slowmode, seconds.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub rate_limit_per_user: Option<u32>,
    /// Channel flags.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub flags: Option<u32>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub thread_metadata: Option<MessageThreadMetadata>,
    /// Messages in the thread, without the starter and deleted ones.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub message_count: Option<u32>,
    /// Messages ever sent in the thread.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub total_message_sent: Option<u32>,
    /// Approximate, capped at 50.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub member_count: Option<u32>,
    /// The viewer's membership, when the viewer is in the thread.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub member: Option<super::ThreadMember>,
}

/// `thread_metadata` of a [`MessageThread`] (`ThreadMetadataResponse`, the fork's
/// `ThreadSchemas.ts:20-29`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageThreadMetadata {
    #[serde(default, deserialize_with = "null_to_default")]
    pub archived: bool,
    /// Minutes: 60, 1440, 4320 or 10080.
    #[serde(default, deserialize_with = "null_to_default")]
    pub auto_archive_duration: u32,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub archive_timestamp: Option<Timestamp>,
    #[serde(default, deserialize_with = "null_to_default")]
    pub locked: bool,
    /// Private threads only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invitable: Option<bool>,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub create_timestamp: Option<Timestamp>,
}

/// A channel mentioned in a message (`MessageChannelMentionResponse`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentionChannel {
    pub id: Snowflake,
    #[serde(default, deserialize_with = "null_to_default")]
    pub name: String,
    #[serde(rename = "type")]
    pub r#type: ChannelType,
}

/// What a reply or forward points at (`MessageReferenceResponse`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MessageReference {
    pub channel_id: Snowflake,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    /// 0 = default (reply), 1 = forward.
    #[serde(rename = "type", default, deserialize_with = "null_to_default")]
    pub r#type: u8,
}

/// Body of `POST /users/@me/preload-messages` (`PreloadMessagesRequest`,
/// `fork:packages/schema/src/domains/user/UserRequestSchemas.ts:622-624`): at most
/// [`PreloadMessagesRequest::MAX_CHANNELS`] channel ids. The original sends it with its DM
/// list's channels (`fluxer_app/src/features/user/commands/UserCommands.ts:375-381`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreloadMessagesRequest {
    pub channels: Vec<Snowflake>,
}

impl PreloadMessagesRequest {
    /// The most channels one request may name (`.max(100)`; the server refuses more with
    /// `CANNOT_PRELOAD_MORE_THAN_100_CHANNELS`, `fork:fluxer_api/src/api/user/services/
    /// UserChannelService.ts:263-265`).
    pub const MAX_CHANNELS: usize = 100;
}

/// Answer of `POST /users/@me/preload-messages` (`PreloadMessagesResponse`,
/// `UserResponseSchemas.ts:737-739`): the newest message of each channel asked for, keyed by
/// channel id. The fork answers only for the DMs and group DMs the user is in
/// (`UserChannelService.ts:257-290`): another channel is left out, one that fails or has no
/// message is `null`.
///
/// Lenient: an entry whose key is not a snowflake or whose message does not parse costs
/// that entry (with a warning); anything but an object reads as empty.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct PreloadedMessages(pub std::collections::BTreeMap<Snowflake, Option<Message>>);

impl<'de> Deserialize<'de> for PreloadedMessages {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let serde_json::Value::Object(entries) = serde_json::Value::deserialize(deserializer)?
        else {
            tracing::warn!("expected the preloaded messages as an object; reading them as empty");
            return Ok(Self::default());
        };
        let mut messages = std::collections::BTreeMap::new();
        for (key, value) in entries {
            let Ok(channel) = key.parse::<Snowflake>() else {
                tracing::warn!("skipping a preloaded message under a key that is not an id");
                continue;
            };
            let message = match value {
                serde_json::Value::Null => None,
                value => match serde_json::from_value::<Message>(value) {
                    Ok(message) => Some(message),
                    Err(error) => {
                        tracing::warn!(%error, "skipping a malformed preloaded message");
                        continue;
                    }
                },
            };
            messages.insert(channel, message);
        }
        Ok(Self(messages))
    }
}

/// Query of `GET /channels/{id}/messages`. The server accepts `limit` 1–100 and at most one
/// cursor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MessagesQuery {
    pub limit: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub around: Option<Snowflake>,
}

/// Body of `POST /channels/{id}/messages` (`MessageRequestSchema`, built as the original's
/// `buildMessageCreateRequest`, `fork:fluxer_app/src/features/messaging/utils/
/// MessageRequestUtils.ts:130-162`).
///
/// Every field but `nonce` is left off the wire while it holds its default, so a plain send
/// is `{"content", "nonce"}` exactly as before, and a send without text (attachments, a
/// sticker, a forward) has no `content`, as the original's. With files the same body travels as
/// the `payload_json` part of a multipart request.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SendMessageRequest {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content: String,
    /// Client-chosen value (1–32 characters) echoed in the created message.
    pub nonce: String,
    /// A reply (`type` 0) or a forward (`type` 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_reference: Option<MessageReferenceRequest>,
    /// The original sends `{replied_user}` with every reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_mentions: Option<AllowedMentions>,
    /// [`MessageFlags`] bits; a client may send only `SUPPRESS_EMBEDS`,
    /// `SUPPRESS_NOTIFICATIONS` and `VOICE_MESSAGE`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<u64>,
    /// One entry per file: `id` is the index of the multipart `files[n]` part, or of the
    /// presigned upload.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<AttachmentPayload>,
    /// At most 3.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sticker_ids: Vec<Snowflake>,
    /// Sends a saved media item ("meme") instead of files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub favorite_meme_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub tts: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll: Option<PollCreate>,
}

/// `message_reference` of a send (`MessageReferenceRequest`,
/// `fork:packages/schema/src/domains/message/SharedMessageSchemas.ts:25-52`). The original
/// sends `{channel_id, message_id, type: 0}` for a reply (`MessageSubmitUtils.ts:67-72`) and adds
/// `guild_id` for a forward (`MessageCommands.tsx:1074-1087`). Forwarding one item of the
/// media viewer names it in `attachment_ids` or `embed_indices` (`MediaViewerModal.tsx:462-493`);
/// both are left out when empty, so a reply or a whole-message forward is unchanged.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageReferenceRequest {
    pub message_id: Snowflake,
    pub channel_id: Snowflake,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    /// 0 = reply, 1 = forward.
    #[serde(rename = "type", default, deserialize_with = "null_to_default")]
    pub r#type: u8,
    /// Forward only these attachments (at most 10).
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub attachment_ids: Vec<Snowflake>,
    /// Forward only these embeds, by index (at most 10).
    #[serde(
        default,
        deserialize_with = "null_to_default",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub embed_indices: Vec<u32>,
}

/// `allowed_mentions` of a send or edit (`AllowedMentionsRequest`).
///
/// The server tells an absent `parse` from an empty one (absent: parse every kind unless
/// `users` or `roles` is given, `MessageMentionService.ts:219-227`), so empty lists are left off
/// the wire; the original only ever sends `{replied_user}`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowedMentions {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parse: Vec<MentionParse>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub users: Vec<Snowflake>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<Snowflake>,
    /// Whether a reply pings the author of the message it replies to.
    #[serde(default)]
    pub replied_user: bool,
}

/// A kind of mention in [`AllowedMentions::parse`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MentionParse {
    Users,
    Roles,
    Everyone,
}

/// Body of `PATCH /channels/{id}/messages/{id}` (`MessageUpdateRequestSchema`, built as the
/// original's `buildMessageEditRequest`, `MessageRequestUtils.ts:164-180`): only what changes
/// is sent. Non-authors may change only `flags` (suppress embeds) and `attachments`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EditMessageRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<u64>,
    /// The attachments to keep (by snowflake) or add; `Some(vec![])` removes them all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<AttachmentPayload>>,
    /// Sent only when set, as the original does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_mentions: Option<AllowedMentions>,
}

/// A page of `GET /channels/{c}/messages/{m}/reactions/{emoji}/users`
/// (`ReactionUsersPageResponse`, `MessageResponseSchemas.ts:200-204`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReactionUsersPage {
    /// Entries that do not parse are dropped.
    #[serde(deserialize_with = "lenient_vec")]
    pub items: Vec<UserPartial>,
    pub has_more: bool,
    /// The `after` cursor of the next page; `null` on the last one.
    #[serde(default)]
    pub next_after: Option<Snowflake>,
}

/// The 200 answer of `POST /channels/{id}/typing` under slowmode: how long until the user may
/// send a message, or create a thread, in that channel, in milliseconds. A 204 (no slowmode)
/// is the default, both zero. A value that does not parse reads as zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypingCooldowns {
    #[serde(default, deserialize_with = "lenient_default")]
    pub message_send_cooldown_ms: u64,
    #[serde(default, deserialize_with = "lenient_default")]
    pub thread_create_cooldown_ms: u64,
}

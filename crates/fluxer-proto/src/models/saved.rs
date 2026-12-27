//! Bookmarks ("saved messages") and recent mentions
//! (`fork:packages/schema/src/domains/user/{UserRequestSchemas.ts:628-662,
//! UserResponseSchemas.ts:591-614}`).

use serde::{Deserialize, Serialize};

use super::Message;
use crate::Snowflake;
use crate::lenient::lenient_option;

/// One bookmark (`SavedMessageEntryResponse`), from `GET /users/@me/saved-messages` or a
/// `SAVED_MESSAGE_CREATE` (whose `d` is the message itself; see
/// [`SavedMessage::from_message`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedMessage {
    /// The entry's id: the saved message's id (`UserContentRequestService.ts:166-174`).
    pub id: Snowflake,
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub status: SavedMessageStatus,
    /// `None` when the user can no longer see the message. A message that does not parse
    /// reads as `None` too.
    #[serde(deserialize_with = "lenient_option")]
    pub message: Option<Message>,
}

impl SavedMessage {
    /// The entry the server lists for a message the user just saved: what a
    /// `SAVED_MESSAGE_CREATE` carries (`UserContentService.ts:114-123,919-943`).
    #[must_use]
    pub fn from_message(message: Message) -> Self {
        Self {
            id: message.id,
            channel_id: message.channel_id,
            message_id: message.id,
            status: SavedMessageStatus::Available,
            message: Some(message),
        }
    }
}

/// Whether a bookmarked message can still be shown (`SavedMessageStatusSchema`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedMessageStatus {
    Available,
    /// The user lost access to the channel; `message` is `None`.
    MissingPermissions,
    /// A status this client does not know.
    #[serde(other)]
    Unknown,
}

/// What `GET /channels/{id}/messages/{mid}?with_saved=true` says about the user's bookmark;
/// the rest of the message is not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedState {
    pub id: Snowflake,
    /// `None` when the server could not read it, or is too old to know `with_saved`.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub saved: Option<bool>,
}

/// Body of `POST /users/@me/saved-messages` (`SaveMessageRequest`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveMessageRequest {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
}

/// Query of `GET /users/@me/mentions` (`UserMentionsQueryRequest`); the answer is a list of
/// messages. The three filters default to `true` on the server and are sent only when set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MentionsQuery {
    /// 1–100.
    pub limit: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Snowflake>,
    /// Include role mentions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roles: Option<bool>,
    /// Include `@everyone` / `@here`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub everyone: Option<bool>,
    /// Include guild messages (not only DMs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guilds: Option<bool>,
}

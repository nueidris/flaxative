//! Payloads of the text chat dispatches that are more than a few ids: reactions
//! (`fork:fluxer_api/src/api/channel/services/interaction/MessageReactionService.ts:431-500`,
//! decorated by `fork:fluxer_gateway/src/guild/guild_dispatch*.erl` and batched by
//! `fork:fluxer_gateway/src/session/session_dispatch_voice.erl`).
//!
//! The client identifies with `DEBOUNCE_MESSAGE_REACTIONS` ([`super::IDENTIFY_FLAGS`]), so the
//! gateway holds reaction adds for 650 ms and sends each message's batch as one
//! `MESSAGE_REACTION_ADD_MANY` ([`ReactionAddMany`]), or as a plain `MESSAGE_REACTION_ADD` when
//! the batch has one entry. A remove that arrives while its add is still buffered cancels the
//! add: neither is sent. Poll votes are held under the same flag and come as
//! `MESSAGE_POLL_VOTE_ADD_MANY` and `MESSAGE_POLL_VOTE_REMOVE_MANY` ([`PollVotesEvent`]).

use serde::{Deserialize, Deserializer, Serialize};

use crate::lenient::{lenient_option, lenient_vec};
use crate::models::{GuildMember, Message, ReactionEmoji, SavedMessage};
use crate::snowflake::Snowflake;

/// `d` of `MESSAGE_REACTION_ADD` and `MESSAGE_REACTION_REMOVE`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReactionEvent {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    /// Guild channels only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    /// Who reacted or removed their reaction.
    pub user_id: Snowflake,
    pub emoji: ReactionEmoji,
    /// The session that made the change, in DMs only (the guild process strips it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The reactor as a guild member (with `user`), in guilds. A member that does not parse
    /// reads as `None`.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub member: Option<Box<GuildMember>>,
}

/// `d` of `MESSAGE_REACTION_ADD_MANY`: the reactions added to one message during one buffer
/// window, oldest first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReactionAddMany {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    /// Entries that do not parse are dropped.
    #[serde(deserialize_with = "lenient_vec")]
    pub reactions: Vec<ReactionAddManyEntry>,
}

/// One reaction of a [`ReactionAddMany`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReactionAddManyEntry {
    pub user_id: Snowflake,
    pub emoji: ReactionEmoji,
    /// In guilds, when the guild knew the member.
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub member: Option<Box<GuildMember>>,
}

/// `d` of `MESSAGE_POLL_VOTE_ADD` and `MESSAGE_POLL_VOTE_REMOVE`
/// (`fluxer_docs/src/content/docs/gateway/events.md`, "Message poll vote add"): one vote.
///
/// What the poll keeps secret is left out: an anonymous poll names no `user_id`; one whose
/// counts are not always visible names no `answer_id` either, and only the total changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollVoteEvent {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    /// Guild channels only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    #[serde(flatten)]
    pub vote: PollVote,
}

/// `d` of `MESSAGE_POLL_VOTE_ADD_MANY` and `MESSAGE_POLL_VOTE_REMOVE_MANY`: the votes the
/// gateway held for one message, oldest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollVotesEvent {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    /// Entries that do not parse are dropped.
    #[serde(deserialize_with = "lenient_vec")]
    pub votes: Vec<PollVote>,
}

/// One vote, as far as the poll lets everyone see it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollVote {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_id: Option<u32>,
}

/// `d` of `MESSAGE_POLL_OWN_VOTES_UPDATE`: the user's own votes in a poll whose vote events do
/// not say who voted. Comes with those events in either order, and changes no count.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollOwnVotes {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guild_id: Option<Snowflake>,
    pub answer_ids: Vec<u32>,
}

/// Reads the `d` of `SAVED_MESSAGE_CREATE`, which is the saved message itself
/// (`UserContentService.ts:114-123`), as the list entry the server would return for it.
pub(super) fn saved_message_from_message<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Box<SavedMessage>, D::Error> {
    Message::deserialize(deserializer).map(|message| Box::new(SavedMessage::from_message(message)))
}

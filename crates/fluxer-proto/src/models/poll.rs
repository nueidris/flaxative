//! Polls (`fluxer_docs/src/content/docs/http-api/polls.mdx`): the `poll` of a message, the one
//! sent to create it, and the bodies of the poll routes.

use serde::{Deserialize, Serialize};

use super::{ReactionEmoji, UserPartial, is_false, null_to_default};
use crate::enums::PollResultsVisibility;
use crate::lenient::{lenient_default, lenient_opt_vec, lenient_option, lenient_vec};
use crate::timestamp::Timestamp;

/// The `poll` of a message. Answers that do not parse are dropped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Poll {
    pub question: PollQuestion,
    #[serde(default, deserialize_with = "lenient_vec")]
    pub answers: Vec<PollAnswer>,
    /// When voting ends; moved to the present when the author ends the poll early.
    pub expiry: Timestamp,
    #[serde(default, deserialize_with = "null_to_default")]
    pub allow_multiselect: bool,
    #[serde(default, deserialize_with = "null_to_default")]
    pub anonymous_voting: bool,
    /// Whether moderators see the votes of an anonymous poll.
    #[serde(default, deserialize_with = "null_to_default")]
    pub moderators_see_votes: bool,
    #[serde(default, deserialize_with = "lenient_default")]
    pub results_visibility: PollResultsVisibility,
    /// 1 is the only layout.
    #[serde(default, deserialize_with = "null_to_default")]
    pub layout_type: u8,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub results: Option<PollResults>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollQuestion {
    #[serde(default, deserialize_with = "null_to_default")]
    pub text: String,
}

/// One answer. `answer_id` identifies it in votes and counts; it is not its position.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollAnswer {
    pub answer_id: u32,
    pub poll_media: PollMedia,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollMedia {
    #[serde(default, deserialize_with = "null_to_default")]
    pub text: String,
    #[serde(
        default,
        deserialize_with = "lenient_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub emoji: Option<ReactionEmoji>,
}

/// The votes of a poll, as far as the viewer may see them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollResults {
    /// The counts are final. An ended poll's counts may still change until then.
    #[serde(default, deserialize_with = "null_to_default")]
    pub is_finalized: bool,
    /// Always visible, even while the counts are not.
    #[serde(default, deserialize_with = "null_to_default")]
    pub total_votes: u32,
    /// Answers without votes are left out. `None`: the counts are hidden from the viewer.
    #[serde(
        default,
        deserialize_with = "lenient_opt_vec",
        skip_serializing_if = "Option::is_none"
    )]
    pub answer_counts: Option<Vec<PollAnswerCount>>,
    /// The viewer's own votes, sent in place of [`PollAnswerCount::me_voted`] while the counts
    /// are hidden.
    #[serde(
        default,
        deserialize_with = "lenient_opt_vec",
        skip_serializing_if = "Option::is_none"
    )]
    pub me_answer_ids: Option<Vec<u32>>,
}

impl PollResults {
    /// The answers the viewer voted for; `None` when this object does not say. The payload of a
    /// `MESSAGE_CREATE` or `MESSAGE_UPDATE` is the same for everyone and never says.
    #[must_use]
    pub fn own_votes(&self) -> Option<Vec<u32>> {
        if let Some(ids) = &self.me_answer_ids {
            return Some(ids.clone());
        }
        let mut own = Vec::new();
        for entry in self.answer_counts.as_ref()? {
            if entry.me_voted? {
                own.push(entry.id);
            }
        }
        Some(own)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollAnswerCount {
    /// The [`PollAnswer::answer_id`].
    pub id: u32,
    #[serde(default, deserialize_with = "null_to_default")]
    pub count: u32,
    /// Absent from gateway events, whose payload is the same for everyone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub me_voted: Option<bool>,
}

/// `poll` of a [`SendMessageRequest`](super::SendMessageRequest).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollCreate {
    pub question: PollQuestion,
    /// 1 to [`PollCreate::MAX_ANSWERS`].
    pub answers: Vec<PollCreateAnswer>,
    /// Hours, 1 to [`PollCreate::MAX_DURATION_HOURS`].
    pub duration: u16,
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_multiselect: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub anonymous_voting: bool,
    /// Always written: the server's default depends on `anonymous_voting`.
    #[serde(default)]
    pub results_visibility: PollResultsVisibility,
}

impl PollCreate {
    pub const MAX_QUESTION_CHARS: usize = 300;
    pub const MAX_ANSWERS: usize = 10;
    pub const MAX_ANSWER_CHARS: usize = 55;
    pub const MAX_DURATION_HOURS: u16 = 768;
    pub const DEFAULT_DURATION_HOURS: u16 = 24;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollCreateAnswer {
    pub poll_media: PollMedia,
}

/// Body of `PUT /channels/{id}/polls/{message}/answers/@me`: replaces the user's votes, so an
/// empty list removes them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollVoteRequest {
    pub answer_ids: Vec<u32>,
}

/// Answer of `GET /channels/{id}/polls/{message}/answers/{answer}`: one page of the users who
/// voted for an answer, ordered by id.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PollVoters {
    #[serde(default, deserialize_with = "lenient_vec")]
    pub users: Vec<UserPartial>,
}

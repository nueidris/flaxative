//! The votes of the polls in loaded messages (`fluxer_docs/src/content/docs/http-api/polls.mdx`,
//! `gateway/events.md` "Poll votes"): what the server's answers and vote events do to them.
//!
//! The user's own votes are a set, so their events are idempotent. Other users' votes are only
//! known as counts, so [`VoteLog`] remembers which of them were already counted. What the user
//! is changing is laid over the record by [`chat::polls`](crate::chat::polls), never written
//! into it.

use std::collections::HashMap;

use fluxer_proto::gateway::PollVote;
use fluxer_proto::models::{Poll, PollAnswerCount, PollResults};
use fluxer_proto::{PollResultsVisibility, Snowflake};

/// The last vote event of each user and answer, per message: an event that says the same again
/// is a duplicate.
#[derive(Clone, Debug, Default)]
pub(super) struct VoteLog(HashMap<Snowflake, HashMap<(Snowflake, u32), bool>>);

impl VoteLog {
    /// Whether the event is news.
    fn note(&mut self, message_id: Snowflake, user: Snowflake, answer: u32, add: bool) -> bool {
        self.0
            .entry(message_id)
            .or_default()
            .insert((user, answer), add)
            != Some(add)
    }

    pub(super) fn forget(&mut self, message_id: Snowflake) {
        self.0.remove(&message_id);
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    /// One vote event of `message_id`. Without an `answer_id` the counts are hidden from the
    /// user and only the total moves.
    pub(super) fn apply(
        &mut self,
        poll: &mut Poll,
        message_id: Snowflake,
        me: Snowflake,
        vote: &PollVote,
        add: bool,
    ) {
        let results = poll.results.get_or_insert_default();
        let Some(answer) = vote.answer_id else {
            shift(&mut results.total_votes, add);
            return;
        };
        match vote.user_id {
            Some(user) if user == me => own_vote(results, answer, add),
            Some(user) if !self.note(message_id, user, answer, add) => {}
            _ => count(results, answer, add),
        }
    }
}

/// Takes in the server's newer version of a poll. Its events are the same for everyone, so they
/// may leave out the user's own votes and the counts; what is held of those stays right. A poll
/// that ended never opens again (`MessagePollVotes.ts`).
pub(super) fn merge(held: &mut Poll, new: &Poll) {
    let mut merged = new.clone();
    merged.expiry = held.expiry.min(new.expiry);
    merged.results = match (held.results.take(), merged.results.take()) {
        (Some(old), Some(mut new)) => {
            if let Some(own) = new.own_votes().or_else(|| old.own_votes()) {
                new.me_answer_ids = Some(own);
            }
            new.answer_counts = new.answer_counts.or(old.answer_counts);
            new.is_finalized |= old.is_finalized;
            Some(new)
        }
        (old, new) => new.or(old),
    };
    *held = merged;
}

/// The answers the user votes for now, as the server says without touching the counts.
pub(super) fn set_own(poll: &mut Poll, answers: &[u32]) {
    poll.results.get_or_insert_default().me_answer_ids = Some(answers.to_vec());
}

/// The server took the user's vote. Where votes are attributed its events repeat the change,
/// which then finds it done; elsewhere they carry no user, so the counts wait for them.
pub(super) fn voted(poll: &mut Poll, answers: &[u32]) {
    if !attributed(poll) {
        set_own(poll, answers);
        return;
    }
    let results = poll.results.get_or_insert_default();
    let before = results.own_votes().unwrap_or_default();
    for answer in before.iter().filter(|answer| !answers.contains(answer)) {
        own_vote(results, *answer, false);
    }
    for answer in answers {
        own_vote(results, *answer, true);
    }
}

/// Whether vote events say who voted for what.
#[must_use]
pub(crate) fn attributed(poll: &Poll) -> bool {
    !poll.anonymous_voting && poll.results_visibility == PollResultsVisibility::Always
}

fn own_vote(results: &mut PollResults, answer: u32, add: bool) {
    let mut own = results.own_votes().unwrap_or_default();
    let had = own.contains(&answer);
    if add == had {
        return;
    }
    if add {
        own.push(answer);
    } else {
        own.retain(|id| *id != answer);
    }
    results.me_answer_ids = Some(own);
    count(results, answer, add);
}

fn count(results: &mut PollResults, answer: u32, add: bool) {
    // Counts that were hidden while there were votes stay unknown.
    if results.total_votes == 0 {
        results.answer_counts.get_or_insert_default();
    }
    shift(&mut results.total_votes, add);
    let Some(counts) = &mut results.answer_counts else {
        return;
    };
    match counts.iter_mut().find(|entry| entry.id == answer) {
        Some(entry) => shift(&mut entry.count, add),
        None if add => counts.push(PollAnswerCount {
            id: answer,
            count: 1,
            // The user's own votes go to `me_answer_ids`, which counts before this.
            me_voted: Some(false),
        }),
        None => {}
    }
    counts.retain(|entry| entry.count > 0);
}

fn shift(count: &mut u32, add: bool) {
    *count = if add {
        count.saturating_add(1)
    } else {
        count.saturating_sub(1)
    };
}

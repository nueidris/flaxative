//! Whether single messages are bookmarked, apart from the inbox's bookmark list, which holds
//! only the pages loaded so far (`SavedMessageState.ts`, `SavedMessageCommands.tsx`).
//!
//! What is known of a message is asked for again after [`STALE_AFTER`] or a resumed session.
//! Every fact carries a sequence number, so that an answer to an older request does not undo
//! what a later event said.

use std::collections::HashMap;
use std::time::Duration;

use fluxer_proto::Snowflake;

use crate::ids::EffectId;

/// How long a known state is taken as it is (`STALE_AFTER_MS`).
const STALE_AFTER: Duration = Duration::from_mins(10);
/// How long a message is left alone, at least, after its state could not be read.
const RETRY_AFTER: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct SavedStates {
    known: HashMap<Snowflake, Known>,
    /// Reads on their way, by message.
    reads: HashMap<Snowflake, Read>,
    /// When a message whose read failed may be asked for again.
    retry_at: HashMap<Snowflake, Duration>,
    /// Bookmarks being added or removed, by message.
    writes: HashMap<Snowflake, Write>,
    seq: u64,
    /// When the session was last resumed: events before it may have been missed.
    resumed_at: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Known {
    /// `None`: the server answered without saying.
    saved: Option<bool>,
    as_of: u64,
    /// On the store's monotonic clock.
    at: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Read {
    effect: EffectId,
    as_of: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Write {
    effect: EffectId,
    saved: bool,
    as_of: u64,
}

impl SavedStates {
    /// The next sequence number.
    pub(super) fn tick(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    /// The state to show: the one being written, else the known one.
    pub(super) fn shown(&self, message_id: Snowflake) -> Option<bool> {
        match self.writes.get(&message_id) {
            Some(write) => Some(write.saved),
            None => self.known.get(&message_id)?.saved,
        }
    }

    pub(super) fn is_writing(&self, message_id: Snowflake) -> bool {
        self.writes.contains_key(&message_id)
    }

    /// Whether the server should be asked: nothing is known, or it is stale, no request for
    /// this message is on its way, and none failed just now.
    pub(super) fn needs_refresh(&self, message_id: Snowflake, now: Duration) -> bool {
        if self.is_writing(message_id)
            || self.reads.contains_key(&message_id)
            || self.retry_at.get(&message_id).is_some_and(|at| now < *at)
        {
            return false;
        }
        self.known.get(&message_id).is_none_or(|known| {
            known.as_of < self.resumed_at || now.saturating_sub(known.at) > STALE_AFTER
        })
    }

    /// Takes in what was true at `as_of`. Returns whether nothing newer was known.
    pub(super) fn learn(
        &mut self,
        message_id: Snowflake,
        saved: bool,
        as_of: u64,
        now: Duration,
    ) -> bool {
        if self.changed_since(message_id, as_of).is_some() {
            return false;
        }
        self.known.insert(
            message_id,
            Known {
                saved: Some(saved),
                as_of,
                at: now,
            },
        );
        true
    }

    /// The known state, when it is newer than `as_of`.
    pub(super) fn changed_since(&self, message_id: Snowflake, as_of: u64) -> Option<bool> {
        self.known
            .get(&message_id)
            .filter(|known| known.as_of > as_of)?
            .saved
    }

    pub(super) fn begin_read(&mut self, message_id: Snowflake, effect: EffectId) {
        let as_of = self.tick();
        self.retry_at.remove(&message_id);
        self.reads.insert(message_id, Read { effect, as_of });
    }

    /// The message whose state the request `effect` reads.
    pub(super) fn reading(&self, effect: EffectId) -> Option<Snowflake> {
        self.reads
            .iter()
            .find_map(|(id, read)| (read.effect == effect).then_some(*id))
    }

    /// The read failed without telling anything: what is known stands, and the message is
    /// asked for again after `wait` at the earliest.
    pub(super) fn put_off_read(&mut self, message_id: Snowflake, wait: Duration, now: Duration) {
        self.reads.remove(&message_id);
        self.retry_at
            .insert(message_id, now.saturating_add(wait.max(RETRY_AFTER)));
    }

    /// The answer to a read. Returns whether it was waited for and nothing newer was known.
    /// An answer without a state keeps the known one and counts as fresh, so that a server
    /// that does not send it is not asked each time.
    pub(super) fn finish_read(
        &mut self,
        message_id: Snowflake,
        effect: EffectId,
        saved: Option<bool>,
        now: Duration,
    ) -> bool {
        let Some(read) = self
            .reads
            .get(&message_id)
            .copied()
            .filter(|read| read.effect == effect)
        else {
            tracing::debug!(%message_id, "dropping a bookmark state nobody is waiting for");
            return false;
        };
        self.reads.remove(&message_id);
        if let Some(saved) = saved {
            return self.learn(message_id, saved, read.as_of, now);
        }
        let known = self.known.entry(message_id).or_insert(Known {
            saved: None,
            as_of: read.as_of,
            at: now,
        });
        if known.as_of > read.as_of {
            return false;
        }
        known.as_of = read.as_of;
        known.at = now;
        true
    }

    pub(super) fn begin_write(&mut self, message_id: Snowflake, effect: EffectId, saved: bool) {
        let as_of = self.tick();
        self.writes.insert(
            message_id,
            Write {
                effect,
                saved,
                as_of,
            },
        );
    }

    /// A bookmark was added or removed on the server. Returns whether that still stands: an
    /// event since the request began may have changed it again.
    pub(super) fn finish_write(
        &mut self,
        message_id: Snowflake,
        saved: bool,
        now: Duration,
    ) -> bool {
        let began = self.writes.remove(&message_id).map(|write| write.as_of);
        let as_of = self.tick();
        if began.is_some_and(|began| self.changed_since(message_id, began) == Some(!saved)) {
            return false;
        }
        self.learn(message_id, saved, as_of, now)
    }

    /// A write failed: the known state shows again. Returns what it would have set.
    pub(super) fn fail_write(&mut self, effect: EffectId) -> Option<bool> {
        let message_id = self
            .writes
            .iter()
            .find_map(|(id, write)| (write.effect == effect).then_some(*id))?;
        self.writes.remove(&message_id).map(|write| write.saved)
    }

    /// The session was resumed: what was known before it is stale.
    pub(super) fn resumed(&mut self) {
        self.resumed_at = self.tick();
        self.retry_at.clear();
    }

    /// A new session: only the writes on their way stand.
    pub(super) fn reset(&mut self) {
        self.known.clear();
        self.reads.clear();
        self.retry_at.clear();
    }
}

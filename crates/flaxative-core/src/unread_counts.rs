//! How many messages are unread in a community channel, and in a community (unread counts
//! spec §7). The number comes from the fork's server: in the read states of READY
//! (`unread_count`, `unread_through`) and from `POST /read-states/unread-counts`
//! ([`ApiRequest::UnreadCounts`](crate::ApiRequest::UnreadCounts)); the store keeps it
//! current from the gateway's message and acknowledgement events.
//!
//! Everything here is off unless the account's last live READY listed `unread_counts`
//! ([`Session::unread_counts`](crate::Session::unread_counts)): then no count is kept and
//! [`unread_count`] knows none, so the rail draws today's pill. The store is **kept** on that
//! flag, which survives a disconnect, so the numbers do not flicker while the gateway
//! reconnects; a request is **sent** only while [`App::unread_counts_supported`] holds (the
//! gateway live on the connection that granted it).
//!
//! # The store (spec §7.1–§7.3)
//!
//! An entry is a count *for a read marker*: the messages of the channel newer than its
//! `marker` and not newer than its `through` (the horizon), capped at [`UNREAD_COUNT_CAP`]
//! (100 means "100 or more"). Every create and delete the gateway reports is applied to the
//! entry by the entry's own marker, so an entry stays true for `(marker, through]` whatever
//! the read marker does meanwhile. [`unread_count`] trusts it only while the channel's read
//! marker is `marker` and its `last_message_id` is not newer than `through`; anything else is
//! [`ChannelUnread::Unknown`]. So reading a channel, an acknowledgement from another device
//! and a "Mark as unread" need no bookkeeping of their own: the marker moves and the old
//! count stops applying (entries of an old marker are dropped on those events, to keep the
//! table small).
//!
//! - READY: the rows with `unread_count` become the entries; the previous ones are dropped.
//! - A live `MESSAGE_CREATE` from someone else in a community channel: a channel that was
//!   [`Read`](ChannelUnread::Read) gets a count of 1; a [`Known`](ChannelUnread::Known) one
//!   adds one (up to the cap) when the message is past the horizon, and nothing when the
//!   count holds it already; an [`Unknown`](ChannelUnread::Unknown) one stays unknown (the
//!   message is remembered for the request under way, below). The user's own message moves
//!   the read marker (`read_state`), so the channel is read.
//! - `MESSAGE_DELETE`, `MESSAGE_DELETE_BULK`: each id inside `(marker, through]` takes one;
//!   a count at the cap is no longer exact and is dropped.
//! - `READ_STATE_UPDATE`: the row's count if it carries one, else the entry is dropped.
//! - `CHANNEL_DELETE` and leaving a community: the entries of channels the store no longer
//!   knows are dropped. "Mark as unread" here drops the channel's entry.
//! - `PASSIVE_UPDATES` raise a channel's `last_message_id` past the horizon
//!   (`read_state::apply_passive`), so the channel is unknown until it is asked for again.
//!
//! # The request under way
//!
//! One [`ApiRequest::UnreadCounts`](crate::ApiRequest::UnreadCounts) at a time
//! (`UnreadCounts::start_request`, the planner's). While it is under way, the ids of the
//! live messages from others in its channels are remembered, and a delete or a
//! `PASSIVE_UPDATES` in one of them spoils that channel's answer. The answer ([`ApiResult::UnreadCounts`]) is merged per
//! channel by the marker rule: only a channel that was asked, whose answer was not spoiled,
//! and whose answer's `last_message_id` is the channel's read marker now. Its count is the
//! answer plus the remembered messages newer than the answer's horizon, capped. A failure
//! ([`CoreEvent::EffectFailed`]) ends the request.
//!
//! # The planner (spec §7.4)
//!
//! After every reducer of an event that can change what is unknown ([`plan`]; READY, message
//! and acknowledgement events, `PASSIVE_UPDATES`, a channel, role or notification-settings
//! change, a user action, the route's answer or failure, its own timers), and only while
//! [`App::unread_counts_supported`]:
//!
//! 1. The wanted set: the channels of [`channel_tree`] that are [`unread`] (so viewable and
//!    not muted) and [`ChannelUnread::Unknown`]; not one the server left out of an answer
//!    (refused until the next READY or a channel, role or member change), not one whose
//!    "Mark as unread" is still on its way (the server must count from the new marker), not
//!    one a `PASSIVE_UPDATES` made unknown within [`PASSIVE_REFRESH`] of its last request,
//!    and not one whose answer could not be used [`UNUSABLE_ANSWERS`] times for the same
//!    marker.
//! 2. One request at a time, at most [`UnreadCountsRequest::MAX_CHANNELS`] channels, the
//!    selected community's first, then by newest activity; none before [`REQUEST_GAP`] has
//!    passed since the previous one started (an [`Effects::schedule`] timer: the core has
//!    no clock, and a timer that is not the one waited for is ignored).
//! 3. A failure is tried again after each wait of [`RETRY_AFTER`] in turn, then the
//!    planner stops until the next READY or until the wanted set gains a channel. A 429
//!    waits what the server said (at least the gap) and is not counted. A 404 or 405 (a
//!    server that advertises counts without the route) stops it until the next READY.
//!
//! [`guild_unread_count`] is the community's number (spec §7.5): the sum over exactly the
//! channels that make its pill, or `None` while one of them is unknown.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

use fluxer_proto::models::{UNREAD_COUNT_CAP, UnreadCountsRequest, UnreadCountsResponse};
use fluxer_proto::{ChannelType, GatewayEvent, Message, Snowflake};

use crate::CoreError;
use crate::app::App;
use crate::channels::Channels;
use crate::effect::{ApiRequest, Effects};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::{EffectId, TimerId};
use crate::read_state::{ReadStates, unread};
use crate::selectors::channel_tree;

/// The least time between the start of one request and the start of the next (spec §7.4).
pub const REQUEST_GAP: Duration = Duration::from_secs(2);
/// The waits before the first and the second retry of a failed request; after a third
/// failure the planner stops (spec §7.4).
pub const RETRY_AFTER: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(30)];
/// A channel that `PASSIVE_UPDATES` keeps making unknown is asked for at most this often
/// (spec §7.4).
pub const PASSIVE_REFRESH: Duration = Duration::from_secs(30);
/// How many answers in a row may be unusable for a channel's marker (the marker moved, a
/// message was deleted meanwhile, or the answer's horizon stops short of the channel's
/// newest message, as for a forum or media channel) before the planner leaves it unknown
/// until the marker moves, the next READY or a channel, role or member change: so a channel
/// whose marker the server never agrees on is not asked for every [`REQUEST_GAP`].
pub const UNUSABLE_ANSWERS: u8 = 3;

/// What is known of a channel's unread messages (unread counts spec §7.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelUnread {
    /// The channel is not unread ([`has_unread_messages`](crate::has_unread_messages) is
    /// false).
    Read,
    /// This many messages are unread, `1..=100` (100 means "100 or more"); 0 when the
    /// unread messages the count covered were deleted (the rail then shows the plain pill).
    Known(u32),
    /// Unread, and the count is not known for the channel's current read marker.
    Unknown,
}

/// The unread counts of one account (unread counts spec §7.1), owned by [`App`] next to the
/// read states.
#[derive(Clone, Debug, Default)]
pub struct UnreadCounts {
    by_channel: HashMap<Snowflake, Entry>,
    in_flight: Option<Flight>,
    planner: Planner,
    /// The planner sends nothing ([`App::pause_unread_count_planner`], for the store's tests).
    paused: bool,
}

/// What the planner remembers between events (spec §7.4).
#[derive(Clone, Debug, Default)]
struct Planner {
    /// An event since the last plan can change what is wanted.
    dirty: bool,
    /// No request before this timer fires: the gap after the last one, or a retry's wait.
    wait: Option<TimerId>,
    /// Failures in a row (a 429 is not one).
    failures: usize,
    /// A failure the store saw, for the planner to act on.
    failed: Option<Failure>,
    /// The third failure: the wanted set is remembered at the next plan.
    give_up: bool,
    /// Stopped after the retries, with the wanted set of then: it starts again when that
    /// set gains a channel.
    stopped: Option<HashSet<Snowflake>>,
    /// The route is missing (404 or 405): nothing more until the next READY.
    missing: bool,
    /// Channels the server left out of an answer: not viewable by its account.
    refused: HashSet<Snowflake>,
    /// Answers in a row that could not be used, per channel, with the marker they were for.
    unusable: HashMap<Snowflake, (Option<Snowflake>, u8)>,
    /// "Mark as unread" acknowledgements on their way: the channel is asked for after it.
    held: HashMap<Snowflake, EffectId>,
    /// Channels asked for within [`PASSIVE_REFRESH`], with the timer that ends it.
    recent: HashMap<Snowflake, TimerId>,
    /// Channels a `PASSIVE_UPDATES` made unknown while [`recent`](Self::recent).
    quiet: HashSet<Snowflake>,
}

impl Planner {
    /// One more answer for `channel` that could not be used at `marker`; the count starts
    /// again when the marker moved.
    fn unusable_answer(&mut self, channel: Snowflake, marker: Option<Snowflake>) {
        let tries = self.unusable.entry(channel).or_insert((marker, 0));
        if tries.0 != marker {
            *tries = (marker, 0);
        }
        tries.1 = tries.1.saturating_add(1);
    }
}

/// How a request failed, as the planner reads it.
#[derive(Clone, Copy, Debug)]
enum Failure {
    /// 429: wait what the server says.
    RateLimited(Duration),
    /// 404 or 405: the route is not there.
    Missing,
    /// Anything else: retried twice.
    Other,
}

impl Failure {
    fn of(error: &CoreError) -> Self {
        match error {
            CoreError::RateLimited { retry_after } => Self::RateLimited(*retry_after),
            CoreError::Http {
                status: 404 | 405, ..
            } => Self::Missing,
            _ => Self::Other,
        }
    }
}

/// A channel's count for one read marker (unread counts spec §7.1). The spec's `exact` flag
/// is not kept: a capped count that loses a message is dropped at once instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    /// `0..=100`; 100 means "100 or more".
    count: u32,
    /// The read marker the count belongs to (`None`: the channel was never read).
    marker: Option<Snowflake>,
    /// The horizon: every message up to this id is in the count.
    through: Option<Snowflake>,
}

impl Entry {
    fn new(count: u32, marker: Option<Snowflake>, through: Option<Snowflake>) -> Self {
        Self {
            count: count.min(UNREAD_COUNT_CAP),
            marker,
            through,
        }
    }

    /// Whether message `id` is one this count covers.
    fn covers(&self, id: Snowflake) -> bool {
        self.marker < Some(id) && Some(id) <= self.through
    }
}

/// The one request under way.
#[derive(Clone, Debug)]
struct Flight {
    id: EffectId,
    /// The channels asked for, with what happened in each meanwhile.
    channels: HashMap<Snowflake, Seen>,
}

/// What happened in a channel while its count was being asked for.
#[derive(Clone, Debug, Default)]
struct Seen {
    /// The live messages from others.
    messages: BTreeSet<Snowflake>,
    /// A message was deleted, or `PASSIVE_UPDATES` told of messages that were not sent
    /// live: the answer may or may not hold them, so it is not used.
    spoiled: bool,
}

/// What the store reads of the account when it takes an event in: the read markers and the
/// channels after the event, and the channel's answer before it.
pub(crate) struct View<'a> {
    pub(crate) me: Snowflake,
    pub(crate) read_state: &'a ReadStates,
    pub(crate) channels: &'a Channels,
    /// [`Session::unread_counts`](crate::Session::unread_counts): without it nothing is kept.
    pub(crate) kept: bool,
    /// For a `MESSAGE_CREATE`: [`unread_count`] of its channel before the event ([`before`]).
    pub(crate) before: Option<ChannelUnread>,
}

impl UnreadCounts {
    /// Takes in an event, after the read states and `PASSIVE_UPDATES` have (unread counts
    /// spec §7.2, §7.3).
    pub(crate) fn reduce(&mut self, event: &CoreEvent, view: &View<'_>) {
        if !view.kept {
            // The capability is gone, or was never there: nothing of a payload is used.
            self.clear();
            return;
        }
        self.reduce_planner(event, view.me);
        match event {
            CoreEvent::Gateway(event) => self.reduce_gateway(event, view),
            CoreEvent::User(
                UserAction::MarkRead(_)
                | UserAction::MarkCategoryRead(_)
                | UserAction::MarkGuildRead(_),
            ) => self.drop_moved(view.read_state),
            // The marker moves back once the view applies it: the count is no longer known.
            CoreEvent::User(UserAction::MarkUnread { channel_id, .. }) => {
                self.by_channel.remove(channel_id);
            }
            CoreEvent::Api(ApiResult::UnreadCounts(answer)) => self.merge(answer, view),
            CoreEvent::EffectFailed { id, error }
                if self
                    .in_flight
                    .as_ref()
                    .is_some_and(|flight| flight.id == *id) =>
            {
                self.in_flight = None;
                self.planner.failed = Some(Failure::of(error));
            }
            _ => {}
        }
        if wakes_planner(event) {
            self.planner.dirty = true;
        }
    }

    /// The planner's side of an event: its timers, the "Mark as unread" acknowledgements it
    /// waits for, `PASSIVE_UPDATES` of channels asked for lately, and what clears the
    /// channels the server refused.
    fn reduce_planner(&mut self, event: &CoreEvent, me: Snowflake) {
        let planner = &mut self.planner;
        match event {
            CoreEvent::Timer(timer) => {
                if planner.wait == Some(*timer) {
                    planner.wait = None;
                    planner.dirty = true;
                }
                let before = planner.recent.len();
                planner.recent.retain(|_, ends| ends != timer);
                if planner.recent.len() != before {
                    let recent = &planner.recent;
                    planner.quiet.retain(|channel| recent.contains_key(channel));
                    planner.dirty = true;
                }
            }
            CoreEvent::Api(ApiResult::ReadStatesAcked(entries)) => {
                for entry in entries.iter().filter(|entry| entry.manual) {
                    planner.held.remove(&entry.channel_id);
                }
            }
            CoreEvent::EffectFailed { id, .. } => {
                planner.held.retain(|_, ack| ack != id);
            }
            CoreEvent::Gateway(GatewayEvent::PassiveUpdates(updates)) => {
                for channel in updates.channels.keys() {
                    if planner.recent.contains_key(channel) {
                        planner.quiet.insert(*channel);
                    }
                }
            }
            CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate { member, .. })
                if member.user.id() == me =>
            {
                // The user's roles may have changed.
                planner.refused.clear();
                planner.unusable.clear();
            }
            CoreEvent::Gateway(
                GatewayEvent::ChannelCreate(_)
                | GatewayEvent::ChannelUpdate(_)
                | GatewayEvent::ChannelUpdateBulk { .. }
                | GatewayEvent::GuildCreate(_)
                | GatewayEvent::GuildSync(_)
                | GatewayEvent::GuildUpdate(_)
                | GatewayEvent::GuildRoleCreate { .. }
                | GatewayEvent::GuildRoleUpdate { .. }
                | GatewayEvent::GuildRoleDelete { .. }
                | GatewayEvent::GuildRoleUpdateBulk { .. },
            ) => {
                // Who may view what may have changed.
                planner.refused.clear();
                planner.unusable.clear();
            }
            _ => {}
        }
    }

    /// The "Mark as unread" of `channel` is on its way as effect `ack`: the channel is not
    /// asked for before its answer, so the server counts from the new marker (spec §7.3).
    pub(crate) fn hold_for_ack(&mut self, channel: Snowflake, ack: EffectId) {
        self.planner.held.insert(channel, ack);
        self.planner.dirty = true;
    }

    fn reduce_gateway(&mut self, event: &GatewayEvent, view: &View<'_>) {
        match event {
            GatewayEvent::Ready(ready) => {
                self.clear();
                self.by_channel = ready
                    .read_states
                    .iter()
                    .filter_map(|row| {
                        let count = row.unread_count?;
                        Some((
                            row.id,
                            Entry::new(count, row.last_message_id, row.unread_through),
                        ))
                    })
                    .collect();
            }
            GatewayEvent::MessageCreate(message) => self.on_create(message, view),
            GatewayEvent::MessageDelete { id, channel_id, .. } => {
                self.on_delete(*channel_id, std::slice::from_ref(id));
            }
            GatewayEvent::MessageDeleteBulk {
                channel_id, ids, ..
            } => self.on_delete(*channel_id, ids),
            GatewayEvent::MessageAck { .. } => self.drop_moved(view.read_state),
            // Messages the session was not sent: the answer cannot be completed with the live
            // ones remembered, so it is not used (the channel is asked for again).
            GatewayEvent::PassiveUpdates(updates) => {
                if let Some(flight) = &mut self.in_flight {
                    for channel in updates.channels.keys() {
                        if let Some(seen) = flight.channels.get_mut(channel) {
                            seen.spoiled = true;
                        }
                    }
                }
            }
            GatewayEvent::ReadStateUpdate(row) => {
                match row.unread_count {
                    Some(count) => {
                        self.by_channel.insert(
                            row.id,
                            Entry::new(count, row.last_message_id, row.unread_through),
                        );
                    }
                    None => {
                        self.by_channel.remove(&row.id);
                    }
                }
                self.drop_moved(view.read_state);
            }
            GatewayEvent::ChannelDelete(_) | GatewayEvent::GuildDelete { .. } => {
                let known = |channel: &Snowflake| view.channels.by_id.contains_key(channel);
                self.by_channel.retain(|channel, _| known(channel));
                if let Some(flight) = &mut self.in_flight {
                    flight.channels.retain(|channel, _| known(channel));
                }
            }
            _ => {}
        }
    }

    fn on_create(&mut self, message: &Message, view: &View<'_>) {
        if crate::read_state::is_own(message, view.me) {
            // The user's own message reads the channel (`read_state`).
            self.drop_moved(view.read_state);
            return;
        }
        if !is_community_channel(view.channels, message.channel_id) {
            return;
        }
        if let Some(seen) = self
            .in_flight
            .as_mut()
            .and_then(|flight| flight.channels.get_mut(&message.channel_id))
        {
            seen.messages.insert(message.id);
        }
        let marker = view.read_state.last_read(message.channel_id);
        if marker >= Some(message.id) {
            return;
        }
        match view.before {
            Some(ChannelUnread::Read) => {
                self.by_channel
                    .insert(message.channel_id, Entry::new(1, marker, Some(message.id)));
            }
            Some(ChannelUnread::Known(_)) => {
                if let Some(entry) = self.by_channel.get_mut(&message.channel_id)
                    && entry.through < Some(message.id)
                {
                    entry.count = entry.count.saturating_add(1).min(UNREAD_COUNT_CAP);
                    entry.through = Some(message.id);
                }
            }
            Some(ChannelUnread::Unknown) | None => {}
        }
    }

    fn on_delete(&mut self, channel_id: Snowflake, ids: &[Snowflake]) {
        if let Some(seen) = self
            .in_flight
            .as_mut()
            .and_then(|flight| flight.channels.get_mut(&channel_id))
        {
            seen.spoiled = true;
        }
        let Some(entry) = self.by_channel.get_mut(&channel_id) else {
            return;
        };
        for id in ids {
            if !entry.covers(*id) {
                continue;
            }
            if entry.count >= UNREAD_COUNT_CAP {
                // "100 or more" less one is not a number: asked for again.
                self.by_channel.remove(&channel_id);
                return;
            }
            entry.count = entry.count.saturating_sub(1);
        }
    }

    /// Merges the route's answer (unread counts spec §7.2).
    fn merge(&mut self, answer: &UnreadCountsResponse, view: &View<'_>) {
        let Some(flight) = self.in_flight.take() else {
            tracing::debug!("ignoring unread counts nobody asked for");
            return;
        };
        self.planner.failures = 0;
        // A channel the answer leaves out is one the server will not count for this user.
        let answered: HashSet<Snowflake> = answer
            .unread_counts
            .iter()
            .map(|row| row.channel_id)
            .collect();
        let left_out = flight
            .channels
            .keys()
            .filter(|channel| !answered.contains(channel));
        self.planner.refused.extend(left_out);
        tracing::debug!(
            asked = flight.channels.len(),
            answered = answered.len(),
            "unread counts answered"
        );
        for row in &answer.unread_counts {
            let Some(seen) = flight.channels.get(&row.channel_id) else {
                continue;
            };
            let marker = view.read_state.last_read(row.channel_id);
            if seen.spoiled || row.last_message_id != marker {
                self.planner.unusable_answer(row.channel_id, marker);
                continue;
            }
            let later: Vec<Snowflake> = seen
                .messages
                .iter()
                .copied()
                .filter(|id| Some(*id) > row.unread_through && Some(*id) > marker)
                .collect();
            let added = u32::try_from(later.len()).unwrap_or(u32::MAX);
            let count = row.unread_count.min(UNREAD_COUNT_CAP).saturating_add(added);
            let through = later.last().copied().or(row.unread_through);
            self.by_channel
                .insert(row.channel_id, Entry::new(count, marker, through));
            // An answer whose horizon stops short of the channel's newest message leaves the
            // channel unknown: a forum or media channel, whose newest "message" is a post the
            // server does not count in the channel (Task 15's acceptance found the planner
            // asking for those every 2 s), or a channel row ahead of the server's state.
            let last = view
                .channels
                .by_id
                .get(&row.channel_id)
                .and_then(|channel| channel.last_message_id);
            if last > through {
                self.planner.unusable_answer(row.channel_id, marker);
            } else {
                self.planner.unusable.remove(&row.channel_id);
            }
        }
    }

    /// Sends one [`ApiRequest::UnreadCounts`] for `channels` (the first
    /// [`UnreadCountsRequest::MAX_CHANNELS`] distinct ones) and remembers it as the request
    /// under way. `None` when one is under way already or there is nothing to ask. The
    /// planner decides when and what (unread counts spec §7.4); this keeps the books.
    pub(crate) fn start_request(
        &mut self,
        channels: impl IntoIterator<Item = Snowflake>,
        effects: &mut Effects<'_>,
    ) -> Option<EffectId> {
        if self.in_flight.is_some() {
            return None;
        }
        let mut asked = HashSet::new();
        let channel_ids: Vec<Snowflake> = channels
            .into_iter()
            .filter(|channel| asked.insert(*channel))
            .take(UnreadCountsRequest::MAX_CHANNELS)
            .collect();
        if channel_ids.is_empty() {
            return None;
        }
        let seen = channel_ids
            .iter()
            .map(|channel| (*channel, Seen::default()))
            .collect();
        let id = effects.api(ApiRequest::UnreadCounts(UnreadCountsRequest {
            channel_ids,
        }));
        self.in_flight = Some(Flight { id, channels: seen });
        Some(id)
    }

    /// Drops the entries whose read marker has moved since they were made: they no longer
    /// apply ([`unread_count`]).
    fn drop_moved(&mut self, read_state: &ReadStates) {
        self.by_channel
            .retain(|channel, entry| read_state.last_read(*channel) == entry.marker);
    }

    /// Forgets everything: the account logged out, the capability is gone, or a new READY.
    pub(crate) fn clear(&mut self) {
        *self = Self {
            paused: self.paused,
            ..Self::default()
        };
    }

    /// The planner sends nothing from now on ([`App::pause_unread_count_planner`]).
    pub(crate) fn pause(&mut self) {
        self.paused = true;
    }

    /// Whether the planner leaves `channel` out of the wanted set for now.
    fn planner_skips(&self, channel: Snowflake, marker: Option<Snowflake>) -> bool {
        let planner = &self.planner;
        planner.refused.contains(&channel)
            || planner.held.contains_key(&channel)
            || planner.quiet.contains(&channel)
            || planner
                .unusable
                .get(&channel)
                .is_some_and(|(at, tries)| *at == marker && *tries >= UNUSABLE_ANSWERS)
    }

    /// The count of `channel` if the store holds one for the channel as it is now.
    fn known(&self, app: &App, channel: Snowflake) -> Option<u32> {
        let entry = self.by_channel.get(&channel)?;
        let last = app
            .channels
            .by_id
            .get(&channel)
            .and_then(|channel| channel.last_message_id);
        (entry.marker == app.read_state.last_read(channel) && last <= entry.through)
            .then_some(entry.count)
    }
}

/// A channel of a community that is not a thread or a category: what the server counts.
fn is_community_channel(channels: &Channels, channel: Snowflake) -> bool {
    channels.by_id.get(&channel).is_some_and(|channel| {
        channel.guild_id.is_some()
            && channel.r#type != ChannelType::GuildCategory
            && !crate::chat::threads::is_thread(channel.r#type)
    })
}

/// For a `MESSAGE_CREATE`, [`unread_count`] of its channel on the store as it is before the
/// event ([`View::before`]); `None` for any other event.
pub(crate) fn before(app: &App, event: &CoreEvent) -> Option<ChannelUnread> {
    match event {
        CoreEvent::Gateway(GatewayEvent::MessageCreate(message)) => {
            Some(unread_count(app, message.channel_id))
        }
        _ => None,
    }
}

/// A channel's unread count (unread counts spec §7.1): [`ChannelUnread::Read`] when the
/// channel is not unread; [`ChannelUnread::Known`] when the store holds a count made for the
/// channel's current read marker whose horizon reaches the channel's newest message; else
/// [`ChannelUnread::Unknown`] (always, without the capability).
#[must_use]
pub fn unread_count(app: &App, channel: Snowflake) -> ChannelUnread {
    if !crate::read_state::has_unread_messages(app, channel) {
        return ChannelUnread::Read;
    }
    if !app.session.unread_counts {
        return ChannelUnread::Unknown;
    }
    app.unread_counts
        .known(app, channel)
        .map_or(ChannelUnread::Unknown, ChannelUnread::Known)
}

/// A community's number for the rail (unread counts spec §7.5): the sum of the counts of
/// exactly the channels that make its pill (the [`channel_tree`] channels that are
/// [`unread`]: muted ones are not), capped at [`UNREAD_COUNT_CAP`] (drawn "99+"). `None`
/// draws today's pill: without the capability, when one of those channels is
/// [`Unknown`](ChannelUnread::Unknown) (a partial sum is never shown: it could later go
/// down without anything being read), or when the sum is 0. The selected community draws
/// its bar whatever this says (spec §15 D7); that is the rail's rule.
#[must_use]
pub fn guild_unread_count(app: &App, guild: Snowflake) -> Option<u32> {
    if !app.session.unread_counts {
        return None;
    }
    let mut sum: u32 = 0;
    for section in channel_tree(app, guild) {
        for channel in section.channels {
            if !unread(app, channel.id) {
                continue;
            }
            match unread_count(app, channel.id) {
                ChannelUnread::Known(n) => sum = sum.saturating_add(n),
                ChannelUnread::Unknown => return None,
                ChannelUnread::Read => {}
            }
        }
    }
    (sum > 0).then_some(sum.min(UNREAD_COUNT_CAP))
}

/// Whether `event` can change what the planner wants or may do (plan decision 9). Its own
/// timers wake it in [`UnreadCounts::reduce_planner`].
fn wakes_planner(event: &CoreEvent) -> bool {
    match event {
        CoreEvent::Gateway(event) => matches!(
            event,
            GatewayEvent::Ready(_)
                | GatewayEvent::Resumed
                | GatewayEvent::MessageCreate(_)
                | GatewayEvent::MessageDelete { .. }
                | GatewayEvent::MessageDeleteBulk { .. }
                | GatewayEvent::MessageAck { .. }
                | GatewayEvent::ReadStateUpdate(_)
                | GatewayEvent::PassiveUpdates(_)
                | GatewayEvent::ChannelCreate(_)
                | GatewayEvent::ChannelUpdate(_)
                | GatewayEvent::ChannelDelete(_)
                | GatewayEvent::ChannelUpdateBulk { .. }
                | GatewayEvent::GuildCreate(_)
                | GatewayEvent::GuildSync(_)
                | GatewayEvent::GuildUpdate(_)
                | GatewayEvent::GuildDelete { .. }
                | GatewayEvent::GuildMemberUpdate { .. }
                | GatewayEvent::GuildRoleCreate { .. }
                | GatewayEvent::GuildRoleUpdate { .. }
                | GatewayEvent::GuildRoleDelete { .. }
                | GatewayEvent::GuildRoleUpdateBulk { .. }
                | GatewayEvent::UserGuildSettingsUpdate(_)
        ),
        CoreEvent::Api(
            ApiResult::UnreadCounts(_)
            | ApiResult::ReadStatesAcked(_)
            | ApiResult::GuildSettingsPatched(_),
        )
        | CoreEvent::GatewayState(_)
        | CoreEvent::User(_)
        | CoreEvent::EffectFailed { .. } => true,
        _ => false,
    }
}

/// The planner (unread counts spec §7.4; the module's doc): after the reducers of an event
/// that woke it, sends the one [`ApiRequest::UnreadCounts`] the account may send now, if
/// any, and schedules the waits.
pub(crate) fn plan(app: &mut App, effects: &mut Effects<'_>) {
    let counts = &mut app.unread_counts;
    if !std::mem::take(&mut counts.planner.dirty)
        || counts.paused
        || !app.session.unread_counts
        || app.session.user().is_none()
    {
        return;
    }
    let planner = &mut counts.planner;
    match planner.failed.take() {
        Some(Failure::Missing) => {
            tracing::debug!("unread counts: the route is missing; not asking again this session");
            planner.missing = true;
        }
        Some(Failure::RateLimited(after)) => {
            planner.wait = Some(effects.schedule(after.max(REQUEST_GAP)));
        }
        Some(Failure::Other) => {
            planner.failures = planner.failures.saturating_add(1);
            match RETRY_AFTER.get(planner.failures - 1) {
                Some(after) => planner.wait = Some(effects.schedule(*after)),
                None => {
                    tracing::debug!("unread counts: the route keeps failing; stopped");
                    planner.wait = None;
                    planner.give_up = true;
                }
            }
        }
        None => {}
    }
    if !app.unread_counts_supported() {
        return;
    }
    let counts = &app.unread_counts;
    if counts.planner.missing || counts.in_flight.is_some() || counts.planner.wait.is_some() {
        return;
    }
    let wanted = wanted(app);
    let planner = &mut app.unread_counts.planner;
    if std::mem::take(&mut planner.give_up) {
        planner.stopped = Some(wanted.into_iter().collect());
        return;
    }
    if let Some(stopped) = &planner.stopped {
        if wanted.iter().all(|channel| stopped.contains(channel)) {
            return;
        }
        planner.stopped = None;
        planner.failures = 0;
    }
    let asked: Vec<Snowflake> = wanted
        .into_iter()
        .take(UnreadCountsRequest::MAX_CHANNELS)
        .collect();
    if app
        .unread_counts
        .start_request(asked.iter().copied(), effects)
        .is_none()
    {
        return;
    }
    tracing::debug!(channels = asked.len(), "asking for unread counts");
    let planner = &mut app.unread_counts.planner;
    planner.wait = Some(effects.schedule(REQUEST_GAP));
    let refresh = effects.schedule(PASSIVE_REFRESH);
    for channel in asked {
        planner.recent.insert(channel, refresh);
        planner.quiet.remove(&channel);
    }
}

/// The wanted set (spec §7.4 step 1), in the order asked: the community channels of the
/// account that make a pill ([`channel_tree`], [`unread`]) and are
/// [`Unknown`](ChannelUnread::Unknown), less those the planner skips for now; the selected
/// community's first, then the most recently active.
fn wanted(app: &App) -> Vec<Snowflake> {
    // The cheap tests first; the channel tree only of the communities that have a candidate.
    let mut by_guild: HashMap<Snowflake, Vec<Snowflake>> = HashMap::new();
    for channel in app.channels.by_id.values() {
        let Some(guild) = channel.guild_id else {
            continue;
        };
        if !is_community_channel(&app.channels, channel.id)
            || app
                .unread_counts
                .planner_skips(channel.id, app.read_state.last_read(channel.id))
            || !unread(app, channel.id)
            || unread_count(app, channel.id) != ChannelUnread::Unknown
        {
            continue;
        }
        by_guild.entry(guild).or_default().push(channel.id);
    }
    let mut wanted: Vec<(bool, std::cmp::Reverse<Option<Snowflake>>, Snowflake)> = Vec::new();
    for (guild, candidates) in by_guild {
        let shown: HashSet<Snowflake> = channel_tree(app, guild)
            .into_iter()
            .flat_map(|section| section.channels)
            .map(|channel| channel.id)
            .collect();
        let selected = app.ui.selected_guild == Some(guild);
        wanted.extend(
            candidates
                .into_iter()
                .filter(|channel| shown.contains(channel))
                .map(|channel| {
                    let last = app
                        .channels
                        .by_id
                        .get(&channel)
                        .and_then(|channel| channel.last_message_id);
                    (!selected, std::cmp::Reverse(last), channel)
                }),
        );
    }
    wanted.sort_unstable();
    wanted.into_iter().map(|(_, _, channel)| channel).collect()
}

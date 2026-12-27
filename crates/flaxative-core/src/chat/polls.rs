//! Polls (`fluxer_docs/src/content/docs/http-api/polls.mdx`; `Poll.tsx`, `PollCommands.tsx`,
//! `MessagePollVotes.ts`): voting, ending, who voted, and what a poll and its result message
//! show. Sending one is the composer's ([`composer`](super::composer)).
//!
//! A message record's poll is the server's (`messages/polls.rs`). What the user votes for is a
//! [`VoteOp`] laid over it until the server took it, so dropping the op is the revert. Requests
//! go out one per message at a time, each with the whole set of answers; a wish made meanwhile
//! goes next.
//!
//! The events of a poll whose counts are hidden from someone say only that the total moved, so
//! the message is asked for again where the user may see the counts ([`Polls::refresh`]).

use std::collections::HashMap;
use std::time::Duration;

use fluxer_proto::models::{Poll, PollCreate, PollCreateAnswer, PollMedia, UserPartial};
use fluxer_proto::{
    Channel, ChannelType, GatewayEvent, Message, MessageType, Permissions, PollResultsVisibility,
    Snowflake, Timestamp,
};

use super::actions::Confirm;
use super::port::EmojiRef;
use super::reactions::{MAX_RETRIES, backoff, emoji_ref, record};
use super::state::{ChatLimits, resolve_limits};
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::channels::Channels;
use crate::effect::ApiRequest;
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::{EffectId, TimerId};
use crate::messages::MessageState;
use crate::messages::polls::attributed;

/// Voters asked for when the list opens on an answer, then per further page
/// (`PollCommands.tsx`).
pub const VOTERS_FIRST_PAGE: u8 = 25;
pub const VOTERS_PAGE: u8 = 100;
/// How often counts that no event carries are asked for (`RESULTS_REFRESH_INTERVAL_MS`).
pub const REFRESH_INTERVAL: Duration = Duration::from_secs(10);
/// The durations the form offers, in hours (`usePollDraft.ts`).
pub const DURATION_PRESETS: [u16; 6] = [1, 4, 8, 24, 72, 168];

const POLL_ENDED: &str = "This poll has ended.";
const POLL_EXPIRED: &str = "POLL_EXPIRED";

/// A message by channel and id.
type MessageKey = (Snowflake, Snowflake);

/// What the user is doing with polls (`app.chat.polls`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Polls {
    votes: Vec<VoteOp>,
    /// Requests that end a poll.
    ending: HashMap<EffectId, MessageKey>,
    fetching: HashMap<EffectId, MessageKey>,
    waiting: HashMap<TimerId, MessageKey>,
    /// The voter list, when open.
    pub voters: Option<Voters>,
}

/// The answers the user wants to vote for, until the server has them.
#[derive(Clone, Debug, PartialEq, Eq)]
struct VoteOp {
    key: MessageKey,
    /// Sorted, each once.
    answers: Vec<u32>,
    /// What the request on its way asks for.
    sending: Vec<u32>,
    request: Option<EffectId>,
    attempts: u8,
    retry: Option<TimerId>,
}

impl VoteOp {
    fn idle(&self) -> bool {
        self.request.is_none() && self.retry.is_none()
    }
}

/// The users who voted for one answer, as the voter list pages them.
#[derive(Clone, Debug, PartialEq)]
pub struct Voters {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub answer: u32,
    pub users: Vec<UserPartial>,
    pub has_more: bool,
    pub loading: Option<EffectId>,
    next_after: Option<Snowflake>,
}

impl Voters {
    fn load(&mut self, limit: u8, effects: &mut Effects<'_>) {
        self.loading = Some(effects.api(ApiRequest::FetchPollVoters {
            channel_id: self.channel_id,
            message_id: self.message_id,
            answer: self.answer,
            after: self.next_after,
            limit,
        }));
    }
}

/// Whether the poll takes votes at `now`.
fn is_open(poll: &Poll, now: Timestamp) -> bool {
    let finalized = poll
        .results
        .as_ref()
        .is_some_and(|results| results.is_finalized);
    !finalized && poll.expiry > now
}

/// The user's votes as the server has them, sorted.
fn own_votes(poll: &Poll) -> Vec<u32> {
    let mut own = poll
        .results
        .as_ref()
        .and_then(fluxer_proto::models::PollResults::own_votes)
        .unwrap_or_default();
    own.sort_unstable();
    own.dedup();
    own
}

fn counts_hidden(poll: &Poll) -> bool {
    poll.results
        .as_ref()
        .is_some_and(|results| results.answer_counts.is_none() && results.total_votes > 0)
}

fn poll_of<'a>(ctx: &ChatCtx<'a>, (channel_id, message_id): MessageKey) -> Option<&'a Poll> {
    record(ctx, channel_id, message_id)?.message.poll.as_deref()
}

/// Whether "End poll now" is for this user: only a poll's author ends it, while it is open.
pub(super) fn can_end(message: &Message, me: Snowflake, now: Timestamp) -> bool {
    message.author.id == me && message.poll.as_ref().is_some_and(|poll| is_open(poll, now))
}

impl Polls {
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        confirm: &mut Option<Confirm>,
        toast: &mut Option<String>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(action) => self.on_action(action, ctx, confirm, effects),
            CoreEvent::Api(result) => self.on_result(result, ctx, effects),
            CoreEvent::EffectFailed { id, error } => {
                if let Some(text) = self.on_failed(*id, error, effects) {
                    *toast = Some(text.to_owned());
                }
            }
            CoreEvent::Timer(id) => {
                for op in &mut self.votes {
                    if op.retry == Some(*id) {
                        op.retry = None;
                    }
                }
                if let Some(key) = self.waiting.remove(id)
                    && poll_of(ctx, key).is_some()
                {
                    self.refresh(key, effects);
                }
            }
            CoreEvent::Gateway(event) => self.on_gateway(event, ctx, effects),
            _ => return,
        }
        self.settle(ctx, effects);
    }

    fn on_action(
        &mut self,
        action: &UserAction,
        ctx: &ChatCtx<'_>,
        confirm: &mut Option<Confirm>,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::VotePoll {
                channel_id,
                message_id,
                answers,
            } => self.vote((*channel_id, *message_id), answers, ctx),
            UserAction::EndPoll {
                channel_id,
                message_id,
                confirmed,
            } => {
                let key = (*channel_id, *message_id);
                let allowed = record(ctx, *channel_id, *message_id)
                    .is_some_and(|record| can_end(&record.message, ctx.me.id, ctx.now));
                if !allowed || self.ending.values().any(|ending| *ending == key) {
                    return;
                }
                if *confirmed {
                    *confirm = None;
                    let request = effects.api(ApiRequest::EndPoll {
                        channel_id: *channel_id,
                        message_id: *message_id,
                    });
                    self.ending.insert(request, key);
                } else {
                    *confirm = Some(Confirm::EndPoll {
                        channel_id: *channel_id,
                        message_id: *message_id,
                    });
                }
            }
            UserAction::OpenPollVoters {
                channel_id,
                message_id,
                answer,
            } => {
                let mut voters = Voters {
                    channel_id: *channel_id,
                    message_id: *message_id,
                    answer: *answer,
                    users: Vec::new(),
                    has_more: true,
                    loading: None,
                    next_after: None,
                };
                voters.load(VOTERS_FIRST_PAGE, effects);
                self.voters = Some(voters);
            }
            UserAction::LoadMorePollVoters => {
                if let Some(voters) = &mut self.voters
                    && voters.loading.is_none()
                    && voters.has_more
                {
                    voters.load(VOTERS_PAGE, effects);
                }
            }
            UserAction::ClosePollVoters => self.voters = None,
            _ => {}
        }
    }

    fn vote(&mut self, key: MessageKey, answers: &[u32], ctx: &ChatCtx<'_>) {
        let Some(poll) = poll_of(ctx, key).filter(|poll| is_open(poll, ctx.now)) else {
            return;
        };
        let mut answers = answers.to_vec();
        answers.sort_unstable();
        answers.dedup();
        let known = |id: &u32| poll.answers.iter().any(|answer| answer.answer_id == *id);
        if !answers.iter().all(known) || (answers.len() > 1 && !poll.allow_multiselect) {
            return;
        }
        match self.votes.iter_mut().find(|op| op.key == key) {
            Some(op) => op.answers = answers,
            None => self.votes.push(VoteOp {
                key,
                answers,
                sending: Vec::new(),
                request: None,
                attempts: 0,
                retry: None,
            }),
        }
    }

    fn on_result(&mut self, result: &ApiResult, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        match result {
            ApiResult::PollVoted {
                channel_id,
                message_id,
                answers,
            } => {
                let key = (*channel_id, *message_id);
                if let Some(op) = self.votes.iter_mut().find(|op| op.key == key) {
                    op.request = None;
                    op.attempts = 0;
                }
                let reveals = poll_of(ctx, key).is_some_and(|poll| {
                    poll.results_visibility == PollResultsVisibility::AfterVoting
                });
                if reveals && !answers.is_empty() {
                    self.refresh(key, effects);
                }
            }
            ApiResult::Edited(message) => {
                let key = (message.channel_id, message.id);
                self.fetching.retain(|_, fetched| *fetched != key);
                self.ending.retain(|_, ended| *ended != key);
            }
            ApiResult::PollVoters {
                channel_id,
                message_id,
                answer,
                after,
                limit,
                page,
            } => {
                if let Some(voters) = &mut self.voters
                    && voters.channel_id == *channel_id
                    && voters.message_id == *message_id
                    && voters.answer == *answer
                    && voters.loading.is_some()
                    && voters.next_after == *after
                {
                    voters.loading = None;
                    voters.has_more = page.users.len() >= usize::from(*limit);
                    voters.next_after = page.users.last().map(|user| user.id).or(*after);
                    for user in &page.users {
                        if !voters.users.iter().any(|known| known.id == user.id) {
                            voters.users.push(user.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Returns what to tell the user.
    fn on_failed(
        &mut self,
        id: EffectId,
        error: &CoreError,
        effects: &mut Effects<'_>,
    ) -> Option<&'static str> {
        if let Some(index) = self.votes.iter().position(|op| op.request == Some(id)) {
            let op = &mut self.votes[index];
            op.request = None;
            if let Some(wait) = backoff(op.attempts, error).filter(|_| op.attempts < MAX_RETRIES) {
                op.attempts += 1;
                op.retry = Some(effects.schedule(wait));
                return None;
            }
            tracing::debug!(%error, "poll vote failed");
            let ended = error_code(error) == Some(POLL_EXPIRED);
            if op.answers != op.sending && !ended {
                // The user changed their mind meanwhile: only the newest wish counts.
                op.attempts = 0;
                return None;
            }
            let key = op.key;
            self.votes.remove(index);
            if ended {
                self.refresh(key, effects);
            }
            return Some(vote_failure(error));
        }
        if let Some(key) = self.ending.remove(&id) {
            tracing::debug!(%error, "ending a poll failed");
            if error_code(error) == Some(POLL_EXPIRED) {
                self.refresh(key, effects);
                return Some(POLL_ENDED);
            }
            return Some("The poll couldn't be ended. Try again.");
        }
        self.fetching.remove(&id);
        if let Some(voters) = &mut self.voters
            && voters.loading == Some(id)
        {
            tracing::debug!(%error, "a page of poll voters failed to load");
            voters.loading = None;
        }
        None
    }

    fn on_gateway(&mut self, event: &GatewayEvent, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        match event {
            GatewayEvent::PollVoteAdd(event) | GatewayEvent::PollVoteRemove(event) => {
                self.on_vote_event((event.channel_id, event.message_id), ctx, effects);
            }
            GatewayEvent::PollVoteAddMany(event) | GatewayEvent::PollVoteRemoveMany(event) => {
                self.on_vote_event((event.channel_id, event.message_id), ctx, effects);
            }
            GatewayEvent::PollOwnVotesUpdate(own) => {
                self.on_vote_event((own.channel_id, own.message_id), ctx, effects);
            }
            // The poll's final counts are ready.
            GatewayEvent::MessageCreate(message) if message.r#type == MessageType::PollResult => {
                let poll = message.message_reference.as_ref().and_then(|reference| {
                    let key = (reference.channel_id, reference.message_id?);
                    Some((key, poll_of(ctx, key)?))
                });
                if let Some((key, poll)) = poll
                    && (counts_hidden(poll)
                        || !poll
                            .results
                            .as_ref()
                            .is_some_and(|results| results.is_finalized))
                {
                    self.refresh(key, effects);
                }
            }
            GatewayEvent::MessageDelete { id, channel_id, .. } => {
                if self
                    .voters
                    .as_ref()
                    .is_some_and(|voters| voters.message_id == *id)
                {
                    self.voters = None;
                }
                self.forget((*channel_id, *id));
            }
            GatewayEvent::Ready(_) => self.waiting.clear(),
            _ => {}
        }
    }

    /// Votes the user may see the counts of, though the event does not have them.
    fn on_vote_event(&mut self, key: MessageKey, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        let reveals = poll_of(ctx, key).is_some_and(|poll| {
            poll.results_visibility == PollResultsVisibility::AfterVoting
                && !own_votes(poll).is_empty()
        });
        if reveals {
            self.refresh_later(key, effects);
        }
    }

    /// Asks for the message again: at once, or later when an answer is on its way, which may be
    /// from before what called for this.
    fn refresh(&mut self, key: MessageKey, effects: &mut Effects<'_>) {
        if self.fetching.values().any(|fetched| *fetched == key) {
            self.refresh_later(key, effects);
            return;
        }
        let (channel_id, message_id) = key;
        let request = effects.api(ApiRequest::FetchMessage {
            channel_id,
            message_id,
        });
        self.fetching.insert(request, key);
    }

    fn refresh_later(&mut self, key: MessageKey, effects: &mut Effects<'_>) {
        if !self.waiting.values().any(|waiting| *waiting == key) {
            self.waiting.insert(effects.schedule(REFRESH_INTERVAL), key);
        }
    }

    fn forget(&mut self, key: MessageKey) {
        self.votes.retain(|op| op.key != key);
        self.ending.retain(|_, message| *message != key);
        self.fetching.retain(|_, message| *message != key);
        self.waiting.retain(|_, message| *message != key);
    }

    /// Drops the votes the server has and those of messages that are gone, then sends what is
    /// left.
    fn settle(&mut self, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        self.votes.retain(|op| {
            !op.idle() || poll_of(ctx, op.key).is_some_and(|poll| own_votes(poll) != op.answers)
        });
        for op in self.votes.iter_mut().filter(|op| op.idle()) {
            let (channel_id, message_id) = op.key;
            op.sending.clone_from(&op.answers);
            op.request = Some(effects.api(ApiRequest::VotePoll {
                channel_id,
                message_id,
                answers: op.answers.clone(),
            }));
        }
    }
}

fn error_code(error: &CoreError) -> Option<&str> {
    match error {
        CoreError::Http { code, .. } => code.as_deref(),
        _ => None,
    }
}

/// `PollCommands.tsx`'s texts.
fn vote_failure(error: &CoreError) -> &'static str {
    match error_code(error) {
        Some("COMMUNICATION_DISABLED") => "You can't vote in polls while you're timed out.",
        Some(POLL_EXPIRED) => POLL_ENDED,
        Some("UNKNOWN_POLL_ANSWER") => "That answer isn't part of this poll.",
        Some("CANNOT_SELECT_MULTIPLE_ANSWERS") => "This poll only allows one answer.",
        Some("MAX_POLL_VOTES") => "That answer already has the most votes it can get.",
        _ => "Your vote didn't go through. Try again.",
    }
}

/// Who learns how the user voted (`getPollPrivacy`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollPrivacy {
    Public,
    /// Anonymous, but not to moderators with "See votes on anonymous polls".
    Moderators,
    Anonymous,
}

impl PollPrivacy {
    fn of(poll: &Poll) -> Self {
        match (poll.anonymous_voting, poll.moderators_see_votes) {
            (false, _) => Self::Public,
            (true, true) => Self::Moderators,
            (true, false) => Self::Anonymous,
        }
    }

    /// The line on top of a poll (`PollPrivacyLine.tsx`).
    #[must_use]
    pub fn text(
        self,
        visibility: PollResultsVisibility,
        closed: bool,
        group_dm: bool,
    ) -> &'static str {
        let [open, after_voting, after_end, ended] = match self {
            Self::Public => [
                "Public poll. Everyone in this channel can see how you vote.",
                "Public poll. People in this channel who vote can see how you voted.",
                "Public poll. Everyone in this channel will see how you voted when the poll ends.",
                "Public poll. Everyone in this channel can see how people voted.",
            ],
            Self::Moderators => [
                "Anonymous poll. Moderators can see how you vote, other members can't.",
                "Anonymous poll. Moderators who vote can see how you voted, other members can't.",
                "Anonymous poll. Moderators will see how you voted when the poll ends, other \
                 members won't.",
                "Anonymous poll. Moderators can see how people voted, other members can't.",
            ],
            Self::Anonymous if group_dm => {
                ["Anonymous poll. Other people in this group can't see how you vote."; 4]
            }
            Self::Anonymous => ["Anonymous poll. Nobody else can see how you vote."; 4],
        };
        match visibility {
            _ if closed => ended,
            PollResultsVisibility::Always => open,
            PollResultsVisibility::AfterVoting => after_voting,
            PollResultsVisibility::AfterEnd | PollResultsVisibility::Unknown(_) => after_end,
        }
    }
}

/// A poll as its message shows it (`Poll.tsx`). The texts are the author's, with their inline
/// markdown.
#[derive(Clone, Debug, PartialEq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one flag per state of the original's Poll component"
)]
pub struct PollModel {
    pub question: String,
    pub answers: Vec<PollAnswerModel>,
    pub total: u32,
    /// More than one answer can be picked.
    pub multiple: bool,
    pub closed: bool,
    pub voted: bool,
    /// The user may see the counts, and the client has them.
    pub counts_visible: bool,
    /// The results can be looked at before voting.
    pub can_preview: bool,
    pub can_vote: bool,
    pub can_see_voters: bool,
    /// Not known while the poll is being sent.
    pub privacy: Option<(PollPrivacy, &'static str)>,
    /// When the hidden counts will show.
    pub waiting: Option<&'static str>,
    /// "3 hours left", or "Poll closed".
    pub status: String,
    pub expiry: Timestamp,
}

impl PollModel {
    /// Whether the rows are results rather than choices; `previewing` is "Show results".
    #[must_use]
    pub const fn shows_results(&self, previewing: bool) -> bool {
        self.counts_visible && (self.closed || self.voted || previewing)
    }

    /// More than one answer has the most votes of a closed poll.
    #[must_use]
    pub fn tied(&self) -> bool {
        self.answers.iter().filter(|answer| answer.winner).count() > 1
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PollAnswerModel {
    pub id: u32,
    pub text: String,
    pub emoji: Option<EmojiRef>,
    pub count: u32,
    pub percent: u8,
    /// The user votes (or is voting) for it.
    pub mine: bool,
    /// It has the most votes of a closed poll, alone or [tied](PollModel::tied).
    pub winner: bool,
}

/// The poll of `message`. A message outside the loaded history (a search result, an inbox
/// entry) shows its poll without votes to cast.
#[must_use]
pub fn poll_model(app: &App, message: &Message) -> Option<PollModel> {
    let loaded = app
        .messages
        .by_channel
        .get(&message.channel_id)
        .and_then(|channel| channel.items.get(&message.id));
    let poll = loaded
        .map_or(message, |record| &record.message)
        .poll
        .as_deref()?;
    let sent = loaded.is_none_or(|record| record.state == MessageState::Sent);
    let channel = app.channels.by_id.get(&message.channel_id);
    let closed = !is_open(poll, app.notif_settings.now());

    let own = own_votes(poll);
    let op = app
        .chat
        .polls
        .votes
        .iter()
        .find(|op| op.key == (message.channel_id, message.id));
    let mine = op.map_or(&own, |op| &op.answers);
    // Without the voter in the events, the counts and the user's own vote meet only at the
    // server: there the counts wait for it.
    let (counted, wanted) = if attributed(poll) {
        (own.as_slice(), mine.as_slice())
    } else {
        ([].as_slice(), [].as_slice())
    };
    let shift = |count: u32, minus: usize, plus: usize| {
        let of = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        count.saturating_sub(of(minus)).saturating_add(of(plus))
    };
    let recorded = |id: u32| {
        poll.results
            .as_ref()
            .and_then(|results| results.answer_counts.as_ref())
            .and_then(|counts| counts.iter().find(|entry| entry.id == id))
            .map_or(0, |entry| entry.count)
    };
    let counts: Vec<u32> = poll
        .answers
        .iter()
        .map(|answer| {
            let id = answer.answer_id;
            let has = |votes: &[u32]| usize::from(votes.contains(&id));
            shift(recorded(id), has(counted), has(wanted))
        })
        .collect();
    let sum: u64 = counts.iter().map(|count| u64::from(*count)).sum();
    let top = counts.iter().copied().max().unwrap_or(0);

    let voted = !mine.is_empty();
    let visible = match poll.results_visibility {
        _ if closed => true,
        PollResultsVisibility::Always => true,
        PollResultsVisibility::AfterVoting => voted,
        PollResultsVisibility::AfterEnd | PollResultsVisibility::Unknown(_) => false,
    };
    let counts_visible = visible && !counts_hidden(poll);
    let privacy = PollPrivacy::of(poll);
    let can_see_voters = sent
        && counts_visible
        && match privacy {
            PollPrivacy::Public => true,
            PollPrivacy::Moderators => {
                poll.moderators_see_votes
                    && channel.is_some_and(|channel| channel.guild_id.is_some())
                    && has_permission(app, channel, Permissions::SEE_VOTES_ON_ANONYMOUS_POLLS)
            }
            PollPrivacy::Anonymous => false,
        };
    let total = poll
        .results
        .as_ref()
        .map_or(0, |results| results.total_votes);

    Some(PollModel {
        question: poll.question.text.clone(),
        answers: poll
            .answers
            .iter()
            .zip(&counts)
            .map(|(answer, count)| PollAnswerModel {
                id: answer.answer_id,
                text: answer.poll_media.text.clone(),
                emoji: answer.poll_media.emoji.as_ref().map(emoji_ref),
                count: *count,
                percent: percent(*count, sum),
                mine: mine.contains(&answer.answer_id),
                winner: closed && counts_visible && top > 0 && *count == top,
            })
            .collect(),
        total: shift(total, counted.len(), wanted.len()),
        multiple: poll.allow_multiselect,
        closed,
        voted,
        counts_visible,
        can_preview: poll.results_visibility == PollResultsVisibility::Always,
        can_vote: sent && loaded.is_some() && !closed,
        can_see_voters,
        privacy: sent.then(|| {
            let group_dm = channel.is_some_and(|channel| channel.r#type == ChannelType::GroupDm);
            let text = privacy.text(poll.results_visibility, closed, group_dm);
            (privacy, text)
        }),
        waiting: match poll.results_visibility {
            _ if counts_visible || closed => None,
            PollResultsVisibility::AfterVoting if !voted => Some("Results show after you vote."),
            PollResultsVisibility::AfterEnd | PollResultsVisibility::Unknown(_) => {
                Some("Results show when the poll ends.")
            }
            PollResultsVisibility::AfterVoting | PollResultsVisibility::Always => None,
        },
        status: if closed {
            "Poll closed".to_owned()
        } else {
            time_left(poll.expiry, app.notif_settings.now())
        },
        expiry: poll.expiry,
    })
}

fn has_permission(app: &App, channel: Option<&Channel>, permission: Permissions) -> bool {
    let (Some(me), Some(channel)) = (app.session.user(), channel) else {
        return false;
    };
    let Some(channel) = permission_channel(&app.channels, channel) else {
        return false;
    };
    app.guilds
        .permissions_in(me.id, channel)
        .contains(permission)
}

fn is_thread(kind: ChannelType) -> bool {
    matches!(
        kind,
        ChannelType::AnnouncementThread | ChannelType::PublicThread | ChannelType::PrivateThread
    )
}

pub(super) fn permission_channel<'a>(
    channels: &'a Channels,
    channel: &'a Channel,
) -> Option<&'a Channel> {
    if is_thread(channel.r#type) {
        channel
            .parent_id
            .and_then(|parent_id| channels.by_id.get(&parent_id))
    } else {
        Some(channel)
    }
}

/// The channel setting copied into a poll when it is created. A thread uses its parent's value.
#[must_use]
pub fn moderators_see_votes(app: &App, channel: Snowflake) -> bool {
    moderators_see_votes_in_channels(&app.channels, channel)
}

pub(super) fn moderators_see_votes_in_channels(
    channels: &Channels,
    channel: Snowflake,
) -> bool {
    let Some(channel) = channels.by_id.get(&channel) else {
        return false;
    };
    if channel.guild_id.is_none() {
        return false;
    }
    let Some(channel) = permission_channel(channels, channel) else {
        return false;
    };
    channel.moderators_see_anonymous_votes
}

fn percent(count: u32, sum: u64) -> u8 {
    if sum == 0 {
        return 0;
    }
    u8::try_from((u64::from(count) * 100 + sum / 2) / sum).unwrap_or(100)
}

/// "{n} votes".
#[must_use]
pub fn vote_count(count: u32) -> String {
    plural(i64::from(count), "vote")
}

fn plural(count: i64, unit: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{s}")
}

/// `formatPollTimeLeft`.
fn time_left(expiry: Timestamp, now: Timestamp) -> String {
    let minutes = expiry.unix_millis().saturating_sub(now.unix_millis()) / 60_000;
    let left = match minutes {
        ..1 => return "Less than a minute left".to_owned(),
        1..60 => plural(minutes, "minute"),
        60..1_440 => plural(minutes / 60, "hour"),
        _ => plural(minutes / 1_440, "day"),
    };
    format!("{left} left")
}

/// A duration of the form: weeks, days or hours, the largest that divides it.
#[must_use]
pub fn duration_label(hours: u16) -> String {
    let hours = i64::from(hours);
    if hours % 168 == 0 {
        plural(hours / 168, "week")
    } else if hours % 24 == 0 {
        plural(hours / 24, "day")
    } else {
        plural(hours, "hour")
    }
}

/// The text without the mark of a small line (`-# `).
#[must_use]
pub fn plain_text(text: &str) -> &str {
    text.strip_prefix("-# ").unwrap_or(text).trim()
}

/// What a closed poll came to, from its result message (`readPollResult`).
#[derive(Clone, Debug, PartialEq)]
pub struct PollResultModel {
    pub question: String,
    /// The answer that beat every other.
    pub winner: Option<PollMedia>,
    pub winner_votes: u32,
    pub total: u32,
}

impl PollResultModel {
    /// The result of `message`, if it is one.
    #[must_use]
    pub fn of(message: &Message) -> Option<Self> {
        if message.r#type != MessageType::PollResult {
            return None;
        }
        let embed = message
            .embeds
            .iter()
            .find(|embed| embed.r#type.as_str() == "poll_result")?;
        let field = |name: &str| {
            embed
                .fields
                .iter()
                .find(|field| field.name == name)
                .map(|field| field.value.as_str())
        };
        let number = |name: &str| {
            field(name)
                .and_then(|value| value.parse().ok())
                .unwrap_or(0)
        };
        let winner = field("victor_answer_id").map(|_| PollMedia {
            text: field("victor_answer_text").unwrap_or_default().to_owned(),
            emoji: field("victor_answer_emoji_name").map(|name| fluxer_proto::ReactionEmoji {
                id: field("victor_answer_emoji_id").and_then(|id| id.parse().ok().map(Snowflake)),
                name: name.to_owned(),
                animated: field("victor_answer_emoji_animated") == Some("true"),
            }),
        });
        Some(Self {
            question: field("poll_question_text").unwrap_or_default().to_owned(),
            winner,
            winner_votes: number("victor_answer_votes"),
            total: number("total_votes"),
        })
    }

    /// The winning answer's emoji.
    #[must_use]
    pub fn emoji(&self) -> Option<EmojiRef> {
        self.winner.as_ref()?.emoji.as_ref().map(emoji_ref)
    }

    #[must_use]
    pub fn title(&self) -> &str {
        match &self.winner {
            Some(winner) => &winner.text,
            None if self.total > 0 => "The results were tied",
            None => "There were no votes",
        }
    }

    /// The line under the title, if anyone voted.
    #[must_use]
    pub fn subtitle(&self) -> Option<String> {
        let percent = percent(self.winner_votes, u64::from(self.total));
        match self.winner {
            Some(_) => Some(format!("Winning answer · {percent}%")),
            None => (self.total > 0).then(|| format!("Tied answers · {percent}% each")),
        }
    }
}

/// What stands for a poll or its result where a message is one line of text.
#[must_use]
pub fn poll_summary(message: &Message) -> Option<String> {
    match &message.poll {
        Some(poll) => Some(format!("Poll: {}", plain_text(&poll.question.text))),
        None => PollResultModel::of(message)
            .map(|result| format!("Poll closed: {}", plain_text(&result.question))),
    }
}

/// Why a poll cannot be posted in a channel now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollBlock {
    /// The channel has no messages of its own, or is the user's personal notes: polls are not
    /// offered.
    Channel,
    /// `SEND_MESSAGES` or `SEND_POLLS` is missing, or the composer is blocked.
    Permission,
    Slowmode,
}

/// Whether the channel takes polls, and this user's.
pub(super) fn channel_block(
    guilds: &Guilds,
    channels: &Channels,
    me: Snowflake,
    channel: &Channel,
) -> Option<PollBlock> {
    if !super::channel_kinds::has_messages(channel)
        || channel.r#type == ChannelType::DmPersonalNotes
    {
        return Some(PollBlock::Channel);
    }
    let allowed = if channel.guild_id.is_none() {
        true
    } else {
        let Some(permission_channel) = permission_channel(channels, channel) else {
            return Some(PollBlock::Permission);
        };
        let send_message = if is_thread(channel.r#type) {
            Permissions::SEND_MESSAGES_IN_THREADS
        } else {
            Permissions::SEND_MESSAGES
        };
        guilds
            .permissions_in(me, permission_channel)
            .contains(send_message | Permissions::SEND_POLLS)
    };
    (!allowed).then_some(PollBlock::Permission)
}

/// Why the user cannot post a poll in `channel` now, for the form and its menu item.
#[must_use]
pub fn poll_block(app: &App, channel: Snowflake) -> Option<PollBlock> {
    let (Some(me), Some(record)) = (app.session.user(), app.channels.by_id.get(&channel)) else {
        return Some(PollBlock::Channel);
    };
    channel_block(&app.guilds, &app.channels, me.id, record)
        .or_else(|| {
            crate::selectors::composer::composer_barrier(app, channel)
                .map(|_| PollBlock::Permission)
        })
        .or_else(|| {
            crate::selectors::voice_note::voice_send_blocked(app, channel)
                .map(|_| PollBlock::Slowmode)
        })
}

/// What is wrong with a poll in the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PollError {
    NoQuestion,
    NoAnswers,
    /// Something is over the instance's limits; the form does not let that happen.
    OverLimit,
}

impl PollError {
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::NoQuestion => "Enter a question.",
            Self::NoAnswers => "Add at least one answer.",
            Self::OverLimit => "This poll is too long.",
        }
    }
}

/// The poll as it is sent: texts trimmed, answers without text left out.
///
/// # Errors
///
/// When there is no question or no answer, or something is over the `limits`.
pub fn prepare_poll(poll: &PollCreate, limits: &ChatLimits) -> Result<PollCreate, PollError> {
    let question = poll.question.text.trim();
    if question.is_empty() {
        return Err(PollError::NoQuestion);
    }
    let answers: Vec<PollCreateAnswer> = poll
        .answers
        .iter()
        .filter(|answer| !answer.poll_media.text.trim().is_empty())
        .map(|answer| PollCreateAnswer {
            poll_media: PollMedia {
                text: answer.poll_media.text.trim().to_owned(),
                emoji: answer.poll_media.emoji.clone(),
            },
        })
        .collect();
    if answers.is_empty() {
        return Err(PollError::NoAnswers);
    }
    let over = |text: &str, max: u32| text.chars().count() > max as usize;
    if over(question, limits.max_poll_question)
        || answers.len() > limits.max_poll_answers as usize
        || answers
            .iter()
            .any(|answer| over(&answer.poll_media.text, limits.max_poll_answer))
        || u32::from(poll.duration) > limits.max_poll_hours
    {
        return Err(PollError::OverLimit);
    }
    Ok(PollCreate {
        question: fluxer_proto::models::PollQuestion {
            text: question.to_owned(),
        },
        answers,
        ..poll.clone()
    })
}

/// The poll limits of the user in `channel`.
#[must_use]
pub fn poll_limits(app: &App, channel: Snowflake) -> ChatLimits {
    resolve_limits(&app.session, &app.guilds, &app.channels, Some(channel))
}

/// The poll of a message that is being sent (`MessageSubmitUtils.ts`).
pub(super) fn pending_poll(
    poll: &PollCreate,
    now: Timestamp,
    moderators_see_votes: bool,
) -> Poll {
    let length = i64::from(poll.duration) * 3_600_000;
    Poll {
        question: poll.question.clone(),
        answers: poll
            .answers
            .iter()
            .zip(1..)
            .map(|(answer, answer_id)| fluxer_proto::models::PollAnswer {
                answer_id,
                poll_media: answer.poll_media.clone(),
            })
            .collect(),
        expiry: Timestamp::from_unix_millis(now.unix_millis().saturating_add(length))
            .unwrap_or(now),
        allow_multiselect: poll.allow_multiselect,
        anonymous_voting: poll.anonymous_voting,
        moderators_see_votes: poll.anonymous_voting && moderators_see_votes,
        results_visibility: poll.results_visibility,
        layout_type: 1,
        results: None,
    }
}

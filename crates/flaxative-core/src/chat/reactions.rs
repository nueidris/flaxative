//! Reactions (Text chat spec §6.2 "Reactions"): optimistic changes waiting for the server,
//! their retries, the reactors list, and the selectors of the reactions row.
//!
//! # How the counts converge
//!
//! A message record's `reactions` are the server's: they change only with the server's
//! answers and gateway events (`messages.rs`), applied so that this user's own reaction is
//! idempotent (`me` says whether it is counted). The user's clicks never touch the record.
//! Each click sets what the user *wants* for one emoji of one message in a [`ReactionOp`],
//! and [`reactions`] shows the record with the wanted state laid over it: the count without
//! the server's `me`, plus one if wanted. An op goes away once the server has done what it
//! asked and the record shows it; a failure drops it, which is the revert. So the shown
//! counts are the server's as soon as nothing is on its way, whatever the order of clicks,
//! answers and echoes (the property test of `tests/chat_reactions.rs`).
//!
//! The server echoes a change as `MESSAGE_REACTION_ADD` (or `_ADD_MANY`, since the client
//! identifies with `DEBOUNCE_MESSAGE_REACTIONS`) or `_REMOVE`. The gateway holds adds for
//! 650 ms and drops an add and its remove that meet in that window
//! (`gw/session/session_dispatch_voice.erl:42-101`), so an echo may never come: an op whose
//! request succeeded waits for its echo at most [`ECHO_GRACE`].
//!
//! Requests go out one per message at a time: `ApiResult::ReactionDone` names the message,
//! not the emoji, so that is how an answer finds its request.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

use fluxer_proto::limits;
use fluxer_proto::models::UserPartial;
use fluxer_proto::{GatewayEvent, Permissions, Reaction, ReactionEmoji, Snowflake};

use super::port::{EmojiRef, PickTarget};
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::effect::ApiRequest;
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::{EffectId, TimerId};
use crate::messages::{MessageRecord, MessageState};

/// Users per page of the reactors modal (`useMessageReactionsState.ts:109-117`).
pub const REACTORS_PAGE: u8 = 100;
/// Retries of a rate-limited request (`ReactionCommands.tsx`, `MAX_RETRIES`).
pub const MAX_RETRIES: u8 = 3;
/// How long a request that succeeded waits for its gateway echo (well past the gateway's
/// 650 ms reaction buffer). After it, the record is taken as the truth.
pub const ECHO_GRACE: Duration = Duration::from_secs(5);
/// The quick reactions when frecency has too few (`EmojiPicker.ts:50`).
pub const DEFAULT_QUICK_REACTIONS: [&str; 4] = ["thumbsup", "ok_hand", "tada", "heart"];
/// Names in a pill's tooltip (`ReactionUtils.ts:33-35`).
const TOOLTIP_NAMES: usize = 3;
/// Users asked for when a pill's tooltip opens (`ReactionTooltip.tsx:85`, `{limit: 3}`).
pub const TOOLTIP_PAGE: u8 = 3;
/// `max_reactions_per_message` when the instance does not say (`LimitConstants.ts`).
const DEFAULT_MAX_REACTIONS: u32 = 30;

/// How many (message, emoji) entries [`ReactionOps::known`] holds before those of messages
/// that are no longer loaded (trimmed history, a channel left) are dropped (#337).
pub const KNOWN_PRUNE_AT: usize = 1024;

/// Reaction changes on their way, the open reactors list, and who is known to have reacted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReactionOps {
    /// What the user wants for an emoji of a message, until the server shows it.
    pub pending: Vec<ReactionOp>,
    /// Moderator removals ("Remove reactions", "Remove all reactions", another user's
    /// reaction). Not optimistic: the gateway's events clear the row.
    pub moderation: Vec<ModerationOp>,
    /// The "View reactions" modal, when open.
    pub reactors: Option<Reactors>,
    /// Why the last click did nothing, for the modal ("Whoa, this is heavy") or a toast.
    /// Cleared by the next reaction action.
    pub refusal: Option<ReactionRefusal>,
    /// Users known to have reacted, per message and emoji key ([`emoji_key`]), oldest
    /// first: from reactor pages and the gateway's events. The tooltip names come from here.
    /// Only loaded messages are recorded, and past [`KNOWN_PRUNE_AT`] entries those of
    /// messages no longer loaded are dropped (#337).
    pub known: HashMap<(Snowflake, String), Vec<UserPartial>>,
    /// The tooltips' fetches of the first reactors, per message and emoji key
    /// (`MessageReactions.getFetchStatus`).
    pub tooltips: HashMap<(Snowflake, String), TooltipFetch>,
}

/// Where a tooltip's fetch of the first reactors stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TooltipFetch {
    /// On its way; the reaction had `count` reactors when it was asked for.
    Pending { request: EffectId, count: u32 },
    /// Answered while the reaction had `count` reactors: a tooltip opened at the same count
    /// asks nothing.
    Done { count: u32 },
    /// Failed: the next opening asks again.
    Failed,
}

/// What the user wants for one emoji of one message, and the request carrying it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReactionOp {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub emoji: ReactionEmoji,
    /// What the user wants: reacted (`PUT`) or not (`DELETE`).
    pub add: bool,
    /// Rate-limited tries of the request in flight (a 429 is retried up to [`MAX_RETRIES`]
    /// times).
    pub attempts: u8,
    /// The request on its way, if any.
    pub request: Option<EffectId>,
    /// What the request on its way asks: `PUT` (`true`) or `DELETE`.
    pub sending: bool,
    /// This user's matching gateway event arrived while the request was on its way.
    pub echoed: bool,
    /// The server answered the last request (`PUT` or `DELETE`) and its echo has not
    /// arrived: what the server has, as far as this client knows.
    pub confirmed: Option<bool>,
    /// The retry after a 429.
    pub retry: Option<TimerId>,
    /// The end of the wait for `confirmed`'s echo.
    pub grace: Option<TimerId>,
}

/// A moderator's removal request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModerationOp {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub removal: Removal,
    pub sent: Option<EffectId>,
    pub attempts: u8,
    pub retry: Option<TimerId>,
}

/// What a moderator removes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Removal {
    /// Another user's reaction (`DELETE …/{emoji}/{user}`).
    User {
        emoji: ReactionEmoji,
        user_id: Snowflake,
    },
    /// Every reaction with this emoji (`DELETE …/{emoji}`).
    Emoji(ReactionEmoji),
    /// Every reaction (`DELETE …/reactions`).
    All,
}

impl ModerationOp {
    fn request(&self) -> ApiRequest {
        let (channel_id, message_id) = (self.channel_id, self.message_id);
        match &self.removal {
            Removal::User { emoji, user_id } => ApiRequest::RemoveUserReaction {
                channel_id,
                message_id,
                emoji: emoji.clone(),
                user_id: *user_id,
            },
            Removal::Emoji(emoji) => ApiRequest::RemoveEmojiReactions {
                channel_id,
                message_id,
                emoji: emoji.clone(),
            },
            Removal::All => ApiRequest::RemoveAllReactions {
                channel_id,
                message_id,
            },
        }
    }
}

/// Why a reaction was not added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReactionRefusal {
    /// The message has `max` distinct emoji (the original's "Whoa, this is heavy" modal).
    TooMany { max: u32 },
    /// A new emoji needs ADD_REACTIONS; another guild's emoji needs USE_EXTERNAL_EMOJIS.
    NoPermission,
}

/// The users who reacted with one emoji, as the modal pages them.
#[derive(Clone, Debug, PartialEq)]
pub struct Reactors {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub emoji: ReactionEmoji,
    pub users: Vec<UserPartial>,
    pub has_more: bool,
    pub loading: Option<EffectId>,
    /// The cursor of the next page (and of the page on its way while `loading`).
    pub next_after: Option<Snowflake>,
}

/// One pill of the reactions row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReactionModel {
    pub emoji: EmojiRef,
    pub count: u32,
    /// This user reacted (or is reacting) with it.
    pub me: bool,
    /// Up to three who reacted, as the client knows them; the tooltip adds "and N others"
    /// from `count`.
    pub tooltip_names: Vec<String>,
    /// The tooltip's names are on their way (the original's spinner).
    pub tooltip_loading: bool,
}

/// The same emoji: a custom one by id, a Unicode one by its characters.
#[must_use]
pub fn same_emoji(a: &ReactionEmoji, b: &ReactionEmoji) -> bool {
    match (a.id, b.id) {
        (Some(x), Some(y)) => x == y,
        (None, None) => a.name == b.name,
        _ => false,
    }
}

/// What identifies an emoji in [`ReactionOps::known`]: the custom emoji's id, or the
/// Unicode emoji.
#[must_use]
pub fn emoji_key(emoji: &ReactionEmoji) -> String {
    match emoji.id {
        Some(id) => id.to_string(),
        None => format!("u:{}", emoji.name),
    }
}

impl ReactionOp {
    fn new(channel_id: Snowflake, message_id: Snowflake, emoji: ReactionEmoji) -> Self {
        Self {
            channel_id,
            message_id,
            emoji,
            add: false,
            attempts: 0,
            request: None,
            sending: false,
            echoed: false,
            confirmed: None,
            retry: None,
            grace: None,
        }
    }

    fn is(&self, message_id: Snowflake, emoji: &ReactionEmoji) -> bool {
        self.message_id == message_id && same_emoji(&self.emoji, emoji)
    }

    fn idle(&self) -> bool {
        self.request.is_none() && self.retry.is_none()
    }

    /// The server does not have (or is not known to have) what the user wants.
    fn needs_request(&self, server_me: bool) -> bool {
        self.add != self.confirmed.unwrap_or(server_me)
    }

    /// Nothing is on its way and the record shows what the user wants.
    fn finished(&self, server_me: bool) -> bool {
        self.idle()
            && !self.needs_request(server_me)
            && self
                .confirmed
                .is_none_or(|confirmed| confirmed == server_me)
    }
}

/// The record's reactions with the user's wishes laid over them: `(emoji, count, me)` with a
/// count of at least one, in the record's order, new emoji last.
fn overlay(
    record: &[Reaction],
    ops: &[ReactionOp],
    message_id: Snowflake,
) -> Vec<(ReactionEmoji, u32, bool)> {
    let mut shown = Vec::with_capacity(record.len() + 1);
    for reaction in record {
        let op = ops.iter().find(|op| op.is(message_id, &reaction.emoji));
        let (count, me) = match op {
            Some(op) => (
                reaction
                    .count
                    .saturating_sub(u32::from(reaction.me))
                    .saturating_add(u32::from(op.add)),
                op.add,
            ),
            None => (reaction.count.max(u32::from(reaction.me)), reaction.me),
        };
        if count > 0 {
            shown.push((reaction.emoji.clone(), count, me));
        }
    }
    for op in ops
        .iter()
        .filter(|op| op.message_id == message_id && op.add)
    {
        if !record
            .iter()
            .any(|reaction| same_emoji(&reaction.emoji, &op.emoji))
        {
            shown.push((op.emoji.clone(), 1, true));
        }
    }
    shown
}

/// A message the server has, by channel and id.
pub(super) fn record<'a>(
    ctx: &ChatCtx<'a>,
    channel_id: Snowflake,
    message_id: Snowflake,
) -> Option<&'a MessageRecord> {
    ctx.messages
        .by_channel
        .get(&channel_id)?
        .items
        .get(&message_id)
        .filter(|record| record.state == MessageState::Sent)
}

/// Whether the server has this user's reaction, as the record says.
fn server_me(ctx: &ChatCtx<'_>, op: &ReactionOp) -> bool {
    record(ctx, op.channel_id, op.message_id).is_some_and(|record| {
        record
            .message
            .reactions
            .iter()
            .any(|reaction| reaction.me && same_emoji(&reaction.emoji, &op.emoji))
    })
}

/// `max_reactions_per_message` for this user in `channel_id`'s guild.
fn max_reactions(ctx: &ChatCtx<'_>, channel_id: Snowflake) -> u32 {
    let Some(config) = ctx.session.limits.as_deref() else {
        return DEFAULT_MAX_REACTIONS;
    };
    let traits = ctx.session.traits();
    let features: BTreeSet<String> = ctx
        .channels
        .by_id
        .get(&channel_id)
        .and_then(|channel| channel.guild_id)
        .and_then(|guild| ctx.guilds.by_id.get(&guild))
        .map(|record| record.guild.features.iter().cloned().collect())
        .unwrap_or_default();
    limits::resolve(config, "max_reactions_per_message", &traits, &features)
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map_or(DEFAULT_MAX_REACTIONS, |value| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "finite, non-negative and clamped to the u32 range"
            )]
            let value = value.floor().min(f64::from(u32::MAX)) as u32;
            value
        })
}

/// The original's backoff: `max(2^n s, retry_after)` for the n-th retry, n from 0.
pub(super) fn backoff(attempt: u8, error: &CoreError) -> Option<Duration> {
    let retry_after = match error {
        CoreError::RateLimited { retry_after } => *retry_after,
        CoreError::Http { status: 429, .. } => Duration::ZERO,
        _ => return None,
    };
    Some(Duration::from_secs(1_u64 << attempt.min(6)).max(retry_after))
}

impl ReactionOps {
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(action) => self.on_action(action, ctx, effects),
            CoreEvent::Api(ApiResult::ReactionDone {
                channel_id,
                message_id,
            }) => self.on_done(*channel_id, *message_id, effects),
            CoreEvent::Api(ApiResult::ReactionUsers {
                channel_id,
                message_id,
                emoji,
                after,
                limit,
                page,
            }) => {
                self.on_page(ctx, *channel_id, *message_id, emoji, &page.items);
                if *limit == TOOLTIP_PAGE && after.is_none() {
                    let key = (*message_id, emoji_key(emoji));
                    if let Some(TooltipFetch::Pending { count, .. }) = self.tooltips.get(&key) {
                        let count = *count;
                        self.tooltips.insert(key, TooltipFetch::Done { count });
                    }
                    return;
                }
                if let Some(reactors) = &mut self.reactors
                    && reactors.channel_id == *channel_id
                    && reactors.message_id == *message_id
                    && same_emoji(&reactors.emoji, emoji)
                    && reactors.loading.is_some()
                    && reactors.next_after == *after
                {
                    reactors.loading = None;
                    for user in &page.items {
                        if !reactors.users.iter().any(|known| known.id == user.id) {
                            reactors.users.push(user.clone());
                        }
                    }
                    reactors.has_more = page.has_more;
                    reactors.next_after = page
                        .next_after
                        .or_else(|| page.items.last().map(|user| user.id));
                }
                return;
            }
            CoreEvent::EffectFailed { id, error } => self.on_failed(*id, error, effects),
            CoreEvent::Timer(id) => self.on_timer(*id),
            CoreEvent::Gateway(event) => {
                if !self.on_gateway(event, ctx) {
                    return;
                }
            }
            _ => return,
        }
        self.settle(ctx, effects);
    }

    fn on_action(&mut self, action: &UserAction, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        match action {
            UserAction::ToggleReaction {
                channel_id,
                message_id,
                emoji,
            } => self.toggle(*channel_id, *message_id, emoji, None, ctx),
            UserAction::PickEmoji {
                target:
                    PickTarget::Reaction {
                        channel_id,
                        message_id,
                    },
                emoji,
                ..
            } => self.toggle(*channel_id, *message_id, &emoji.reaction_emoji(), None, ctx),
            UserAction::RemoveReaction {
                channel_id,
                message_id,
                emoji,
                user_id,
            } => match user_id {
                Some(user_id) if *user_id != ctx.me.id => self.moderate(
                    *channel_id,
                    *message_id,
                    Removal::User {
                        emoji: emoji.clone(),
                        user_id: *user_id,
                    },
                    ctx,
                ),
                _ => self.toggle(*channel_id, *message_id, emoji, Some(false), ctx),
            },
            UserAction::RemoveAllReactions {
                channel_id,
                message_id,
                emoji,
            } => {
                let removal = match emoji {
                    Some(emoji) => Removal::Emoji(emoji.clone()),
                    None => Removal::All,
                };
                self.moderate(*channel_id, *message_id, removal, ctx);
            }
            UserAction::OpenReactors {
                channel_id,
                message_id,
                emoji,
            } => {
                let mut reactors = Reactors {
                    channel_id: *channel_id,
                    message_id: *message_id,
                    emoji: emoji.clone(),
                    users: Vec::new(),
                    has_more: true,
                    loading: None,
                    next_after: None,
                };
                reactors.loading = Some(effects.api(ApiRequest::FetchReactionUsers {
                    channel_id: *channel_id,
                    message_id: *message_id,
                    emoji: emoji.clone(),
                    after: None,
                    limit: REACTORS_PAGE,
                }));
                self.reactors = Some(reactors);
            }
            UserAction::OpenReactionTooltip {
                channel_id,
                message_id,
                emoji,
            } => self.open_tooltip(*channel_id, *message_id, emoji, ctx, effects),
            UserAction::LoadMoreReactors => {
                if let Some(reactors) = &mut self.reactors
                    && reactors.loading.is_none()
                    && reactors.has_more
                {
                    reactors.loading = Some(effects.api(ApiRequest::FetchReactionUsers {
                        channel_id: reactors.channel_id,
                        message_id: reactors.message_id,
                        emoji: reactors.emoji.clone(),
                        after: reactors.next_after,
                        limit: REACTORS_PAGE,
                    }));
                }
            }
            _ => {}
        }
    }

    /// A pill's tooltip opened: fetch its first reactors, unless that is on its way or was
    /// answered at the reaction's current count (`ReactionTooltip.tsx:69-89`).
    fn open_tooltip(
        &mut self,
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: &ReactionEmoji,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let Some(record) = record(ctx, channel_id, message_id) else {
            return;
        };
        let Some(count) = overlay(&record.message.reactions, &self.pending, message_id)
            .into_iter()
            .find(|(shown, _, _)| same_emoji(shown, emoji))
            .map(|(_, count, _)| count)
        else {
            return;
        };
        let key = (message_id, emoji_key(emoji));
        match self.tooltips.get(&key) {
            Some(TooltipFetch::Pending { .. }) => return,
            Some(TooltipFetch::Done { count: known }) if *known == count => return,
            _ => {}
        }
        let request = effects.api(ApiRequest::FetchReactionUsers {
            channel_id,
            message_id,
            emoji: emoji.clone(),
            after: None,
            limit: TOOLTIP_PAGE,
        });
        self.tooltips
            .insert(key, TooltipFetch::Pending { request, count });
    }

    /// A click on a pill or a pick from the reaction picker; `only` makes it a removal
    /// ("Remove reaction" of the user's own).
    fn toggle(
        &mut self,
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: &ReactionEmoji,
        only: Option<bool>,
        ctx: &ChatCtx<'_>,
    ) {
        self.refusal = None;
        let Some(record) = record(ctx, channel_id, message_id) else {
            tracing::debug!(%message_id, "not reacting to a message the client does not have");
            return;
        };
        let shown = overlay(&record.message.reactions, &self.pending, message_id);
        let current = shown.iter().find(|(e, _, _)| same_emoji(e, emoji));
        let me = current.is_some_and(|(_, _, me)| *me);
        let want = only.unwrap_or(!me);
        if want == me {
            return;
        }
        if want && current.is_none() {
            // A new emoji on this message (`MessageReactionService.addReaction`).
            let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
                return;
            };
            if let Some(guild_id) = channel.guild_id {
                let permissions = ctx.guilds.permissions_in(ctx.me.id, channel);
                let external = emoji.id.is_some_and(|id| {
                    !ctx.guilds.by_id.get(&guild_id).is_some_and(|record| {
                        record.guild.emojis.iter().any(|known| known.id == id)
                    })
                });
                if !permissions.contains(Permissions::ADD_REACTIONS)
                    || (external && !permissions.contains(Permissions::USE_EXTERNAL_EMOJIS))
                {
                    self.refusal = Some(ReactionRefusal::NoPermission);
                    return;
                }
            }
            let max = max_reactions(ctx, channel_id);
            if u32::try_from(shown.len()).unwrap_or(u32::MAX) >= max {
                self.refusal = Some(ReactionRefusal::TooMany { max });
                return;
            }
        }
        let index = match self.pending.iter().position(|op| op.is(message_id, emoji)) {
            Some(index) => index,
            None => {
                self.pending
                    .push(ReactionOp::new(channel_id, message_id, emoji.clone()));
                self.pending.len() - 1
            }
        };
        self.pending[index].add = want;
    }

    fn moderate(
        &mut self,
        channel_id: Snowflake,
        message_id: Snowflake,
        removal: Removal,
        ctx: &ChatCtx<'_>,
    ) {
        self.refusal = None;
        let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
            return;
        };
        if channel.guild_id.is_some()
            && !ctx
                .guilds
                .permissions_in(ctx.me.id, channel)
                .contains(Permissions::MANAGE_MESSAGES)
        {
            tracing::debug!("not removing reactions without MANAGE_MESSAGES");
            return;
        }
        self.moderation.push(ModerationOp {
            channel_id,
            message_id,
            removal,
            sent: None,
            attempts: 0,
            retry: None,
        });
    }

    /// The request on its way for `message_id` succeeded.
    fn on_done(&mut self, channel_id: Snowflake, message_id: Snowflake, effects: &mut Effects<'_>) {
        if let Some(op) = self.pending.iter_mut().find(|op| {
            op.channel_id == channel_id && op.message_id == message_id && op.request.is_some()
        }) {
            op.request = None;
            op.attempts = 0;
            if std::mem::take(&mut op.echoed) {
                op.confirmed = None;
            } else {
                op.confirmed = Some(op.sending);
                op.grace = Some(effects.schedule(ECHO_GRACE));
            }
            return;
        }
        if let Some(index) = self.moderation.iter().position(|op| {
            op.channel_id == channel_id && op.message_id == message_id && op.sent.is_some()
        }) {
            self.moderation.remove(index);
        }
    }

    fn on_failed(&mut self, id: EffectId, error: &CoreError, effects: &mut Effects<'_>) {
        if let Some(index) = self.pending.iter().position(|op| op.request == Some(id)) {
            let op = &mut self.pending[index];
            op.request = None;
            match backoff(op.attempts, error).filter(|_| op.attempts < MAX_RETRIES) {
                Some(wait) => {
                    op.attempts += 1;
                    op.retry = Some(effects.schedule(wait));
                }
                None => {
                    tracing::debug!(%error, "reaction request failed; reverting");
                    if matches!(error, CoreError::Http { status: 400, code: Some(code), .. } if code == "MAX_REACTIONS")
                    {
                        // The server's limit may be the instance's, not the client's guess.
                        self.refusal = Some(ReactionRefusal::TooMany {
                            max: DEFAULT_MAX_REACTIONS,
                        });
                    }
                    // The record holds what the server has: dropping the wish is the revert.
                    self.pending.remove(index);
                }
            }
            return;
        }
        if let Some(index) = self.moderation.iter().position(|op| op.sent == Some(id)) {
            let op = &mut self.moderation[index];
            op.sent = None;
            match backoff(op.attempts, error).filter(|_| op.attempts < MAX_RETRIES) {
                Some(wait) => {
                    op.attempts += 1;
                    op.retry = Some(effects.schedule(wait));
                }
                None => {
                    tracing::debug!(%error, "reaction removal failed");
                    self.moderation.remove(index);
                }
            }
            return;
        }
        if let Some(fetch) = self
            .tooltips
            .values_mut()
            .find(|fetch| matches!(fetch, TooltipFetch::Pending { request, .. } if *request == id))
        {
            tracing::debug!(%error, "a reaction tooltip's reactors failed to load");
            *fetch = TooltipFetch::Failed;
            return;
        }
        if let Some(reactors) = &mut self.reactors
            && reactors.loading == Some(id)
        {
            // The next "load more" asks again.
            reactors.loading = None;
        }
    }

    fn on_timer(&mut self, id: TimerId) {
        for op in &mut self.pending {
            if op.retry == Some(id) {
                op.retry = None;
            }
            if op.grace == Some(id) {
                op.grace = None;
                // The echo did not come (the gateway may have dropped it): the record is
                // the truth now.
                op.confirmed = None;
            }
        }
        for op in &mut self.moderation {
            if op.retry == Some(id) {
                op.retry = None;
            }
        }
    }

    /// Notes this user's echoes and the clears. Returns whether the event is about
    /// reactions.
    fn on_gateway(&mut self, event: &GatewayEvent, ctx: &ChatCtx<'_>) -> bool {
        let me = ctx.me.id;
        match event {
            GatewayEvent::ReactionAdd(reaction) => {
                let user = reaction
                    .member
                    .as_ref()
                    .and_then(|member| member.user.full())
                    .or_else(|| ctx.users.get(reaction.user_id));
                self.remember(
                    ctx,
                    reaction.channel_id,
                    reaction.message_id,
                    &reaction.emoji,
                    reaction.user_id,
                    user,
                );
                if reaction.user_id == me {
                    self.on_echo(reaction.message_id, &reaction.emoji, true);
                }
            }
            GatewayEvent::ReactionAddMany(many) => {
                for entry in &many.reactions {
                    let user = entry
                        .member
                        .as_ref()
                        .and_then(|member| member.user.full())
                        .or_else(|| ctx.users.get(entry.user_id));
                    self.remember(
                        ctx,
                        many.channel_id,
                        many.message_id,
                        &entry.emoji,
                        entry.user_id,
                        user,
                    );
                    if entry.user_id == me {
                        self.on_echo(many.message_id, &entry.emoji, true);
                    }
                }
            }
            GatewayEvent::ReactionRemove(reaction) => {
                if let Some(users) = self
                    .known
                    .get_mut(&(reaction.message_id, emoji_key(&reaction.emoji)))
                {
                    users.retain(|user| user.id != reaction.user_id);
                }
                if reaction.user_id == me {
                    self.on_echo(reaction.message_id, &reaction.emoji, false);
                }
            }
            GatewayEvent::ReactionRemoveEmoji {
                message_id, emoji, ..
            } => {
                self.known.remove(&(*message_id, emoji_key(emoji)));
                self.tooltips.remove(&(*message_id, emoji_key(emoji)));
                self.on_clear(*message_id, Some(emoji));
            }
            GatewayEvent::ReactionRemoveAll { message_id, .. } => {
                self.known.retain(|(message, _), _| message != message_id);
                self.tooltips
                    .retain(|(message, _), _| message != message_id);
                self.on_clear(*message_id, None);
            }
            GatewayEvent::Ready(_) => {
                // A new session: the records are fetched again, so what the server
                // confirmed earlier is in them.
                self.known.clear();
                self.tooltips.clear();
                for op in &mut self.pending {
                    op.confirmed = None;
                    op.grace = None;
                }
            }
            GatewayEvent::MessageDelete { id, .. } => {
                self.known.retain(|(message, _), _| message != id);
                self.tooltips.retain(|(message, _), _| message != id);
            }
            _ => return false,
        }
        true
    }

    /// Notes a reactor of a gateway event, for a loaded message only: the reactions of
    /// messages never loaded are not kept (#337).
    fn remember(
        &mut self,
        ctx: &ChatCtx<'_>,
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: &ReactionEmoji,
        user_id: Snowflake,
        user: Option<&UserPartial>,
    ) {
        if record(ctx, channel_id, message_id).is_none() {
            return;
        }
        let Some(user) = user.filter(|user| user.id == user_id) else {
            return;
        };
        let users = self
            .known
            .entry((message_id, emoji_key(emoji)))
            .or_default();
        if !users.iter().any(|known| known.id == user_id) {
            users.push(user.clone());
        }
        self.bound_known(ctx);
    }

    /// Past [`KNOWN_PRUNE_AT`] entries, drops those of messages that are no longer loaded.
    fn bound_known(&mut self, ctx: &ChatCtx<'_>) {
        if self.known.len() <= KNOWN_PRUNE_AT {
            return;
        }
        let loaded: HashSet<Snowflake> = ctx
            .messages
            .by_channel
            .values()
            .flat_map(|channel| channel.items.keys().copied())
            .collect();
        self.known
            .retain(|(message, _), _| loaded.contains(message));
    }

    /// This user's own reaction changed on the server (from this client or another one).
    fn on_echo(&mut self, message_id: Snowflake, emoji: &ReactionEmoji, add: bool) {
        let Some(op) = self.pending.iter_mut().find(|op| op.is(message_id, emoji)) else {
            return;
        };
        if op.request.is_some() && op.sending == add {
            op.echoed = true;
        } else if op.confirmed == Some(add) {
            op.confirmed = None;
            op.grace = None;
        }
    }

    /// A moderator cleared an emoji (or everything) of a message.
    fn on_clear(&mut self, message_id: Snowflake, emoji: Option<&ReactionEmoji>) {
        for op in &mut self.pending {
            if op.message_id != message_id
                || emoji.is_some_and(|emoji| !same_emoji(emoji, &op.emoji))
            {
                continue;
            }
            // A request the server has not handled yet lands after the clear; anything
            // it handled before is cleared, and the user's wish with it.
            if op.request.is_some() && !op.echoed {
                continue;
            }
            op.add = false;
            op.echoed = false;
            op.confirmed = None;
            op.grace = None;
        }
    }

    /// Drops what is finished, then sends the next request of each message that has none
    /// on its way.
    fn settle(&mut self, ctx: &ChatCtx<'_>, effects: &mut Effects<'_>) {
        self.pending.retain(|op| {
            let exists = record(ctx, op.channel_id, op.message_id).is_some();
            // A message that is gone (deleted, or history reloaded) takes its wishes with
            // it once nothing is on its way.
            !(op.finished(server_me(ctx, op)) || (!exists && op.idle()))
        });
        let mut messages: Vec<(Snowflake, Snowflake)> = self
            .pending
            .iter()
            .map(|op| (op.channel_id, op.message_id))
            .chain(
                self.moderation
                    .iter()
                    .map(|op| (op.channel_id, op.message_id)),
            )
            .collect();
        messages.sort_unstable();
        messages.dedup();
        for (channel_id, message_id) in messages {
            self.pump(channel_id, message_id, ctx, effects);
        }
    }

    fn pump(
        &mut self,
        channel_id: Snowflake,
        message_id: Snowflake,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        let mine = |op_channel: Snowflake, op_message: Snowflake| {
            op_channel == channel_id && op_message == message_id
        };
        let busy = self
            .pending
            .iter()
            .any(|op| mine(op.channel_id, op.message_id) && op.request.is_some())
            || self
                .moderation
                .iter()
                .any(|op| mine(op.channel_id, op.message_id) && op.sent.is_some());
        if busy {
            return;
        }
        for index in 0..self.pending.len() {
            let op = &self.pending[index];
            if !mine(op.channel_id, op.message_id)
                || !op.idle()
                || !op.needs_request(server_me(ctx, op))
            {
                continue;
            }
            let op = &mut self.pending[index];
            let request = if op.add {
                ApiRequest::AddReaction {
                    channel_id,
                    message_id,
                    emoji: op.emoji.clone(),
                }
            } else {
                ApiRequest::RemoveOwnReaction {
                    channel_id,
                    message_id,
                    emoji: op.emoji.clone(),
                }
            };
            op.sending = op.add;
            op.echoed = false;
            op.request = Some(effects.api(request));
            return;
        }
        if let Some(op) = self.moderation.iter_mut().find(|op| {
            mine(op.channel_id, op.message_id) && op.sent.is_none() && op.retry.is_none()
        }) {
            op.sent = Some(effects.api(op.request()));
        }
    }

    /// A page of reactors arrived: the tooltip may name them.
    fn on_page(
        &mut self,
        ctx: &ChatCtx<'_>,
        channel_id: Snowflake,
        message_id: Snowflake,
        emoji: &ReactionEmoji,
        users: &[UserPartial],
    ) {
        if record(ctx, channel_id, message_id).is_none() {
            return;
        }
        let known = self
            .known
            .entry((message_id, emoji_key(emoji)))
            .or_default();
        for user in users {
            if !known.iter().any(|seen| seen.id == user.id) {
                known.push(user.clone());
            }
        }
        self.bound_known(ctx);
    }
}

/// The emoji as the pickers and the row name it.
pub(crate) fn emoji_ref(emoji: &ReactionEmoji) -> EmojiRef {
    match emoji.id {
        Some(id) => EmojiRef::Custom {
            id,
            name: emoji.name.clone(),
            animated: emoji.animated,
        },
        None => EmojiRef::Unicode(emoji.name.clone()),
    }
}

/// The reactions row of a message: the server's counts with this user's changes on their
/// way already applied (Text chat spec §3.5, §6.2). Empty for a message the client does not
/// have.
#[must_use]
pub fn reactions(app: &App, channel_id: Snowflake, message_id: Snowflake) -> Vec<ReactionModel> {
    let Some(record) = app
        .messages
        .by_channel
        .get(&channel_id)
        .and_then(|channel| channel.items.get(&message_id))
    else {
        return Vec::new();
    };
    let guild = app
        .channels
        .by_id
        .get(&channel_id)
        .and_then(|channel| channel.guild_id);
    let ops = &app.chat.reactions;
    overlay(&record.message.reactions, &ops.pending, message_id)
        .into_iter()
        .map(|(emoji, count, me)| {
            let tooltip_names = ops
                .known
                .get(&(message_id, emoji_key(&emoji)))
                .map(|users| {
                    users
                        .iter()
                        .take(TOOLTIP_NAMES)
                        .map(|user| reactor_name(app, user, guild))
                        .collect()
                })
                .unwrap_or_default();
            let tooltip_loading = matches!(
                ops.tooltips.get(&(message_id, emoji_key(&emoji))),
                Some(TooltipFetch::Pending { .. })
            );
            ReactionModel {
                emoji: emoji_ref(&emoji),
                count,
                me,
                tooltip_names,
                tooltip_loading,
            }
        })
        .collect()
}

/// The guild nickname, else the display name, else the username (`NicknameUtils`).
fn reactor_name(app: &App, user: &UserPartial, guild: Option<Snowflake>) -> String {
    let nick = guild
        .and_then(|guild| app.guilds.by_id.get(&guild))
        .and_then(|record| record.members.get(&user.id))
        .and_then(|member| member.nick.as_deref());
    [
        nick,
        user.global_name.as_deref(),
        Some(user.username.as_str()),
    ]
    .into_iter()
    .flatten()
    .find(|name| !name.is_empty())
    .unwrap_or_default()
    .to_owned()
}

/// The quick reactions of the hover bar (3) and the context menu (4): favorite emoji in
/// preference order, then usable emoji by frecency, then [`DEFAULT_QUICK_REACTIONS`]
/// (`Emoji.ts:391-416`). Custom emoji are filtered through the target channel's availability.
///
/// The store has no clock, so frecency is scored as of the latest recorded use.
#[must_use]
pub fn quick_reactions(app: &App, channel_id: Option<Snowflake>, n: usize) -> Vec<EmojiRef> {
    let expressions = &app.chat.expressions;
    let dataset = flaxative_emoji::dataset();
    let unicode = |name: &str| {
        dataset
            .by_name(name)
            .map(|emoji| EmojiRef::Unicode(emoji.with_skin(expressions.skin_tone).into_owned()))
    };
    let custom = |guild: Snowflake, id: Snowflake| {
        let in_expressions = expressions
            .guild_emojis
            .get(&guild)
            .and_then(|emojis| emojis.iter().find(|emoji| emoji.id == id));
        let in_guild = || {
            app.guilds
                .by_id
                .get(&guild)
                .and_then(|record| record.guild.emojis.iter().find(|emoji| emoji.id == id))
        };
        in_expressions
            .or_else(in_guild)
            .map(|emoji| EmojiRef::Custom {
                id: emoji.id,
                name: emoji.name.clone(),
                animated: emoji.animated,
            })
    };
    let now = expressions
        .frecency
        .entries()
        .values()
        .map(|(_, last)| *last)
        .max()
        .unwrap_or(0);
    let resolve = |key: &str| {
        if let Some(name) = key.strip_prefix("unicode:") {
            unicode(name)
        } else {
            let rest = key.strip_prefix("custom:")?;
            let (guild, id) = rest.split_once(':')?;
            custom(Snowflake(guild.parse().ok()?), Snowflake(id.parse().ok()?))
        }
    };
    let favorites = expressions.favorite_emojis.iter().filter_map(|key| resolve(key));
    let used = expressions
        .frecency
        .top(expressions.frecency.len(), now)
        .into_iter()
        .filter_map(|key| resolve(&key));
    let defaults = DEFAULT_QUICK_REACTIONS.into_iter().filter_map(unicode);
    let mut quick: Vec<EmojiRef> = Vec::with_capacity(n);
    for emoji in favorites.chain(used).chain(defaults) {
        if quick.len() >= n {
            break;
        }
        if super::expressions::usable(app, &emoji, channel_id)
            != super::expressions::Usability::Yes
        {
            continue;
        }
        if !quick.contains(&emoji) {
            quick.push(emoji);
        }
    }
    quick
}

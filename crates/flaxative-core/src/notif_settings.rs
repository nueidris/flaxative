//! Notification settings and mutes (Daily use spec §3.4, §6.2 "Mute state").
//!
//! The user's `UserGuildSettings` by guild, and by `@me` for direct messages, where a DM's
//! mute is the override of its channel. Every consumer (read state, sidebar, guild rail,
//! notifications, quick switcher, keyboard navigation) asks the selectors of this module;
//! none reads the raw settings.
//!
//! As the original (`feat/user/state/UserGuildSettings.ts`,
//! `feat/user/commands/UserGuildSettingsCommands.ts`):
//!
//! - `READY`, `USER_GUILD_SETTINGS_UPDATE` and the answer to a write replace a scope's
//!   settings whole, with this client's writes still on their way and its changes not sent
//!   yet shown on top until their own answers come (#559). Mutes whose `end_time` has passed are dropped as they arrive, and every
//!   mute still running gets a timer that unmutes it locally when it ends; nothing is
//!   written back for an expiry.
//! - The mute and unmute of the menus are written at once
//!   ([`UserAction::Mute`], [`UserAction::Unmute`]); the changes of the "Notification
//!   settings" modal ([`UserAction::SetGuildNotifications`]) are shown at once and sent
//!   together [`DEBOUNCE`] after the last one. A guild mute sends `{muted, mute_config}`
//!   only; a channel, category or DM change sends the **whole** `channel_overrides` map,
//!   because the server replaces it (`null` when it is empty).
//! - A write that fails puts the scope back to the server's last word, with the other writes
//!   on their way and the changes not sent yet on top (the original only logs the failure).
//!
//! `selected_time_window` is in milliseconds, as the original sends it (spec §17 Q10).
//!
//! The store has no clock of its own: [`NotifSettings`] reads the system clock through
//! [`Clock`], which tests fix with [`NotifSettings::set_clock`].
//!
//! Daily use 13 decides mentions ([`mentions_me`]), thread levels and whether a guild hides
//! its muted channels; Daily use 17 the collapsed categories ([`is_collapsed`]: the category
//! override's `collapsed`, written with the modal's changes 3 s after the last one, like
//! "Hide muted channels" of the guild menu).

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fluxer_proto::models::{
    ChannelOverride, MessageNotifications, MuteConfig, RelationshipType, ThreadMemberFlags,
    UserGuildSettings, UserGuildSettingsPatch,
};
use fluxer_proto::{Channel, ChannelType, GatewayEvent, Message, Snowflake, Timestamp};
use time::UtcOffset;

use crate::app::App;
use crate::channels::Channels;
use crate::effect::{ApiRequest, Effects};
use crate::event::{
    ApiResult, CoreEvent, GuildKey, GuildNotifChange, MuteDuration, MuteTarget, OverrideChange,
    UserAction,
};
use crate::ids::{EffectId, TimerId};
use crate::selectors::settings_pages;
use crate::time::TimeSettings;

/// How long the modal's changes wait for one another before they are sent
/// (`UserGuildSettingsCommands.ts:101-123`).
pub const DEBOUNCE: Duration = Duration::from_secs(3);

/// Where the store reads the time to start, end and show mutes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Clock {
    /// The system clock.
    #[default]
    System,
    /// Always this instant (tests, recordings).
    Fixed(Timestamp),
    /// Always this wall time, and this monotonic count ([`Clock::monotonic`]) apart from it:
    /// a test of a step of the system clock, which moves the one and not the other (#1517).
    Stepped {
        wall: Timestamp,
        monotonic: Duration,
    },
}

impl Clock {
    /// The time now.
    #[must_use]
    pub fn now(self) -> Timestamp {
        match self {
            Self::Fixed(at) | Self::Stepped { wall: at, .. } => at,
            Self::System => {
                let millis = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |since| {
                        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
                    });
                Timestamp::from_unix_millis(millis).unwrap_or(Timestamp::UNIX_EPOCH)
            }
        }
    }

    /// The time on a monotonic count from an arbitrary start, which a step of the system
    /// clock (NTP, a manual change, a resume that jumps) never moves: what a rate limit counts
    /// on (#1517). A fixed clock's is its instant, so a test that moves the clock moves both.
    #[must_use]
    pub fn monotonic(self) -> Duration {
        match self {
            Self::Fixed(at) => Duration::from_millis(u64::try_from(at.unix_millis()).unwrap_or(0)),
            Self::Stepped { monotonic, .. } => monotonic,
            Self::System => {
                static START: OnceLock<Instant> = OnceLock::new();
                START.get_or_init(Instant::now).elapsed()
            }
        }
    }
}

/// The notification settings the server sent, by guild and `@me`, with the changes the
/// user made since on top.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotifSettings {
    /// The settings of each guild, and of direct messages ([`GuildKey::Me`]), as shown. A
    /// guild without an entry has the original's defaults ([`UserGuildSettings::default`]).
    pub by_guild: HashMap<GuildKey, UserGuildSettings>,
    /// The server's last word for each scope: what a failed write goes back to.
    confirmed: HashMap<GuildKey, UserGuildSettings>,
    /// The modal's changes not sent yet, and the timer that sends them.
    pending: HashMap<GuildKey, Pending>,
    /// The writes on their way, at most one per scope: their scope and what they write.
    /// Shown on top of the server's word until their answer comes (#559).
    in_flight: BTreeMap<EffectId, (GuildKey, UserGuildSettingsPatch)>,
    /// The writes of a scope made while its last one was on its way, merged: sent when that
    /// one is answered, so that the server applies them in the order they were made, and
    /// shown on top of it until then. Two writes sent at once could be applied in the other
    /// order, and the older override map then replaced the newer one on the server: a
    /// channel unmuted, then its category muted, ended with the category not muted.
    queued: HashMap<GuildKey, UserGuildSettingsPatch>,
    /// The mute expiry timers.
    timers: HashMap<TimerId, MuteTimer>,
    clock: Clock,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Pending {
    patch: UserGuildSettingsPatch,
    timer: TimerId,
}

/// A mute that ends at `end_time`: the scope's own (`channel: None`) or a channel
/// override's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MuteTimer {
    key: GuildKey,
    channel: Option<Snowflake>,
    end_time: Timestamp,
}

/// How long something stays muted, for the "Muted until …" hint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MuteState {
    /// When the mute ends; `None` until it is turned back on.
    pub end_time: Option<Timestamp>,
}

impl NotifSettings {
    /// Reads the time from `clock` from now on.
    pub fn set_clock(&mut self, clock: Clock) {
        self.clock = clock;
    }

    /// Where the time is read from: the clock last set, or the system's.
    #[must_use]
    pub fn clock(&self) -> Clock {
        self.clock
    }

    /// The time now, as the [`Clock`] tells it.
    #[must_use]
    pub fn now(&self) -> Timestamp {
        self.clock.now()
    }

    /// The store's clock on its monotonic count ([`Clock::monotonic`]).
    #[must_use]
    pub fn monotonic(&self) -> Duration {
        self.clock.monotonic()
    }

    /// The settings of `key` as shown, if the server sent any or the user changed them.
    #[must_use]
    pub fn get(&self, key: GuildKey) -> Option<&UserGuildSettings> {
        self.by_guild.get(&key)
    }

    /// Sees every event of a logged-in store.
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::Gateway(GatewayEvent::Ready(ready)) => {
                self.by_guild.clear();
                self.confirmed.clear();
                self.pending.clear();
                self.in_flight.clear();
                self.queued.clear();
                self.timers.clear();
                for settings in &ready.user_guild_settings {
                    self.receive(settings.clone(), effects);
                }
            }
            CoreEvent::Gateway(GatewayEvent::UserGuildSettingsUpdate(settings)) => {
                self.receive(settings.clone(), effects);
            }
            CoreEvent::Api(ApiResult::GuildSettingsPatched(settings)) => {
                let key = GuildKey::from(settings.guild_id);
                // The answer carries no request id: the scope's one write on its way is done.
                if let Some(id) = self
                    .in_flight
                    .iter()
                    .find_map(|(id, (scope, _))| (*scope == key).then_some(*id))
                {
                    self.in_flight.remove(&id);
                }
                self.receive((**settings).clone(), effects);
                self.send_queued(key, effects);
            }
            CoreEvent::User(UserAction::Mute(target, duration)) => {
                self.mute(channels, *target, Some(*duration), effects);
            }
            CoreEvent::User(UserAction::Unmute(target)) => {
                self.mute(channels, *target, None, effects);
            }
            CoreEvent::User(UserAction::SetGuildNotifications { guild, change }) => {
                self.change(*guild, *change, effects);
            }
            CoreEvent::User(UserAction::SetHideMutedChannels { guild_id, hide }) => {
                self.hide_muted(*guild_id, *hide, effects);
            }
            CoreEvent::User(UserAction::ToggleCategory { channel_id }) => {
                self.toggle_category(channels, *channel_id, effects);
            }
            CoreEvent::User(UserAction::CollapseAllCategories { guild_id, collapse }) => {
                self.collapse_all(channels, *guild_id, *collapse, effects);
            }
            CoreEvent::Timer(id) => self.timer(*id, effects),
            CoreEvent::EffectFailed { id, error } => {
                if let Some((key, _)) = self.in_flight.remove(id) {
                    tracing::warn!(?key, %error, "a notification settings write failed; reverting");
                    self.revert(key, effects);
                    self.send_queued(key, effects);
                }
            }
            _ => {}
        }
    }

    /// The server's settings for a scope replace the stored ones; the writes still on their
    /// way (#559) and the changes not sent yet stay on top. Settings older than the server's
    /// last word (a lower `version`) are dropped: the echo of a write that comes on the
    /// gateway after the answer to the next write would otherwise undo that write until its
    /// own echo came.
    fn receive(&mut self, settings: UserGuildSettings, effects: &mut Effects<'_>) {
        let key = GuildKey::from(settings.guild_id);
        let known = self.confirmed.get(&key).and_then(|known| known.version);
        let base = match (known, settings.version) {
            (Some(known), Some(version)) if version < known => {
                tracing::debug!(?key, version, known, "older notification settings dropped");
                self.confirmed.get(&key).cloned().unwrap_or(settings)
            }
            _ => {
                let settings = sanitize(settings, self.now());
                self.confirmed.insert(key, settings.clone());
                settings
            }
        };
        let shown = self.with_local_changes(key, base);
        self.show(key, shown, effects);
    }

    /// `settings` with what this client changed in `key` and the server has not answered
    /// yet on top: the write on its way, the writes waiting for its answer, then the changes
    /// not sent yet. As the original keeps its pending state over an answer: the answer to
    /// the first of two writes does not hide the second until its own answer comes (#559).
    fn with_local_changes(
        &self,
        key: GuildKey,
        mut settings: UserGuildSettings,
    ) -> UserGuildSettings {
        for (scope, patch) in self.in_flight.values() {
            if *scope == key {
                apply_patch(&mut settings, patch);
            }
        }
        if let Some(queued) = self.queued.get(&key) {
            apply_patch(&mut settings, queued);
        }
        if let Some(pending) = self.pending.get(&key) {
            apply_patch(&mut settings, &pending.patch);
        }
        settings
    }

    /// Shows `settings` for `key`, dropping ended mutes and timing the others.
    fn show(&mut self, key: GuildKey, settings: UserGuildSettings, effects: &mut Effects<'_>) {
        let now = self.now();
        let settings = sanitize(settings, now);
        let mut ends = Vec::new();
        if let Some(end_time) = running_end(settings.muted, settings.mute_config.as_ref()) {
            ends.push((None, end_time));
        }
        for (channel, over) in &settings.channel_overrides {
            if let Some(end_time) = running_end(over.muted, over.mute_config.as_ref()) {
                ends.push((Some(*channel), end_time));
            }
        }
        for (channel, end_time) in ends {
            let timer = MuteTimer {
                key,
                channel,
                end_time,
            };
            if self.timers.values().any(|known| *known == timer) {
                continue;
            }
            let millis = end_time.unix_millis().saturating_sub(now.unix_millis());
            let after = Duration::from_millis(u64::try_from(millis).unwrap_or(0));
            let id = effects.schedule(after);
            self.timers.insert(id, timer);
        }
        self.by_guild.insert(key, settings);
    }

    /// The settings of `key` as shown, or the defaults of that scope.
    fn current(&self, key: GuildKey) -> UserGuildSettings {
        self.by_guild
            .get(&key)
            .cloned()
            .unwrap_or_else(|| defaults(key))
    }

    /// A menu's mute (`duration`) or unmute (`None`) of `target`, written at once.
    fn mute(
        &mut self,
        channels: &Channels,
        target: MuteTarget,
        duration: Option<MuteDuration>,
        effects: &mut Effects<'_>,
    ) {
        let (muted, mute_config) = match duration {
            None => (false, None),
            Some(duration) => (true, self.mute_config(duration)),
        };
        let set_mute = |over: &mut ChannelOverride| {
            over.muted = muted;
            over.mute_config = mute_config;
        };
        let (key, patch) = match target {
            MuteTarget::Guild(guild_id) => (
                GuildKey::Guild(guild_id),
                UserGuildSettingsPatch {
                    muted: Some(muted),
                    mute_config: Some(mute_config),
                    ..UserGuildSettingsPatch::default()
                },
            ),
            MuteTarget::Category(channel_id) | MuteTarget::Channel(channel_id) => {
                let Some(channel) = channels.by_id.get(&channel_id) else {
                    tracing::debug!(%channel_id, "not muting an unknown channel");
                    return;
                };
                let key = scope_of(channel);
                (key, self.override_patch(key, channel_id, set_mute))
            }
            MuteTarget::Dm(channel_id) => (
                GuildKey::Me,
                self.override_patch(GuildKey::Me, channel_id, set_mute),
            ),
        };
        self.change_locally(key, &patch, effects);
        // Immediate: whatever the modal had waiting goes with it.
        let mut body = self
            .pending
            .remove(&key)
            .map(|pending| pending.patch)
            .unwrap_or_default();
        merge(&mut body, patch);
        self.send(key, body, effects);
    }

    /// `{selected_time_window, end_time}` for a mute of `duration` starting now; `None`
    /// until turned back on (`MuteOptions.ts` `createMuteConfig`).
    fn mute_config(&self, duration: MuteDuration) -> Option<MuteConfig> {
        let length = duration.as_duration()?;
        let window = i64::try_from(length.as_millis()).unwrap_or(i64::MAX);
        let end_time = Timestamp::from_unix_millis(self.now().unix_millis().saturating_add(window));
        Some(MuteConfig {
            end_time,
            selected_time_window: window,
        })
    }

    /// The whole override map of `key` with `edit` made to `channel_id`'s override (the
    /// original's defaults when it has none).
    fn override_patch(
        &self,
        key: GuildKey,
        channel_id: Snowflake,
        edit: impl FnOnce(&mut ChannelOverride),
    ) -> UserGuildSettingsPatch {
        let mut overrides = self.current(key).channel_overrides;
        edit(overrides.entry(channel_id).or_default());
        overrides_patch(overrides)
    }

    /// A change of the "Notification settings" modal: shown at once, sent with the others
    /// [`DEBOUNCE`] after the last one.
    fn change(&mut self, key: GuildKey, change: GuildNotifChange, effects: &mut Effects<'_>) {
        let none = UserGuildSettingsPatch::default();
        let patch = match change {
            GuildNotifChange::Level(level) => UserGuildSettingsPatch {
                message_notifications: Some(level),
                ..none
            },
            GuildNotifChange::SuppressEveryone(value) => UserGuildSettingsPatch {
                suppress_everyone: Some(value),
                ..none
            },
            GuildNotifChange::SuppressRoles(value) => UserGuildSettingsPatch {
                suppress_roles: Some(value),
                ..none
            },
            GuildNotifChange::MobilePush(value) => UserGuildSettingsPatch {
                mobile_push: Some(value),
                ..none
            },
            GuildNotifChange::Mute(muted) => UserGuildSettingsPatch {
                muted: Some(muted),
                ..none
            },
            GuildNotifChange::Override {
                channel_id,
                change: OverrideChange::Add,
            } => {
                // `handleAddOverride`: an existing override stays as it is.
                if self
                    .current(key)
                    .channel_overrides
                    .contains_key(&channel_id)
                {
                    return;
                }
                self.override_patch(key, channel_id, |_| {})
            }
            GuildNotifChange::Override {
                channel_id,
                change: OverrideChange::Level(level),
            } => self.override_patch(key, channel_id, |over| {
                over.message_notifications = level;
            }),
            GuildNotifChange::Override {
                channel_id,
                change: OverrideChange::Mute(muted),
            } => self.override_patch(key, channel_id, |over| over.muted = muted),
            GuildNotifChange::RemoveOverride { channel_id } => {
                let mut overrides = self.current(key).channel_overrides;
                if overrides.remove(&channel_id).is_none() {
                    return;
                }
                overrides_patch(overrides)
            }
        };
        self.queue(key, patch, effects);
    }

    /// "Hide muted channels" of the guild menu (`toggleHideMutedChannels`): not immediate,
    /// and nothing when it is so already.
    fn hide_muted(&mut self, guild_id: Snowflake, hide: bool, effects: &mut Effects<'_>) {
        let key = GuildKey::Guild(guild_id);
        if self.current(key).hide_muted_channels == hide {
            return;
        }
        let patch = UserGuildSettingsPatch {
            hide_muted_channels: Some(hide),
            ..UserGuildSettingsPatch::default()
        };
        self.queue(key, patch, effects);
    }

    /// A click on a category, or its "Collapse category" / "Expand category"
    /// (`toggleChannelCollapsed`): the override's `collapsed` flipped, the whole map written
    /// with the other waiting changes.
    fn toggle_category(
        &mut self,
        channels: &Channels,
        category: Snowflake,
        effects: &mut Effects<'_>,
    ) {
        let Some(record) = channels.by_id.get(&category).filter(|c| is_category(c)) else {
            tracing::debug!(%category, "not collapsing what is not a known category");
            return;
        };
        let key = scope_of(record);
        let collapsed = self
            .current(key)
            .channel_overrides
            .get(&category)
            .is_some_and(|over| over.collapsed);
        let patch = self.override_patch(key, category, |over| over.collapsed = !collapsed);
        self.queue(key, patch, effects);
    }

    /// "Collapse all categories" / "Expand all categories" (`toggleAllCategoriesCollapsed`):
    /// every category of the guild in one write of the whole map.
    fn collapse_all(
        &mut self,
        channels: &Channels,
        guild_id: Snowflake,
        collapse: bool,
        effects: &mut Effects<'_>,
    ) {
        let categories: Vec<Snowflake> = channels
            .by_id
            .values()
            .filter(|channel| channel.guild_id == Some(guild_id) && is_category(channel))
            .map(|channel| channel.id)
            .collect();
        if categories.is_empty() {
            return;
        }
        let key = GuildKey::Guild(guild_id);
        let mut overrides = self.current(key).channel_overrides;
        for category in categories {
            overrides.entry(category).or_default().collapsed = collapse;
        }
        self.queue(key, overrides_patch(overrides), effects);
    }

    /// Shows `patch` at once and sends it with the other waiting changes [`DEBOUNCE`] after
    /// the last one (`scheduleUpdate` without `persistImmediately`).
    fn queue(&mut self, key: GuildKey, patch: UserGuildSettingsPatch, effects: &mut Effects<'_>) {
        self.change_locally(key, &patch, effects);
        let timer = effects.schedule(DEBOUNCE);
        let mut waiting = self
            .pending
            .remove(&key)
            .map(|pending| pending.patch)
            .unwrap_or_default();
        merge(&mut waiting, patch);
        self.pending.insert(
            key,
            Pending {
                patch: waiting,
                timer,
            },
        );
    }

    fn change_locally(
        &mut self,
        key: GuildKey,
        patch: &UserGuildSettingsPatch,
        effects: &mut Effects<'_>,
    ) {
        let mut settings = self.current(key);
        apply_patch(&mut settings, patch);
        self.show(key, settings, effects);
    }

    /// Sends `patch` now, or after the answer to the scope's write on its way, with the
    /// other writes waiting for it ([`Self::queued`]).
    fn send(&mut self, key: GuildKey, patch: UserGuildSettingsPatch, effects: &mut Effects<'_>) {
        if self.in_flight.values().any(|(scope, _)| *scope == key) {
            merge(self.queued.entry(key).or_default(), patch);
            return;
        }
        let id = effects.api(ApiRequest::PatchUserGuildSettings {
            guild: key,
            patch: Box::new(patch.clone()),
        });
        self.in_flight.insert(id, (key, patch));
    }

    /// The scope's write on its way is done: the writes that waited for it go.
    fn send_queued(&mut self, key: GuildKey, effects: &mut Effects<'_>) {
        if let Some(patch) = self.queued.remove(&key) {
            self.send(key, patch, effects);
        }
    }

    fn timer(&mut self, id: TimerId, effects: &mut Effects<'_>) {
        let due = self
            .pending
            .iter()
            .find_map(|(key, pending)| (pending.timer == id).then_some(*key));
        if let Some(key) = due {
            if let Some(pending) = self.pending.remove(&key) {
                self.send(key, pending.patch, effects);
            }
            return;
        }
        let Some(timer) = self.timers.remove(&id) else {
            return;
        };
        // The mute ended: unmuted here only, as the original (`setupMuteTimers`); the
        // server keeps its record. A mute replaced since goes on.
        for settings in [
            self.by_guild.get_mut(&timer.key),
            self.confirmed.get_mut(&timer.key),
        ]
        .into_iter()
        .flatten()
        {
            expire(settings, &timer);
        }
    }

    /// A write failed: back to the server's last word, with the other writes on their way
    /// and the changes not sent yet.
    fn revert(&mut self, key: GuildKey, effects: &mut Effects<'_>) {
        let known = self.confirmed.contains_key(&key);
        let local = self.pending.contains_key(&key)
            || self.queued.contains_key(&key)
            || self.in_flight.values().any(|(scope, _)| *scope == key);
        if !known && !local {
            self.by_guild.remove(&key);
            return;
        }
        let confirmed = self
            .confirmed
            .get(&key)
            .cloned()
            .unwrap_or_else(|| defaults(key));
        let settings = self.with_local_changes(key, confirmed);
        self.show(key, settings, effects);
    }
}

/// The defaults of a scope the server sent nothing for.
fn defaults(key: GuildKey) -> UserGuildSettings {
    UserGuildSettings {
        guild_id: match key {
            GuildKey::Guild(id) => Some(id),
            GuildKey::Me => None,
        },
        ..UserGuildSettings::default()
    }
}

/// The overrides as a patch: the whole map, `null` when it is empty
/// (`UserGuildSettingsCommands.ts` `commitChannelOverrides`).
fn overrides_patch(overrides: BTreeMap<Snowflake, ChannelOverride>) -> UserGuildSettingsPatch {
    UserGuildSettingsPatch {
        channel_overrides: Some((!overrides.is_empty()).then_some(overrides)),
        ..UserGuildSettingsPatch::default()
    }
}

/// `patch` as the server applies it: the fields it sets, the override map whole.
fn apply_patch(settings: &mut UserGuildSettings, patch: &UserGuildSettingsPatch) {
    if let Some(level) = patch.message_notifications {
        settings.message_notifications = level;
    }
    if let Some(muted) = patch.muted {
        settings.muted = muted;
    }
    if let Some(config) = patch.mute_config {
        settings.mute_config = config;
    }
    if let Some(value) = patch.mobile_push {
        settings.mobile_push = value;
    }
    if let Some(value) = patch.suppress_everyone {
        settings.suppress_everyone = value;
    }
    if let Some(value) = patch.suppress_roles {
        settings.suppress_roles = value;
    }
    if let Some(value) = patch.hide_muted_channels {
        settings.hide_muted_channels = value;
    }
    if let Some(overrides) = &patch.channel_overrides {
        settings.channel_overrides = overrides.clone().unwrap_or_default();
    }
}

/// `later` on top of `earlier`: what both send together (`mergePayloads`).
fn merge(earlier: &mut UserGuildSettingsPatch, later: UserGuildSettingsPatch) {
    let UserGuildSettingsPatch {
        message_notifications,
        muted,
        mute_config,
        mobile_push,
        suppress_everyone,
        suppress_roles,
        hide_muted_channels,
        channel_overrides,
    } = later;
    earlier.message_notifications = message_notifications.or(earlier.message_notifications);
    earlier.muted = muted.or(earlier.muted);
    earlier.mute_config = mute_config.or(earlier.mute_config);
    earlier.mobile_push = mobile_push.or(earlier.mobile_push);
    earlier.suppress_everyone = suppress_everyone.or(earlier.suppress_everyone);
    earlier.suppress_roles = suppress_roles.or(earlier.suppress_roles);
    earlier.hide_muted_channels = hide_muted_channels.or(earlier.hide_muted_channels);
    if channel_overrides.is_some() {
        earlier.channel_overrides = channel_overrides;
    }
}

/// When a running mute ends; `None` for no mute or one until turned back on.
fn running_end(muted: bool, config: Option<&MuteConfig>) -> Option<Timestamp> {
    if muted { config?.end_time } else { None }
}

/// Whether a mute is in force at `now` (`isMuteActive`): muted, and not past its end.
fn active(muted: bool, config: Option<&MuteConfig>, now: Timestamp) -> bool {
    muted && running_end(muted, config).is_none_or(|end| end > now)
}

/// Drops the mutes that ended by `now` (`sanitizeGuildMute`, `sanitizeChannelMutes`).
fn sanitize(mut settings: UserGuildSettings, now: Timestamp) -> UserGuildSettings {
    if settings.muted && !active(true, settings.mute_config.as_ref(), now) {
        settings.muted = false;
        settings.mute_config = None;
    }
    for over in settings.channel_overrides.values_mut() {
        if over.muted && !active(true, over.mute_config.as_ref(), now) {
            over.muted = false;
            over.mute_config = None;
        }
    }
    settings
}

/// Unmutes what `timer` was for, if it is still that mute.
fn expire(settings: &mut UserGuildSettings, timer: &MuteTimer) {
    let same = |muted: bool, config: Option<&MuteConfig>| {
        running_end(muted, config) == Some(timer.end_time)
    };
    match timer.channel {
        None => {
            if same(settings.muted, settings.mute_config.as_ref()) {
                settings.muted = false;
                settings.mute_config = None;
            }
        }
        Some(channel) => {
            if let Some(over) = settings.channel_overrides.get_mut(&channel)
                && same(over.muted, over.mute_config.as_ref())
            {
                over.muted = false;
                over.mute_config = None;
            }
        }
    }
}

/// The scope a channel's settings live in: its guild's, or `@me` for a DM.
fn scope_of(channel: &Channel) -> GuildKey {
    GuildKey::from(channel.guild_id)
}

/// `channel_id`'s override in `key`, if it is muted now.
fn override_mute(app: &App, key: GuildKey, channel_id: Snowflake) -> Option<MuteState> {
    let over = app
        .notif_settings
        .get(key)?
        .channel_overrides
        .get(&channel_id)?;
    active(
        over.muted,
        over.mute_config.as_ref(),
        app.notif_settings.now(),
    )
    .then(|| MuteState {
        end_time: over.mute_config.and_then(|config| config.end_time),
    })
}

/// The guild's own mute, if it is muted now.
fn guild_mute(app: &App, guild_id: Snowflake) -> Option<MuteState> {
    let settings = app.notif_settings.get(GuildKey::Guild(guild_id))?;
    active(
        settings.muted,
        settings.mute_config.as_ref(),
        app.notif_settings.now(),
    )
    .then(|| MuteState {
        end_time: settings.mute_config.and_then(|config| config.end_time),
    })
}

/// Whether `channel` is muted: by its own override, its parent's (its category) or its
/// guild's, a DM by its `@me` override (`isMutedAtAnyLevel`). A thread is muted by the user's
/// membership in it or when its parent channel is muted at any level (`isThreadMuted`). An
/// unknown channel is not.
#[must_use]
pub fn is_muted(app: &App, channel: Snowflake) -> bool {
    let Some(record) = app.channels.by_id.get(&channel) else {
        return false;
    };
    if is_thread(record) {
        return thread_member_muted(app, record)
            || record.parent_id.is_some_and(|parent| {
                parent != channel
                    && app
                        .channels
                        .by_id
                        .get(&parent)
                        .is_some_and(|parent| !is_thread(parent))
                    && is_muted(app, parent)
            });
    }
    let key = scope_of(record);
    match record.guild_id {
        None => override_mute(app, key, channel).is_some(),
        Some(guild_id) => {
            guild_mute(app, guild_id).is_some()
                || override_mute(app, key, channel).is_some()
                || record
                    .parent_id
                    .is_some_and(|parent| override_mute(app, key, parent).is_some())
        }
    }
}

/// The user muted the thread itself (`ThreadMemberships.isMuted`): a mute without an end, or
/// one that has not ended.
fn thread_member_muted(app: &App, thread: &Channel) -> bool {
    thread.member.as_ref().is_some_and(|member| {
        member.muted
            && member
                .mute_config
                .as_ref()
                .and_then(|config| config.end_time)
                .is_none_or(|end| end > app.notif_settings.now())
    })
}

/// Whether `target` itself is muted (not through its category or guild), and until when.
#[must_use]
pub fn muted_until(app: &App, target: MuteTarget) -> Option<MuteState> {
    match target {
        MuteTarget::Guild(guild_id) => guild_mute(app, guild_id),
        MuteTarget::Category(channel) | MuteTarget::Channel(channel) => {
            let record = app.channels.by_id.get(&channel)?;
            override_mute(app, scope_of(record), channel)
        }
        MuteTarget::Dm(channel) => override_mute(app, GuildKey::Me, channel),
    }
}

/// Whether a guild channel is muted directly or by its category, without treating a
/// whole-guild mute as a hidden channel. Favorites' synced `hide_muted_channels` uses this
/// same notification-state resolver as the channel sidebar.
#[must_use]
pub fn is_category_or_channel_muted(app: &App, channel: Snowflake) -> bool {
    let Some(record) = app.channels.by_id.get(&channel) else {
        return false;
    };
    muted_until(app, MuteTarget::Channel(channel)).is_some()
        || record.parent_id.is_some_and(|parent| {
            parent != channel && muted_until(app, MuteTarget::Category(parent)).is_some()
        })
}

/// An explicit level: not INHERIT or NULL (`isExplicitNotificationLevel`).
fn explicit(level: MessageNotifications) -> Option<MessageNotifications> {
    match level {
        MessageNotifications::Inherit | MessageNotifications::Null => None,
        level => Some(level),
    }
}

/// The level a guild's members get when they have not chosen one
/// (`Guild.effectiveMessageNotifications`): only mentions in a large guild, else its
/// `default_message_notifications`. All messages for a guild the client does not know.
#[must_use]
pub fn guild_default_level(app: &App, guild_id: Snowflake) -> MessageNotifications {
    app.guilds
        .by_id
        .get(&guild_id)
        .map_or(MessageNotifications::AllMessages, |record| {
            if crate::admin::guild::is_large_guild(record) {
                MessageNotifications::OnlyMentions
            } else {
                record.guild.default_message_notifications
            }
        })
}

/// The scope's own level (`getGuildMessageNotifications`): INHERIT and NULL mean the
/// guild's default ([`guild_default_level`]), or all messages for `@me`.
#[must_use]
pub fn scope_level(app: &App, key: GuildKey) -> MessageNotifications {
    app.notif_settings
        .get(key)
        .and_then(|settings| explicit(settings.message_notifications))
        .unwrap_or_else(|| match key {
            GuildKey::Guild(guild_id) => guild_default_level(app, guild_id),
            GuildKey::Me => MessageNotifications::AllMessages,
        })
}

/// The level of `channel_id`'s override in `key`, if explicit.
fn override_level(app: &App, key: GuildKey, channel_id: Snowflake) -> Option<MessageNotifications> {
    let over = app
        .notif_settings
        .get(key)?
        .channel_overrides
        .get(&channel_id)?;
    explicit(over.message_notifications)
}

/// The effective notification level of `channel`: its override's, else (in a guild) its
/// parent's, else its guild's (or `@me`'s), else the guild's default (all messages for
/// `@me`) (`resolveEffectiveMessageNotifications`).
#[must_use]
pub fn level(app: &App, channel: Snowflake) -> MessageNotifications {
    let Some(record) = app.channels.by_id.get(&channel) else {
        return MessageNotifications::AllMessages;
    };
    let key = scope_of(record);
    override_level(app, key, channel)
        .or_else(|| {
            record
                .guild_id
                .and(record.parent_id)
                .and_then(|parent| override_level(app, key, parent))
        })
        .unwrap_or_else(|| scope_level(app, key))
}

/// Whether `message` mentions the user as the original decides it (spec §6.2 "Mentions";
/// `MessageUtils.isMentioned` and `Notification.isMessageMentionLike`):
///
/// - never for a blocked author;
/// - `@everyone`/`@here`, unless the guild (for a DM, the direct-message settings) suppresses
///   it or the message is in a thread the user has not joined; also in a muted DM (#650);
/// - the user named in `mentions`;
/// - in a guild, a role the user has, unless the guild suppresses role mentions;
/// - any message of a DM or group DM that is not muted.
///
/// A message in a channel the client does not know mentions nobody.
#[must_use]
pub fn mentions_me(app: &App, message: &Message) -> bool {
    let Some(me) = app.session.user().map(|user| user.id) else {
        return false;
    };
    if is_blocked(app, message.author.id) {
        return false;
    }
    let Some(channel) = app.channels.by_id.get(&message.channel_id) else {
        return false;
    };
    // `isSuppressEveryoneEnabled(channel.guildId ?? null)`: a DM reads the direct-message
    // settings.
    let scope_settings = app
        .notif_settings
        .get(channel.guild_id.map_or(GuildKey::Me, GuildKey::Guild));
    let suppress_everyone = scope_settings.is_some_and(|settings| settings.suppress_everyone);
    let suppress_roles = scope_settings.is_some_and(|settings| settings.suppress_roles);
    let unjoined_thread = is_thread(channel) && channel.member.is_none();
    if message.mention_everyone && !suppress_everyone && !unjoined_thread {
        return true;
    }
    if message.mentions.iter().any(|user| user.id == me) {
        return true;
    }
    if let Some(guild) = channel.guild_id {
        let roles = app
            .guilds
            .by_id
            .get(&guild)
            .and_then(|record| record.members.get(&me))
            .map(|member| member.roles.as_slice())
            .unwrap_or_default();
        return !suppress_roles
            && message
                .mention_roles
                .iter()
                .any(|role| roles.contains(role));
    }
    is_private(channel) && !is_muted(app, channel.id)
}

/// The user blocked `user`.
pub(crate) fn is_blocked(app: &App, user: Snowflake) -> bool {
    crate::social::relationship(app, user)
        .is_some_and(|relationship| relationship.r#type == RelationshipType::Blocked)
}

fn is_private(channel: &Channel) -> bool {
    channel.guild_id.is_none()
        && matches!(
            channel.r#type,
            ChannelType::Dm | ChannelType::GroupDm | ChannelType::DmPersonalNotes
        )
}

/// The level a message of `thread` notifies at (`Notification.shouldNotifyBasedOnSettings`):
/// in a joined thread the user's thread level, else (Default) the parent channel's; in an
/// unjoined thread the forum's level for a post's first message
/// (`resolveNewPostNotificationLevel`), else only mentions. A thread whose parent is unknown
/// is at only mentions.
#[must_use]
pub fn thread_level(app: &App, thread: &Channel, message: &Message) -> MessageNotifications {
    let parent = thread
        .parent_id
        .and_then(|parent| app.channels.by_id.get(&parent));
    if let Some(member) = &thread.member {
        let flags = ThreadMemberFlags::from_bits_retain(member.flags);
        return if flags.contains(ThreadMemberFlags::ALL_MESSAGES) {
            MessageNotifications::AllMessages
        } else if flags.contains(ThreadMemberFlags::ONLY_MENTIONS) {
            MessageNotifications::OnlyMentions
        } else if flags.contains(ThreadMemberFlags::NO_MESSAGES) {
            MessageNotifications::NoMessages
        } else {
            parent.map_or(MessageNotifications::OnlyMentions, |parent| {
                level(app, parent.id)
            })
        };
    }
    match parent {
        Some(forum)
            if message.id == thread.id
                && matches!(
                    forum.r#type,
                    ChannelType::GuildForum | ChannelType::GuildMedia
                ) =>
        {
            level(app, forum.id)
        }
        _ => MessageNotifications::OnlyMentions,
    }
}

/// Whether the sidebar of `guild_id` hides its muted channels: the guild's
/// `hide_muted_channels`, or, for a guild without settings, the synced "Hide muted channels
/// by default" (`user_settings.default_hide_muted_channels`; the server copies it into a new
/// guild's settings on join, `GuildMemberOperationsService.ts:683`).
#[must_use]
pub fn hides_muted_channels(app: &App, guild_id: Snowflake) -> bool {
    match app.notif_settings.get(GuildKey::Guild(guild_id)) {
        Some(settings) => settings.hide_muted_channels,
        None => app
            .session
            .user_settings
            .as_ref()
            .is_some_and(fluxer_proto::UserSettings::default_hide_muted_channels),
    }
}

/// Whether `category` is collapsed in the channel list: its override's `collapsed`, synced
/// with the other clients (`UserGuildSettings.isChannelSectionCollapsed`). Not for an
/// unknown channel.
#[must_use]
pub fn is_collapsed(app: &App, category: Snowflake) -> bool {
    let Some(record) = app.channels.by_id.get(&category) else {
        return false;
    };
    app.notif_settings
        .get(scope_of(record))
        .and_then(|settings| settings.channel_overrides.get(&category))
        .is_some_and(|over| over.collapsed)
}

/// Whether every category of the guild is collapsed (the category menu then offers "Expand
/// all categories"); `false` for a guild without categories.
#[must_use]
pub fn all_categories_collapsed(app: &App, guild_id: Snowflake) -> bool {
    let mut categories = app
        .channels
        .by_id
        .values()
        .filter(|channel| channel.guild_id == Some(guild_id) && is_category(channel))
        .peekable();
    categories.peek().is_some() && categories.all(|category| is_collapsed(app, category.id))
}

/// The "Muted until {datetime}" or "Muted" hint of a mute (`getMutedText`): the end in the
/// system's time zone, as `getFormattedDateTime` writes it with the account's time and
/// date formats (`11/14/2026, 6:15 PM` at the defaults).
#[must_use]
pub fn muted_text(app: &App, state: MuteState) -> String {
    let Some(end) = state.end_time else {
        return "Muted".to_owned();
    };
    let offset = app.utc_offset();
    format!(
        "Muted until {}",
        format_date_time(end, offset, settings_pages::time_settings(app))
    )
}

/// `getFormattedDateTime` (`crate::time::format::date_time`).
fn format_date_time(at: Timestamp, offset: UtcOffset, settings: TimeSettings) -> String {
    // Server data must never panic: an end near year 9999 shifted east is out of range,
    // and is then written in UTC (the formatter's rule).
    crate::time::format::date_time(at.as_offset_date_time(), offset, settings)
}

/// A switch of the "Notification settings" modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SwitchRow {
    pub label: String,
    pub description: Option<String>,
    pub checked: bool,
}

/// A choice of "Community notification settings".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelOption {
    pub level: MessageNotifications,
    pub label: String,
    pub selected: bool,
}

/// A channel or category of "Select a channel or category".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverridePickerOption {
    pub channel_id: Snowflake,
    pub label: String,
    /// The category a channel is in; `None` for a category or a channel outside any.
    pub category_name: Option<String>,
    pub is_category: bool,
}

/// A row of "Notification overrides".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverrideRow {
    pub channel_id: Snowflake,
    pub name: String,
    pub is_category: bool,
    /// The line under a channel's name: its category, or "No category"; `None` for a
    /// category.
    pub category: Option<String>,
    /// The override's own level (INHERIT for a new one).
    pub level: MessageNotifications,
    /// The "All", "Mentions" and "Nothing" columns: the override's level, or the guild's
    /// when it inherits.
    pub checked: [bool; 3],
    /// The "Mute" column.
    pub muted: bool,
}

/// The "Notification settings" modal of a guild (`GuildNotificationSettingsModal.tsx`),
/// drawn by Daily use 30. Each control sends a [`UserAction::SetGuildNotifications`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotifModalModel {
    pub guild_id: Snowflake,
    /// "Notification settings".
    pub title: String,
    /// "Mute {guildName}" ([`GuildNotifChange::Mute`]).
    pub mute: SwitchRow,
    /// "Community notification settings".
    pub level_title: String,
    /// "All messages", "Only mentions", "Nothing" ([`GuildNotifChange::Level`]).
    pub levels: Vec<LevelOption>,
    pub suppress_everyone: SwitchRow,
    pub suppress_roles: SwitchRow,
    pub mobile_push: SwitchRow,
    /// "Notification overrides".
    pub overrides_title: String,
    /// "Select a channel or category".
    pub picker_placeholder: String,
    /// Categories first, then the other channels ([`OverrideChange::Add`]).
    pub picker: Vec<OverridePickerOption>,
    /// "Channel or category", "All", "Mentions", "Nothing", "Mute".
    pub columns: [String; 5],
    /// Sorted as the channel list; overrides of channels the client does not know are left
    /// out.
    pub overrides: Vec<OverrideRow>,
    /// "Remove override" ([`GuildNotifChange::RemoveOverride`]).
    pub remove_label: String,
}

/// The order of the modal's lists: position, then id as text
/// (`GuildNotificationSettingsModal.tsx:296-305`).
fn by_position(a: &Channel, b: &Channel) -> Ordering {
    a.position
        .unwrap_or(0)
        .cmp(&b.position.unwrap_or(0))
        .then_with(|| a.id.to_string().cmp(&b.id.to_string()))
}

fn is_thread(channel: &Channel) -> bool {
    matches!(
        channel.r#type,
        ChannelType::AnnouncementThread | ChannelType::PublicThread | ChannelType::PrivateThread
    )
}

fn is_category(channel: &Channel) -> bool {
    channel.r#type == ChannelType::GuildCategory
}

fn switch(label: &str, checked: bool) -> SwitchRow {
    SwitchRow {
        label: label.to_owned(),
        description: None,
        checked,
    }
}

/// The "Notification settings" modal of `guild_id`; `None` for a guild the client does
/// not know.
#[must_use]
pub fn guild_settings_modal(app: &App, guild_id: Snowflake) -> Option<NotifModalModel> {
    let guild = app.guilds.by_id.get(&guild_id)?;
    let key = GuildKey::Guild(guild_id);
    let settings = app.notif_settings.current(key);
    let guild_level = scope_level(app, key);

    let name = |channel: &Channel| channel.name.clone().unwrap_or_default();
    let category_name = |channel: &Channel| {
        channel
            .parent_id
            .and_then(|parent| app.channels.by_id.get(&parent))
            .filter(|parent| is_category(parent))
            .map(name)
    };
    let mut channels: Vec<&Channel> = guild
        .channels
        .iter()
        .filter_map(|id| app.channels.by_id.get(id))
        .filter(|channel| !is_thread(channel))
        .collect();
    channels.sort_by(|a, b| by_position(a, b));
    let (categories, others): (Vec<&Channel>, Vec<&Channel>) = channels
        .into_iter()
        .partition(|channel| is_category(channel));
    let picker = categories
        .iter()
        .chain(&others)
        .map(|channel| OverridePickerOption {
            channel_id: channel.id,
            label: name(channel),
            category_name: if is_category(channel) {
                None
            } else {
                category_name(channel)
            },
            is_category: is_category(channel),
        })
        .collect();

    let mut rows: Vec<(&Channel, &ChannelOverride)> = settings
        .channel_overrides
        .iter()
        .filter_map(|(id, over)| Some((app.channels.by_id.get(id)?, over)))
        .collect();
    rows.sort_by(|(a, _), (b, _)| by_position(a, b));
    let overrides = rows
        .into_iter()
        .map(|(channel, over)| {
            let shown = if over.message_notifications == MessageNotifications::Inherit {
                guild_level
            } else {
                over.message_notifications
            };
            OverrideRow {
                channel_id: channel.id,
                name: name(channel),
                is_category: is_category(channel),
                category: (!is_category(channel))
                    .then(|| category_name(channel).unwrap_or_else(|| "No category".to_owned())),
                level: over.message_notifications,
                checked: [
                    shown == MessageNotifications::AllMessages,
                    shown == MessageNotifications::OnlyMentions,
                    shown == MessageNotifications::NoMessages,
                ],
                muted: over.muted,
            }
        })
        .collect();

    Some(NotifModalModel {
        guild_id,
        title: "Notification settings".to_owned(),
        mute: SwitchRow {
            label: format!("Mute {}", guild.guild.name),
            description: Some(
                "Muting a community hides its unread badge and prevents notifications from \
                 appearing"
                    .to_owned(),
            ),
            checked: settings.muted,
        },
        level_title: "Community notification settings".to_owned(),
        levels: [
            (MessageNotifications::AllMessages, "All messages"),
            (MessageNotifications::OnlyMentions, "Only mentions"),
            (MessageNotifications::NoMessages, "Nothing"),
        ]
        .into_iter()
        .map(|(level, label)| LevelOption {
            level,
            label: label.to_owned(),
            selected: level == guild_level,
        })
        .collect(),
        suppress_everyone: switch("Suppress @everyone and @here", settings.suppress_everyone),
        suppress_roles: switch("Suppress all role mentions", settings.suppress_roles),
        mobile_push: switch("Mobile push notifications", settings.mobile_push),
        overrides_title: "Notification overrides".to_owned(),
        picker_placeholder: "Select a channel or category".to_owned(),
        picker,
        columns: ["Channel or category", "All", "Mentions", "Nothing", "Mute"].map(str::to_owned),
        overrides,
        remove_label: "Remove override".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_date_time_past_year_9999_does_not_panic() {
        // Server data: a mute ending in the last hour Timestamp accepts, read east of UTC,
        // lands in year 10000. It falls back to UTC rather than panicking.
        let end: Timestamp = "9999-12-31T23:30:00.000Z".parse().expect("timestamp");
        let east = UtcOffset::from_hms(2, 0, 0).expect("offset");
        let auto = TimeSettings::default();
        assert_eq!(format_date_time(end, east, auto), "12/31/9999, 11:30 PM");
        let west = UtcOffset::from_hms(-2, 0, 0).expect("offset");
        assert_eq!(format_date_time(end, west, auto), "12/31/9999, 9:30 PM");
    }
}

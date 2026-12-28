//! The start goes back to the place that was on screen at the last quit (#615): a guild and
//! its channel, a DM, or the home.
//!
//! As the original: the place on screen is kept as it changes (`Location.lastLocation`,
//! `useLastLocationPersistence.ts`), here `[navigation] last_location`; once logged in, the
//! start goes there if the home is still what is shown (`RootComponent.tsx`, the restore
//! effect, which only replaces `/channels/@me`). A place that cannot be reached falls back
//! as `abandonUnreachableLastLocation` (`ChannelRouteReachability.ts`) does once the live
//! `READY` is in: a guild the user is no longer in (an outage is not that: it comes back)
//! or a DM that no longer exists is the home. A channel gone or not viewable in a guild that
//! is still there opens the guild on its default channel, as a guild route without a
//! channel does (`GuildChannelRouter.tsx`, `resolveDefaultChannelId`), here
//! [`UserAction::OpenGuild`]. A fresh profile has nothing stored and starts on the home.
//!
//! The first `READY` that has the data is the cached one when there is a cache: the place is
//! restored at once and the live `READY` checks it. A place the cache does not have (a guild
//! joined after it was written, or a thread: the cached `READY` fills the guilds and the
//! channels, not the threads) waits for the live `READY`.
//!
//! Both ends are logged at INFO (guild and channel ids only): the place gone back to, or
//! why none was.

use fluxer_proto::{Permissions, Snowflake};

use crate::channels::Channels;
use crate::event::{CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::persist::LastLocation;
use crate::ui::{StartPlace, UiState};

/// What the return reads of the store.
pub(crate) struct StartCtx<'a> {
    pub guilds: &'a Guilds,
    pub channels: &'a Channels,
    /// The logged-in user.
    pub me: Snowflake,
    /// The store holds the cached `READY` ([`App::stale`](crate::App::stale)).
    pub stale: bool,
    /// This event is the live `READY`.
    pub live_ready: bool,
}

/// Logged in: the stored place is to be gone back to.
pub(crate) fn begin(ui: &mut UiState, stored: Option<LastLocation>) {
    ui.start = StartPlace::Waiting(stored);
}

/// Whether the place on screen is to be kept: not before the start has gone back to the
/// stored one, which it would overwrite.
pub(crate) fn keeps_place(ui: &UiState) -> bool {
    matches!(ui.start, StartPlace::Checking | StartPlace::Done)
}

/// Goes back to the stored place once a `READY` has the data. Returns the selection events
/// that take the user there, applied after this event; the place on screen is not kept
/// until they are.
pub(crate) fn reduce(ui: &mut UiState, ctx: &StartCtx<'_>) -> Vec<CoreEvent> {
    match ui.start {
        StartPlace::Waiting(stored) | StartPlace::WaitingLive(stored)
            if ctx.live_ready || (ctx.stale && matches!(ui.start, StartPlace::Waiting(_))) =>
        {
            let at_home = ui.selected_guild.is_none() && ui.selected_channel.is_none();
            let Some(place) = stored else {
                tracing::info!("start place: none stored; starting on the home");
                ui.start = StartPlace::Done;
                return Vec::new();
            };
            if !at_home {
                tracing::info!(
                    guild = ?ui.selected_guild,
                    channel = ?ui.selected_channel,
                    "start place given up: another place was opened before the data came"
                );
                ui.start = StartPlace::Done;
                return Vec::new();
            }
            let from = if ctx.live_ready {
                "live READY"
            } else {
                "cached READY"
            };
            match go_to(ui, ctx, place) {
                Some(events) => {
                    tracing::info!(
                        guild = ?place.guild_id,
                        channel = ?place.channel_id,
                        from,
                        "start place restored"
                    );
                    ui.start = if ctx.live_ready {
                        StartPlace::Done
                    } else {
                        StartPlace::Checking
                    };
                    events
                }
                // Not in the cache: the live `READY` decides.
                None if !ctx.live_ready => {
                    tracing::info!(
                        guild = ?place.guild_id,
                        channel = ?place.channel_id,
                        "start place not in the cached READY; waiting for the live one"
                    );
                    ui.start = StartPlace::WaitingLive(stored);
                    Vec::new()
                }
                // Unreachable: the home, which is what is shown.
                None => {
                    tracing::info!(
                        guild = ?place.guild_id,
                        channel = ?place.channel_id,
                        reason = if place.guild_id.is_some() {
                            "the community is gone"
                        } else {
                            "the DM is gone"
                        },
                        "start place given up; starting on the home"
                    );
                    ui.start = StartPlace::Done;
                    Vec::new()
                }
            }
        }
        StartPlace::Checking if ctx.live_ready => {
            ui.start = StartPlace::Done;
            check(ui, ctx)
        }
        _ => Vec::new(),
    }
}

/// The events that open `place`, or `None` when the store does not have it.
fn go_to(ui: &mut UiState, ctx: &StartCtx<'_>, place: LastLocation) -> Option<Vec<CoreEvent>> {
    match place {
        LastLocation {
            guild_id: Some(guild),
            channel_id,
        } => {
            let record = ctx.guilds.by_id.get(&guild)?;
            // The guild opens on its last channel, which is this one; one gone or not
            // viewable gives way to the guild's default channel (`keynav::guild_target`).
            if let Some(channel) = channel_id {
                if ctx.channels.by_id.get(&channel).is_some_and(crate::chat::dms::is_private) {
                    // A past build could save a private channel under a guild. Do not put it
                    // back in the history; the guild's normal fallback resolves its channel.
                    ui.drop_private_guild_channels(ctx.channels);
                } else if record.unavailable || ctx.channels.by_id.contains_key(&channel) {
                    ui.head_to(Some(guild), channel);
                } else if !ctx.live_ready {
                    // Not in the cache (a thread: the cached `READY` has no threads in the
                    // store): only the live `READY` can say it is gone.
                    return None;
                } else {
                    tracing::info!(
                        %guild,
                        %channel,
                        "start place's channel is gone; opening the community's default channel"
                    );
                }
            }
            Some(vec![CoreEvent::User(UserAction::OpenGuild(guild))])
        }
        LastLocation {
            guild_id: None,
            channel_id: Some(channel),
        } => {
            let dm = ctx.channels.by_id.get(&channel)?;
            if dm.guild_id.is_some() {
                return None;
            }
            ui.head_to(None, channel);
            Some(vec![CoreEvent::User(UserAction::SelectChannel(channel))])
        }
        LastLocation {
            guild_id: None,
            channel_id: None,
        } => Some(Vec::new()),
    }
}

/// The live `READY` after a restore from the cache: the place on screen, if the cache had it
/// and the server no longer does, falls back.
fn check(ui: &mut UiState, ctx: &StartCtx<'_>) -> Vec<CoreEvent> {
    match (ui.selected_guild, ui.selected_channel) {
        (Some(guild), channel) => {
            let Some(record) = ctx.guilds.by_id.get(&guild) else {
                tracing::info!(
                    %guild,
                    "start place given up with the live READY: the community is gone; starting on the home"
                );
                go_home(ui);
                return Vec::new();
            };
            if record.unavailable || channel.is_none_or(|channel| viewable_in(ctx, guild, channel))
            {
                tracing::info!(%guild, channel = ?channel, "start place confirmed by the live READY");
                return Vec::new();
            }
            tracing::info!(
                %guild,
                channel = ?channel,
                "start place's channel is gone with the live READY; opening the community's default channel"
            );
            ui.selected_channel = None;
            vec![CoreEvent::User(UserAction::OpenGuild(guild))]
        }
        (None, Some(channel)) if !ctx.channels.by_id.contains_key(&channel) => {
            tracing::info!(
                %channel,
                "start place given up with the live READY: the DM is gone; starting on the home"
            );
            go_home(ui);
            Vec::new()
        }
        (None, _) => Vec::new(),
    }
}

/// A channel of `guild` the user sees (`selectors::sidebar::can_view`).
fn viewable_in(ctx: &StartCtx<'_>, guild: Snowflake, channel: Snowflake) -> bool {
    ctx.channels.by_id.get(&channel).is_some_and(|channel| {
        channel.guild_id == Some(guild)
            && ctx
                .guilds
                .permissions_in(ctx.me, channel)
                .contains(Permissions::VIEW_CHANNEL)
    })
}

/// The original's `replaceWith(Routes.ME)`.
fn go_home(ui: &mut UiState) {
    ui.selected_guild = None;
    ui.selected_channel = None;
}

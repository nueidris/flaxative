//! Keyboard navigation (Daily use spec §3.7, §6.2 "Keyboard navigation"): what each
//! navigation keybind (`UserAction::Navigate(NavAction)`) does, as the original's
//! `KeybindManager.ts:296-425` and `keybind_manager/handlers/defaultHandlers.ts:306-446`.
//!
//! - **Guilds** (Ctrl+Alt+↑/↓, Ctrl+Tab, Ctrl+1–9): the slots are `[DMs, …guild order]`
//!   (the guild rail's order). A guild opens on its last channel, else on its first channel
//!   by position that is no category, link or thread; the DMs open on the last DM, else on
//!   the home. Ctrl+Alt+→ toggles between the DMs and the last guild.
//! - **Channels** (Alt+↑/↓): in a guild, per category group (the channels without one
//!   first) its text channels then its voice channels; categories and links are skipped,
//!   muted channels are not, collapsed categories make no difference; it wraps, and from a
//!   channel that is not in the walk (a thread) down goes to the first and up to the last.
//!   In the DMs: `[home, …DMs newest first]`. The unread (Alt+Shift+↑/↓) and mention
//!   (Ctrl+Alt+Shift+↑/↓) walks are the guild walk filtered, in the current guild only.
//! - **History** (Alt+←/→): back and forward through the channels viewed, as
//!   `SelectedChannel.navigateViewedChannelHistory`; a channel gone since is passed over.
//!   The history is [`ChannelHistory`] in the chat navigation; it is not persisted.
//! - **The rest**: Escape marks the channel read when it is unread (`MarkRead`), Shift+Escape
//!   the guild (the menus' `MarkGuildRead`), Ctrl+Shift+L copies the channel link (the menus'
//!   `CopyChannelLink`), Ctrl+Shift+T opens the friend picker for a new group, Ctrl+Shift+N
//!   the add-a-community modal, Ctrl+Alt+Shift+V selects the voice channel of the call,
//!   Ctrl+Shift+E acks the top channel of the unread list and Shift+PageUp jumps to the
//!   oldest unread message of the channel (the existing `JumpToMessage`).
//!
//! A guild opened by itself (`UserAction::OpenGuild`: a click on the guild rail) follows the
//! guild keys' rule, as the original's guild route redirects to the last, else the first
//! viewable channel (`GuildChannelRouter.tsx`, #645).
//!
//! A selection made here lands on its channel at once: the target is made the guild's last
//! channel before the guild switch, so no other channel is opened (and recorded as a visit)
//! on the way.
//!
//! Divergences: a guild slot with nothing to open (an unavailable guild) is passed over by
//! the guild cycle, where the original would stop on it; the unread list of Ctrl+Shift+E is
//! the original's "Unread channels" inbox list (`getUnreadChannels`: unread or mentioned,
//! not muted unless mentioned, newest first; threads left out), which the native inbox does
//! not show yet.
//!
//! [`ChannelHistory`]: crate::chat::ChannelHistory

use fluxer_proto::{Channel, ChannelType, Snowflake};

use crate::app::App;
use crate::chat::Navigation;
use crate::event::{AddGuildAction, AddGuildStep, CoreEvent, Dir, NavAction, UserAction};
use crate::messages::MessageState;
use crate::read_state::{has_unread_messages, mention_count, unread};
use crate::selectors::sidebar::{can_view, dm_list, guild_order};
use crate::ui::UiState;
use crate::voice::VoiceConnection;

/// What keyboard navigation remembers between keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyNav {
    /// The guild last shown (`SelectedGuild.lastSelectedGuildId`): Ctrl+Alt+→ goes back to it
    /// from the DMs.
    pub last_guild: Option<Snowflake>,
}

/// What a navigation key leads to, decided on the store as it was before the key.
#[derive(Debug)]
pub(crate) enum Step {
    /// Open `channel` of `guild` (`None`: the DMs).
    Go {
        guild: Option<Snowflake>,
        channel: Snowflake,
    },
    /// The DM home (the friends page).
    Home,
    /// Move to entry `index` of the history, which shows `channel` of `guild`.
    History {
        index: usize,
        guild: Option<Snowflake>,
        channel: Snowflake,
    },
    /// Existing actions.
    Events(Vec<CoreEvent>),
}

impl KeyNav {
    /// Carries out `step` ([`plan`]) and returns the events it leads to.
    pub(crate) fn reduce(
        step: Option<Step>,
        ui: &mut UiState,
        nav: &mut Navigation,
    ) -> Vec<CoreEvent> {
        match step {
            None => Vec::new(),
            Some(Step::Go { guild, channel }) => go(ui, guild, channel),
            Some(Step::History {
                index,
                guild,
                channel,
            }) => {
                nav.history.move_to(index);
                go(ui, guild, channel)
            }
            Some(Step::Home) => {
                if ui.go_home() {
                    vec![CoreEvent::User(UserAction::SelectGuild(None))]
                } else {
                    Vec::new()
                }
            }
            Some(Step::Events(events)) => events,
        }
    }

    /// Follows the selection once the event took it in.
    pub(crate) fn follow(&mut self, ui: &UiState) {
        if ui.selected_guild.is_some() {
            self.last_guild = ui.selected_guild;
        }
    }
}

/// The selection of `channel` in `guild`, landing on it at once.
fn go(ui: &mut UiState, guild: Option<Snowflake>, channel: Snowflake) -> Vec<CoreEvent> {
    ui.head_to(guild, channel);
    vec![
        CoreEvent::User(UserAction::SelectGuild(guild)),
        CoreEvent::User(UserAction::SelectChannel(channel)),
    ]
}

/// Whether Alt+← (`Dir::Previous`) or Alt+→ (`Dir::Next`) would land anywhere: the title
/// bar's back and forward arrows are dimmed and inert where it would not (#1500).
#[must_use]
pub fn history_available(app: &App, dir: Dir) -> bool {
    plan(
        app,
        &CoreEvent::User(UserAction::Navigate(NavAction::History(dir))),
    )
    .is_some()
}

/// What `event` asks of keyboard navigation, on the store before it; `None` for every
/// other event and while logged out.
pub(crate) fn plan(app: &App, event: &CoreEvent) -> Option<Step> {
    let action = match event {
        CoreEvent::User(UserAction::Navigate(action)) => action,
        CoreEvent::User(UserAction::OpenGuild(guild)) => {
            app.session.user()?;
            return Some(open_guild(app, *guild));
        }
        _ => return None,
    };
    app.session.user()?;
    let guild = app.ui.selected_guild;
    let channel = app.ui.selected_channel;
    match *action {
        NavAction::OpenLocation { guild, channel } => {
            let target = app.channels.by_id.get(&channel)?;
            (target.guild_id == guild && can_view(app, target)).then_some(Step::Go { guild, channel })
        }
        NavAction::Guild(dir) => cycle_guild(app, dir),
        NavAction::GuildSlot(slot) => {
            let index = usize::from(slot.checked_sub(1)?);
            if index > 8 {
                return None;
            }
            slot_target(app, &slots(app), index)
        }
        NavAction::ToggleGuildDms => match guild {
            Some(_) => Some(dms_target(app)),
            None => guild_target(app, app.keynav.last_guild?),
        },
        NavAction::Channel(dir) => match guild {
            None => dm_walk(app, dir),
            Some(guild) => walk(app, guild, dir, |_| true),
        },
        NavAction::Unread(dir) => walk(app, guild?, dir, |id| has_unread_messages(app, id)),
        NavAction::Mention(dir) => walk(app, guild?, dir, |id| mention_count(app, id) > 0),
        NavAction::History(dir) => {
            let shown = |entry: &crate::chat::HistoryEntry| {
                app.channels
                    .by_id
                    .get(&entry.channel_id)
                    .is_some_and(|channel| navigable(app, channel))
            };
            // The members page sits after the channel it was opened from: back is that
            // channel (Server administration 15).
            if dir == Dir::Previous
                && app.admin.members_page.is_some()
                && let Some((index, entry)) = app.chat.nav.history.current()
                && shown(&entry)
            {
                return Some(Step::History {
                    index,
                    guild: entry.guild_id,
                    channel: entry.channel_id,
                });
            }
            let (index, entry) = app.chat.nav.history.step(dir, shown)?;
            Some(Step::History {
                index,
                guild: entry.guild_id,
                channel: entry.channel_id,
            })
        }
        NavAction::MarkChannelRead => {
            let channel = channel?;
            has_unread_messages(app, channel).then(|| events(UserAction::MarkRead(channel)))
        }
        NavAction::MarkGuildRead => Some(events(UserAction::MarkGuildRead(guild?))),
        NavAction::CopyChannelLink => Some(events(UserAction::CopyChannelLink(channel?))),
        NavAction::StartGroupDm => Some(events(UserAction::OpenFriendPicker(None))),
        NavAction::AddGuild => Some(events(UserAction::AddGuild(AddGuildAction::Open(
            AddGuildStep::Landing,
        )))),
        NavAction::CurrentCall => {
            if matches!(app.voice.connection, VoiceConnection::Failed { .. }) {
                return None;
            }
            let target = app.voice.connection.target()?;
            Some(Step::Go {
                guild: target.guild_id,
                channel: target.channel_id,
            })
        }
        NavAction::MarkTopInboxRead => {
            let top = unread_list(app).into_iter().next()?;
            Some(events(UserAction::MarkRead(top)))
        }
        NavAction::JumpOldestUnread => {
            let channel = channel?;
            let message_id = oldest_unread_message(app, channel)?;
            Some(events(UserAction::JumpToMessage {
                channel_id: channel,
                message_id,
            }))
        }
    }
}

fn events(action: UserAction) -> Step {
    Step::Events(vec![CoreEvent::User(action)])
}

/// The guild slots after the DMs: the guild rail's order.
fn slots(app: &App) -> Vec<Snowflake> {
    guild_order(app)
}

/// Slot `index` of `[DMs, …guilds]`; `None` when it has nothing to open.
fn slot_target(app: &App, guilds: &[Snowflake], index: usize) -> Option<Step> {
    match index.checked_sub(1) {
        None => Some(dms_target(app)),
        Some(guild) => guild_target(app, *guilds.get(guild)?),
    }
}

/// `cycleGuildLikeSlot`, passing over the slots with nothing to open.
fn cycle_guild(app: &App, dir: Dir) -> Option<Step> {
    let guilds = slots(app);
    let count = guilds.len() + 1;
    let current = app
        .ui
        .selected_guild
        .and_then(|guild| guilds.iter().position(|id| *id == guild))
        .map_or(0, |index| index + 1);
    let mut index = current;
    for _ in 1..count {
        index = step_index(index, count, dir);
        if let Some(step) = slot_target(app, &guilds, index) {
            return Some(step);
        }
    }
    None
}

fn step_index(index: usize, count: usize, dir: Dir) -> usize {
    match dir {
        Dir::Next => (index + 1) % count,
        Dir::Previous => (index + count - 1) % count,
    }
}

/// `navigateToDirectMessages`: the last DM, else the home.
fn dms_target(app: &App) -> Step {
    match app
        .ui
        .last_channel_per_guild
        .get(&None)
        .filter(|channel| app.channels.by_id.contains_key(channel))
    {
        Some(channel) => Step::Go {
            guild: None,
            channel: *channel,
        },
        None => Step::Home,
    }
}

/// The channel a guild opens on (the router's `resolveDefaultChannelId` and
/// `pickDefaultGuildChannelId`, `ChannelShared.ts:20-42`): its last channel when the user
/// may still see it, else its first text, voice or announcement channel by (position, id);
/// a forum or media channel only when the guild has none of those, and (stored or not)
/// only while its threads are active.
fn guild_target(app: &App, guild: Snowflake) -> Option<Step> {
    let threads = crate::admin::perms::threads_active(app, guild);
    let last = app
        .ui
        .last_channel_per_guild
        .get(&Some(guild))
        .and_then(|channel| app.channels.by_id.get(channel))
        .filter(|channel| {
            channel.guild_id == Some(guild)
                && can_view(app, channel)
                && (threads || !thread_only(channel.r#type))
        });
    let channel = match last {
        Some(channel) => channel.id,
        None => {
            let by_position = |channel: &&Channel| (channel.position.unwrap_or(0), channel.id);
            let navigable = || guild_channels(app, guild).filter(|channel| navigable(app, channel));
            navigable()
                .filter(|channel| {
                    matches!(
                        channel.r#type,
                        ChannelType::GuildText
                            | ChannelType::GuildVoice
                            | ChannelType::GuildAnnouncement
                    )
                })
                .min_by_key(by_position)
                .or_else(|| {
                    navigable()
                        .filter(|channel| threads && thread_only(channel.r#type))
                        .min_by_key(by_position)
                })?
                .id
        }
    };
    Some(Step::Go {
        guild: Some(guild),
        channel,
    })
}

/// A channel of only threads (`THREAD_ONLY_CHANNEL_TYPES`): a forum or a media channel.
fn thread_only(kind: ChannelType) -> bool {
    matches!(kind, ChannelType::GuildForum | ChannelType::GuildMedia)
}

/// The channel a click on guild `guild`'s icon would open (`UserAction::OpenGuild`): the
/// one last open in it, else its first the user may open; `None` when it has none. What a
/// rest on the icon preloads (`useChannelHoverPreload` of `GuildListItem.tsx`, #1323).
#[must_use]
pub fn guild_open_channel(app: &App, guild: Snowflake) -> Option<Snowflake> {
    match guild_target(app, guild)? {
        Step::Go { channel, .. } => Some(channel),
        _ => None,
    }
}

/// `UserAction::OpenGuild`: the guild keys' rule ([`guild_target`]); the guild alone when
/// it has nothing to open, and nothing for the guild shown with a channel open (#645).
fn open_guild(app: &App, guild: Snowflake) -> Step {
    if app.ui.selected_guild == Some(guild) && app.ui.selected_channel.is_some() {
        return Step::Events(Vec::new());
    }
    guild_target(app, guild).unwrap_or_else(|| events(UserAction::SelectGuild(Some(guild))))
}

fn guild_channels(app: &App, guild: Snowflake) -> impl Iterator<Item = &Channel> {
    app.guilds
        .by_id
        .get(&guild)
        .into_iter()
        .flat_map(|record| record.channels.iter())
        .filter_map(|id| app.channels.by_id.get(id))
}

/// A channel keyboard navigation may open: no category, link or thread, and visible.
fn navigable(app: &App, channel: &Channel) -> bool {
    !matches!(
        channel.r#type,
        ChannelType::GuildCategory | ChannelType::GuildLink
    ) && !crate::chat::threads::is_thread(channel.r#type)
        && can_view(app, channel)
}

/// The guild walk (`flattenGuildChannelsByDisplayOrder`, `organizeChannels`): the channels
/// without a category, then each category by position; in each, the text channels then the
/// voice channels by position. Muted and collapsed make no difference.
#[must_use]
pub fn walk_order(app: &App, guild: Snowflake) -> Vec<Snowflake> {
    let channels: Vec<&Channel> = guild_channels(app, guild).collect();
    let mut categories: Vec<&Channel> = channels
        .iter()
        .copied()
        .filter(|channel| channel.r#type == ChannelType::GuildCategory)
        .collect();
    categories.sort_by_key(|category| (category.position.unwrap_or(0), category.id));
    let mut rows: Vec<&Channel> = channels
        .iter()
        .copied()
        .filter(|channel| navigable(app, channel))
        .collect();
    rows.sort_by_key(|channel| {
        (
            channel.r#type == ChannelType::GuildVoice,
            channel.position.unwrap_or(0),
            channel.id,
        )
    });
    let in_group = |parent: Option<Snowflake>| {
        rows.iter()
            .filter(move |channel| channel.parent_id == parent)
            .map(|channel| channel.id)
    };
    let mut order: Vec<Snowflake> = in_group(None).collect();
    for category in categories {
        order.extend(in_group(Some(category.id)));
    }
    order
}

/// `getNextChannel` over the guild walk filtered by `keep`.
fn walk(app: &App, guild: Snowflake, dir: Dir, keep: impl Fn(Snowflake) -> bool) -> Option<Step> {
    let channels: Vec<Snowflake> = walk_order(app, guild)
        .into_iter()
        .filter(|id| keep(*id))
        .collect();
    let count = channels.len();
    if count == 0 {
        return None;
    }
    let current = app
        .ui
        .selected_channel
        .and_then(|selected| channels.iter().position(|id| *id == selected));
    let index = match (current, dir) {
        (Some(index), dir) => step_index(index, count, dir),
        (None, Dir::Next) => 0,
        (None, Dir::Previous) => count - 1,
    };
    Some(Step::Go {
        guild: Some(guild),
        channel: channels[index],
    })
}

/// `cycleDirectMessageContext`: `[home, …DMs]`.
fn dm_walk(app: &App, dir: Dir) -> Option<Step> {
    let dms: Vec<Snowflake> = dm_list(app).into_iter().map(|channel| channel.id).collect();
    let count = dms.len() + 1;
    let current = app
        .ui
        .selected_channel
        .and_then(|selected| dms.iter().position(|id| *id == selected))
        .map_or(0, |index| index + 1);
    match step_index(current, count, dir).checked_sub(1) {
        None => Some(Step::Home),
        Some(index) => Some(Step::Go {
            guild: None,
            channel: dms[index],
        }),
    }
}

/// The "Unread channels" list of the original's inbox (`getUnreadChannels`): the channels
/// that are unread (not muted) or mentioned, most recent message first. Threads are left
/// out.
fn unread_list(app: &App) -> Vec<Snowflake> {
    let mut channels: Vec<&Channel> = app
        .channels
        .by_id
        .values()
        .filter(|channel| {
            channel.r#type != ChannelType::GuildCategory
                && !crate::chat::threads::is_thread(channel.r#type)
                && can_view(app, channel)
                && (unread(app, channel.id) || mention_count(app, channel.id) > 0)
        })
        .collect();
    channels.sort_by_key(|channel| {
        std::cmp::Reverse((channel.last_message_id.unwrap_or(channel.id), channel.id))
    });
    channels.into_iter().map(|channel| channel.id).collect()
}

/// The first loaded message after the read marker of an unread channel
/// (`ReadStates.getOldestUnreadMessageId`); `None` when it is read or none is loaded.
/// First loaded sent message newer than the read marker for an unread `channel`.
#[must_use]
pub fn oldest_unread_message(app: &App, channel: Snowflake) -> Option<Snowflake> {
    if !has_unread_messages(app, channel) {
        return None;
    }
    let last_read = app.read_state.last_read(channel);
    app.messages
        .by_channel
        .get(&channel)?
        .items
        .iter()
        .find(|(id, record)| Some(**id) > last_read && record.state == MessageState::Sent)
        .map(|(id, _)| *id)
}

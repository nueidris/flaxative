//! Who is in a voice channel, under its row in the sidebar
//! (`fork:fluxer_app/src/features/app/components/layout/{VoiceParticipantsList,
//! VoiceParticipantItem,GroupedVoiceParticipant,CollapsedCategoryVoiceParticipants,
//! VoiceChannelUserCount}.{tsx,module.css}` and `features/ui/avatars/AvatarStack*`).
//!
//! [`channel`] is the testable half: what the sidebar shows for one voice channel, computed
//! from the store's `voice_channel_participants` selector. A user in the channel from
//! several devices is one row with a "(N)" button that shows the devices ([`State`] keeps
//! which are shown; that is view state, as in the web app). [`stack`] is the row of avatars
//! that stands in for the participants while their category is collapsed.
//!
//! [`participant_rows`], [`user_count_badge`], [`collapsed_category`] and
//! [`collapsed_channel`] draw them; each participant is a row of the sidebar's channel list
//! of its own, which a user with MOVE_MEMBERS drags onto another voice channel to move them
//! there (#1555, `sidebar.rs`). A right-click on a participant emits
//! `Message::OpenParticipantMenu` with the cursor's position. The row of somebody who shares
//! their screen ends with the LIVE badge, opens the [`stream_hover`] card when the cursor
//! rests on it and watches on a double click.
//!
//! The row of somebody playing a game ends, left of the state icons, with the game's picture
//! as an 18 px circle (game icons spec §7.9, Charles 2026-11-29: "in a voice channel, instead
//! of having the name of the game show, we should only show the icon like on discord"):
//! [`GameIconSize::VoiceRow`], the game's name as its tooltip, the bare controller without a
//! picture or on a server without game icons. The row keeps the height of a row without a
//! game; the name gives way first (cut with an ellipsis), and when less than
//! [`MIN_NAME_ROOM`] would be left for it the tile is left out ([`GAME_TILE_GAP`]). A sensor
//! on the tile says when it comes near the sidebar's viewport ([`GAME_ANTICIPATE`],
//! [`Message::VoiceGameInView`]), and only those rows' pictures are asked for
//! (`media::game_pictures_wanted`).
//!
//! "In the channel" ([`VoiceChannelModel::connected`]) is this client's own voice connection
//! ([`client_in`]); the row of that connection is highlighted ([`DeviceModel::current`],
//! #111).

use std::collections::BTreeSet;

use flaxative_core::media_urls::default_avatar_index;
use flaxative_core::selectors::{
    VoiceParticipantRow, stream_of, voice_channel_participants, voice_channel_user_count,
    voice_channels_participants,
};
use flaxative_core::{App, Avatar};
use fluxer_proto::Snowflake;
use fluxer_proto::stream::StreamKey;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{Column, Row, Stack, button, column, container, row, sensor, svg, text};
use iced::{
    Center, Color, Event, Fill, Length, Padding, Pixels, Point, Rectangle, Size, Vector, border,
    mouse,
};

use super::Message;
use super::media::{self, Animate};
use super::soundboard::effect::{self, EffectModel};
use super::stream_hover;
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::widgets::game_icon::{self, GameIconSize, GameIconSlot};
use crate::widgets::inline_flow::measure_text;
use crate::widgets::speaking_ring::{self, speaking_ring};
use crate::widgets::tag_chip::{self, ChipSize};
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::voice_state_icons::{self, VoiceStateIcons};
use crate::widgets::{avatar, popout};

/// `<AvatarWithPresence size={24}>` in a participant's row.
pub(crate) const AVATAR_SIZE: f32 = 24.0;
/// `.participantRow { gap: 0.375rem }`.
pub(crate) const ROW_GAP: f32 = 6.0;
/// `.participantRow { border-radius: 0.375rem }`.
pub(crate) const ROW_RADIUS: f32 = 6.0;
/// As in VoiceParticipantItem and GroupedVoiceParticipant, indent the content
/// inside the hover surface. Keep the native avatar at 32 px from the panel edge.
pub(crate) const ROW_PADDING: Padding = Padding {
    top: 4.0,
    right: 8.0,
    bottom: 4.0,
    left: 24.0,
};
/// `.participantName { font-size: 0.875rem; line-height: 1.25rem }`.
pub(crate) const NAME_SIZE: f32 = 14.0;
pub(crate) const NAME_LINE_HEIGHT: f32 = 20.0;
/// Both edges line up with the channel rows, including their pointer targets.
const LIST_PADDING: Padding = Padding {
    top: 4.0,
    right: 8.0,
    bottom: 0.0,
    left: 8.0,
};
const LIST_GAP: f32 = 2.0;
/// Device rows have the same surface as their parent and an extra 1rem inside.
const DEVICES_PADDING: Padding = Padding {
    top: 2.0,
    right: 0.0,
    bottom: 0.0,
    left: 0.0,
};
/// `.iconContainer { height: 1.25rem; width: 1.25rem }`: the device icon.
const DEVICE_ICON_SIZE: f32 = 20.0;
/// `.deviceCountButton { font-size: 0.75rem }`.
const DEVICE_COUNT_SIZE: f32 = 12.0;
/// `.nameContainer { gap: 0.25rem }`.
const NAME_GAP: f32 = 4.0;
/// The least room the name keeps beside the game's tile: with less, the tile is left out
/// (the name, then the state icons, matter more than the game).
pub const MIN_NAME_ROOM: f32 = 40.0;
/// Between the name (or the sound's emoji) and the game's tile: the row's gap.
pub const GAME_TILE_GAP: f32 = ROW_GAP;
/// How far from the sidebar's viewport a game tile asks for its picture: about a screen.
pub const GAME_ANTICIPATE: f32 = 720.0;
/// The id of a participant row's game tile and of its state icons (the containers around
/// them), by which the layout tests find them.
pub const GAME_TILE_ID: &str = "voice-row-game-tile";
pub const STATE_ICONS_ID: &str = "voice-row-state-icons";
/// `SoundboardEffectEmoji.module.css .inline { margin-left: var(--spacing-1) }`.
const EFFECT_MARGIN: f32 = 4.0;

/// `VoiceChannelUserCount .wrapper { height: 1rem; border-radius: 0.25rem; font-size:
/// 0.75rem; line-height: 0.875rem }`.
pub const COUNT_HEIGHT: f32 = 16.0;
const COUNT_RADIUS: f32 = 4.0;
const COUNT_SIZE: f32 = 12.0;
const COUNT_LINE_HEIGHT: f32 = 14.0;
/// `.users { width: 1.75rem }` and `.total { width: 1.25rem }`.
pub const COUNT_USERS_WIDTH: f32 = 28.0;
pub const COUNT_TOTAL_WIDTH: f32 = 20.0;
/// `.total { padding-inline: 0.125rem 0.25rem }`.
const COUNT_TOTAL_PADDING_START: f32 = 2.0;
const COUNT_TOTAL_PADDING_END: f32 = 4.0;
/// `.total::after { border-inline-end: 0.3125rem; border-top: 1rem }`: the diagonal notch
/// the limit cell reaches into the count cell with, from its bottom left corner up to its
/// own top left one.
pub const COUNT_NOTCH_WIDTH: f32 = 5.0;

/// `<AvatarStack size={28} maxVisible={5}>` of the collapsed rows.
const STACK_AVATAR_SIZE: f32 = 28.0;
/// How many avatars a collapsed row shows before "+N".
pub const STACK_MAX_VISIBLE: usize = 5;
/// `AvatarStackGeometry.ts`: neighbours overlap by `round(0.35 * size)`, and every avatar
/// has an outline of `round(0.05 * size)` (1 to 3 px) in the stack's backdrop.
const STACK_STEP: f32 = STACK_AVATAR_SIZE - 10.0;
const STACK_OUTLINE: f32 = 1.0;
/// `.remainingCount { font-size: 0.625rem }`.
const STACK_REMAINING_SIZE: f32 = 10.0;
/// `CollapsedCategoryVoiceParticipants .container`: `margin-inline: 0.5rem; padding:
/// 0.25rem 0.5rem; gap: 0.375rem`.
const COLLAPSED_PADDING: Padding = Padding {
    top: 4.0,
    right: 16.0,
    bottom: 4.0,
    left: 16.0,
};
/// `.channelContainer`: the same, with `margin-top: 0.25rem; margin-inline-start: 1.5rem`.
const COLLAPSED_CHANNEL_PADDING: Padding = Padding {
    top: 8.0,
    right: 16.0,
    bottom: 4.0,
    left: 32.0,
};
/// `.icon { height: 1.25rem; width: 1.25rem }`: the speaker before a category's avatars.
const COLLAPSED_ICON_SIZE: f32 = 20.0;

/// The device rows' names (`VoiceParticipantItem.tsx`).
pub const DESKTOP_DEVICE: &str = "Desktop device";
pub const MOBILE_DEVICE: &str = "Mobile device";

/// Whose devices are shown, per voice channel, and whose game tiles are near the sidebar's
/// viewport. View state: it is forgotten with the window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// `(channel, user)` of every expanded group.
    expanded: BTreeSet<(Snowflake, Snowflake)>,
    /// `(channel, user)` of every row whose game tile is in or near the viewport, as the
    /// tiles' sensors last said ([`Message::VoiceGameInView`]). A row that went away without
    /// saying so stays here; `media::game_pictures_wanted` asks only for the rows still drawn.
    games_in_view: BTreeSet<(Snowflake, Snowflake)>,
}

impl State {
    /// Whether the devices of `user` in `channel` are shown.
    #[must_use]
    pub fn is_expanded(&self, channel: Snowflake, user: Snowflake) -> bool {
        self.expanded.contains(&(channel, user))
    }

    /// Shows the devices of `user` in `channel`, or hides them again.
    pub fn toggle(&mut self, channel: Snowflake, user: Snowflake) {
        if !self.expanded.remove(&(channel, user)) {
            self.expanded.insert((channel, user));
        }
    }

    /// Notes that the game tile of `user` in `channel` came near the viewport, or left it.
    pub fn set_game_in_view(&mut self, channel: Snowflake, user: Snowflake, in_view: bool) {
        if in_view {
            self.games_in_view.insert((channel, user));
        } else {
            self.games_in_view.remove(&(channel, user));
        }
    }

    /// `(channel, user)` of the rows whose game tiles are in or near the viewport.
    pub fn games_in_view(&self) -> impl Iterator<Item = (Snowflake, Snowflake)> + '_ {
        self.games_in_view.iter().copied()
    }
}

/// What the sidebar shows for one voice channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceChannelModel {
    /// The channel's guild, for `UserAction::JoinVoice`; `None` for a channel the client
    /// does not know.
    pub guild_id: Option<Snowflake>,
    /// This client's own voice connection is in the channel, or joining it
    /// ([`client_in`]): a click opens it instead of joining. Being there from another device
    /// only does not count (#111).
    pub connected: bool,
    /// Shown beside the channel's name when the channel has a user limit.
    pub user_count: Option<UserCount>,
    /// One per user, in the selector's order.
    pub participants: Vec<ParticipantModel>,
}

/// The "02 | 10" badge of a voice channel with a user limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserCount {
    /// Connections in the channel (a user on two devices counts twice, as in the web app).
    pub current: usize,
    pub limit: u32,
}

impl UserCount {
    /// The two numbers as the badge writes them: at least two digits, no grouping.
    #[must_use]
    pub fn labels(&self) -> (String, String) {
        (format!("{:02}", self.current), format!("{:02}", self.limit))
    }

    /// The badge's two cells, left to right: the count (`.users`) and the limit (`.total`,
    /// on `--background-modifier-selected`, with the notch).
    #[must_use]
    pub fn cells(&self) -> [BadgeCell; 2] {
        let (current, limit) = self.labels();
        [
            BadgeCell {
                label: current,
                width: COUNT_USERS_WIDTH,
                notch: false,
            },
            BadgeCell {
                label: limit,
                width: COUNT_TOTAL_WIDTH,
                notch: true,
            },
        ]
    }
}

/// One cell of the user-limit badge.
#[derive(Clone, Debug, PartialEq)]
pub struct BadgeCell {
    pub label: String,
    pub width: f32,
    /// The cell reaches into the one before it with the diagonal notch
    /// ([`COUNT_NOTCH_WIDTH`]).
    pub notch: bool,
}

/// The badge the row of `voice` shows: its user count, unless the row's hover affordances
/// are `active` (`ChannelItem.tsx:517-528` and `ChannelItem.module.css:366-390`: a voice
/// channel's row trades the badge for its hover buttons while it is hovered, its context menu
/// is open or its chat is open; see [`hover_affordances`]).
#[must_use]
pub fn shown_user_count(voice: &VoiceChannelModel, active: bool) -> Option<UserCount> {
    voice.user_count.filter(|_| !active)
}

/// Whether a voice channel's row shows its hover affordances (`hoverAffordancesActive`):
/// while it is `hovered`, while its context menu is open (`menu_open`, `contextMenuOpen`) or
/// while it is the `selected` channel, its chat open (`shouldShowSelectedState`, a voice
/// channel selected by path) (#634).
#[must_use]
pub const fn hover_affordances(hovered: bool, menu_open: bool, selected: bool) -> bool {
    hovered || menu_open || selected
}

/// One user in a voice channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParticipantModel {
    pub user_id: Snowflake,
    /// Nickname, display name or username, as the selector gives it.
    pub name: String,
    /// Where the user's avatar is.
    pub avatar: Avatar,
    /// Draw the speaking ring: one of the user's devices is heard.
    pub speaking: bool,
    /// The logged-in user: the name is written in the primary text colour.
    pub current_user: bool,
    /// For a user on several devices, what holds for the user as a whole
    /// (`GroupedVoiceParticipant.tsx`): muted only when every device is.
    pub icons: VoiceStateIcons,
    /// The user's connections, by connection id. One for most users; with more, the row is
    /// a group with a "(N)" button.
    pub devices: Vec<DeviceModel>,
    /// The group's devices are shown. Always `false` for a user on one device.
    pub expanded: bool,
    /// The screen share the row stands for: the user's first sharing device's. `None` when
    /// none of them shares (and in what [`participants`] alone computes; [`channel`] fills
    /// it in from the store).
    pub stream: Option<StreamKey>,
    /// The emoji of a sound the user just played in this channel, after their name
    /// (`SoundboardEffectEmoji variant="inline"`). Only on a one-device row, as in the
    /// original (`{!isGroupedItem && …}`; a group's head is another component, without
    /// one). `None` in what [`participants`] alone computes; [`channel`] fills it in.
    pub effect: Option<EffectModel>,
    /// The name of the game the user is shown playing (Game activity spec §9.1): the
    /// tooltip of the game's tile at the row's end (game icons spec §7.9), the row's height
    /// unchanged. `None` draws no tile. `None` in what [`participants`] alone computes;
    /// [`channel`] fills it in.
    pub activity: Option<String>,
    /// The game's pictures for its tile (`game_icon::slot` at [`GameIconSize::VoiceRow`]);
    /// `None` on a server without game icons, where the tile is the controller glyph.
    pub game_icon: Option<GameIconSlot>,
    /// The community tag the user wears (#1530), after their name, before the game's tile and
    /// the state icons. `None` in what [`participants`] alone computes; [`channel`] fills it
    /// in (with the channel's community as the context of its hide bit).
    pub tag: Option<flaxative_core::guild_tags::TagChip>,
    /// Where the tag's badge picture is (filled in with [`tag`](Self::tag)).
    pub tag_badge: Option<url::Url>,
}

/// One connection of a user in a voice channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceModel {
    pub connection_id: String,
    /// This client's own connection (`isCurrentUserConnection`): the row has the hover
    /// background and the primary text colour while not speaking
    /// (`.participantRowCurrentConnection`, `.deviceIconCurrent`, #111).
    pub current: bool,
    /// A mobile client: the phone icon and "Mobile device".
    pub mobile: bool,
    pub speaking: bool,
    pub icons: VoiceStateIcons,
    /// The device's screen share, when it shares (filled in by [`channel`]).
    pub stream: Option<StreamKey>,
}

impl DeviceModel {
    /// The device row's name.
    #[must_use]
    pub fn label(&self) -> &'static str {
        if self.mobile {
            MOBILE_DEVICE
        } else {
            DESKTOP_DEVICE
        }
    }
}

/// The avatars that stand in for the participants of a collapsed category.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StackModel {
    /// At most [`STACK_MAX_VISIBLE`].
    pub avatars: Vec<StackAvatar>,
    /// How many more users there are: the "+N" after the avatars.
    pub remaining: usize,
}

/// One avatar of a [`StackModel`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackAvatar {
    pub user_id: Snowflake,
    pub avatar: Avatar,
    pub speaking: bool,
}

/// What the sidebar shows for the voice channel `channel_id`. A channel nobody is in, or
/// one the client does not know, has no participants.
#[must_use]
pub fn channel(app: &App, channel_id: Snowflake, state: &State) -> VoiceChannelModel {
    let known = app.channels.by_id.get(&channel_id);
    let me = app.session.user().map(|user| user.id);
    let rows = voice_channel_participants(app, channel_id);
    let mut participants = participants(&rows, me);
    let own = app.voice.connection.connection_id();
    for participant in &mut participants {
        participant.avatar = avatar_of(app, participant.user_id, known.and_then(|c| c.guild_id));
        participant.expanded =
            participant.devices.len() > 1 && state.is_expanded(channel_id, participant.user_id);
        for device in &mut participant.devices {
            device.stream = stream_of(app, participant.user_id, &device.connection_id);
            device.current = participant.current_user && own == Some(device.connection_id.as_str());
        }
        participant.stream = participant
            .devices
            .iter()
            .find_map(|device| device.stream.clone());
        participant.effect = (participant.devices.len() == 1)
            .then(|| effect::of_user(app, participant.user_id, channel_id, effect::INLINE_SIZE))
            .flatten();
        let game = super::status_popout::activity(app, participant.user_id);
        participant.game_icon = game
            .as_ref()
            .and_then(|game| game_icon::slot(app, game.icon.as_ref(), GameIconSize::VoiceRow));
        participant.activity = game.map(|game| game.name);
        participant.tag = flaxative_core::guild_tags::tag_chip(
            app,
            participant.user_id,
            None,
            known.and_then(|c| c.guild_id),
        );
        participant.tag_badge = participant.tag.as_ref().and_then(|chip| {
            super::status_popout::endpoints(app)
                .and_then(|endpoints| tag_chip::badge_url(chip, endpoints, ChipSize::Dense))
        });
    }
    VoiceChannelModel {
        guild_id: known.and_then(|channel| channel.guild_id),
        connected: client_in(app, channel_id),
        user_count: known
            .and_then(|_| flaxative_core::voice::user_limit(app, channel_id))
            .map(|limit| UserCount {
                current: voice_channel_user_count(app, channel_id),
                limit,
            }),
        participants,
    }
}

/// Whether this client's own voice connection is in `channel_id` or on its way there (the
/// original's `isConnected`: the media engine's channel), not one that failed.
#[must_use]
pub fn client_in(app: &App, channel_id: Snowflake) -> bool {
    let connection = &app.voice.connection;
    !matches!(
        connection,
        flaxative_core::voice::VoiceConnection::Failed { .. }
    ) && connection
        .target()
        .is_some_and(|target| target.channel_id == channel_id)
}

/// The selector's rows as the sidebar's rows: one per user, the user's devices inside it.
/// `me` is the logged-in user. Nobody is expanded and every avatar is the default one;
/// [`channel`] fills those in from the store and the view state.
///
/// What the web app decides in `VoiceParticipantDisplayState.ts` is decided here: somebody
/// who is muted (by themselves, by a moderator or by a missing permission) is not shown as
/// speaking, whatever the room reports.
#[must_use]
pub fn participants(rows: &[VoiceParticipantRow], me: Option<Snowflake>) -> Vec<ParticipantModel> {
    let mut users: Vec<Snowflake> = Vec::new();
    for row in rows {
        if !users.contains(&row.user_id) {
            users.push(row.user_id);
        }
    }
    users
        .into_iter()
        .map(|user_id| {
            let of_user: Vec<&VoiceParticipantRow> =
                rows.iter().filter(|row| row.user_id == user_id).collect();
            let devices: Vec<DeviceModel> = of_user
                .iter()
                .map(|row| DeviceModel {
                    connection_id: row.connection_id.clone(),
                    current: false,
                    mobile: row.is_mobile,
                    speaking: is_speaking(row),
                    icons: device_icons(row),
                    stream: None,
                })
                .collect();
            ParticipantModel {
                user_id,
                name: of_user
                    .first()
                    .map(|row| row.display_name.clone())
                    .unwrap_or_default(),
                avatar: Avatar::Default(default_avatar_index(user_id)),
                speaking: devices.iter().any(|device| device.speaking),
                current_user: me == Some(user_id),
                icons: user_icons(&devices),
                devices,
                expanded: false,
                stream: None,
                effect: None,
                activity: None,
                game_icon: None,
                tag: None,
                tag_badge: None,
            }
        })
        .collect()
}

/// `resolveVoiceParticipantSpeaking`.
fn is_speaking(row: &VoiceParticipantRow) -> bool {
    row.speaking && !row.self_mute && !row.suppress && !row.server_mute
}

fn device_icons(row: &VoiceParticipantRow) -> VoiceStateIcons {
    VoiceStateIcons {
        camera: row.video,
        self_mute: row.self_mute,
        self_deaf: row.self_deaf,
        server_mute: row.server_mute,
        server_deaf: row.server_deaf,
        permission_mute: row.suppress,
        live: row.stream,
    }
}

/// The icons of a user's own row. On one device they are the device's; on several, the
/// camera, the screen share and what a moderator did show when any device has them, the
/// user's own mute and deafen only when every device has them.
fn user_icons(devices: &[DeviceModel]) -> VoiceStateIcons {
    let any = |of: fn(&VoiceStateIcons) -> bool| devices.iter().any(|device| of(&device.icons));
    let all = |of: fn(&VoiceStateIcons) -> bool| {
        !devices.is_empty() && devices.iter().all(|device| of(&device.icons))
    };
    VoiceStateIcons {
        camera: any(|icons| icons.camera),
        self_mute: all(|icons| icons.self_mute || icons.permission_mute),
        self_deaf: all(|icons| icons.self_deaf),
        server_mute: any(|icons| icons.server_mute),
        server_deaf: any(|icons| icons.server_deaf),
        permission_mute: any(|icons| icons.permission_mute),
        live: any(|icons| icons.live),
    }
}

/// The avatars of everybody in `channels`, each user once, the users of all the channels
/// sorted together by name as the original's collapsed category does (`voice_channels_participants`,
/// #111).
#[must_use]
pub fn stack(app: &App, channels: &[Snowflake]) -> StackModel {
    let guild = channels
        .iter()
        .find_map(|channel_id| app.channels.by_id.get(channel_id))
        .and_then(|channel| channel.guild_id);
    let mut avatars: Vec<StackAvatar> = Vec::new();
    for row in voice_channels_participants(app, channels) {
        let speaking = is_speaking(&row);
        match avatars
            .iter_mut()
            .find(|avatar| avatar.user_id == row.user_id)
        {
            Some(avatar) => avatar.speaking |= speaking,
            None => avatars.push(StackAvatar {
                user_id: row.user_id,
                avatar: avatar_of(app, row.user_id, guild),
                speaking,
            }),
        }
    }
    let remaining = avatars.len().saturating_sub(STACK_MAX_VISIBLE);
    avatars.truncate(STACK_MAX_VISIBLE);
    StackModel { avatars, remaining }
}

/// The avatar of `user_id` in the guild of the voice channel (`AvatarWithPresence` with
/// `guildId`: the member's own avatar first); the default avatar for a user the client has
/// never seen and while the media endpoint is not known.
fn avatar_of(app: &App, user_id: Snowflake, guild: Option<Snowflake>) -> Avatar {
    media::user_avatar(app, user_id, guild)
}

/// What to draw for an avatar: it plays while the participant speaks
/// (`AvatarWithPresence.tsx:53-80`).
fn face(media: &media::State, avatar: &Avatar, speaking: bool) -> avatar::Source {
    media.avatar(avatar, Animate::playing_if(speaking))
}

/// Every avatar the sidebar's voice channels show, with whether it plays: for the
/// selected guild's voice channels.
#[must_use]
pub fn avatars(app: &App, state: &State) -> Vec<(Avatar, bool)> {
    let Some(guild) = app.ui.selected_guild else {
        return Vec::new();
    };
    flaxative_core::selectors::channel_tree(app, guild)
        .into_iter()
        .flat_map(|section| section.channels)
        .filter(|channel| channel.r#type == fluxer_proto::ChannelType::GuildVoice)
        .flat_map(|channel| channel_avatars(app, channel.id, state))
        .collect()
}

fn channel_avatars(app: &App, channel_id: Snowflake, state: &State) -> Vec<(Avatar, bool)> {
    channel(app, channel_id, state)
        .participants
        .into_iter()
        .map(|participant| (participant.avatar, participant.speaking))
        .collect()
}

/// The participants of `channel_id`, one under the other ([`participant_rows`] in a
/// column); `None` when nobody is there.
pub fn list<'a>(
    channel_id: Snowflake,
    guild_id: Option<Snowflake>,
    participants: &[ParticipantModel],
    media: &media::State,
) -> Option<Element<'a, Message>> {
    let rows = participant_rows(channel_id, guild_id, participants, media, 0.0, false);
    (!rows.is_empty()).then(|| {
        rows.into_iter()
            .fold(Column::new().width(Fill), |list, (_, row)| list.push(row))
            .into()
    })
}

/// The participants of `channel_id`, one row each, with their user ids: for a list that
/// puts `spacing` between its rows (the sidebar's channel list), drawn as one column of
/// them would be (`.container`'s margins around them, its gap between them), so each can be
/// a row of its own that is dragged (#1555). Empty when nobody is there.
///
/// A left click on a participant's row opens their profile in `guild_id`
/// (`VoiceParticipantItem.tsx:332-344`); a right click the participant menu. `draggable`
/// rows open the profile on the release, not the press, as a press there may start a drag
/// instead.
pub fn participant_rows<'a>(
    channel_id: Snowflake,
    guild_id: Option<Snowflake>,
    participants: &[ParticipantModel],
    media: &media::State,
    spacing: f32,
    draggable: bool,
) -> Vec<(Snowflake, Element<'a, Message>)> {
    let last = participants.len().saturating_sub(1);
    participants
        .iter()
        .enumerate()
        .map(|(index, participant)| {
            let user_id = participant.user_id;
            let view = participant_view(channel_id, participant, media);
            let open = move |bounds| Message::OpenProfile {
                user_id,
                guild_id,
                bounds,
            };
            let view = if draggable {
                popout::trigger_on_click(view, open)
            } else {
                popout::trigger(view, open)
            };
            // Resting on a participant fetches their profile (#218).
            let view = iced::widget::mouse_area(view)
                .on_enter(Message::HoverProfile {
                    user_id,
                    guild_id,
                    hovered: true,
                })
                .on_exit(Message::HoverProfile {
                    user_id,
                    guild_id,
                    hovered: false,
                });
            // The list's margin above the first, its gap (less the list's own spacing)
            // above the others, its margin below the last.
            let padding = Padding {
                top: if index == 0 {
                    LIST_PADDING.top
                } else {
                    (LIST_GAP - spacing).max(0.0)
                },
                bottom: if index == last {
                    LIST_PADDING.bottom
                } else {
                    0.0
                },
                ..LIST_PADDING
            };
            (user_id, container(view).width(Fill).padding(padding).into())
        })
        .collect()
}

fn participant_view<'a>(
    channel_id: Snowflake,
    participant: &ParticipantModel,
    media: &media::State,
) -> Element<'a, Message> {
    let user_id = participant.user_id;
    let face = speaking_ring(
        avatar::view(
            face(media, &participant.avatar, participant.speaking),
            AVATAR_SIZE,
            // No presence dot in a voice row.
            None,
        ),
        AVATAR_SIZE,
        participant.speaking,
    );
    let icons = (!participant.icons.shown().is_empty()).then(|| {
        container(voice_state_icons::view(
            participant.icons,
            participant.current_user,
        ))
        .id(iced::widget::Id::new(STATE_ICONS_ID))
        .into()
    });

    let [device] = participant.devices.as_slice() else {
        return group_view(channel_id, participant, media, face, icons);
    };
    let connection_id = device.connection_id.clone();
    let current = device.current;
    let effect = participant
        .effect
        .as_ref()
        .map(|effect| inline_effect(effect, &media.images, media.elapsed));
    // The name and the sound's emoji after it, the row's gap between them as before.
    let lead = row![fitted_name(&participant.name, chip_art(participant, media))]
        .push(effect)
        .spacing(ROW_GAP)
        .width(Fill)
        .align_y(Center);
    let content = row![face, with_game(lead.into(), channel_id, participant, media)]
        .push(icons)
        .spacing(ROW_GAP)
        .align_y(Center);
    streaming(
        surface(
            content,
            ROW_PADDING,
            // `.participantRowCurrentConnection`: this client's own row, as when speaking.
            participant.speaking || current,
            participant.speaking || participant.current_user,
            move |position| Message::OpenParticipantMenu {
                user_id,
                connection_id: Some(connection_id.clone()),
                position,
            },
        ),
        participant.stream.as_ref(),
    )
}

/// `SoundboardEffectEmoji variant="inline"`: the 16 px emoji after the name
/// (`.inline { margin-left: var(--spacing-1); flex-shrink: 0 }`), the sound's name as its
/// tooltip once the sound list is loaded.
fn inline_effect<'a>(
    effect: &EffectModel,
    images: &crate::images::Images,
    elapsed: std::time::Duration,
) -> Element<'a, Message> {
    let glyph = container(effect::view(
        effect::resolve(effect, images, elapsed),
        effect::INLINE_SIZE,
    ))
    .padding(Padding {
        left: EFFECT_MARGIN,
        ..Padding::ZERO
    });
    match &effect.sound_name {
        Some(sound) => tooltip_for(glyph, sound, Position::Top).into(),
        None => glyph.into(),
    }
}

/// A row that stands for a screen share: its hover card and its double click.
fn streaming<'a>(row: Element<'a, Message>, stream: Option<&StreamKey>) -> Element<'a, Message> {
    match stream {
        Some(key) => stream_hover::row(row, key.clone(), Message::StreamHover),
        None => row,
    }
}

/// A user on several devices: their row with the "(N)" button and, when expanded, one row
/// per device under it.
fn group_view<'a>(
    channel_id: Snowflake,
    participant: &ParticipantModel,
    media: &media::State,
    face: Element<'a, Message>,
    icons: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let user_id = participant.user_id;
    let count = participant.devices.len();
    let toggle = button(
        text(format!("({count})"))
            .size(DEVICE_COUNT_SIZE)
            .line_height(Pixels(NAME_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_link),
            }),
    )
    .padding(0)
    .on_press(Message::ToggleDevices {
        channel_id,
        user_id,
    })
    .style(|_theme: &Theme, _status| button::Style::default());
    let hint = if participant.expanded {
        format!("Hide {count} devices")
    } else {
        format!("Show {count} devices")
    };

    // The community tag (#1530): the name cut first, then the chip dropped
    // ([`tag_chip::fit`]), in what the "(N)" leaves.
    let named = match chip_art(participant, media) {
        Some(art) => {
            let count_width = measure_text(
                &format!("({count})"),
                crate::theme::fonts::FONT_SANS,
                DEVICE_COUNT_SIZE,
            )
            .ceil()
                + NAME_GAP;
            tag_chip::name_line_within(
                move |room| room - count_width,
                participant.name.clone(),
                FONT_SANS_MEDIUM,
                NAME_SIZE,
                NAME_LINE_HEIGHT,
                Some(art),
                ChipSize::Dense,
                |theme: &Theme| theme.colors().background_secondary,
                |guild_id, bounds| Message::OpenTagCard { guild_id, bounds },
                |shown, _| {
                    text(shown)
                        .size(NAME_SIZE)
                        .line_height(Pixels(NAME_LINE_HEIGHT))
                        .font(FONT_SANS_MEDIUM)
                        .wrapping(Wrapping::None)
                        .into()
                },
            )
        }
        None => name(&participant.name, Length::Shrink),
    };
    let name_row = row![named]
        .push(tooltip_for(toggle, &hint, Position::Top))
        .spacing(NAME_GAP)
        .align_y(Center);
    // The name and its "(N)" take what the state icons and the game's tile leave.
    let lead = container(name_row).width(Fill).clip(true);
    let content = row![face, with_game(lead.into(), channel_id, participant, media)]
        .push(icons)
        .spacing(ROW_GAP)
        .align_y(Center);
    let head = streaming(
        surface(
            content,
            ROW_PADDING,
            participant.speaking,
            participant.speaking || participant.current_user,
            // The user as a whole: no connection.
            move |position| Message::OpenParticipantMenu {
                user_id,
                connection_id: None,
                position,
            },
        ),
        participant.stream.as_ref(),
    );
    if !participant.expanded {
        return head;
    }

    let devices = participant
        .devices
        .iter()
        .fold(Column::new().spacing(LIST_GAP), |rows, device| {
            rows.push(device_view(user_id, participant.current_user, device))
        });
    column![head, container(devices).padding(DEVICES_PADDING)].into()
}

fn device_view<'a>(
    user_id: Snowflake,
    current_user: bool,
    device: &DeviceModel,
) -> Element<'a, Message> {
    let speaking = device.speaking;
    let current = device.current;
    let icon = svg(icons::svg(if device.mobile {
        IconName::DeviceMobile
    } else {
        IconName::Desktop
    }))
    .width(DEVICE_ICON_SIZE)
    .height(DEVICE_ICON_SIZE)
    .style(move |theme: &Theme, _| svg::Style {
        // `.deviceIconSpeaking { color: rgb(34 197 94) }`
        // `.deviceIconCurrent { color: var(--text-primary) }`.
        color: Some(if speaking {
            speaking_ring::COLOR
        } else if current {
            theme.colors().text_primary
        } else {
            theme.colors().text_primary_muted
        }),
    });
    let icons = (!device.icons.shown().is_empty())
        .then(|| voice_state_icons::view(device.icons, current_user));
    let connection_id = device.connection_id.clone();
    streaming(
        surface(
            row![icon, name(device.label(), Fill)]
                .push(icons)
                .spacing(ROW_GAP)
                .align_y(Center),
            Padding {
                left: ROW_PADDING.left + 16.0,
                ..ROW_PADDING
            },
            speaking || current,
            speaking || current,
            move |position| Message::OpenParticipantMenu {
                user_id,
                connection_id: Some(connection_id.clone()),
                position,
            },
        ),
        device.stream.as_ref(),
    )
}

/// `lead` (the name, and what follows it) with the game's tile after it when the participant
/// plays (game icons spec §7.9): the 18 px picture ([`GameIconSize::VoiceRow`], the icon
/// before the cover, the bare controller without either), the game's name as its tooltip,
/// and a sensor that says when the tile comes near the viewport. Without a game, `lead`
/// alone.
fn with_game<'a>(
    lead: Element<'a, Message>,
    channel_id: Snowflake,
    participant: &ParticipantModel,
    media: &media::State,
) -> Element<'a, Message> {
    match game_tile(channel_id, participant, &media.images) {
        Some(tile) => Element::new(WithTile { lead, tile }),
        None => lead,
    }
}

/// The game's tile of `participant`'s row: `None` when they play nothing (or what they play
/// is hidden from others).
pub fn game_tile<'a>(
    channel_id: Snowflake,
    participant: &ParticipantModel,
    images: &crate::images::Images,
) -> Option<Element<'a, Message>> {
    let game = game_tooltip(participant)?;
    let slot = participant.game_icon.clone().unwrap_or(GameIconSlot::Glyph);
    let picture = slot.picture_at(GameIconSize::VoiceRow, images);
    let tile = game_icon::tile(&slot, picture, GameIconSize::VoiceRow);
    let user_id = participant.user_id;
    let tile = sensor(tooltip_for(tile, game, Position::Top))
        .key((channel_id, user_id))
        .anticipate(GAME_ANTICIPATE)
        .on_show(move |_| Message::VoiceGameInView {
            channel_id,
            user_id,
            in_view: true,
        })
        .on_hide(Message::VoiceGameInView {
            channel_id,
            user_id,
            in_view: false,
        });
    Some(
        container(tile)
            .id(iced::widget::Id::new(GAME_TILE_ID))
            .into(),
    )
}

/// The tooltip of `participant`'s game tile: the game's name (the row shows it nowhere
/// else); `None` without a tile.
#[must_use]
pub fn game_tooltip(participant: &ParticipantModel) -> Option<&str> {
    participant.activity.as_deref()
}

/// The chip of `participant`'s worn tag, its badge from `media`'s images.
fn chip_art(participant: &ParticipantModel, media: &media::State) -> Option<tag_chip::ChipArt> {
    let chip = participant.tag.as_ref()?;
    Some(tag_chip::art_with(
        chip,
        Some(&media.images),
        participant.tag_badge.as_ref(),
    ))
}

/// A name on one line, as wide as the row leaves it, cut with an ellipsis when it does not
/// fit.
fn fitted_name<'a>(name: &str, chip: Option<tag_chip::ChipArt>) -> Element<'a, Message> {
    if let Some(art) = chip {
        // The name cut first, then the chip dropped (#1530).
        return container(tag_chip::name_line(
            name.to_owned(),
            FONT_SANS_MEDIUM,
            NAME_SIZE,
            NAME_LINE_HEIGHT,
            Some(art),
            ChipSize::Dense,
            |theme: &Theme| theme.colors().background_secondary,
            |guild_id, bounds| Message::OpenTagCard { guild_id, bounds },
            |shown, _| {
                text(shown)
                    .size(NAME_SIZE)
                    .line_height(Pixels(NAME_LINE_HEIGHT))
                    .font(FONT_SANS_MEDIUM)
                    .wrapping(Wrapping::None)
                    .into()
            },
        ))
        .width(Fill)
        .height(NAME_LINE_HEIGHT)
        .clip(true)
        .into();
    }
    let name = name.to_owned();
    container(iced::widget::responsive(move |bounds| {
        text(super::status_popout::ellipsize_in(
            &name,
            bounds.width,
            NAME_SIZE,
            FONT_SANS_MEDIUM,
        ))
        .size(NAME_SIZE)
        .line_height(Pixels(NAME_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None)
        .into()
    }))
    .width(Fill)
    .height(NAME_LINE_HEIGHT)
    .clip(true)
    .into()
}

/// A name on one line, cut off where the row ends. It has no colour of its own: the row's
/// surface says which one it is drawn in.
fn name<'a>(name: &str, width: Length) -> Element<'a, Message> {
    container(
        text(name.to_owned())
            .size(NAME_SIZE)
            .line_height(Pixels(NAME_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None),
    )
    .width(width)
    .height(NAME_LINE_HEIGHT)
    .clip(true)
    .into()
}

/// The badge of a voice channel with a user limit: who is there, and how many may be
/// (`VoiceChannelUserCount.{tsx,module.css}`). The limit cell's notch, a CSS border
/// triangle in the original, is a triangle drawn over the right edge of the count cell.
pub fn user_count_badge<'a>(count: UserCount) -> Element<'a, Message> {
    let [current, limit] = count.cells();
    let label = |label: String| {
        text(label)
            .size(COUNT_SIZE)
            .line_height(Pixels(COUNT_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
    };
    let notch = container(
        svg(svg::Handle::from_memory(NOTCH_SVG.as_bytes()))
            .width(COUNT_NOTCH_WIDTH)
            .height(COUNT_HEIGHT)
            // An SVG tint is opaque: the limit cell's translucent colour as it shows over
            // the badge's `--background-secondary`.
            .style(|theme: &Theme, _| svg::Style {
                color: Some(over_opaque(
                    theme.colors().background_secondary,
                    theme.colors().background_modifier_selected,
                )),
            }),
    )
    .width(Fill)
    .height(COUNT_HEIGHT)
    .align_x(iced::Right);
    let users = Stack::new()
        .push(
            container(label(current.label))
                .width(current.width)
                .height(COUNT_HEIGHT)
                .center(Fill)
                .clip(true)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().background_secondary.into()),
                    ..container::Style::default()
                }),
        )
        .push(notch)
        .width(current.width)
        .height(COUNT_HEIGHT);
    let total = container(label(limit.label))
        .width(limit.width)
        .height(COUNT_HEIGHT)
        .center_y(COUNT_HEIGHT)
        .align_x(Center)
        .padding(Padding {
            left: COUNT_TOTAL_PADDING_START,
            right: COUNT_TOTAL_PADDING_END,
            ..Padding::ZERO
        })
        .clip(true)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_selected.into()),
            ..container::Style::default()
        });
    container(row![users, total])
        .clip(true)
        .style(|theme: &Theme| container::Style {
            text_color: Some(theme.colors().text_tertiary),
            border: border::rounded(COUNT_RADIUS)
                .width(1)
                .color(theme.colors().theme_border),
            ..container::Style::default()
        })
        .into()
}

/// `fg` drawn over the opaque `bg`.
fn over_opaque(bg: Color, fg: Color) -> Color {
    Color {
        r: fg.r * fg.a + bg.r * (1.0 - fg.a),
        g: fg.g * fg.a + bg.g * (1.0 - fg.a),
        b: fg.b * fg.a + bg.b * (1.0 - fg.a),
        a: 1.0,
    }
}

/// The notch of the limit cell: `.total::after`'s right border under a transparent top one,
/// the triangle from the bottom left corner to the top right one.
const NOTCH_SVG: &str = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 5 16' \
     preserveAspectRatio='none'><path d='M5 0 L5 16 L0 16 Z' fill='currentColor'/></svg>";

/// Under a collapsed category: a speaker and the avatars of everybody in its voice
/// channels. `None` when nobody is there.
pub fn collapsed_category<'a>(
    stack: &StackModel,
    media: &media::State,
) -> Option<Element<'a, Message>> {
    if stack.avatars.is_empty() {
        return None;
    }
    let icon = svg(icons::svg(IconName::SpeakerHigh))
        .width(COLLAPSED_ICON_SIZE)
        .height(COLLAPSED_ICON_SIZE)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    Some(
        container(
            row![icon, avatar_stack(stack, media)]
                .spacing(ROW_GAP)
                .align_y(Center),
        )
        .width(Fill)
        .padding(COLLAPSED_PADDING)
        .clip(true)
        .into(),
    )
}

/// Under the voice channel the user is in, while its category is collapsed: the avatars of
/// everybody in it. `None` when nobody is there.
pub fn collapsed_channel<'a>(
    stack: &StackModel,
    media: &media::State,
) -> Option<Element<'a, Message>> {
    if stack.avatars.is_empty() {
        return None;
    }
    Some(
        container(avatar_stack(stack, media))
            .width(Fill)
            .padding(COLLAPSED_CHANNEL_PADDING)
            .clip(true)
            .into(),
    )
}

/// Overlapping avatars, the later over the earlier, then "+N" for those that do not fit.
fn avatar_stack<'a>(stack: &StackModel, media: &media::State) -> Element<'a, Message> {
    let disc = move |content: Element<'a, Message>| -> Element<'a, Message> {
        container(content)
            .padding(STACK_OUTLINE)
            // `--avatar-stack-outline-color`, by default `--background-tertiary`.
            .style(move |theme: &Theme| container::Style {
                background: Some(theme.colors().background_tertiary.into()),
                border: border::rounded(STACK_AVATAR_SIZE / 2.0 + STACK_OUTLINE),
                ..container::Style::default()
            })
            .into()
    };
    let mut cells: Vec<Element<'a, Message>> = stack
        .avatars
        .iter()
        .map(|member| {
            disc(speaking_ring(
                avatar::view(
                    face(media, &member.avatar, member.speaking),
                    STACK_AVATAR_SIZE,
                    None,
                ),
                STACK_AVATAR_SIZE,
                member.speaking,
            ))
        })
        .collect();
    if stack.remaining > 0 {
        cells.push(disc(
            container(
                text(format!("+{}", stack.remaining))
                    .size(STACK_REMAINING_SIZE)
                    .line_height(Pixels(STACK_REMAINING_SIZE))
                    .font(FONT_SANS_SEMIBOLD)
                    .wrapping(Wrapping::None)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_secondary),
                    }),
            )
            .width(STACK_AVATAR_SIZE)
            .height(STACK_AVATAR_SIZE)
            .center(Fill)
            .clip(true)
            .into(),
        ));
    }

    let cell = STACK_AVATAR_SIZE + 2.0 * STACK_OUTLINE;
    // A handful of avatars: the count is far below where `f32` stops being exact.
    #[expect(
        clippy::cast_precision_loss,
        reason = "at most STACK_MAX_VISIBLE + 1 cells"
    )]
    let width = cell + STACK_STEP * cells.len().saturating_sub(1) as f32;
    let mut offset = 0.0;
    let layers = cells.into_iter().map(|cell| {
        let layer = container(cell).padding(Padding {
            left: offset,
            ..Padding::ZERO
        });
        offset += STACK_STEP;
        layer.into()
    });
    Row::new()
        .push(
            Stack::with_children(layers)
                .width(Length::Fixed(width))
                .height(Length::Fixed(cell)),
        )
        .into()
}

/// See [`with_game`]: `lead` as wide as the row leaves it less the tile and
/// [`GAME_TILE_GAP`], the tile at the right end, both centred on the row's middle. When `lead`
/// would keep less than [`MIN_NAME_ROOM`], the tile is left out: laid out empty, not drawn,
/// given no events (so its sensor never asks for its picture).
struct WithTile<'a> {
    lead: Element<'a, Message>,
    tile: Element<'a, Message>,
}

impl WithTile<'_> {
    /// Whether the tile was laid out (it has an area).
    fn shows(tile: Layout<'_>) -> bool {
        tile.bounds().width > 0.0
    }
}

impl Widget<Message, Theme, iced::Renderer> for WithTile<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.lead), Tree::new(&self.tile)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.lead, &self.tile]);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let max = limits.max();
        let tile = self.tile.as_widget_mut().layout(
            &mut tree.children[1],
            renderer,
            &layout::Limits::new(Size::ZERO, max),
        );
        let tile_size = tile.size();
        let shows = max.width >= MIN_NAME_ROOM + GAME_TILE_GAP + tile_size.width;
        let lead_width = if shows {
            max.width - GAME_TILE_GAP - tile_size.width
        } else {
            max.width
        };
        let lead = self.lead.as_widget_mut().layout(
            &mut tree.children[0],
            renderer,
            &layout::Limits::new(Size::ZERO, Size::new(lead_width, max.height)),
        );
        let lead_size = lead.size();
        let height = if shows {
            lead_size.height.max(tile_size.height)
        } else {
            lead_size.height
        };
        let lead = lead.move_to(Point::new(0.0, (height - lead_size.height) / 2.0));
        let tile = if shows {
            tile.move_to(Point::new(
                max.width - tile_size.width,
                (height - tile_size.height) / 2.0,
            ))
        } else {
            layout::Node::new(Size::ZERO).move_to(Point::new(max.width, height / 2.0))
        };
        layout::Node::with_children(Size::new(max.width, height), vec![lead, tile])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let mut children = layout.children();
        let (Some(lead), Some(tile)) = (children.next(), children.next()) else {
            return;
        };
        let (lead_tree, tile_tree) = tree.children.split_at_mut(1);
        operation.traverse(&mut |operation| {
            self.lead
                .as_widget_mut()
                .operate(&mut lead_tree[0], lead, renderer, operation);
            if Self::shows(tile) {
                self.tile
                    .as_widget_mut()
                    .operate(&mut tile_tree[0], tile, renderer, operation);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let mut children = layout.children();
        let (Some(lead), Some(tile)) = (children.next(), children.next()) else {
            return;
        };
        self.lead.as_widget_mut().update(
            &mut tree.children[0],
            event,
            lead,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if Self::shows(tile) {
            self.tile.as_widget_mut().update(
                &mut tree.children[1],
                event,
                tile,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let mut children = layout.children();
        let (Some(lead), Some(tile)) = (children.next(), children.next()) else {
            return mouse::Interaction::None;
        };
        let lead = self.lead.as_widget().mouse_interaction(
            &tree.children[0],
            lead,
            cursor,
            viewport,
            renderer,
        );
        if Self::shows(tile) {
            lead.max(self.tile.as_widget().mouse_interaction(
                &tree.children[1],
                tile,
                cursor,
                viewport,
                renderer,
            ))
        } else {
            lead
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let mut children = layout.children();
        let (Some(lead), Some(tile)) = (children.next(), children.next()) else {
            return;
        };
        self.lead.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            lead,
            cursor,
            viewport,
        );
        if Self::shows(tile) {
            self.tile.as_widget().draw(
                &tree.children[1],
                renderer,
                theme,
                style,
                tile,
                cursor,
                viewport,
            );
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        let mut children = layout.children();
        let (lead, tile) = (children.next()?, children.next()?);
        let (lead_tree, tile_tree) = tree.children.split_at_mut(1);
        let lead = self.lead.as_widget_mut().overlay(
            &mut lead_tree[0],
            lead,
            renderer,
            viewport,
            translation,
        );
        let tile = if Self::shows(tile) {
            self.tile.as_widget_mut().overlay(
                &mut tile_tree[0],
                tile,
                renderer,
                viewport,
                translation,
            )
        } else {
            None
        };
        match (lead, tile) {
            (Some(lead), Some(tile)) => {
                Some(overlay::Group::with_children(vec![lead, tile]).overlay())
            }
            (lead, tile) => lead.or(tile),
        }
    }
}

/// A participant's row: `content` on a surface that lights up under the cursor (and for
/// good while `highlighted`), written in the primary text colour while it does or while
/// `bright`, and asking for the participant menu on a right-click.
fn surface<'a>(
    content: impl Into<Element<'a, Message>>,
    padding: Padding,
    highlighted: bool,
    bright: bool,
    menu: impl Fn(Point) -> Message + 'a,
) -> Element<'a, Message> {
    Element::new(Surface {
        content: container(content).width(Fill).padding(padding).into(),
        highlighted,
        bright,
        menu: Box::new(menu),
    })
}

/// See [`surface`]. iced's `button` cannot do this: it has no right-click, and a row that
/// does nothing on a left click must not look pressed.
struct Surface<'a> {
    content: Element<'a, Message>,
    /// `.participantRowSpeaking`: the hover background without the hover.
    highlighted: bool,
    /// `.participantNameCurrent`: the primary text colour without the hover.
    bright: bool,
    /// The message of a right-click at this position of the window.
    menu: Box<dyn Fn(Point) -> Message + 'a>,
}

/// Whether the cursor was over the row when it last moved, to redraw when that changes.
#[derive(Default)]
struct Hover(bool);

impl Widget<Message, Theme, iced::Renderer> for Surface<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Hover>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Hover::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );

        let bounds = layout.bounds();
        let hover: &mut Hover = tree.state.downcast_mut();
        let hovered = cursor.is_over(bounds);
        if hover.0 != hovered {
            hover.0 = hovered;
            shell.request_redraw();
        }
        if shell.is_event_captured() {
            return;
        }
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event
            && let Some(position) = cursor.position_over(bounds)
        {
            shell.publish((self.menu)(position));
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let inner = self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        );
        // `.participantRow { cursor: pointer }`
        if inner == mouse::Interaction::None && cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            inner
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let colors = theme.colors();
        let bounds = layout.bounds();
        let hovered = cursor.is_over(bounds);
        if hovered || self.highlighted {
            renderer::Renderer::fill_quad(
                renderer,
                renderer::Quad {
                    bounds,
                    border: border::rounded(ROW_RADIUS),
                    ..renderer::Quad::default()
                },
                colors.background_modifier_hover,
            );
        }
        let text_color: Color = if hovered || self.highlighted || self.bright {
            colors.text_primary
        } else {
            colors.text_primary_muted
        };
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            &renderer::Style { text_color },
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::voice_state_icons::{StateIcon, Tone};

    fn row(user: u64, connection: &str) -> VoiceParticipantRow {
        VoiceParticipantRow {
            user_id: Snowflake(user),
            connection_id: connection.to_owned(),
            display_name: format!("user{user}"),
            avatar: None,
            self_mute: false,
            self_deaf: false,
            server_mute: false,
            server_deaf: false,
            suppress: false,
            video: false,
            stream: false,
            is_mobile: false,
            speaking: false,
            devices: 1,
        }
    }

    #[test]
    fn one_row_per_user_with_their_devices_inside() {
        let rows = [
            row(1, "a"),
            VoiceParticipantRow {
                is_mobile: true,
                ..row(2, "b")
            },
            row(2, "c"),
            row(3, "d"),
        ];
        let models = participants(&rows, Some(Snowflake(3)));
        assert_eq!(
            models
                .iter()
                .map(|model| (model.user_id.0, model.name.as_str(), model.devices.len()))
                .collect::<Vec<_>>(),
            [(1, "user1", 1), (2, "user2", 2), (3, "user3", 1)]
        );
        assert_eq!(
            models
                .iter()
                .map(|model| model.current_user)
                .collect::<Vec<_>>(),
            [false, false, true]
        );
        assert_eq!(models[1].devices[0].label(), MOBILE_DEVICE);
        assert_eq!(models[1].devices[1].label(), DESKTOP_DEVICE);
        assert!(models.iter().all(|model| !model.expanded));
        assert_eq!(participants(&[], None), []);
    }

    #[test]
    fn a_group_is_muted_only_when_every_device_is() {
        let muted = |connection: &str| VoiceParticipantRow {
            self_mute: true,
            self_deaf: true,
            ..row(1, connection)
        };
        let one = participants(&[muted("a"), row(1, "b")], None);
        assert_eq!(one[0].icons.shown(), []);
        let both = participants(&[muted("a"), muted("b")], None);
        assert_eq!(
            both[0].icons.shown(),
            [
                StateIcon::Microphone(Tone::Muted),
                StateIcon::Speaker(Tone::Muted)
            ]
        );
        // What a moderator did to one device shows on the user; so do camera and stream.
        let moderated = participants(
            &[
                VoiceParticipantRow {
                    server_mute: true,
                    server_deaf: true,
                    video: true,
                    ..row(1, "a")
                },
                VoiceParticipantRow {
                    stream: true,
                    ..row(1, "b")
                },
            ],
            None,
        );
        assert_eq!(
            moderated[0].icons.shown(),
            [
                StateIcon::Camera,
                StateIcon::Microphone(Tone::GuildAction),
                StateIcon::Speaker(Tone::GuildAction),
                StateIcon::Live,
            ]
        );
    }

    #[test]
    fn a_group_speaks_when_one_of_its_devices_is_heard() {
        let models = participants(
            &[
                VoiceParticipantRow {
                    speaking: true,
                    self_mute: true,
                    ..row(1, "a")
                },
                row(1, "b"),
            ],
            None,
        );
        assert!(!models[0].speaking, "a muted device is not heard");
        let models = participants(
            &[
                row(1, "a"),
                VoiceParticipantRow {
                    speaking: true,
                    ..row(1, "b")
                },
            ],
            None,
        );
        assert!(models[0].speaking);
        assert_eq!(
            models[0]
                .devices
                .iter()
                .map(|device| device.speaking)
                .collect::<Vec<_>>(),
            [false, true]
        );
    }

    #[test]
    fn expanding_is_per_channel_and_user() {
        let mut state = State::default();
        let (hangout, stage, ada) = (Snowflake(10), Snowflake(11), Snowflake(1));
        assert!(!state.is_expanded(hangout, ada));
        state.toggle(hangout, ada);
        assert!(state.is_expanded(hangout, ada));
        assert!(!state.is_expanded(stage, ada));
        assert!(!state.is_expanded(hangout, Snowflake(2)));
        state.toggle(hangout, ada);
        assert_eq!(state, State::default());
    }

    #[test]
    fn user_count_has_two_digits_at_least() {
        let labels = |current, limit| UserCount { current, limit }.labels();
        assert_eq!(labels(2, 10), ("02".to_owned(), "10".to_owned()));
        assert_eq!(labels(0, 5), ("00".to_owned(), "05".to_owned()));
        assert_eq!(labels(120, 99), ("120".to_owned(), "99".to_owned()));
    }

    #[test]
    fn views_build_for_every_kind_of_row() {
        let rows = [
            row(1, "a"),
            VoiceParticipantRow {
                speaking: true,
                is_mobile: true,
                ..row(2, "b")
            },
            VoiceParticipantRow {
                self_mute: true,
                stream: true,
                ..row(2, "c")
            },
        ];
        let mut models = participants(&rows, Some(Snowflake(1)));
        let media = media::State::default();
        assert!(participant_rows(Snowflake(10), None, &[], &media, 1.0, false).is_empty());
        assert_eq!(
            participant_rows(Snowflake(10), None, &models, &media, 1.0, false).len(),
            2
        );
        models[1].expanded = true;
        assert_eq!(
            participant_rows(Snowflake(10), None, &models, &media, 1.0, true).len(),
            2
        );

        let _ = user_count_badge(UserCount {
            current: 2,
            limit: 10,
        });
        assert!(collapsed_category(&StackModel::default(), &media::State::default()).is_none());
        assert!(collapsed_channel(&StackModel::default(), &media::State::default()).is_none());
        let stack = StackModel {
            avatars: (1..=5)
                .map(|user| StackAvatar {
                    user_id: Snowflake(user),
                    avatar: Avatar::Default(0),
                    speaking: user == 2,
                })
                .collect(),
            remaining: 3,
        };
        assert!(collapsed_category(&stack, &media::State::default()).is_some());
        assert!(collapsed_channel(&stack, &media::State::default()).is_some());
    }
}

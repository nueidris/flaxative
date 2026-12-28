//! The call view: what the middle of the main screen shows while a guild voice channel is
//! selected (`fork:fluxer_app/src/features/voice/components/{VoiceCallView.tsx,VoiceCallView.module.css}`).
//!
//! ```text
//! in the channel, chat hidden       in the channel, chat shown     not in the channel
//! +---------------------------+     +---------------------------+  +-------------------+
//! | header             [chat] |     | call stage          | chat |  | header            |
//! |  +------+  +------+       |     |  +------+  +------+  |     |  |     Hangout       |
//! |  | tile |  | tile |  grid |     |  | tile |  | tile |  |     |  |  [ Join voice ]   |
//! |  +------+  +------+       |     |  +------+  +------+  |     |  |                   |
//! |      [control bar]        |     |    [control bar]     |     |  |                   |
//! +---------------------------+     +---------------------------+  +-------------------+
//! ```
//!
//! [`model`] says which of them shows, from the store; [`grid`] packs the [`tile`]s as the
//! original does, each screen share's [`stream_tile`] next to its sharer's tile (with its
//! [`info_pill`] and [`spectators`]); [`control_bar`] and [`compact`] are the bar and the
//! view over the chat. A watched stream is pinned: [`focus`] draws it large over the others
//! (a click on another watched one drawn small, or "Show large" of its menu, pins that one),
//! with the [`corner_controls`] (its volume, fullscreen); away from the call, [`pip`] keeps
//! it on screen. "Grid view" of the bar's [`more_options`] menu keeps the grid instead,
//! where every watched stream is a tile as large as the others (#935).
//! "Focus this person" / "Focus this device" of the participant menu pins a participant in
//! the store (Camera spec §10.3): [`focus`] draws their tile large the same way, their
//! camera or their avatar, and "Unfocus" returns to the grid; "Grid view" keeps the grid.
//! Whether the chat is shown, the pinned stream, fullscreen and whether the participants
//! are shown around it are view-local ([`State`]), and so is the "Hide your own camera?"
//! modal of the menu's "Show my own camera".

pub mod camera_menu;
pub mod compact;
pub mod control_bar;
pub mod corner_controls;
pub mod focus;
pub mod grid;
pub mod info_pill;
pub mod more_options;
pub mod pip;
pub mod shown;
pub mod spectators;
pub mod stream_details;
pub mod stream_tile;
pub mod tile;

use crate::screens::main::soundboard::effect;
use flaxative_core::selectors::{VoiceParticipantRow, voice_channel_participants};
use flaxative_core::theme_css::Part;
use flaxative_core::voice::camera::{CameraAction, ConnectionRef, FocusDefault, tile_camera};
use flaxative_core::voice::{CallLayout, VoiceConnection, VoiceSettingChange};
use flaxative_core::{App, SettingsTab, UserAction};
use fluxer_proto::stream::StreamKey;
use fluxer_proto::{ChannelType, Snowflake};
use iced::widget::{Stack, button, column, container, responsive, text};
use iced::{Bottom, Center, Color, Fill, Padding, Pixels, Point, Right};

use self::control_bar::ControlBarModel;
use self::stream_tile::StreamTileModel;
use self::tile::TileModel;
use crate::Element;
use crate::screens::main::media::{self, Animate};
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::{Theme, palette};
use crate::widgets::panel::panel;
use crate::widgets::voice_state_icons::VoiceStateIcons;

pub const SOUNDBOARD: &str = "Soundboard";
pub const DISCONNECT: &str = "Disconnect";
pub const JOIN_VOICE: &str = "Join voice";
/// The header's chat button (`CompactCallHeightToggleButton.tsx`).
pub const SHOW_CHAT: &str = "Show chat";
pub const HIDE_CHAT: &str = "Hide chat";

/// `--voice-surface-0: #0d0d0f`, `--voice-surface-2: #1c1c1e` (`VoiceCallView.module.css`;
/// the call view's own colours, not theme tokens).
pub const VOICE_SURFACE_0: Color = palette::voice_call::SURFACE_0;
pub const VOICE_SURFACE_2: Color = palette::voice_call::SURFACE_2;
/// `--voice-text-strong: #fff`, `--voice-text-muted`, `--voice-hud-material-border`.
pub const VOICE_TEXT_STRONG: Color = Color::WHITE;
pub const VOICE_TEXT_MUTED: Color = palette::voice_call::TEXT_MUTED;
pub const VOICE_HUD_BORDER: Color = palette::voice_call::HUD_BORDER;

/// `.controlBarSection`-like room under the grid: the bar floats `--spacing-4` above the
/// bottom edge.
const BAR_BOTTOM: f32 = 16.0;
/// The bar and the room under it: `--vc-button-size` and the bar's padding, and
/// [`BAR_BOTTOM`].
pub const BAR_ROOM: f32 = 44.0 + 2.0 * 6.0 + BAR_BOTTOM;
const TITLE_SIZE: f32 = 20.0;
const SUBTITLE_SIZE: f32 = 14.0;
const JOIN_BUTTON_HEIGHT: f32 = 40.0;

/// What the user did in the call view.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The soundboard button: open the popout (the popout is the Voice plan's Task 19).
    OpenSoundboard,
    ToggleSelfMute,
    ToggleSelfDeaf,
    /// Mute or deafen was right-clicked: Settings → Voice & video.
    OpenVoiceSettings,
    Disconnect,
    /// "Join voice".
    Join {
        guild_id: Option<Snowflake>,
        channel_id: Snowflake,
    },
    /// The header's chat button: channel chat beside a server call, or below a DM call.
    ToggleChat,
    /// "Watch stream" on a stream tile: watch it alone.
    WatchStream(StreamKey),
    /// "Add stream": watch it besides the others.
    AddStream(StreamKey),
    /// A click on a watched stream drawn small, or "Show large" of its menu: draw it
    /// large instead of the one large now, every stream still watched
    /// ([`State::focus_stream`]). View state: the store hears nothing.
    FocusStream(StreamKey),
    FocusParticipant {
        channel_id: Snowflake,
        participant: ConnectionRef,
    },
    BackToGrid(Snowflake),
    /// Stop viewing a remote stream without changing the broadcast.
    StopWatching(StreamKey),
    /// The stream volume of the tile's control pill, in percent (0–200).
    SetStreamVolume {
        key: StreamKey,
        percent: u8,
    },
    /// The speaker of the tile's control pill.
    SetStreamMuted {
        key: StreamKey,
        muted: bool,
    },
    /// "Watch stream" on the own hidden stream: "Show my screen share" on again.
    ShowOwnStream,
    /// The screen share button or its caret (see [`screenshare`](super::screenshare)).
    ScreenShare(super::screenshare::Message),
    /// "Enter fullscreen" / "Exit fullscreen" of the corner controls.
    ToggleFullscreen,
    /// "Show participants" / "Hide participants" around the focused stream.
    ToggleParticipants,
    /// A stream tile was right-clicked at `position` (in the window): open the
    /// [`stream_menu`](super::stream_menu).
    OpenStreamMenu {
        key: StreamKey,
        position: iced::Point,
    },
    /// The spectators slot of a stream tile's pill, or its popout (Daily use 38).
    Spectators(spectators::Message),
    /// The bar's "More options" button, whose menu opens at this point (window coordinates).
    OpenMoreOptions(Point),
    /// A click outside the open "More options" menu.
    CloseMoreOptions,
    /// "Grid view" of the menu: on is the grid, off the focus layout (#935).
    SetGridView(bool),
    /// "Show non-video participants" of the menu.
    SetShowNonVideo(bool),
    /// "Show my own camera" of the menu: on at once, off after "Hide your own camera?"
    /// ([`more_options::update`]).
    SetShowOwnCamera(bool),
    /// The "Hide your own camera?" modal.
    HideOwnCamera(crate::screens::main::modals::hide_own_camera::Message),
    /// The connections whose camera tiles the call view draws now (spec §9): reported once
    /// per layout that changes them ([`State::report_cameras`] tells the store).
    ShownCameras(Vec<String>),
    /// "Show camera" on the own hidden camera: "Show my own camera" on again.
    ShowOwnCamera,
    /// The camera button or its caret (see [`camera_menu`]).
    Camera(camera_menu::Message),
    /// The info mark of a video tile (#1166).
    Details(stream_details::Message),
    /// The fullscreen members row was scrolled to this offset (px from its start): which
    /// of its camera tiles are shown follows it (#998).
    MembersRowScrolled(f32),
    /// The window's focus layout was scrolled to this offset (px from its top): which of
    /// the mini grid's camera tiles are shown follows it (#998).
    FocusBodyScrolled(f32),
    /// The "⋯" button of someone's video tile: open the participant menu for this
    /// connection at `position` (in the window).
    OpenParticipantMenu {
        user_id: Snowflake,
        connection_id: String,
        position: Point,
    },
}

impl Message {
    /// The store's word for this message; `None` for the chat button and the stream menu,
    /// which only change the view, and for the screen share and camera controls, whose menus
    /// are view state ([`screenshare::update`](super::screenshare::update),
    /// [`camera_menu::update`]).
    #[must_use]
    pub fn into_action(self) -> Option<UserAction> {
        Some(match self {
            Self::OpenSoundboard => UserAction::OpenSoundboard,
            Self::ToggleSelfMute => UserAction::ToggleSelfMute,
            Self::ToggleSelfDeaf => UserAction::ToggleSelfDeaf,
            Self::OpenVoiceSettings => UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
            Self::Disconnect => UserAction::LeaveVoice,
            Self::Join {
                guild_id,
                channel_id,
            } => UserAction::JoinVoice {
                guild_id,
                channel_id,
            },
            Self::WatchStream(key) => UserAction::WatchStream(key),
            Self::AddStream(key) => UserAction::AddStream(key),
            Self::StopWatching(key) => UserAction::StopWatching(key),
            Self::SetStreamVolume { key, percent } => UserAction::SetStreamVolume { key, percent },
            Self::SetStreamMuted { key, muted } => UserAction::SetStreamMuted { key, muted },
            Self::ShowOwnStream => {
                UserAction::SetVoiceSetting(VoiceSettingChange::ShowMyOwnScreenShare(true))
            }
            Self::SetGridView(on) => {
                UserAction::SetVoiceSetting(VoiceSettingChange::CallLayout(if on {
                    CallLayout::Grid
                } else {
                    CallLayout::Focus
                }))
            }
            Self::SetShowNonVideo(on) => {
                UserAction::SetVoiceSetting(VoiceSettingChange::ShowNonVideoParticipants(on))
            }
            Self::ShowOwnCamera => {
                UserAction::SetVoiceSetting(VoiceSettingChange::ShowMyOwnCamera(true))
            }
            Self::ShownCameras(connections) => {
                UserAction::Camera(CameraAction::SetShown(connections))
            }
            Self::ToggleChat
            | Self::FocusStream(_)
            | Self::FocusParticipant { .. }
            | Self::BackToGrid(_)
            | Self::OpenParticipantMenu { .. }
            | Self::ScreenShare(_)
            | Self::Camera(_)
            | Self::ToggleFullscreen
            | Self::ToggleParticipants
            | Self::OpenStreamMenu { .. }
            | Self::Spectators(_)
            | Self::Details(_)
            | Self::OpenMoreOptions(_)
            | Self::CloseMoreOptions
            | Self::SetShowOwnCamera(_)
            | Self::HideOwnCamera(_)
            | Self::MembersRowScrolled(_)
            | Self::FocusBodyScrolled(_) => return None,
        })
    }
}

/// Temporary stage selection, independent of the saved layout and PiP pin.
#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Grid,
    Participant(ConnectionRef),
    Stream(StreamKey),
}

impl Stage {
    fn valid(&self, app: &App, channel: Snowflake) -> bool {
        if app.ui.selected_channel != Some(channel) || !in_channel(app, channel) {
            return false;
        }
        match self {
            Self::Grid => true,
            Self::Participant(peer) => app
                .voice
                .states
                .by_connection(&peer.connection_id)
                .is_some_and(|state| {
                    state.channel_id == Some(channel) && state.user_id == peer.user_id
                }),
            Self::Stream(key) => {
                app.voice.streams.is_watching(key)
                    || (app.voice.connection.connection_id() == Some(key.connection_id.as_str())
                        && app.session.user().is_some_and(|me| {
                            flaxative_core::selectors::stream_of(app, me.id, &key.connection_id)
                                .as_ref()
                                == Some(key)
                        }))
            }
        }
    }
}

/// View-local state of the call view.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// A DM call's chat is shown below its compact call.
    pub chat_open: bool,
    /// A server voice channel's chat is shown in the right sidebar, independently from DM calls.
    pub server_voice_chat_open: bool,
    /// Manual fallback when no custom theme has a saved width.
    pub voice_chat_width: Option<u16>,
    /// The pinned stream: the one watched last, or the one the user clicked, while it is
    /// watched ([`State::sync`], [`State::focus_stream`]).
    pub focus: Option<StreamKey>,
    /// The window is fullscreen and shows the call view alone.
    pub fullscreen: bool,
    /// "Hide participants": the focused stream alone.
    pub participants_hidden: bool,
    /// Where the picture-in-picture overlay's menu is open, in window coordinates.
    pub pip_menu: Option<Point>,
    /// Where the bar's "More options" menu is open, in window coordinates.
    pub more_options: Option<Point>,
    /// The call's channel while the overlay's expand button is on its way there: until
    /// the store has selected it, [`State::sync`] keeps the fullscreen it asked for.
    expanding: Option<Snowflake>,
    /// The streams watched at the last [`State::sync`].
    seen: Vec<StreamKey>,
    /// How far the focus layout's fullscreen members row is scrolled, in px.
    pub members_row_offset: f32,
    /// How far the focus layout's scroll body (in the window) is scrolled, in px.
    pub focus_body_offset: f32,
    /// The window is shown: set by the shell. Only then does the call view report the
    /// camera tiles it draws.
    pub on_screen: bool,
    /// The camera tiles the store was last told are shown ([`CameraAction::SetShown`]).
    cameras_shown: Vec<String>,
    /// "Hide your own camera?" is open, with its checkbox.
    pub hide_own_camera: Option<crate::screens::main::modals::hide_own_camera::State>,
    /// The participant the store had pinned at the last [`State::sync`].
    pin_seen: Option<ConnectionRef>,
    /// The pinned participant goes large rather than the watched stream: it was pinned
    /// after the stream started being watched.
    camera_first: bool,
    stage: Option<(Snowflake, Stage)>,
}

impl State {
    /// Chat visibility for the currently selected call kind.
    #[must_use]
    pub const fn chat_open_for(&self, server_voice: bool) -> bool {
        if server_voice {
            self.server_voice_chat_open
        } else {
            self.chat_open
        }
    }

    /// Toggle chat without carrying the choice between server voice and DM calls.
    pub fn toggle_chat(&mut self, server_voice: bool) {
        if server_voice {
            self.server_voice_chat_open = !self.server_voice_chat_open;
        } else {
            self.chat_open = !self.chat_open;
        }
    }

    /// Follows the store: a stream that starts being watched (from anywhere: its tile, the
    /// sidebar, a menu) is pinned, as the original's watch pins it; a stream the user made
    /// large ([`State::focus_stream`]) stays pinned until then. One no longer watched is
    /// unpinned, and the most recently watched of the others, if any, is pinned instead.
    /// Fullscreen ends when the call view is gone, the overlay's menu when the
    /// overlay is.
    pub fn sync(&mut self, app: &App) {
        if self
            .stage
            .as_ref()
            .is_some_and(|(channel, stage)| !stage.valid(app, *channel))
        {
            self.reset_stage();
        }
        let watching = &app.voice.streams.watching;
        if let Some(new) = watching.iter().rev().find(|key| !self.seen.contains(key)) {
            self.reset_stage();
            self.focus = Some(new.clone());
            self.camera_first = false;
        }
        // Whichever was pinned last goes large: a participant pinned now wins over the
        // watched stream, a stream watched later wins back.
        let pinned = app.voice.camera.remote.pinned();
        if pinned != self.pin_seen.as_ref() {
            if pinned.is_some() {
                self.reset_stage();
            }
            self.camera_first = pinned.is_some();
            self.pin_seen = pinned.cloned();
        }
        if self
            .focus
            .as_ref()
            .is_some_and(|key| !watching.contains(key))
        {
            // The large stream is no longer watched: the most recently watched of the
            // others takes its place, rather than the grid while streams are watched.
            self.focus = watching.last().cloned();
        }
        self.seen.clone_from(watching);
        let call = pip::call_channel(app);
        if self.expanding.is_some() && (call.is_none() || app.ui.selected_channel == call) {
            self.expanding = None;
        }
        if self.fullscreen
            && self.expanding.is_none()
            && (call.is_none() || app.ui.selected_channel != call)
        {
            self.fullscreen = false;
        }
        if self.pip_menu.is_some() && pip::model(app, self).is_none() {
            self.pip_menu = None;
        }
        if self.more_options.is_some() && (call.is_none() || app.ui.selected_channel != call) {
            self.more_options = None;
        }
    }

    /// Escape: leaves fullscreen. Whether there was a fullscreen to leave.
    pub fn escape(&mut self) -> bool {
        self.expanding = None;
        std::mem::take(&mut self.fullscreen)
    }

    /// The camera tiles the call view reports drawing: the store's `SetShown` when they
    /// changed since it was last told, else nothing.
    pub fn report_cameras(&mut self, shown: Vec<String>) -> Option<UserAction> {
        if shown == self.cameras_shown {
            return None;
        }
        self.cameras_shown.clone_from(&shown);
        Some(UserAction::Camera(CameraAction::SetShown(shown)))
    }

    /// The camera tiles the store was last told are shown.
    #[must_use]
    pub fn cameras_shown(&self) -> &[String] {
        &self.cameras_shown
    }

    /// Whether the pinned participant goes large rather than the watched stream.
    #[must_use]
    pub fn camera_first(&self) -> bool {
        self.camera_first
    }

    pub(crate) fn reset_stage(&mut self) {
        self.stage = None;
        self.focus_body_offset = 0.0;
        self.members_row_offset = 0.0;
    }

    fn select_stage(&mut self, app: &App, channel: Snowflake, stage: Stage) {
        if stage.valid(app, channel) {
            self.reset_stage();
            self.stage = Some((channel, stage));
        }
    }

    pub fn focus_participant(&mut self, app: &App, channel: Snowflake, peer: ConnectionRef) {
        self.select_stage(app, channel, Stage::Participant(peer));
    }

    pub fn back_to_grid(&mut self, app: &App, channel: Snowflake) {
        self.select_stage(app, channel, Stage::Grid);
    }

    /// An own share can fill the stage but must never become a watched PiP stream.
    pub fn focus_stream(&mut self, app: &App, key: &StreamKey) {
        if let Some(channel) = key.channel_id {
            self.select_stage(app, channel, Stage::Stream(key.clone()));
        }
        if app.voice.streams.is_watching(key) {
            self.focus = Some(key.clone());
            self.camera_first = false;
        }
    }

    /// The overlay's expand button: `key` pinned and fullscreen on, kept while the store
    /// selects `channel_id` (#934).
    pub fn expand(&mut self, channel_id: Snowflake, key: StreamKey) {
        self.reset_stage();
        self.focus = Some(key);
        self.fullscreen = true;
        self.expanding = Some(channel_id);
    }
}

/// What the middle of the main screen shows for a selected voice channel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallViewModel {
    /// The user is in the channel, or on the way there.
    Call(CallModel),
    /// The user is elsewhere, or nowhere.
    Join(JoinModel),
}

/// The call the user is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallModel {
    pub channel_id: Snowflake,
    /// One per connection, in the sidebar's order.
    pub tiles: Vec<TileModel>,
    /// One per screen share, in the order of their sharers; [`grid::arrange`] puts each
    /// next to its sharer's tile.
    pub streams: Vec<StreamTileModel>,
    pub controls: ControlBarModel,
    /// Whether a pinned stream is drawn large ([`CallLayout::Focus`]) or as a tile of the
    /// grid like the others ([`CallLayout::Grid`], "Grid view").
    pub layout: CallLayout,
    /// "Show non-video participants": off, the grid leaves out the tiles of participants
    /// without a camera ([`grid::shown`]).
    pub show_non_video: bool,
    /// The connection whose tile the focus layout draws large when no watched stream goes
    /// before it: the participant pinned with "Focus this person" / "Focus this device";
    /// when the pinned participant has left, the camera of whoever spoke last (the
    /// original's default focus, row 39). `None` while nothing is pinned.
    pub pinned: Option<String>,
}

/// A voice channel the user is not in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinModel {
    pub guild_id: Option<Snowflake>,
    pub channel_id: Snowflake,
    pub channel_name: String,
    /// How many connections are in the channel.
    pub participants: usize,
}

/// The call view for the selected channel; `None` unless it is a guild voice channel.
#[must_use]
pub fn model(app: &App) -> Option<CallViewModel> {
    let channel = app
        .ui
        .selected_channel
        .and_then(|id| app.channels.by_id.get(&id))
        .filter(|channel| channel.r#type == ChannelType::GuildVoice)?;
    let rows = voice_channel_participants(app, channel.id);
    if !in_channel(app, channel.id) {
        return Some(CallViewModel::Join(JoinModel {
            guild_id: channel.guild_id,
            channel_id: channel.id,
            channel_name: channel.name.clone().unwrap_or_default(),
            participants: rows.len(),
        }));
    }
    let me = app.session.user().map(|user| user.id);
    let own_connection = app.voice.connection.connection_id();
    let tiles = rows
        .iter()
        .map(|row| TileModel {
            user_id: row.user_id,
            connection_id: row.connection_id.clone(),
            name: row.display_name.clone(),
            avatar: crate::screens::main::media::user_avatar(app, row.user_id, channel.guild_id),
            placeholder: flaxative_core::selectors::profile::placeholder_avatar_color(
                app.users.get(row.user_id),
            ),
            speaking: shown_speaking(row),
            icons: icons(row),
            current_user: Some(row.user_id) == me
                && own_connection.is_none_or(|own| own == row.connection_id),
            effect: effect::of_user(app, row.user_id, channel.id, effect::TILE_SIZE),
            camera: tile_camera(app, &row.connection_id),
            activity: crate::screens::main::status_popout::activity(app, row.user_id)
                .map(|game| game.name),
            details: None,
            details_open: false,
        })
        .map(|mut tile| {
            // The info mark of a tile showing a camera (#1166).
            // The own camera's once the room confirmed it.
            tile.details = stream_details::for_camera(&tile.camera).filter(|target| {
                *target != flaxative_core::voice::details::DetailsTarget::OwnCamera
                    || app.voice.camera.is_published()
            });
            tile.details_open = stream_details::is_open(app, tile.details.as_ref());
            tile
        })
        .collect();
    let layout = app.machine.voice.settings.video.call_layout;
    Some(CallViewModel::Call(CallModel {
        channel_id: channel.id,
        tiles,
        streams: stream_tile::model(app, channel.id),
        controls: ControlBarModel {
            grid_view: Some(layout == CallLayout::Grid),
            ..control_bar::model(app)
        },
        layout,
        show_non_video: app.machine.voice.settings.video.show_non_video_participants,
        pinned: pinned(app, &rows),
    }))
}

/// [`CallModel::pinned`]: the store's pin while its participant is in the call; when they
/// left, the default camera (`usePinnedTrackRef`'s `mainTrack` in the focus mode a pin
/// entered).
fn pinned(app: &App, rows: &[VoiceParticipantRow]) -> Option<String> {
    let pin = app.voice.camera.remote.pinned()?;
    if rows
        .iter()
        .any(|row| row.connection_id == pin.connection_id)
    {
        return Some(pin.connection_id.clone());
    }
    match flaxative_core::voice::camera::focus_default(app) {
        Some(FocusDefault::Camera(camera)) => Some(camera.connection_id),
        _ => None,
    }
}

/// Whether the call view is drawn with its tiles: the window shown, a voice channel the
/// user is in selected, and no settings screen over the main screen. Open server voice chat
/// keeps the call stage visible beside it; DM call chat still replaces the stage with compact.
#[must_use]
pub fn on_screen(app: &App, state: &State) -> bool {
    let channel_type = super::voice_chat::selected_kind(app);
    let chat_open = state.chat_open_for(channel_type == Some(ChannelType::GuildVoice));
    state.on_screen
        && super::voice_chat::call_stage_visible(
            channel_type,
            chat_open,
        )
        && app.ui.settings.is_none()
        && crate::screens::entity_settings::guild::model(app).is_none()
        && crate::screens::entity_settings::channel::model(app).is_none()
        && matches!(model(app), Some(CallViewModel::Call(_)))
}

/// What the store must hear when the call view is not on screen: no camera is shown
/// (spec §9). Once; nothing while it is on screen, which reports for itself.
pub fn hide_cameras(state: &mut State, app: &App) -> Option<UserAction> {
    if on_screen(app, state) {
        return None;
    }
    state.report_cameras(Vec::new())
}

/// The connection is in `channel_id` or heading there, and has not failed.
pub(super) fn in_channel(app: &App, channel_id: Snowflake) -> bool {
    let connection = &app.voice.connection;
    !matches!(connection, VoiceConnection::Failed { .. })
        && connection
            .target()
            .is_some_and(|target| target.channel_id == channel_id)
}

/// `resolveVoiceParticipantSpeaking`: never while muted.
fn shown_speaking(row: &VoiceParticipantRow) -> bool {
    row.speaking && !row.self_mute && !row.suppress && !row.server_mute
}

fn icons(row: &VoiceParticipantRow) -> VoiceStateIcons {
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

/// What each tile draws now from the loaded images: its avatar, which plays while the user
/// speaks (`VoiceParticipantTile.tsx:308`), and the emoji of a sound they just played.
#[must_use]
pub fn faces(call: &CallModel, media: &media::State) -> Vec<tile::Face> {
    call.tiles
        .iter()
        .map(|tile| tile::Face {
            avatar: media.avatar(&tile.avatar, Animate::playing_if(tile.speaking)),
            effect: tile::effect_glyph(tile, &media.images, media.elapsed),
        })
        .collect()
}

/// Every avatar of the selected call, with whether it plays.
#[must_use]
pub fn avatars(app: &App) -> Vec<(flaxative_core::Avatar, bool)> {
    match model(app) {
        Some(CallViewModel::Call(call)) => call
            .tiles
            .into_iter()
            .map(|tile| (tile.avatar, tile.speaking))
            .collect(),
        _ => Vec::new(),
    }
}

/// A tile click overrides the saved layout for this stage only.
#[must_use]
pub fn main_target<'c>(call: &'c CallModel, state: &State) -> Option<focus::Target<'c>> {
    if let Some((channel, stage)) = &state.stage
        && *channel == call.channel_id
    {
        return match stage {
            Stage::Grid => None,
            Stage::Participant(peer) => call
                .tiles
                .iter()
                .find(|tile| {
                    tile.connection_id == peer.connection_id && tile.user_id == peer.user_id
                })
                .map(focus::Target::Participant),
            Stage::Stream(key) => call
                .streams
                .iter()
                .find(|tile| tile.key == *key)
                .map(focus::Target::Stream),
        };
    }
    match call.layout {
        CallLayout::Focus => focus::target(call, state),
        CallLayout::Grid => None,
    }
}

/// The stream the call view draws large, if what it draws large is a stream.
#[must_use]
pub fn large<'c>(call: &'c CallModel, state: &State) -> Option<&'c StreamTileModel> {
    match main_target(call, state)? {
        focus::Target::Stream(tile) => Some(tile),
        focus::Target::Participant(_) => None,
    }
}

/// Whether the corner controls show: something is focused (in either layout), or the
/// window is fullscreen.
#[must_use]
pub fn corners_shown(call: &CallModel, state: &State) -> bool {
    state.fullscreen || main_target(call, state).is_some() || focus::target(call, state).is_some()
}

/// The volume control of the corner controls: the large stream's sound. A camera has none.
#[must_use]
pub fn corner_volume(call: &CallModel, state: &State) -> Option<corner_controls::Volume> {
    let tile = large(call, state)?;
    tile.audio.map(|audio| corner_controls::Volume {
        key: tile.key.clone(),
        audio,
    })
}

/// The control bar of `call` as `state` shows it: with "Stop watching stream" while a
/// stream someone else shares is drawn large.
#[must_use]
pub fn controls(call: &CallModel, state: &State) -> ControlBarModel {
    ControlBarModel {
        stop_watching: large(call, state)
            .filter(|tile| !tile.own)
            .map(|tile| tile.key.clone()),
        ..call.controls.clone()
    }
}

/// `--voice-call-corner-lift`: the corner controls go up over the bar when the bar, centred
/// in a view `width` wide, would reach them.
#[must_use]
pub fn corner_lift(width: f32, bar_width: f32, corners_width: f32) -> f32 {
    let beside_bar = (width - bar_width) / 2.0;
    if beside_bar < corners_width + corner_controls::INSET_RIGHT + CORNER_CLEARANCE {
        BAR_ROOM - corner_controls::INSET_BOTTOM + CORNER_CLEARANCE
    } else {
        0.0
    }
}

/// Between the bar and the corner controls.
const CORNER_CLEARANCE: f32 = 8.0;

/// How much taller than the call view the window is outside fullscreen: the header above
/// it. (The 76 % rule of the focused stream is the window's.)
const HEADER_HEIGHT: f32 = 48.0;

/// The call alone: the grid, or the focused stream over the others, and the bar under it;
/// the corner controls while a stream is pinned or the window is fullscreen. In the grid
/// layout a pinned stream stays a tile, and fullscreen is the grid over the whole window
/// with the bar over it. The stream tiles draw the frames of `media.frames`.
pub fn view<'a>(call: &CallModel, media: &'a media::State, state: &State) -> Element<'a, Message> {
    let focused = main_target(call, state);
    // Only a shown window reports the camera tiles it draws (spec §9).
    let told = state.on_screen.then(|| state.cameras_shown.clone());
    let bar = container(control_bar::view(&controls(call, state)))
        .center_x(Fill)
        .padding(Padding {
            bottom: BAR_BOTTOM,
            ..Padding::ZERO
        });
    let body: Element<'a, Message> = match focused {
        // Fullscreen, the stream takes the whole window and the bar floats over it.
        Some(tile) if state.fullscreen => Stack::new()
            .width(Fill)
            .height(Fill)
            .push(focus::view(call, &tile, media, state, 0.0))
            .push(container(bar).height(Fill).align_y(Bottom))
            .into(),
        Some(tile) => column![
            container(focus::view(
                call,
                &tile,
                media,
                state,
                HEADER_HEIGHT + BAR_ROOM
            ))
            .width(Fill)
            .height(Fill),
            bar,
        ]
        .into(),
        None if state.fullscreen => Stack::new()
            .width(Fill)
            .height(Fill)
            .push(
                container(grid::view(
                    call,
                    faces(call, media),
                    &media.frames,
                    false,
                    told.clone(),
                ))
                .width(Fill)
                .height(Fill)
                .padding(Padding {
                    bottom: BAR_ROOM,
                    ..Padding::ZERO
                }),
            )
            .push(container(bar).height(Fill).align_y(Bottom))
            .into(),
        None => column![
            container(grid::view(
                call,
                faces(call, media),
                &media.frames,
                false,
                told.clone()
            ))
            .width(Fill)
            .height(Fill),
            bar,
        ]
        .into(),
    };
    let bar_width = control_bar::width(&controls(call, state));
    let fullscreen = state.fullscreen;
    let corners = corners_shown(call, state).then(|| {
        let volume = corner_volume(call, state);
        let corners_width = corner_controls::width(volume.is_some());
        responsive(move |size| {
            container(corner_controls::view(fullscreen, volume.as_ref()))
                .width(Fill)
                .height(Fill)
                .align_x(Right)
                .align_y(Bottom)
                .padding(Padding {
                    right: corner_controls::INSET_RIGHT,
                    bottom: corner_controls::INSET_BOTTOM
                        + corner_lift(size.width, bar_width, corners_width),
                    ..Padding::ZERO
                })
                .into()
        })
    });
    let content = Stack::new()
        .width(Fill)
        .height(Fill)
        .push(body)
        .push(corners);
    panel(Part::CallView, surface, content)
}

/// A voice channel the user is not in: its name, who is there, and "Join voice".
pub fn join_view<'a>(
    join: &JoinModel,
    images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
) -> Element<'a, Message> {
    let title = join_title(join, images);
    let subtitle = text(match join.participants {
        0 => "No one is in voice".to_owned(),
        1 => "1 person is in voice".to_owned(),
        n => format!("{n} people are in voice"),
    })
    .size(SUBTITLE_SIZE)
    .line_height(Pixels(SUBTITLE_SIZE * 1.4))
    .color(VOICE_TEXT_MUTED);
    let content = container(
        column![title, subtitle, join_button(join)]
            .spacing(12)
            .align_x(Center),
    )
    .center(Fill);
    panel(Part::CallView, surface, content)
}

/// The same emoji-aware channel title in the ordinary join view and the preview.
fn join_title<'a>(
    join: &JoinModel,
    images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
) -> Element<'a, Message> {
    crate::widgets::emoji_text::name(&join.channel_name, images)
        .size(TITLE_SIZE)
        .line_height(TITLE_SIZE * 1.3)
        .font(FONT_SANS_SEMIBOLD)
        .style(|_: &Theme| iced::widget::text::Style {
            color: Some(VOICE_TEXT_STRONG),
        })
        .into()
}

/// The only interactive control in the disconnected participant stage.
fn join_button<'a>(join: &JoinModel) -> Element<'a, Message> {
    button(container(text(JOIN_VOICE).font(FONT_SANS_SEMIBOLD)).center_y(Fill))
        .height(JOIN_BUTTON_HEIGHT)
        .padding(Padding {
            left: 16.0,
            right: 16.0,
            ..Padding::ZERO
        })
        .on_press(Message::Join {
            guild_id: join.guild_id,
            channel_id: join.channel_id,
        })
        .style(palette::button::primary)
        .into()
}

/// Gateway rows for the same participant cards, without any connected-media state.
pub(super) fn preview_participants(app: &App, channel_id: Snowflake) -> Vec<tile::PreviewParticipant> {
    let guild_id = app.channels.by_id.get(&channel_id).and_then(|channel| channel.guild_id);
    voice_channel_participants(app, channel_id)
        .into_iter()
        .map(|row| tile::PreviewParticipant {
            icons: icons(&row),
            name: row.display_name,
            avatar: media::user_avatar(app, row.user_id, guild_id),
            placeholder: flaxative_core::selectors::profile::placeholder_avatar_color(
                app.users.get(row.user_id),
            ),
        })
        .collect()
}

/// A read-only participant stage alongside voice chat, before the user joins the call.
pub(super) fn preview_view<'a>(
    join: &JoinModel,
    app: &App,
    media: &'a media::State,
) -> Element<'a, Message> {
    let participants = preview_participants(app, join.channel_id);
    let images = media::name_images(app, media);
    if participants.is_empty() {
        return join_view(join, images.as_ref());
    }
    let cards = participants
        .into_iter()
        .map(|participant| {
            let avatar = media.avatar(&participant.avatar, Animate::No);
            (participant, avatar)
        })
        .collect();
    let content = column![
        join_title(join, images.as_ref()),
        grid::preview(cards),
        join_button(join),
    ]
    .width(Fill)
    .height(Fill)
    .align_x(Center)
    .padding(16);
    panel(Part::CallView, surface, content)
}

/// The dark surface of a call, whatever the theme.
pub(super) fn surface(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(VOICE_SURFACE_0.into()),
        text_color: Some(VOICE_TEXT_STRONG),
        ..container::Style::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_controls_lift_over_a_wide_bar() {
        // A wide view: room beside the bar.
        assert!(corner_lift(1280.0, 352.0, 186.0).abs() < f32::EPSILON);
        // A narrow one: the controls go up over the bar.
        assert!(corner_lift(624.0, 352.0, 186.0) > 0.0);
    }

    #[test]
    fn chat_button_stays_in_the_view() {
        assert!(Message::ToggleChat.into_action().is_none());
        assert!(matches!(
            Message::Disconnect.into_action(),
            Some(UserAction::LeaveVoice)
        ));
        assert!(matches!(
            Message::OpenSoundboard.into_action(),
            Some(UserAction::OpenSoundboard)
        ));
    }

    #[test]
    fn server_voice_chat_does_not_change_dm_chat_state() {
        let mut state = State::default();
        state.toggle_chat(true);
        assert!(state.chat_open_for(true));
        assert!(!state.chat_open_for(false));

        state.toggle_chat(false);
        assert!(state.chat_open_for(true));
        assert!(state.chat_open_for(false));
    }
}

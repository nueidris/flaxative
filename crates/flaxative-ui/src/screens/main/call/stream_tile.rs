//! A screen share's own tile in the call grid, next to its sharer's avatar tile (spec §10
//! "Stream tile"; `fork:fluxer_app/src/features/voice/components/{VoiceParticipantTile.{tsx,module.css},voice_participant_tile/WatchStreamOverlay.tsx,ScreenShareBufferingFrame.{tsx,module.css},FeedHiddenOverlay.{tsx,module.css}}`,
//! the control pill of `VoiceCallView.module.css:216-280`).
//!
//! ```text
//! +-----------------------------------------+
//! | [vol ----o-- | eye 2]   [1080p] [LIVE] |   control pill (top left), HUD (top right)
//! |                                         |
//! |   video, or the overlay of its state:   |
//! |   [> Watch stream] [+ Add stream]       |   not watching (the preview, dimmed, under it)
//! |   Stream ended / [Stop watching]        |   the share went while watched
//! |   (spinner)                             |   no frame for 5 s
//! |   Watching failed :( / error code …     |   the room could not receive it
//! |   Stream hidden / [Watch stream]        |   own, "Show my screen share" off
//! |   (pause) Preview paused to save …      |   own, window unfocused
//! |   (camera) No picture from this device… |   own capture device, no frame for 3 s
//! | [name]                                  |
//! +-----------------------------------------+
//! ```
//!
//! A right-click anywhere on the tile opens its [`stream_menu`](crate::screens::main::stream_menu).
//! Drawn small beside the large stream while watched ([`small`]), a left click makes it the
//! large one; the body of a tile not watched takes no click (its buttons do).
//!
//! [`model`] decides everything from the store; [`view`] draws it. The pixels come from the
//! `FrameBus` through `widgets::video`: the room's video while watching, the local capture
//! for the own share, the preview thumbnail while not watching.

use flaxative_core::App;
use flaxative_core::selectors::{
    Spectator, spectators, streams_in_channel, voice_channel_participants,
};
use flaxative_core::voice::SourceChoice;
use flaxative_core::voice::port::EncodeParams;
use flaxative_core::voice::settings::ScreenshareResolution;
use flaxative_core::voice::stream::device::{self, NO_PICTURE};
use flaxative_core::voice::stream::{
    GoLive, RemoteStreamState, effective_quality, entitlement, own_capture_stalled, preset_size,
    preview_state,
};
use flaxative_video::{FrameBus, VideoKey};
use fluxer_proto::Snowflake;
use fluxer_proto::stream::StreamKey;
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{
    Column, Row, Space, Stack, button, container, hover, mouse_area, svg, text, tooltip,
};
use iced::{Center, Color, Fill, Length, Padding, Right, border};

use super::info_pill::{self, hud_shadow};
use super::spectators::{self, PILL_ICON};
use super::stream_details;
use super::tile::name_plate;
use super::{Message, VOICE_HUD_BORDER, VOICE_SURFACE_0, VOICE_TEXT_STRONG};
use crate::Element;
use crate::screens::main::screenshare::on_right_press;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::slider;
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::video::{Fit, video};
use flaxative_core::voice::details::DetailsTarget;

/// `WATCH_STREAM_DESCRIPTOR`.
pub const WATCH_STREAM: &str = "Watch stream";
/// What a click on a watched stream drawn small does: it becomes the large one. The
/// original has no words for it (its tile click pins the tile without a label), so these
/// are the client's own.
pub const SHOW_LARGE: &str = "Show large";
/// `ADD_STREAM_DESCRIPTOR`.
pub const ADD_STREAM: &str = "Add stream";
/// `WATCH_DESCRIPTOR`: the hover preview's button.
pub const WATCH: &str = "Watch";
pub const STREAM_ENDED: &str = "Stream ended";
/// `VOICE_STOP_WATCHING_DESCRIPTOR`.
pub const STOP_WATCHING: &str = "Stop watching";
/// The buffering frame's label (read by screen readers in the original; its tooltip here).
pub const STREAM_BUFFERING: &str = "Stream buffering";
pub const WATCHING_FAILED: &str = "Watching failed :(";
pub const STREAM_HIDDEN: &str = "Stream hidden";
pub const PREVIEW_PAUSED: &str = "Preview paused to save resources";
pub const STILL_LIVE: &str = "Your stream is still live";
/// `SHARE_NOT_UPDATING_DESCRIPTOR`.
pub const NOT_UPDATING: &str = "What you're sharing isn't updating";
/// `STREAM_VOLUME_DESCRIPTOR`.
pub const STREAM_VOLUME: &str = "Stream volume";
/// The hover preview's placeholder (`StreamWatchHoverCard`).
pub const NO_PREVIEW_YET: &str = "No preview yet";

/// `WATCHING_FAILED_ERROR_CODE_DESCRIPTOR`.
#[must_use]
pub fn failed_subtext(code: &str) -> String {
    format!("error code {code}")
}

/// The "Add stream" tooltip (`addStreamTooltipText`), for the `count` streams watched now.
#[must_use]
pub fn add_stream_tooltip(count: usize) -> String {
    if count == 1 {
        "Keep watching 1 stream and add this one".to_owned()
    } else {
        format!("Keep watching {count} streams and add this one")
    }
}

/// `--radius-lg`, the tile's corners (as `.lkParticipantTile`).
pub(super) const RADIUS: f32 = 12.0;
/// `--voice-overlay-strong: rgba(0, 0, 0, 0.78)`.
pub(super) const OVERLAY_STRONG: Color = palette::voice_call::OVERLAY_STRONG;
/// `.screensharePreviewBackground { filter: brightness(0.4) }`: black at 60 % over it.
const PREVIEW_DIM: Color = palette::scrim(0.6);
/// `.streamPreviewUnavailableSurface`: `color-mix(in srgb, --voice-surface-4 80%,
/// --voice-surface-0)` with `--voice-surface-4: #2a2a2d`.
const PREVIEW_UNAVAILABLE: Color = palette::voice_call::PREVIEW_UNAVAILABLE;
/// `.streamInfoHud`, `.tileControlPill`: `top`/`inset-inline` 0.375rem.
const HUD_INSET: f32 = 6.0;
/// `.containerOnTile { gap: 0.25rem }`: the info mark beside the HUD.
const HUD_GAP: f32 = 4.0;
/// `.tileControlPill`: `height: 1.5rem`, `border-radius: 0.5rem`.
const PILL_HEIGHT: f32 = 24.0;
const PILL_RADIUS: f32 = 8.0;
/// `.tileControlPillSlot { min-width: 1.5rem }`.
const SLOT_MIN: f32 = 24.0;
/// The stream volume slider in the pill (the original's opens below the speaker).
const VOLUME_WIDTH: f32 = 72.0;
const VOLUME_PADDING_X: f32 = 6.0;
/// `.watchStreamButtons`: `gap: 0.375rem`, `max-width: calc(100cqw - 1rem)`.
const BUTTONS_GAP: f32 = 6.0;
const BUTTONS_MARGIN: f32 = 16.0;
/// The buttons' icons: `remFromPx(18)`.
const BUTTON_ICON: f32 = 18.0;
/// `.previewPopover`: 9.5 × 6 rem, `padding: 0.25rem`, `gap: 0.5rem`, `--radius-md`.
const POPOVER_SIZE: (f32, f32) = (152.0, 96.0);
const POPOVER_PADDING: f32 = 4.0;
const POPOVER_RADIUS: f32 = 8.0;
/// `--voice-surface-3: #232326`.
const VOICE_SURFACE_3: Color = palette::voice_call::SURFACE_3;
/// `.streamEndedButton { min-width: 9rem }`.
const ENDED_BUTTON_MIN: f32 = 144.0;
/// The spinner of `ScreenShareBufferingFrame`: nine dots, `--dot-size: 0.833333cqw`,
/// `--orbit: 1.641836cqw`, 40° apart; their opacities at the start of the animation.
const SPINNER_OPACITY: [f32; 9] = [0.44, 0.58, 0.69, 0.78, 0.86, 0.93, 0.98, 1.0, 0.0];
const SPINNER_DOT: f32 = 0.008_333_33;
const SPINNER_ORBIT: f32 = 0.016_418_36;

/// What covers the tile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Overlay {
    /// Not watching: "Watch stream", and "Add stream" when other streams are watched.
    Watch { can_add: bool },
    /// The video, nothing over it (also while the first frame is awaited).
    None,
    /// Watched, no frame for 5 s.
    Buffering,
    /// The share went while watched: "Stream ended" and "Stop watching".
    Ended,
    /// The room could not receive it: "Watching failed :(" and the session's code.
    Failed { code: String },
    /// The own share, "Show my screen share" off: "Stream hidden" and "Watch stream".
    OwnHidden,
    /// The own share while the window is not focused and the preview pauses then.
    OwnPaused,
    /// The own share, while what is shared sends no new frames.
    OwnStalled,
    /// The own share of a capture device that sent no frame for 3 s (Capture card spec §6):
    /// "No picture from this device. …"; the share stays live.
    OwnNoPicture,
}

/// The stream's sound, as this listener hears it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamAudio {
    /// Percent, 0–200.
    pub volume: u8,
    pub muted: bool,
}

/// One stream tile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamTileModel {
    pub key: StreamKey,
    /// Who shares.
    pub user_id: Snowflake,
    /// The sharer's name, as their avatar tile shows it.
    pub name: String,
    /// This client's own share.
    pub own: bool,
    pub overlay: Overlay,
    /// What is drawn under the overlay; `None` for the plain surface.
    pub video: Option<VideoKey>,
    /// The info pill's text; `None` for the LIVE badge alone.
    pub info: Option<String>,
    /// Who watches it: the sharer and this client are not among them.
    pub spectators: Vec<Spectator>,
    /// The stream's sound while it is watched and has one; `None` otherwise.
    pub audio: Option<StreamAudio>,
    /// How many streams this client watches (the "Add stream" tooltip).
    pub watched: usize,
    /// The video the info mark opens the stream details of (#1166): the own share once it
    /// is published, a watched stream that has not ended or failed; `None` otherwise.
    pub details: Option<DetailsTarget>,
    /// That panel is open: the mark stays shown.
    pub details_open: bool,
}

impl StreamTileModel {
    /// Whether the tile has a control pill: the stream's sound, or someone watching.
    #[must_use]
    pub fn control_pill(&self) -> bool {
        self.audio.is_some() || !self.spectators.is_empty()
    }

    /// The pill stays shown without the pointer on the tile while someone watches
    /// (`.tileControlPillPersistent`); otherwise it shows on hover.
    #[must_use]
    pub fn pill_persistent(&self) -> bool {
        !self.spectators.is_empty()
    }

    /// Whether a click on this tile drawn small makes it the large one: a stream of
    /// someone else this client watches (not the own share, which is never watched, nor a
    /// tile still offering "Watch stream").
    #[must_use]
    pub fn shows_large(&self) -> bool {
        !self.own && !matches!(self.overlay, Overlay::Watch { .. })
    }

    /// The HUD (info pill, LIVE badge) is shown unless the tile says the stream is not
    /// there to see.
    #[must_use]
    pub fn shows_hud(&self) -> bool {
        !matches!(
            self.overlay,
            Overlay::OwnHidden | Overlay::Ended | Overlay::Failed { .. } | Overlay::OwnPaused
        )
    }
}

/// The stream tiles of `channel_id`, in the order of their sharers.
#[must_use]
pub fn model(app: &App, channel_id: Snowflake) -> Vec<StreamTileModel> {
    let streams = &app.voice.streams;
    let watched = streams.watching.len();
    let mut tiles = streams_in_channel(app, channel_id)
        .into_iter()
        .map(|row| {
            let remote = streams.remote_for(&row.key);
            let (overlay, video) = if row.own {
                own_state(app)
            } else if !row.watching {
                let preview = preview_state(app, &row.key);
                let shown = preview.version > 0 && !preview.missing;
                (
                    Overlay::Watch {
                        can_add: watched > 0,
                    },
                    shown.then(|| VideoKey::Preview {
                        stream_key: row.key.to_string(),
                    }),
                )
            } else {
                let sid = remote
                    .map(|stream| stream.sid.clone())
                    .or_else(|| row.video_sid.clone());
                let overlay = match remote.map(|stream| &stream.state) {
                    Some(RemoteStreamState::Buffering) => Overlay::Buffering,
                    Some(RemoteStreamState::Ended) => Overlay::Ended,
                    Some(RemoteStreamState::Failed { code }) => {
                        Overlay::Failed { code: code.clone() }
                    }
                    Some(RemoteStreamState::Waiting | RemoteStreamState::Playing { .. }) | None => {
                        Overlay::None
                    }
                };
                (overlay, sid.map(|sid| VideoKey::Remote { sid }))
            };
            let info = if row.own {
                own_info(app)
            } else {
                match remote.map(|stream| &stream.state) {
                    Some(RemoteStreamState::Playing { width, height }) if row.watching => {
                        Some(info_pill::track_label(*width, *height, None))
                    }
                    _ => None,
                }
            };
            let audio = (!row.own && row.watching && row.has_audio).then(|| StreamAudio {
                volume: streams.audio_prefs.volume(&row.key),
                muted: streams.audio_prefs.is_muted(&row.key),
            });
            let details = if row.own {
                app.voice
                    .streams
                    .outgoing
                    .is_published()
                    .then(|| stream_details::for_video(video.as_ref()))
                    .flatten()
            } else if row.watching && !matches!(overlay, Overlay::Ended | Overlay::Failed { .. }) {
                stream_details::for_video(video.as_ref())
            } else {
                None
            };
            StreamTileModel {
                spectators: spectators(app, &row.key),
                user_id: row.user_id,
                name: row.display_name,
                own: row.own,
                overlay,
                video,
                info,
                audio,
                watched,
                details_open: stream_details::is_open(app, details.as_ref()),
                details,
                key: row.key,
            }
        })
        .map(|mut tile| {
            // No pill over a stream that is not there to see.
            if !tile.shows_hud() {
                tile.info = None;
            }
            tile
        })
        .collect::<Vec<_>>();
    // A watched share that ended stays as "Stream ended" until it is no longer watched,
    // also once its sharer's voice state says it no longer shares.
    let mut ended: Vec<StreamTileModel> = Vec::new();
    for stream in streams.remote.values() {
        let shown = tiles
            .iter()
            .chain(&ended)
            .any(|tile| tile.key == stream.key);
        if shown
            || stream.state != RemoteStreamState::Ended
            || stream.key.channel_id != Some(channel_id)
        {
            continue;
        }
        let Some(sharer) = voice_channel_participants(app, channel_id)
            .into_iter()
            .find(|row| row.connection_id == stream.key.connection_id)
        else {
            continue;
        };
        ended.push(StreamTileModel {
            key: stream.key.clone(),
            user_id: sharer.user_id,
            name: sharer.display_name,
            own: false,
            overlay: Overlay::Ended,
            video: Some(VideoKey::Remote {
                sid: stream.sid.clone(),
            }),
            info: None,
            spectators: spectators(app, &stream.key),
            audio: None,
            watched,
            details: None,
            details_open: false,
        });
    }
    tiles.extend(ended);
    tiles
}

/// The own tile: the local capture, unless hidden or paused.
fn own_state(app: &App) -> (Overlay, Option<VideoKey>) {
    let settings = &app.machine.voice.settings.video;
    let device_share = matches!(
        &app.voice.streams.outgoing,
        GoLive::Live {
            source: SourceChoice::Device(_),
            ..
        }
    );
    if !settings.show_my_own_screen_share {
        (Overlay::OwnHidden, None)
    } else if device_share && device::no_picture(app) {
        (Overlay::OwnNoPicture, Some(VideoKey::LocalCapture))
    } else if settings.pause_own_preview_on_unfocus && !app.machine.ui.window_focused {
        (Overlay::OwnPaused, Some(VideoKey::LocalCapture))
    } else if own_capture_stalled(app) {
        (Overlay::OwnStalled, Some(VideoKey::LocalCapture))
    } else {
        (Overlay::None, Some(VideoKey::LocalCapture))
    }
}

/// The own share's pill: what it was started with (`StreamInfoPill` with the committed
/// target), once it is live.
fn own_info(app: &App) -> Option<String> {
    let GoLive::Live { params, .. } = &app.voice.streams.outgoing else {
        return None;
    };
    let (resolution, _) = effective_quality(
        &app.machine.voice.settings.video,
        entitlement(app).higher_quality,
    );
    Some(own_label(resolution, params))
}

/// The own share's pill (`formatScreenShareTargetLabel` of the share's target): what is
/// really sent, `params` being the size and rate the share is encoded at. "Source" for a
/// Source share at the full 3840×2160 box, otherwise the sent size ("1080p" when 16:9 at a
/// usual height, `{w}×{h}` otherwise), and the sent frame rate. So a 3440×1440 monitor shared
/// at 1080p reads "1920×802", and a share held to 720p30 because H.264 has no hardware
/// encoder reads "720p 30 FPS", not the setting (#876).
fn own_label(resolution: ScreenshareResolution, params: &EncodeParams) -> String {
    let source_box = preset_size(ScreenshareResolution::Source);
    let label = if resolution == ScreenshareResolution::Source
        && (params.width, params.height) == source_box
    {
        "Source".to_owned()
    } else {
        info_pill::target_resolution(params.width, params.height)
    };
    info_pill::with_fps(&label, params.fps)
}

/// The watch buttons at a tile `width` wide (the original's container queries on the tile).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonLayout {
    /// "Watch stream" has its label (`max-width: 190px` drops it).
    pub primary_label: bool,
    /// "Add stream" has its label (`max-width: 300px` drops it).
    pub secondary_label: bool,
    /// 2 rem, or 1.875 rem at 230 px and under.
    pub height: f32,
    /// 13 px, or 12 px at 230 px and under.
    pub text_size: f32,
    /// `padding: 0 0.75rem`, or `0 0.625rem` at 230 px and under.
    pub padding_x: f32,
}

/// [`ButtonLayout`] at `width`.
#[must_use]
pub fn buttons(width: f32) -> ButtonLayout {
    let small = width <= 230.0;
    ButtonLayout {
        primary_label: width > 190.0,
        secondary_label: width > 300.0,
        height: if small { 30.0 } else { 32.0 },
        text_size: if small { 12.0 } else { 13.0 },
        padding_x: if small { 10.0 } else { 12.0 },
    }
}

/// `clamp(min, share × size, max)`, the original's `cqh`/`cqw` sizes.
fn fluid(min: f32, share: f32, size: f32, max: f32) -> f32 {
    (share * size).clamp(min, max)
}

/// The tile of `tile`, `width` × `height` logical pixels, its pictures from `bus`.
pub fn view<'a>(
    tile: &StreamTileModel,
    bus: &'a FrameBus,
    width: f32,
    height: f32,
) -> Element<'a, Message> {
    view_with_radius(tile, bus, width, height, RADIUS)
}

/// [`view`] with corners of `radius`: the focused stream's are square
/// (`.focusLayoutMain .lkParticipantTile`), the members row's 0.5 rem.
pub fn view_with_radius<'a>(
    tile: &StreamTileModel,
    bus: &'a FrameBus,
    width: f32,
    height: f32,
    radius: f32,
) -> Element<'a, Message> {
    let base: Element<'a, Message> = Stack::new()
        .width(Length::Fixed(width))
        .height(Length::Fixed(height))
        .push(surface(tile, bus, radius))
        .push(overlay(tile, width, height, radius))
        .push(tile.shows_hud().then(|| {
            container(info_pill::view(tile.info.as_deref()))
                .width(Fill)
                .padding(HUD_INSET)
                .align_x(Right)
        }))
        .push(
            container(name_plate(&tile.name, &[]))
                .width(Fill)
                .height(Fill)
                .padding(HUD_INSET)
                .align_bottom(Fill),
        )
        .into();
    // What shows over the tile: the control pill (on hover, or always while someone
    // watches) and the info mark beside the HUD (on hover, or always while its panel is
    // open, #1166).
    let mut shown = Stack::new().push(base);
    let mut on_hover = Stack::new();
    let mut hovers = false;
    if tile.control_pill() {
        let pill = container(control_pill(tile))
            .width(Fill)
            .height(Fill)
            .padding(HUD_INSET);
        if tile.pill_persistent() {
            shown = shown.push(pill);
        } else {
            on_hover = on_hover.push(pill);
            hovers = true;
        }
    }
    if let Some(target) = &tile.details {
        let hud = details_hud(tile, target);
        if tile.details_open {
            shown = shown.push(hud);
        } else {
            on_hover = on_hover.push(hud);
            hovers = true;
        }
    }
    let tile_view: Element<'a, Message> = if hovers {
        hover(shown, on_hover)
    } else {
        shown.into()
    };
    let key = tile.key.clone();
    let tile_view = on_right_press(tile_view, move |position| Message::OpenStreamMenu {
        key: key.clone(),
        position,
    });
    match (&tile.overlay, &tile.video) {
        // `.previewPopover`: the preview and "Watch" beside a tile not watched yet.
        (Overlay::Watch { .. }, video_key) => tooltip(
            tile_view,
            preview_popover(bus, video_key.clone()),
            Position::Right,
        )
        .gap(8.0)
        .into(),
        _ => tile_view,
    }
}

/// A guild grid or carousel tile. The focused view already has its own stop
/// control. An unwatched preview must still ask before subscribing.
pub(super) fn stage_tile<'a>(
    tile: &StreamTileModel,
    bus: &'a FrameBus,
    width: f32,
    height: f32,
    radius: f32,
) -> Element<'a, Message> {
    let view = view_with_radius(tile, bus, width, height, radius);
    if tile.own {
        return small(view, &tile.key);
    }
    if !tile.shows_large() || matches!(tile.overlay, Overlay::Ended) {
        return view;
    }
    let stop = button(text(STOP_WATCHING).size(12).font(FONT_SANS_SEMIBOLD))
        .on_press(Message::StopWatching(tile.key.clone()))
        .style(palette::button::secondary);
    hover(
        small(view, &tile.key),
        container(stop)
            .padding(HUD_INSET)
            .align_right(Fill)
            .align_bottom(Fill),
    )
}

/// `tile_view`, the tile of `key` drawn small beside the large one: a left click on it
/// asks for it large ([`Message::FocusStream`]), with the pointer and the
/// [`SHOW_LARGE`] tooltip. Its buttons, pill and right-click keep their own clicks.
pub fn small<'a>(tile_view: Element<'a, Message>, key: &StreamKey) -> Element<'a, Message> {
    tooltip_for(
        mouse_area(tile_view)
            .on_press(Message::FocusStream(key.clone()))
            .interaction(iced::mouse::Interaction::Pointer),
        SHOW_LARGE,
        Position::FollowCursor,
    )
    .into()
}

/// The info mark of `target` left of the HUD: the HUD's room is kept beside it (not drawn
/// again), so the mark lands just left of the pill and the badge.
fn details_hud<'a>(tile: &StreamTileModel, target: &DetailsTarget) -> Element<'a, Message> {
    container(
        Row::new()
            .spacing(HUD_GAP)
            .push(stream_details::mark(target, Message::Details))
            .push(
                tile.shows_hud()
                    .then(|| stream_details::room_of(info_pill::view(tile.info.as_deref()))),
            ),
    )
    .width(Fill)
    .padding(HUD_INSET)
    .align_x(Right)
    .into()
}

/// What is under the overlay: the video, or the surface of the state.
fn surface<'a>(tile: &StreamTileModel, bus: &'a FrameBus, radius: f32) -> Element<'a, Message> {
    let background = match tile.overlay {
        Overlay::Watch { .. } if tile.video.is_none() => PREVIEW_UNAVAILABLE,
        _ => VOICE_SURFACE_0,
    };
    let picture: Element<'a, Message> = match &tile.video {
        Some(key) => video(bus, key.clone(), Fit::Contain).into(),
        None => Space::new().width(Fill).height(Fill).into(),
    };
    container(picture)
        .width(Fill)
        .height(Fill)
        .clip(true)
        .style(move |_theme: &Theme| container::Style {
            background: Some(background.into()),
            border: border::rounded(radius),
            ..container::Style::default()
        })
        .into()
}

fn layer<'a>(
    content: impl Into<Element<'a, Message>>,
    background: Color,
    radius: f32,
) -> Element<'a, Message> {
    container(content)
        .center(Fill)
        .style(move |_theme: &Theme| container::Style {
            background: Some(background.into()),
            border: border::rounded(radius),
            ..container::Style::default()
        })
        .into()
}

fn overlay<'a>(
    tile: &StreamTileModel,
    width: f32,
    height: f32,
    radius: f32,
) -> Element<'a, Message> {
    match &tile.overlay {
        Overlay::None => Space::new().into(),
        Overlay::Watch { can_add } => {
            let prompt = layer(
                watch_buttons(&tile.key, *can_add, tile.watched, width),
                OVERLAY_STRONG,
                radius,
            );
            if tile.video.is_some() {
                Stack::new()
                    .push(layer(Space::new(), PREVIEW_DIM, radius))
                    .push(prompt)
                    .into()
            } else {
                prompt
            }
        }
        Overlay::Ended => {
            let title = text(STREAM_ENDED)
                .size(fluid(13.0, 0.06, height, 16.0))
                .line_height(1.2)
                .font(FONT_SANS_SEMIBOLD)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary),
                });
            let stop = button(
                text(STOP_WATCHING)
                    .size(13)
                    .font(FONT_SANS_SEMIBOLD)
                    .center()
                    .width(Fill),
            )
            .width(Length::Fixed(ENDED_BUTTON_MIN))
            .padding(Padding::from([6, 12]))
            .on_press(Message::StopWatching(tile.key.clone()))
            .style(palette::button::secondary);
            layer(
                Column::new()
                    .spacing(fluid(6.0, 0.05, height, 12.0))
                    .padding(fluid(8.0, 0.06, height, 16.0))
                    .align_x(Center)
                    .push(title)
                    .push(stop),
                OVERLAY_STRONG,
                radius,
            )
        }
        Overlay::Buffering => tooltip_for(
            spinner(width, height, radius),
            STREAM_BUFFERING,
            Position::FollowCursor,
        )
        .into(),
        Overlay::Failed { code } => {
            let title = text(WATCHING_FAILED)
                .size(fluid(14.0, 0.07, height, 18.0))
                .line_height(1.2)
                .font(FONT_SANS_BOLD)
                .color(VOICE_TEXT_STRONG)
                .center();
            let subtext = text(failed_subtext(code))
                .size(fluid(12.0, 0.05, height, 14.0))
                .line_height(1.25)
                .font(FONT_SANS_MEDIUM)
                .color(palette::on_dark(0.7))
                .center();
            layer(
                Column::new()
                    .spacing(fluid(4.0, 0.03, height, 8.0))
                    .padding(fluid(8.0, 0.06, height, 16.0))
                    .max_width((width * 0.92).min(352.0))
                    .align_x(Center)
                    .push(title)
                    .push(subtext),
                VOICE_SURFACE_0,
                radius,
            )
        }
        Overlay::OwnHidden => feed_hidden(
            STREAM_HIDDEN,
            (IconName::Eye, 16.0),
            WATCH_STREAM,
            Message::ShowOwnStream,
            radius,
        ),
        Overlay::OwnPaused => paused(PREVIEW_PAUSED, IconName::Pause, width, height, radius),
        Overlay::OwnStalled => paused(NOT_UPDATING, IconName::Pause, width, height, radius),
        Overlay::OwnNoPicture => paused(
            NO_PICTURE,
            IconName::VideoCameraSlash,
            width,
            height,
            radius,
        ),
    }
}

/// `FeedHiddenOverlay`: what the user hid of their own (the stream, the camera), on
/// `--background-tertiary`, with the button that shows it again.
pub(super) fn feed_hidden<'a>(
    words: &'static str,
    (icon_name, icon_size): (IconName, f32),
    label: &'static str,
    on_press: Message,
    radius: f32,
) -> Element<'a, Message> {
    let message = text(words)
        .size(14)
        .font(FONT_SANS_MEDIUM)
        .center()
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_secondary),
        });
    let reveal = button(
        Row::new()
            .spacing(6)
            .align_y(Center)
            .push(icon(icon_name, icon_size, on_secondary))
            .push(text(label).size(14).font(FONT_SANS_SEMIBOLD)),
    )
    .padding(Padding::from([8, 16]))
    .on_press(on_press)
    .style(palette::button::secondary);
    container(
        Column::new()
            .spacing(12)
            .align_x(Center)
            .push(container(message).padding(Padding::from([0, 16])))
            .push(reveal),
    )
    .center(Fill)
    .style(move |theme: &Theme| container::Style {
        background: Some(theme.colors().background_tertiary.into()),
        border: border::rounded(radius),
        ..container::Style::default()
    })
    .into()
}

/// `.selfStreamOverlay.paused`: the icon (pause), the words, "Your stream is still live".
fn paused<'a>(
    words: &'static str,
    icon_name: IconName,
    width: f32,
    height: f32,
    radius: f32,
) -> Element<'a, Message> {
    let edge = fluid(28.0, 0.18, height, 56.0);
    let title = text(words)
        .size(fluid(13.0, 0.07, height, 20.0))
        .line_height(1.2)
        .font(FONT_SANS_SEMIBOLD)
        .center()
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    let subtext = text(STILL_LIVE)
        .size(fluid(11.0, 0.045, height, 14.0))
        .line_height(1.25)
        .center()
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_secondary),
        });
    let column = Column::new()
        .spacing(fluid(6.0, 0.05, height, 12.0))
        .padding(fluid(8.0, 0.08, height, 24.0))
        .max_width((width - 16.0).max(0.0))
        .align_x(Center)
        // `@container (max-height: 108px)` hides the icon, `(max-height: 140px)` the
        // subtext.
        .push((height > 108.0).then(|| {
            svg(icons::svg(icon_name))
                .width(edge)
                .height(edge)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_primary),
                })
        }))
        .push(title)
        .push((height > 140.0).then_some(subtext));
    layer(column, OVERLAY_STRONG, radius)
}

/// The full buffering frame: `--voice-surface-0` and the nine dots in the middle.
pub(super) fn spinner<'a>(width: f32, height: f32, radius: f32) -> Element<'a, Message> {
    let dot = (SPINNER_DOT * width).max(2.0);
    let orbit = SPINNER_ORBIT * width;
    let (cx, cy) = (width / 2.0, height / 2.0);
    let dots = SPINNER_OPACITY
        .iter()
        .enumerate()
        .fold(Stack::new(), |stack, (index, opacity)| {
            #[expect(clippy::cast_precision_loss, reason = "nine dots")]
            let angle = (index as f32 * 40.0).to_radians();
            let (x, y) = (cx + orbit * angle.sin(), cy - orbit * angle.cos());
            let alpha = *opacity;
            stack.push(
                container(container(Space::new()).width(dot).height(dot).style(
                    move |_theme: &Theme| container::Style {
                        background: Some(palette::on_dark(alpha).into()),
                        border: border::rounded(dot),
                        ..container::Style::default()
                    },
                ))
                .padding(Padding {
                    left: (x - dot / 2.0).max(0.0),
                    top: (y - dot / 2.0).max(0.0),
                    ..Padding::ZERO
                }),
            )
        });
    container(dots)
        .width(Fill)
        .height(Fill)
        .style(move |_theme: &Theme| container::Style {
            background: Some(VOICE_SURFACE_0.into()),
            border: border::rounded(radius),
            ..container::Style::default()
        })
        .into()
}

fn icon<'a>(name: IconName, size: f32, color: fn(&Theme) -> Color) -> Element<'a, Message> {
    svg(icons::svg(name))
        .width(size)
        .height(size)
        .style(move |theme: &Theme, _status| svg::Style {
            color: Some(color(theme)),
        })
        .into()
}

fn strong(_theme: &Theme) -> Color {
    VOICE_TEXT_STRONG
}

fn on_primary(theme: &Theme) -> Color {
    theme.colors().brand_primary_fill
}

fn on_secondary(theme: &Theme) -> Color {
    theme.colors().button_secondary_text
}

fn danger(theme: &Theme) -> Color {
    theme.colors().status_danger
}

/// `WatchStreamOverlay`: "Watch stream" (primary) and, when other streams are watched,
/// "Add stream" (secondary), shrinking with the tile.
fn watch_buttons<'a>(
    key: &StreamKey,
    can_add: bool,
    watched: usize,
    width: f32,
) -> Element<'a, Message> {
    let layout = buttons(width);
    let make = |icon_name: IconName,
                label: &'static str,
                with_label: bool,
                message: Message,
                primary: bool| {
        let tint = if primary { on_primary } else { on_secondary };
        let content = Row::new()
            .spacing(6)
            .align_y(Center)
            .push(icon(icon_name, BUTTON_ICON, tint))
            .push(with_label.then(|| {
                text(label)
                    .size(layout.text_size)
                    .line_height(1.2)
                    .font(FONT_SANS_SEMIBOLD)
                    .wrapping(Wrapping::None)
            }));
        let content = container(content).center_y(Fill);
        let button = if with_label {
            button(content).padding(Padding {
                left: layout.padding_x,
                right: layout.padding_x,
                ..Padding::ZERO
            })
        } else {
            button(container(icon(icon_name, BUTTON_ICON, tint)).center(Fill))
                .width(32)
                .padding(0)
        };
        button
            .height(layout.height)
            .on_press(message)
            .style(move |theme: &Theme, status| {
                let style = if primary {
                    palette::button::primary(theme, status)
                } else {
                    palette::button::secondary(theme, status)
                };
                button::Style {
                    border: iced::Border {
                        radius: 8.0.into(),
                        ..style.border
                    },
                    ..style
                }
            })
    };
    let watch = make(
        IconName::MonitorPlay,
        WATCH_STREAM,
        layout.primary_label,
        Message::WatchStream(key.clone()),
        true,
    );
    let add: Option<Element<'a, Message>> = can_add.then(|| {
        tooltip_for(
            make(
                IconName::Plus,
                ADD_STREAM,
                layout.secondary_label,
                Message::AddStream(key.clone()),
                false,
            ),
            &add_stream_tooltip(watched),
            Position::Top,
        )
        .into()
    });
    container(
        Row::new()
            .spacing(BUTTONS_GAP)
            .align_y(Center)
            .push(watch)
            .push(add),
    )
    .max_width((width - BUTTONS_MARGIN).max(0.0))
    .into()
}

/// `.tileControlPill`: the stream's volume while it is watched with sound, then who watches.
fn control_pill<'a>(tile: &StreamTileModel) -> Element<'a, Message> {
    let audio = tile.audio.map(|audio| {
        let key = tile.key.clone();
        let mute_key = tile.key.clone();
        let speaker = button(
            container(if audio.muted {
                // `.streamAudioSlotMuted { color: var(--status-danger) }`.
                icon(IconName::SpeakerSlash, PILL_ICON, danger)
            } else {
                icon(IconName::SpeakerHigh, PILL_ICON, strong)
            })
            .center(Fill),
        )
        .width(SLOT_MIN)
        .height(Fill)
        .padding(0)
        .on_press(Message::SetStreamMuted {
            key: mute_key,
            muted: !audio.muted,
        })
        .style(|_theme: &Theme, _status| button::Style::default());
        let volume = container(slider::percent(audio.volume, 200, move |percent| {
            Message::SetStreamVolume {
                key: key.clone(),
                percent,
            }
        }))
        .width(VOLUME_WIDTH + VOLUME_PADDING_X)
        .padding(Padding {
            right: VOLUME_PADDING_X,
            ..Padding::ZERO
        })
        .center_y(Fill);
        tooltip_for(
            Row::new().height(Fill).push(speaker).push(volume),
            STREAM_VOLUME,
            Position::Bottom,
        )
    });
    let viewers = (!tile.spectators.is_empty()).then(|| {
        let divider = audio.is_some().then(|| {
            container(Space::new())
                .width(1)
                .height(Fill)
                .style(|_theme: &Theme| container::Style {
                    background: Some(VOICE_HUD_BORDER.into()),
                    ..container::Style::default()
                })
        });
        Row::new().push(divider).push(spectators::slot(
            &tile.key,
            tile.spectators.len(),
            PILL_HEIGHT - 2.0,
        ))
    });
    container(Row::new().height(Fill).push(audio).push(viewers))
        .height(PILL_HEIGHT)
        .clip(true)
        .style(|_theme: &Theme| container::Style {
            background: Some(Color::BLACK.into()),
            border: border::rounded(PILL_RADIUS)
                .width(1.0)
                .color(VOICE_HUD_BORDER),
            shadow: hud_shadow(),
            text_color: Some(VOICE_TEXT_STRONG),
            ..container::Style::default()
        })
        .into()
}

/// `.previewPopover` with `StreamWatchHoverCard variant="compact"`: the preview, or "No
/// preview yet", and "Watch".
fn preview_popover<'a>(bus: &'a FrameBus, key: Option<VideoKey>) -> Element<'a, Message> {
    let picture: Element<'a, Message> = match key {
        Some(key) => video(bus, key, Fit::Contain).into(),
        None => container(
            text(NO_PREVIEW_YET)
                .size(12)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_secondary),
                }),
        )
        .center(Fill)
        .into(),
    };
    let watch = container(
        text(WATCH)
            .size(12)
            .font(FONT_SANS_SEMIBOLD)
            .color(VOICE_TEXT_STRONG),
    )
    .padding(Padding::from([2, 8]))
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().brand_primary.into()),
        border: border::rounded(6),
        ..container::Style::default()
    });
    container(
        Stack::new()
            .push(container(picture).width(Fill).height(Fill))
            .push(
                container(watch)
                    .center_x(Fill)
                    .align_bottom(Fill)
                    .padding(4),
            ),
    )
    .width(POPOVER_SIZE.0)
    .height(POPOVER_SIZE.1)
    .padding(POPOVER_PADDING)
    .clip(true)
    .style(|_theme: &Theme| container::Style {
        background: Some(VOICE_SURFACE_3.into()),
        border: border::rounded(POPOVER_RADIUS),
        ..container::Style::default()
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(width: u32, height: u32, fps: u32) -> EncodeParams {
        EncodeParams {
            width,
            height,
            fps,
            max_bitrate: 6_000_000,
            degradation: flaxative_core::voice::Degradation::MaintainResolution,
            scalability_mode: None,
            backend: flaxative_core::voice::EncoderBackend::Auto,
            encoder_gpu: None,
            motion: false,
        }
    }

    /// #876: the own pill names what is sent, not the setting.
    #[test]
    fn own_label_names_what_is_sent() {
        use ScreenshareResolution as R;
        assert_eq!(own_label(R::High, &sent(1920, 1080, 60)), "1080p 60 FPS");
        // A 3440×1440 monitor at 1080p, 1440p and Source.
        assert_eq!(own_label(R::High, &sent(1920, 802, 60)), "1920×802 60 FPS");
        assert_eq!(
            own_label(R::Ultra, &sent(2560, 1070, 60)),
            "2560×1070 60 FPS"
        );
        assert_eq!(
            own_label(R::Source, &sent(3440, 1440, 60)),
            "3440×1440 60 FPS"
        );
        assert_eq!(own_label(R::Source, &sent(3840, 2160, 30)), "Source 30 FPS");
        // 1080p60 held to 720p30 (H.264 without a hardware encoder).
        assert_eq!(own_label(R::High, &sent(1280, 720, 30)), "720p 30 FPS");
    }

    #[test]
    fn add_stream_tooltip_counts() {
        assert_eq!(
            add_stream_tooltip(1),
            "Keep watching 1 stream and add this one"
        );
        assert_eq!(
            add_stream_tooltip(2),
            "Keep watching 2 streams and add this one"
        );
    }

    #[test]
    fn fluid_sizes_clamp() {
        assert!((fluid(13.0, 0.06, 100.0, 16.0) - 13.0).abs() < f32::EPSILON);
        assert!((fluid(13.0, 0.06, 250.0, 16.0) - 15.0).abs() < 1e-4);
        assert!((fluid(13.0, 0.06, 1000.0, 16.0) - 16.0).abs() < f32::EPSILON);
    }
}

//! The video player (Text chat spec §19; Text chat 67): inline in a message, in the lightbox
//! and in fullscreen, cloned from
//! `fork:fluxer_app/src/features/voice/components/media_player/components/VideoPlayer.tsx`
//! and its `Media*` components, and the GIFV of `embeds/media/EmbedGifv.tsx`.
//!
//! The store decides which players exist and what they do (`flaxative_core::chat::video`); this
//! module draws them and turns what the user does into `UserAction`s:
//!
//! - [`tile`]: a video attachment or embed. Before it plays, its poster with the centre
//!   "Play video" button (`PlayVideo`); once the store has a player for it, the player
//!   ([`view`]); a player that failed, the poster with "Open in browser" (the old behaviour).
//! - [`view`]: the frames of `VideoKey::Media { id }` drawn by `widgets::video` (the poster
//!   over them until the player has opened), a spinner while loading or buffering, and the
//!   controls of [`controls`] at the bottom: the progress bar on top ([`progress`]), then
//!   play/pause, the vertical volume ([`volume`]), the time, the playback rate and
//!   fullscreen. There is no picture-in-picture button (spec §19.5). The controls hide after
//!   [`CONTROLS_AUTOHIDE_DELAY`] without the pointer moving while the video plays
//!   (`useControlsVisibility.ts`, `MediaControlsVisibilityStateMachine.ts`).
//! - [`gifv`]: a GIFV (or an MP4 GIF attachment): its poster with the "GIF" indicator until
//!   its player shows frames, then the frames; muted, looping, no controls.
//! - [`keyboard`]: the keys of `useMediaKeyboard.ts`, for the player that has the focus (or
//!   the fullscreen one): [`Players::key`].
//! - [`focus`]: the player's focus: a click on it gives it the keys, a click anywhere else
//!   takes them away (the original's container `tabIndex`, #475).
//!
//! What only the view needs (the pointer, a drag on the progress bar, the volume being
//! dragged, the controls' idle clock) is [`PlayerLocal`], kept per player in [`Players`] in
//! the window's `Local`, never in the store. The player has the keyboard from a click on it
//! until a click elsewhere, wherever the pointer goes ([`focus`]).

pub mod controls;
pub mod focus;
pub mod keyboard;
pub mod progress;
pub mod volume;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::time::Duration;

use flaxative_core::chat::video::{PlayerId, VideoKind, VideoPlayerModel, VideoState, VideoTarget};
use flaxative_core::{App, UserAction};
use flaxative_video::{FrameBus, VideoKey};
use fluxer_proto::models::{AttachmentFlags, EmbedMedia};
use fluxer_proto::{EmbedType, Message as ProtoMessage, Snowflake};
use iced::widget::image::Handle;
use iced::widget::text::LineHeight;
use iced::widget::{button, center, container, image, mouse_area, space, stack, svg, text};
use iced::{Alignment, Color, ContentFit, Length, Padding, Pixels, Size, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::video::{Fit, video};

/// `VIDEO_DESCRIPTOR`: the player's label.
pub const VIDEO: &str = "Video";
/// `PLAY_VIDEO_DESCRIPTOR`: the poster's button.
pub const PLAY_VIDEO: &str = "Play video";
/// A video that cannot be played offers the browser instead.
pub const OPEN_IN_BROWSER: &str = "Open in browser";
/// `GifIndicator.tsx`.
pub const GIF: &str = "GIF";
/// `CONTROLS_AUTOHIDE_DELAY_MS`.
pub const CONTROLS_AUTOHIDE_DELAY: Duration = Duration::from_millis(3000);
/// `CONTROLS_AUTOHIDE_FULLSCREEN_DELAY_MS`.
pub const CONTROLS_AUTOHIDE_FULLSCREEN_DELAY: Duration = Duration::from_millis(1000);
/// `.playOverlayButton`: 3 rem, `rgba(0, 0, 0, 0.6)`, the 24 px play icon.
const PLAY_OVERLAY: f32 = 48.0;
const PLAY_OVERLAY_ICON: f32 = 24.0;
/// `.container`: `--radius-md`.
const RADIUS: f32 = 6.0;

/// What a player's view keeps between frames (in [`Players`], per player).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerLocal {
    /// The window's clock when this was read ([`Players::now`]).
    pub now: Duration,
    /// The pointer is over the player.
    pub hovered: bool,
    /// The pointer left the player (the controls hide at once while it plays).
    pub left: bool,
    /// When the pointer last moved over the player (or it opened): the controls' idle clock.
    pub last_activity: Duration,
    /// Where the progress bar's thumb is being dragged to.
    pub seek_drag: Option<Duration>,
    /// The pointer over the progress bar: its x in the bar and the time there.
    pub seek_hover: Option<(f32, Duration)>,
    /// The volume being dragged, sent when the slider is let go.
    pub volume_draft: Option<f32>,
    /// The volume slider is open (the pointer is over the mute button or the slider).
    pub volume_open: bool,
    /// The player has the keyboard ([`Players::focused`]).
    pub focused: bool,
}

/// The view state of every player, the keyboard's player and the GIFVs told to the store.
#[derive(Clone, Debug, Default)]
pub struct Players {
    /// The window's clock (`media::State::elapsed`), for the controls' idle delay.
    pub now: Duration,
    locals: HashMap<PlayerId, PlayerLocal>,
    /// The player the keys go to: the one last clicked, until a click elsewhere (#475).
    pub focused: Option<PlayerId>,
    /// The GIFVs last told to the store as in view: their URL and whether hovered.
    gifvs: BTreeMap<VideoTarget, (String, bool)>,
    /// The messages the message list showed last.
    visible: Vec<Snowflake>,
    /// The messages the thread side panel's list showed last (#475): its GIFVs play too.
    panel_visible: Vec<Snowflake>,
}

/// What the user did on a player.
#[derive(Clone, PartialEq)]
pub enum Message {
    /// The poster's "Play video" (or a GIFV's poster): open the target's player.
    Play(VideoTarget),
    /// Play/pause, a click on the picture, the replay after the end.
    TogglePlay(PlayerId),
    /// A press on the progress bar, at this time.
    SeekPress {
        id: PlayerId,
        to: Duration,
    },
    /// The progress bar's thumb dragged to this time.
    SeekDrag {
        id: PlayerId,
        to: Duration,
    },
    /// The progress bar let go: seek where the thumb is.
    SeekRelease(PlayerId),
    /// The pointer over the progress bar (its x and the time there), or off it.
    SeekHover {
        id: PlayerId,
        hover: Option<(f32, Duration)>,
    },
    /// The volume slider dragged to this value (0 to 1).
    VolumeDraft {
        id: PlayerId,
        volume: f32,
    },
    /// The volume slider let go: the value goes to the store.
    VolumeRelease(PlayerId),
    /// The pointer came over the mute button or the slider, or left them.
    VolumeOpen {
        id: PlayerId,
        open: bool,
    },
    ToggleMute(PlayerId),
    CycleRate(PlayerId),
    ToggleFullscreen(PlayerId),
    /// The pointer entered or left the player.
    Pointer {
        id: PlayerId,
        inside: bool,
    },
    /// The pointer moved over the player.
    Moved(PlayerId),
    /// "Open in browser" of a player that failed: the file's (signed) URL.
    OpenInBrowser(String),
    /// A press on the player: it takes the keyboard (#475).
    Focus(PlayerId),
    /// A press anywhere else while it has the keyboard: it lets go of it.
    Blur(PlayerId),
}

/// Leaves out the signed URL.
impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Play(target) => f.debug_tuple("Play").field(target).finish(),
            Self::TogglePlay(id) => f.debug_tuple("TogglePlay").field(id).finish(),
            Self::SeekPress { id, to } => f
                .debug_struct("SeekPress")
                .field("id", id)
                .field("to", to)
                .finish(),
            Self::SeekDrag { id, to } => f
                .debug_struct("SeekDrag")
                .field("id", id)
                .field("to", to)
                .finish(),
            Self::SeekRelease(id) => f.debug_tuple("SeekRelease").field(id).finish(),
            Self::SeekHover { id, hover } => f
                .debug_struct("SeekHover")
                .field("id", id)
                .field("hover", hover)
                .finish(),
            Self::VolumeDraft { id, volume } => f
                .debug_struct("VolumeDraft")
                .field("id", id)
                .field("volume", volume)
                .finish(),
            Self::VolumeRelease(id) => f.debug_tuple("VolumeRelease").field(id).finish(),
            Self::VolumeOpen { id, open } => f
                .debug_struct("VolumeOpen")
                .field("id", id)
                .field("open", open)
                .finish(),
            Self::ToggleMute(id) => f.debug_tuple("ToggleMute").field(id).finish(),
            Self::CycleRate(id) => f.debug_tuple("CycleRate").field(id).finish(),
            Self::ToggleFullscreen(id) => f.debug_tuple("ToggleFullscreen").field(id).finish(),
            Self::Pointer { id, inside } => f
                .debug_struct("Pointer")
                .field("id", id)
                .field("inside", inside)
                .finish(),
            Self::Moved(id) => f.debug_tuple("Moved").field(id).finish(),
            Self::OpenInBrowser(_) => f.write_str("OpenInBrowser(..)"),
            Self::Focus(id) => f.debug_tuple("Focus").field(id).finish(),
            Self::Blur(id) => f.debug_tuple("Blur").field(id).finish(),
        }
    }
}

impl Message {
    /// The player this press on it gives the keyboard to, if one: the pointer passing over
    /// a player does not (#475).
    fn focuses(&self) -> Option<PlayerId> {
        match self {
            Self::TogglePlay(id)
            | Self::SeekPress { id, .. }
            | Self::SeekDrag { id, .. }
            | Self::SeekRelease(id)
            | Self::VolumeDraft { id, .. }
            | Self::VolumeRelease(id)
            | Self::ToggleMute(id)
            | Self::CycleRate(id)
            | Self::ToggleFullscreen(id)
            | Self::Focus(id) => Some(*id),
            Self::SeekHover { .. }
            | Self::VolumeOpen { .. }
            | Self::Pointer { .. }
            | Self::Moved(_)
            | Self::Blur(_)
            | Self::Play(_)
            | Self::OpenInBrowser(_) => None,
        }
    }
}

impl Players {
    /// The view state of player `id`, at the current clock.
    #[must_use]
    pub fn local(&self, id: PlayerId) -> PlayerLocal {
        PlayerLocal {
            now: self.now,
            focused: self.focused == Some(id),
            ..self.locals.get(&id).cloned().unwrap_or_default()
        }
    }

    fn entry(&mut self, id: PlayerId) -> &mut PlayerLocal {
        let now = self.now;
        self.locals.entry(id).or_insert_with(|| PlayerLocal {
            last_activity: now,
            ..PlayerLocal::default()
        })
    }

    /// Follows the store's players: a new one starts with its controls shown (the idle
    /// clock starts now), a closed one is forgotten.
    pub fn sync(&mut self, app: &App) {
        let players = &app.chat.video.players;
        self.locals.retain(|id, _| players.contains_key(id));
        for id in players.keys() {
            self.entry(*id);
        }
        if self.focused.is_some_and(|id| !players.contains_key(&id)) {
            self.focused = None;
        }
    }

    /// Applies `message` to the view state and says what the store has to be told.
    pub fn update(&mut self, message: Message, app: &App) -> Vec<UserAction> {
        let now = self.now;
        if let Some(id) = message.focuses() {
            self.focused = Some(id);
        }
        match message {
            Message::Play(target) => vec![UserAction::PlayVideo(target)],
            Message::TogglePlay(id) => {
                self.entry(id).last_activity = now;
                toggle(app, id).into_iter().collect()
            }
            Message::SeekPress { id, to } => {
                let local = self.entry(id);
                local.seek_drag = Some(to);
                local.last_activity = now;
                vec![UserAction::SeekVideo { id, to }]
            }
            Message::SeekDrag { id, to } => {
                let local = self.entry(id);
                local.seek_drag = Some(to);
                local.last_activity = now;
                Vec::new()
            }
            Message::SeekRelease(id) => {
                let local = self.entry(id);
                local.last_activity = now;
                local
                    .seek_drag
                    .take()
                    .map(|to| UserAction::SeekVideo { id, to })
                    .into_iter()
                    .collect()
            }
            Message::SeekHover { id, hover } => {
                let local = self.entry(id);
                local.seek_hover = hover;
                local.last_activity = now;
                Vec::new()
            }
            Message::VolumeDraft { id, volume } => {
                let local = self.entry(id);
                local.volume_draft = (!volume.is_nan()).then(|| volume.clamp(0.0, 1.0));
                local.last_activity = now;
                Vec::new()
            }
            Message::VolumeRelease(id) => self
                .entry(id)
                .volume_draft
                .take()
                .map(UserAction::SetMediaVolume)
                .into_iter()
                .collect(),
            Message::VolumeOpen { id, open } => {
                self.entry(id).volume_open = open;
                Vec::new()
            }
            Message::ToggleMute(id) => {
                self.entry(id).volume_draft = None;
                vec![UserAction::ToggleMediaMute]
            }
            Message::CycleRate(id) => vec![UserAction::CycleVideoRate(id)],
            Message::ToggleFullscreen(id) => vec![UserAction::ToggleVideoFullscreen(id)],
            Message::Pointer { id, inside } => {
                let local = self.entry(id);
                local.hovered = inside;
                local.left = !inside;
                if inside {
                    local.last_activity = now;
                } else {
                    local.seek_hover = None;
                    local.volume_open = false;
                }
                Vec::new()
            }
            Message::Focus(_) => Vec::new(),
            Message::Blur(id) => {
                if self.focused == Some(id) {
                    self.focused = None;
                }
                Vec::new()
            }
            Message::Moved(id) => {
                let local = self.entry(id);
                local.hovered = true;
                local.left = false;
                local.last_activity = now;
                Vec::new()
            }
            Message::OpenInBrowser(url) => url::Url::parse(&url)
                .map(|url| vec![UserAction::OpenUrl(url)])
                .unwrap_or_default(),
        }
    }

    /// What a key does: the focused player (or the fullscreen one) takes the keys of
    /// `useMediaKeyboard.ts`. `code` is the physical key, `text` what it types.
    #[must_use]
    pub fn key(
        &self,
        app: &App,
        code: iced::keyboard::key::Code,
        text: Option<&str>,
    ) -> Option<UserAction> {
        let id = fullscreen_id(app).or(self.focused)?;
        let player = app.chat.video.players.get(&id)?;
        if player.kind != VideoKind::Video {
            return None;
        }
        let model = flaxative_core::selectors::video_player(app, &player.target)?;
        let shortcut = keyboard::shortcut(code, text)?;
        Some(keyboard::action(shortcut, &model, player.target))
    }

    /// Escape leaves fullscreen.
    #[must_use]
    pub fn escape(app: &App) -> Option<UserAction> {
        fullscreen_id(app).map(UserAction::ToggleVideoFullscreen)
    }

    /// Whether the window's clock has to run: a playing video's controls are waiting to
    /// hide.
    #[must_use]
    pub fn needs_clock(&self, app: &App) -> bool {
        self.locals.iter().any(|(id, local)| {
            app.chat
                .video
                .players
                .get(id)
                .is_some_and(|player| player.state == VideoState::Playing)
                && !local.left
                && self.now.saturating_sub(local.last_activity) <= CONTROLS_AUTOHIDE_DELAY
        })
    }

    /// The messages the message list showed last ([`Players::gifv_views`]).
    #[must_use]
    pub fn visible(&self) -> &[Snowflake] {
        &self.visible
    }

    /// What to tell the store about the GIFVs now that the thread side panel's list shows
    /// `visible` (#475): [`Players::gifv_views`] over both lists.
    pub fn panel_gifv_views(
        &mut self,
        app: &App,
        visible: &[Snowflake],
        hovered: Option<Snowflake>,
    ) -> Vec<UserAction> {
        self.panel_visible = visible.to_vec();
        let channel = std::mem::take(&mut self.visible);
        self.gifv_views(app, &channel, hovered)
    }

    /// What to tell the store about the GIFVs now that the message list shows `visible`
    /// (message ids) and the pointer is over `hovered`'s row: each GIFV that came into view
    /// or whose hover changed, and each one that left it (`GifViewportGate.ts`). The thread
    /// side panel's list counts too, while its thread is open there (#475): one visible set
    /// per list, joined.
    pub fn gifv_views(
        &mut self,
        app: &App,
        visible: &[Snowflake],
        hovered: Option<Snowflake>,
    ) -> Vec<UserAction> {
        self.visible = visible.to_vec();
        let panel = app.chat.threads.open_panel;
        let in_panel = self.panel_visible.iter().filter(|id| {
            panel.is_some_and(|thread| {
                find_message(app, **id).is_some_and(|message| message.channel_id == thread)
            })
        });
        let visible: Vec<Snowflake> = visible.iter().chain(in_panel).copied().collect();
        let mut wanted: BTreeMap<VideoTarget, (String, bool)> = BTreeMap::new();
        for id in &visible {
            let Some(message) = find_message(app, *id) else {
                continue;
            };
            for (target, url) in gifv_targets(message) {
                wanted.insert(target, (url, hovered == Some(*id)));
            }
        }
        let mut actions = Vec::new();
        for (target, (url, _)) in &self.gifvs {
            if !wanted.contains_key(target) {
                actions.push(UserAction::GifvView {
                    target: *target,
                    url: url.clone(),
                    visible: false,
                    hovered: false,
                });
            }
        }
        for (target, (url, hovered)) in &wanted {
            if self.gifvs.get(target) != Some(&(url.clone(), *hovered)) {
                actions.push(UserAction::GifvView {
                    target: *target,
                    url: url.clone(),
                    visible: true,
                    hovered: *hovered,
                });
            }
        }
        self.gifvs = wanted;
        actions
    }
}

/// A loaded message by id, in whichever channel it is.
fn find_message(app: &App, id: Snowflake) -> Option<&ProtoMessage> {
    app.messages
        .by_channel
        .values()
        .find_map(|channel| channel.items.get(&id))
        .map(|record| &record.message)
}

/// Play/pause of player `id`: pause one that plays, else play (an ended one starts over).
fn toggle(app: &App, id: PlayerId) -> Option<UserAction> {
    let player = app.chat.video.players.get(&id)?;
    Some(match player.state {
        VideoState::Loading | VideoState::Playing | VideoState::Buffering => {
            UserAction::PauseVideo(id)
        }
        VideoState::Paused | VideoState::Ended | VideoState::Failed(_) => {
            UserAction::PlayVideo(player.target)
        }
    })
}

/// The player in fullscreen, if one is.
fn fullscreen_id(app: &App) -> Option<PlayerId> {
    app.chat
        .video
        .players
        .values()
        .find(|player| player.fullscreen)
        .map(|player| player.id)
}

/// What the player in fullscreen plays, if one is: the window goes fullscreen and the player
/// fills it.
#[must_use]
pub fn fullscreen(app: &App) -> Option<VideoTarget> {
    app.chat
        .video
        .players
        .values()
        .find(|player| player.fullscreen)
        .map(|player| player.target)
}

/// `isValidMedia`: a proxy URL and both dimensions.
fn valid(media: Option<&EmbedMedia>) -> Option<&EmbedMedia> {
    media.filter(|media| {
        media
            .proxy_url
            .as_deref()
            .is_some_and(|url| !url.is_empty())
            && media.width.is_some()
            && media.height.is_some()
    })
}

/// The GIFVs of `message` and the URL each plays: its GIFV embeds (as `ChannelEmbed.tsx`
/// draws them: a video, a thumbnail and a URL) and its MP4 GIF attachments (a video flagged
/// animated). The URL is the one the message carries: the proxy's, else the original.
#[must_use]
pub fn gifv_targets(message: &ProtoMessage) -> Vec<(VideoTarget, String)> {
    let attachments = message
        .attachments
        .iter()
        .filter(|attachment| is_gif_video(attachment))
        .filter_map(|attachment| {
            let url = [&attachment.proxy_url, &attachment.url]
                .into_iter()
                .find(|url| !url.is_empty())?;
            Some((
                VideoTarget::Attachment {
                    message_id: message.id,
                    attachment_id: attachment.id,
                },
                url.clone(),
            ))
        });
    let embeds = message
        .embeds
        .iter()
        .enumerate()
        .filter(|(_, embed)| {
            embed.r#type == EmbedType::Gifv
                && valid(embed.thumbnail.as_ref()).is_some()
                && embed.url.is_some()
        })
        .filter_map(|(index, embed)| {
            let clip = valid(embed.video.as_ref())?;
            let url = clip.proxy_url.clone().filter(|url| !url.is_empty())?;
            Some((
                VideoTarget::Embed {
                    message_id: message.id,
                    embed_index: index,
                },
                url,
            ))
        });
    attachments.chain(embeds).collect()
}

/// An MP4 GIF: a video attachment flagged animated by the proxy.
#[must_use]
pub fn is_gif_video(attachment: &fluxer_proto::Attachment) -> bool {
    attachment
        .content_type
        .as_deref()
        .is_some_and(|kind| kind.to_ascii_lowercase().starts_with("video/"))
        && AttachmentFlags::from_bits_retain(attachment.flags)
            .contains(AttachmentFlags::IS_ANIMATED)
}

/// What a video tile shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileState {
    /// No player: the poster and "Play video".
    Poster,
    Player,
    /// The player failed: the poster and "Open in browser".
    Failed,
}

/// What the tile of a target with this player shows.
#[must_use]
pub fn tile_state(model: Option<&VideoPlayerModel>) -> TileState {
    match model.map(|model| model.state) {
        None => TileState::Poster,
        Some(VideoState::Failed(_)) => TileState::Failed,
        Some(_) => TileState::Player,
    }
}

/// The spinner shows while the player opens or waits for data.
#[must_use]
pub fn spinner_shown(model: &VideoPlayerModel) -> bool {
    matches!(model.state, VideoState::Loading | VideoState::Buffering)
}

/// A video attachment or embed `size` large: the poster with "Play video", the player once
/// the store has one, or the poster with "Open in browser" (`fallback`, the file's URL) when
/// it failed.
pub fn tile<'a>(
    target: VideoTarget,
    model: Option<&VideoPlayerModel>,
    bus: &FrameBus,
    poster: Option<&Handle>,
    size: Size,
    local: &PlayerLocal,
    fallback: Option<String>,
) -> Element<'a, Message> {
    match (tile_state(model), model) {
        (TileState::Player, Some(model)) => view(model, bus, poster, size, local),
        (TileState::Failed, _) => failed(poster, size, fallback),
        _ => poster_with_play(target, poster, size),
    }
}

/// The black box of the player with the poster fitted in it (or nothing yet).
fn poster_layer<'a>(poster: Option<&Handle>, size: Size, fit: ContentFit) -> Element<'a, Message> {
    let picture: Element<'a, Message> = match poster {
        Some(handle) => image(handle.clone())
            .width(size.width)
            .height(size.height)
            .content_fit(fit)
            .into(),
        None => space().width(size.width).height(size.height).into(),
    };
    container(picture)
        .width(size.width)
        .height(size.height)
        .style(|_theme: &Theme| container::Style {
            background: Some(Color::BLACK.into()),
            border: border::rounded(RADIUS),
            ..container::Style::default()
        })
        .into()
}

fn glyph<'a>(name: IconName, size: f32, color: Color) -> Element<'a, Message> {
    svg(icons::svg(name))
        .width(size)
        .height(size)
        .style(move |_theme: &Theme, _| svg::Style { color: Some(color) })
        .into()
}

/// The round dark play button of the poster and the play/pause indicator.
fn overlay_disc<'a>(icon: IconName, alpha: f32) -> Element<'a, Message> {
    container(center(glyph(icon, PLAY_OVERLAY_ICON, Color::WHITE)))
        .width(PLAY_OVERLAY)
        .height(PLAY_OVERLAY)
        .style(move |_theme: &Theme| container::Style {
            background: Some(palette::scrim(alpha).into()),
            border: border::rounded(PLAY_OVERLAY / 2.0),
            ..container::Style::default()
        })
        .into()
}

/// `.posterOverlay`: the poster dimmed by 30 % (40 % hovered), the play disc in the middle;
/// all of it is the "Play video" button.
fn poster_with_play<'a>(
    target: VideoTarget,
    poster: Option<&Handle>,
    size: Size,
) -> Element<'a, Message> {
    let overlay = button(center(overlay_disc(IconName::Play, 0.6)))
        .width(size.width)
        .height(size.height)
        .padding(0)
        .style(|_theme: &Theme, status| button::Style {
            background: Some(
                palette::scrim(match status {
                    button::Status::Hovered | button::Status::Pressed => 0.4,
                    button::Status::Active | button::Status::Disabled => 0.3,
                })
                .into(),
            ),
            border: border::rounded(RADIUS),
            ..button::Style::default()
        })
        .on_press(Message::Play(target));
    stack![poster_layer(poster, size, ContentFit::Contain), overlay]
        .width(size.width)
        .height(size.height)
        .into()
}

/// A player that failed: the poster, and "Open in browser" when there is a URL.
fn failed<'a>(
    poster: Option<&Handle>,
    size: Size,
    fallback: Option<String>,
) -> Element<'a, Message> {
    let mut layers = vec![poster_layer(poster, size, ContentFit::Contain)];
    if let Some(url) = fallback {
        let open = button(
            text(OPEN_IN_BROWSER)
                .size(14)
                .line_height(LineHeight::Absolute(Pixels(20.0)))
                .font(FONT_SANS_SEMIBOLD)
                .color(Color::WHITE),
        )
        .padding([8, 16])
        .style(|_theme: &Theme, status| button::Style {
            background: Some(
                palette::scrim(match status {
                    button::Status::Hovered | button::Status::Pressed => 0.85,
                    button::Status::Active | button::Status::Disabled => 0.6,
                })
                .into(),
            ),
            border: border::rounded(8),
            ..button::Style::default()
        })
        .on_press(Message::OpenInBrowser(url));
        layers.push(center(open).width(size.width).height(size.height).into());
    }
    stack(layers).width(size.width).height(size.height).into()
}

/// `Spinner`: a still ring, as the other spinners of this client.
fn spinner<'a>() -> Element<'a, Message> {
    container(space())
        .width(32)
        .height(32)
        .style(|theme: &Theme| container::Style {
            border: border::rounded(16)
                .width(3)
                .color(theme.colors().text_on_dark),
            ..container::Style::default()
        })
        .into()
}

/// The player of `model`, `size` large: the frames (the poster over them until it has
/// opened), the spinner while it waits, and the controls at the bottom while they show.
pub fn view<'a>(
    model: &VideoPlayerModel,
    bus: &FrameBus,
    poster: Option<&Handle>,
    size: Size,
    local: &PlayerLocal,
) -> Element<'a, Message> {
    let id = model.id;
    let frames = container(video(bus, VideoKey::Media { id: id.0 }, Fit::Contain))
        .width(size.width)
        .height(size.height)
        .style(|_theme: &Theme| container::Style {
            background: Some(Color::BLACK.into()),
            border: border::rounded(RADIUS),
            ..container::Style::default()
        });
    let mut layers: Vec<Element<'a, Message>> = vec![frames.into()];
    if model.state == VideoState::Loading {
        layers.push(poster_layer(poster, size, ContentFit::Contain));
    }
    // A click on the picture plays or pauses; a double click goes fullscreen.
    layers.push(
        mouse_area(space().width(size.width).height(size.height))
            .on_press(Message::TogglePlay(id))
            .on_double_click(Message::ToggleFullscreen(id))
            .into(),
    );
    if spinner_shown(model) {
        layers.push(
            center(spinner())
                .width(size.width)
                .height(size.height)
                .into(),
        );
    }
    if model.kind == VideoKind::Video && controls::visible(model, local) {
        layers.push(
            container(controls::view(model, local, size.width))
                .width(size.width)
                .height(size.height)
                .align_y(Alignment::End)
                .into(),
        );
        if let Some(popup) = volume::popup(model, local, size) {
            layers.push(popup);
        }
    }
    // The pointer over any part of the player (the controls included) keeps it hovered; a
    // press on it gives it the keyboard, one elsewhere takes it away (#475).
    focus::focus_area(
        mouse_area(stack(layers).width(size.width).height(size.height))
            .on_enter(Message::Pointer { id, inside: true })
            .on_move(move |_| Message::Moved(id))
            .on_exit(Message::Pointer { id, inside: false })
            .into(),
        local.focused,
        Message::Focus(id),
        Message::Blur(id),
    )
}

/// A GIFV `size` large: its poster with the GIF indicator until its player (`playing`, from
/// `gifv_playing`) shows frames, then the frames. A click is the caller's (the lightbox).
pub fn gifv<'a>(
    playing: Option<PlayerId>,
    bus: &FrameBus,
    poster: Option<&Handle>,
    size: Size,
    radius: f32,
) -> Element<'a, Message> {
    let surface: Element<'a, Message> = match playing {
        Some(id) => container(video(bus, VideoKey::Media { id: id.0 }, Fit::Cover))
            .width(size.width)
            .height(size.height)
            .into(),
        None => match poster {
            Some(handle) => image(handle.clone())
                .width(size.width)
                .height(size.height)
                .content_fit(ContentFit::Cover)
                .border_radius(crate::theme::view_corner(radius))
                .into(),
            None => container(space())
                .width(size.width)
                .height(size.height)
                .style(move |theme: &Theme| container::Style {
                    background: Some(theme.colors().background_secondary.into()),
                    border: border::rounded(radius),
                    ..container::Style::default()
                })
                .into(),
        },
    };
    // `.indicator`: 0.5 rem from the top left, `rgba(0, 0, 0, 0.8)`, 0.875 rem semibold.
    let indicator = container(
        text(GIF)
            .size(14)
            .line_height(LineHeight::Absolute(Pixels(14.0)))
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_on_dark),
            }),
    )
    .padding(4)
    .style(|_theme: &Theme| container::Style {
        background: Some(palette::scrim(0.8).into()),
        border: border::rounded(4),
        ..container::Style::default()
    });
    stack![
        surface,
        container(indicator)
            .width(size.width)
            .height(size.height)
            .padding(Padding::new(8.0))
    ]
    .width(size.width)
    .height(size.height)
    .into()
}

/// What the players need from the window to draw a message's videos.
#[derive(Clone, Copy)]
pub struct Videos<'c> {
    pub app: &'c App,
    pub frames: &'c FrameBus,
    pub players: &'c Players,
    /// The message drawn.
    pub message_id: Snowflake,
}

impl fmt::Debug for Videos<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Videos")
            .field("message_id", &self.message_id)
            .finish_non_exhaustive()
    }
}

/// A video or GIFV of a message, ready to draw: owned, so that a view built later (a
/// `responsive` mosaic) can draw it.
#[derive(Clone)]
pub struct Inline {
    pub target: VideoTarget,
    pub kind: InlineKind,
    bus: FrameBus,
}

/// What an [`Inline`] is.
#[derive(Clone, Debug, PartialEq)]
pub enum InlineKind {
    /// A video: its player, if the store has one, and the player's view state.
    Video {
        model: Option<VideoPlayerModel>,
        local: PlayerLocal,
    },
    /// A GIFV: its player once it shows frames.
    Gifv { playing: Option<PlayerId> },
}

impl fmt::Debug for Inline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Inline")
            .field("target", &self.target)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl Videos<'_> {
    /// The video (or, with `gifv`, the GIFV) `target` as it is now.
    #[must_use]
    pub fn inline(&self, target: VideoTarget, gifv: bool) -> Inline {
        let kind = if gifv {
            InlineKind::Gifv {
                playing: flaxative_core::selectors::gifv_playing(self.app, &target),
            }
        } else {
            let model = flaxative_core::selectors::video_player(self.app, &target)
                .filter(|model| model.kind == VideoKind::Video);
            let local = model
                .as_ref()
                .map(|model| self.players.local(model.id))
                .unwrap_or_default();
            InlineKind::Video { model, local }
        };
        Inline {
            target,
            kind,
            bus: self.frames.clone(),
        }
    }
}

/// Draws `inline` `size` large over `poster`; `fallback` is the URL "Open in browser" opens
/// when a video cannot be played.
pub fn inline_view<'a>(
    inline: &Inline,
    poster: Option<&Handle>,
    size: Size,
    fallback: Option<String>,
) -> Element<'a, Message> {
    match &inline.kind {
        InlineKind::Video { model, local } => tile(
            inline.target,
            model.as_ref(),
            &inline.bus,
            poster,
            size,
            local,
            fallback,
        ),
        InlineKind::Gifv { playing } => gifv(*playing, &inline.bus, poster, size, RADIUS),
    }
}

/// A layout length as `f32`.
#[must_use]
pub fn length(value: u32) -> f32 {
    f32::from(u16::try_from(value).unwrap_or(u16::MAX))
}

/// The player filling the window, over everything: the fullscreen layer.
pub fn fullscreen_layer<'a>(
    app: &App,
    bus: &FrameBus,
    players: &Players,
    window: Size,
) -> Option<Element<'a, Message>> {
    let target = fullscreen(app)?;
    let model = flaxative_core::selectors::video_player(app, &target)?;
    let local = players.local(model.id);
    Some(
        container(view(&model, bus, None, window, &local))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_theme: &Theme| container::Style {
                background: Some(Color::BLACK.into()),
                ..container::Style::default()
            })
            .into(),
    )
}

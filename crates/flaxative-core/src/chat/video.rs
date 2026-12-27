//! Video players (Text chat spec §19; Text chat 66): which players exist, what they play,
//! the GIFV rules, the lightbox hand-off, the hidden-window hold and the saved media
//! volume. The store never sees a frame, a sample or a byte: it opens players with
//! [`MediaCommand`]s ([`Effect::Media`]) and follows them through [`MediaEvent`]s
//! ([`CoreEvent::Media`]).
//!
//! The rules are those of the fork's `useMediaPlayer.ts`, `useHiddenPlaybackGuard.ts`,
//! `EmbedGifv.tsx`, `GifViewportGate.ts`, `useShouldAnimate.ts`,
//! `useAnimatedMediaPlayback.ts`, `MediaViewerModal.tsx`, `useMediaVolume.ts` and
//! `MediaConstants.ts`:
//!
//! - A video plays only when the user plays it (`UserAction::PlayVideo`); several may play at
//!   once, and playing one stops nothing else (attachment audio included: the original's
//!   players do not pause each other). The URL is the one the message carries: an
//!   attachment's `proxy_url` (else its `url`), an embed's `video.proxy_url` (else
//!   `video.url`).
//! - At most [`MAX_VIDEO_PLAYERS`] videos are open, the lightbox's included: opening another
//!   closes the least recently used paused or ended one, else the least recently used playing
//!   one.
//! - A GIFV plays muted, looping and without controls while it is in view
//!   (`UserAction::GifvView`), "Automatically play GIFs" holds under the reduced-motion rule
//!   ([`GifvPolicy`], `settings_pages::motion`, #1228) or it is hovered, the window is
//!   focused (or "Stay fully interactive when unfocused" is on) and shown, and no lightbox is
//!   open (`EmbedGifv.tsx:660-695`, `useShouldAnimate.ts`); the first [`MAX_GIFV_PLAYERS`]
//!   in view in message order get a player, which closes when the GIFV leaves the view.
//!   GIFVs count separately from videos.
//! - The lightbox opens a [`VideoTarget::Lightbox`] player on a video, playing from where the
//!   inline player of the same attachment was (which pauses), and closes it with itself. On
//!   an embed's GIFV it opens a [`VideoTarget::EmbedLightbox`] one: muted and looping, as
//!   inline (`EmbedGifv.tsx` opens the viewer with `animated: true`, #475).
//! - A hidden window (`UserAction::WindowVisible(false)`) holds every playing video and
//!   resumes them when it is shown again: the original holds them unless they are in
//!   picture-in-picture, which this client does not have.
//! - A channel no longer shown (selected, in the thread panel or under the lightbox) closes
//!   its players; so does deleting their message.
//! - Volume and mute are one pair for every player ([`MediaVolume`]), saved in
//!   [`LocalSettings::media`](crate::LocalSettings::media) [`VOLUME_SAVE_DELAY`] after the
//!   last change (a held key or a dragged slider writes the file once; #427) and applied to
//!   every open video (never to a GIFV) with [`MediaCommand::SetGain`] at once.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::Duration;

use fluxer_proto::{Attachment, EmbedType, GatewayEvent, Message, Snowflake};

use super::known::{self, Listed};
use super::media::{LightboxSource, MediaPlayback, embed_items, is_video, is_visual};
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::effect::Effect;
use crate::event::{CoreEvent, UserAction};
use crate::ids::TimerId;
use crate::machine::MachineUi;
use crate::messages::Messages;
use crate::ui::UiState;

/// The media volume is written this long after its last change (#427), as the window state
/// is (`shell::window::SAVE_DEBOUNCE`).
pub const VOLUME_SAVE_DELAY: Duration = Duration::from_millis(500);

/// Videos open at once, the lightbox's included.
pub const MAX_VIDEO_PLAYERS: usize = 4;
/// What decides whether a GIFV in view plays by itself (#1228): the same rule as every
/// animated image (`settings_pages::motion`, `getAnimatedMediaPlaybackAllowed`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GifvPolicy {
    /// "Automatically play GIFs" under the reduced-motion table
    /// ([`Motion::gif_auto_play`](crate::settings::accessibility::Motion::gif_auto_play)):
    /// otherwise a GIFV plays while hovered only.
    pub auto_play: bool,
    /// "Stay fully interactive when unfocused": GIFVs go on behind another window.
    pub unfocused: bool,
}

/// GIFVs playing at once. With [`MAX_VIDEO_PLAYERS`], the playback runtime's limit but for the
/// one it keeps for the video behind the client.
pub const MAX_GIFV_PLAYERS: usize = 4;
/// The playback rates the rate button cycles through (`VIDEO_PLAYBACK_RATES`).
pub const VIDEO_PLAYBACK_RATES: [f32; 4] = [1.0, 1.5, 2.0, 0.75];
/// `VOLUME_CURVE_EXPONENT` of `useMediaVolume.ts`.
const VOLUME_CURVE_EXPONENT: f32 = 2.8;

/// A player, as the store and the playback runtime name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlayerId(pub u64);

/// What a player plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VideoTarget {
    /// A video attachment, inline.
    Attachment {
        message_id: Snowflake,
        attachment_id: Snowflake,
    },
    /// The `embed_index`th embed of a message: a video or a GIFV.
    Embed {
        message_id: Snowflake,
        embed_index: usize,
    },
    /// The lightbox on the `index`th media item of a message.
    Lightbox { message_id: Snowflake, index: usize },
    /// The lightbox on the `index`th item of the `embed_index`th embed of a message: a GIFV
    /// ([`embed_items`](super::media::embed_items), #475).
    EmbedLightbox {
        message_id: Snowflake,
        embed_index: usize,
        index: usize,
    },
}

impl VideoTarget {
    /// The message the target belongs to.
    #[must_use]
    pub fn message_id(&self) -> Snowflake {
        match self {
            Self::Attachment { message_id, .. }
            | Self::Embed { message_id, .. }
            | Self::Lightbox { message_id, .. }
            | Self::EmbedLightbox { message_id, .. } => *message_id,
        }
    }

    /// Message order: by message, then by place in it.
    fn order(&self) -> (Snowflake, u8, u64) {
        match self {
            Self::Attachment {
                message_id,
                attachment_id,
            } => (*message_id, 0, attachment_id.0),
            Self::Embed {
                message_id,
                embed_index,
            } => (*message_id, 1, *embed_index as u64),
            Self::Lightbox { message_id, index } => (*message_id, 2, *index as u64),
            Self::EmbedLightbox {
                message_id,
                embed_index,
                index,
            } => (
                *message_id,
                3,
                ((*embed_index as u64) << 32) | (*index as u64 & 0xffff_ffff),
            ),
        }
    }
}

/// A video with controls, or a GIFV (muted, looping, no controls).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoKind {
    Video,
    Gifv,
}

/// Where a player is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoState {
    /// Opened, not yet reported open.
    Loading,
    Playing,
    Paused,
    /// Playing, waiting for data.
    Buffering,
    /// At its end; playing again starts over.
    Ended,
    /// It cannot play: the poster stays, with "Open in browser".
    Failed(VideoError),
}

impl VideoState {
    /// Playing, or about to.
    fn is_playing(self) -> bool {
        matches!(self, Self::Loading | Self::Playing | Self::Buffering)
    }
}

/// Why a player failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VideoError {
    /// A codec or container this client does not decode.
    Unsupported,
    /// The file could not be fetched.
    Network,
    /// The file is broken.
    Decode,
}

/// One open player.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoPlayer {
    pub id: PlayerId,
    pub target: VideoTarget,
    pub kind: VideoKind,
    /// The URL it plays, as the message carries it.
    pub url: String,
    pub state: VideoState,
    pub position: Duration,
    /// Known once the player is open, if the file says.
    pub duration: Option<Duration>,
    /// Width and height, once open.
    pub size: Option<(u32, u32)>,
    pub has_audio: bool,
    pub looping: bool,
    /// One of [`VIDEO_PLAYBACK_RATES`].
    pub rate: f32,
    pub fullscreen: bool,
    /// When the user last did something with it (store time, in actions).
    pub last_used: u64,
}

/// A GIFV the message list shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GifvView {
    pub url: String,
    pub hovered: bool,
}

/// The one volume and mute of every player (`fluxer:media_player:volume` / `muted`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaVolume {
    /// The slider's value, 0 to 1 (default 1).
    pub volume: f32,
    pub muted: bool,
}

// The volume is never NaN: everything that sets it goes through `normalized`.
impl Eq for MediaVolume {}

impl Default for MediaVolume {
    fn default() -> Self {
        Self {
            volume: 1.0,
            muted: false,
        }
    }
}

impl MediaVolume {
    /// The gain a player applies: `mediaGainFromVolumeSetting` of `useMediaVolume.ts`
    /// (`volume^2.8`), 0 when muted.
    #[must_use]
    pub fn media_gain(&self) -> f32 {
        if self.muted || self.volume.is_nan() || self.volume <= 0.0 {
            return 0.0;
        }
        if self.volume >= 1.0 {
            return 1.0;
        }
        self.volume.powf(VOLUME_CURVE_EXPONENT)
    }

    /// Within 0–1; NaN reads as the default.
    #[must_use]
    pub fn normalized(self) -> Self {
        let volume = if self.volume.is_nan() {
            1.0
        } else {
            self.volume.clamp(0.0, 1.0)
        };
        Self {
            volume,
            muted: self.muted,
        }
    }
}

/// An instruction for the playback runtime, carried by [`Effect::Media`].
#[derive(Clone, PartialEq)]
pub enum MediaCommand {
    /// Open a player on `url` and start it at `start` (when `autoplay`).
    Open {
        id: PlayerId,
        url: String,
        kind: VideoKind,
        autoplay: bool,
        looping: bool,
        start: Duration,
        gain: f32,
    },
    Play(PlayerId),
    Pause(PlayerId),
    Seek {
        id: PlayerId,
        to: Duration,
    },
    SetGain {
        id: PlayerId,
        gain: f32,
    },
    SetRate {
        id: PlayerId,
        rate: f32,
    },
    Close(PlayerId),
}

/// Leaves the URL out: an attachment's is signed.
impl fmt::Debug for MediaCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open {
                id,
                kind,
                autoplay,
                looping,
                start,
                gain,
                ..
            } => f
                .debug_struct("Open")
                .field("id", id)
                .field("url", &"[redacted]")
                .field("kind", kind)
                .field("autoplay", autoplay)
                .field("looping", looping)
                .field("start", start)
                .field("gain", gain)
                .finish(),
            Self::Play(id) => f.debug_tuple("Play").field(id).finish(),
            Self::Pause(id) => f.debug_tuple("Pause").field(id).finish(),
            Self::Seek { id, to } => f
                .debug_struct("Seek")
                .field("id", id)
                .field("to", to)
                .finish(),
            Self::SetGain { id, gain } => f
                .debug_struct("SetGain")
                .field("id", id)
                .field("gain", gain)
                .finish(),
            Self::SetRate { id, rate } => f
                .debug_struct("SetRate")
                .field("id", id)
                .field("rate", rate)
                .finish(),
            Self::Close(id) => f.debug_tuple("Close").field(id).finish(),
        }
    }
}

/// What the playback runtime reports, carried by [`CoreEvent::Media`]. Events for players
/// the store does not know (closed since) are ignored.
#[derive(Clone, Debug, PartialEq)]
pub enum MediaEvent {
    Opened {
        id: PlayerId,
        duration: Option<Duration>,
        width: u32,
        height: u32,
        has_audio: bool,
    },
    Position {
        id: PlayerId,
        position: Duration,
    },
    Buffering {
        id: PlayerId,
        buffering: bool,
    },
    Ended(PlayerId),
    Failed {
        id: PlayerId,
        error: VideoError,
    },
}

/// Every player, the GIFVs in view and the media volume (`app.chat.video`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VideoPlayers {
    pub players: BTreeMap<PlayerId, VideoPlayer>,
    /// The GIFVs the message list reports in view.
    pub gifv_visible: BTreeMap<VideoTarget, GifvView>,
    pub volume: MediaVolume,
    /// The window is hidden: the videos that were playing are held.
    pub held: bool,
    /// The channel each player belongs to.
    channels: BTreeMap<PlayerId, Snowflake>,
    /// The videos the hidden window paused, resumed when it is shown.
    held_ids: BTreeSet<PlayerId>,
    /// The volume unmuting at 0 goes back to (the original's `previousVolumeRef`): the last
    /// audible volume set or loaded; `None` (nothing audible yet) is 1.
    restore: Option<f32>,
    /// The last player id handed out.
    next_id: u64,
    /// Counts the user's actions on players, for [`VideoPlayer::last_used`].
    clock: u64,
    /// The audio attachment players open (`chat::media`, 0 or 1), which count against
    /// [`MAX_VIDEO_PLAYERS`].
    audio_players: usize,
    /// Fires [`VOLUME_SAVE_DELAY`] after the last volume or mute change.
    volume_save: Option<TimerId>,
    /// The volume save's delay is over: the store writes it ([`Self::take_due_volume`]).
    volume_due: bool,
}

/// What the inline or lightbox player shows.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoPlayerModel {
    pub id: PlayerId,
    pub kind: VideoKind,
    pub state: VideoState,
    pub position: Duration,
    pub duration: Option<Duration>,
    pub has_audio: bool,
    pub volume: f32,
    pub muted: bool,
    pub rate: f32,
    pub fullscreen: bool,
    /// "1:05 / 3:20" ([`format_media_time`]).
    pub time_text: String,
}

/// The player of `target`, if one is open.
#[must_use]
pub fn video_player(app: &App, target: &VideoTarget) -> Option<VideoPlayerModel> {
    let video = &app.chat.video;
    let player = video.find(target)?;
    Some(VideoPlayerModel {
        id: player.id,
        kind: player.kind,
        state: player.state,
        position: player.position,
        duration: player.duration,
        has_audio: player.has_audio,
        volume: video.volume.volume,
        muted: video.volume.muted,
        rate: player.rate,
        fullscreen: player.fullscreen,
        time_text: format_media_time(player.position, player.duration),
    })
}

/// The GIFV player of `target` once it shows frames (open, not failed); the UI shows the
/// poster until then.
#[must_use]
pub fn gifv_playing(app: &App, target: &VideoTarget) -> Option<PlayerId> {
    app.chat
        .video
        .find(target)
        .filter(|player| {
            player.kind == VideoKind::Gifv
                && matches!(
                    player.state,
                    VideoState::Playing | VideoState::Buffering | VideoState::Paused
                )
        })
        .map(|player| player.id)
}

/// The time display of `MediaTimeDisplay.tsx`: "position / duration", each `m:ss`, or
/// `h:mm:ss` from an hour; an unknown duration is `0:00`.
#[must_use]
pub fn format_media_time(position: Duration, duration: Option<Duration>) -> String {
    format!(
        "{} / {}",
        format_seconds(position.as_secs()),
        format_seconds(duration.map_or(0, |duration| duration.as_secs()))
    )
}

/// `formatDuration` of `@fluxer/date_utils`.
fn format_seconds(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// A loaded message by id, in whichever channel it is.
fn find_message(messages: &Messages, message_id: Snowflake) -> Option<&Message> {
    messages
        .by_channel
        .values()
        .find_map(|channel| channel.items.get(&message_id))
        .map(|record| &record.message)
}

/// The URL an attachment plays: its `proxy_url`, else its `url`.
fn attachment_url(attachment: &Attachment) -> Option<String> {
    [&attachment.proxy_url, &attachment.url]
        .into_iter()
        .find(|url| !url.is_empty())
        .cloned()
}

/// The `index`th media item of `message` (its image and video attachments, in order), when
/// it is a video.
fn lightbox_video(message: &Message, index: usize) -> Option<&Attachment> {
    message
        .attachments
        .iter()
        .filter(|attachment| is_visual(attachment))
        .nth(index)
        .filter(|attachment| is_video(attachment))
}

/// The clip URL of the `index`th lightbox item of `message`'s `embed_index`th embed, when it
/// is a GIFV.
fn lightbox_gifv(message: &Message, embed_index: usize, index: usize) -> Option<String> {
    let clip = embed_items(&message.embeds, embed_index).get(index)?.clip?;
    clip.proxy_url
        .iter()
        .chain(std::iter::once(&clip.url))
        .find(|url| !url.is_empty())
        .cloned()
}

/// What a target plays: its URL and kind, and the channel of its message.
fn resolve(messages: &Messages, target: &VideoTarget) -> Option<(String, VideoKind, Snowflake)> {
    let message = find_message(messages, target.message_id())?;
    let (url, kind) = match target {
        VideoTarget::Attachment { attachment_id, .. } => {
            let attachment = message
                .attachments
                .iter()
                .find(|attachment| attachment.id == *attachment_id)
                .filter(|attachment| is_video(attachment))?;
            (attachment_url(attachment)?, VideoKind::Video)
        }
        VideoTarget::Embed { embed_index, .. } => {
            let embed = message.embeds.get(*embed_index)?;
            let kind = match embed.r#type {
                EmbedType::Video => VideoKind::Video,
                EmbedType::Gifv => VideoKind::Gifv,
                _ => return None,
            };
            let video = embed.video.as_ref()?;
            let url = video
                .proxy_url
                .iter()
                .chain(std::iter::once(&video.url))
                .find(|url| !url.is_empty())?
                .clone();
            (url, kind)
        }
        VideoTarget::Lightbox { index, .. } => (
            attachment_url(lightbox_video(message, *index)?)?,
            VideoKind::Video,
        ),
        VideoTarget::EmbedLightbox {
            embed_index, index, ..
        } => (
            lightbox_gifv(message, *embed_index, *index)?,
            VideoKind::Gifv,
        ),
    };
    Some((url, kind, message.channel_id))
}

/// A player to open.
struct Opening {
    target: VideoTarget,
    kind: VideoKind,
    url: String,
    channel: Snowflake,
    start: Duration,
}

impl VideoPlayers {
    /// The player of `target`, if one is open.
    #[must_use]
    pub fn find(&self, target: &VideoTarget) -> Option<&VideoPlayer> {
        self.players
            .values()
            .find(|player| player.target == *target)
    }

    fn find_id(&self, target: &VideoTarget) -> Option<PlayerId> {
        self.find(target).map(|player| player.id)
    }

    fn tick(&mut self) -> u64 {
        self.clock = self.clock.wrapping_add(1);
        self.clock
    }

    /// Takes the saved volume in (startup).
    pub(crate) fn load_volume(&mut self, volume: MediaVolume) {
        self.volume = volume.normalized();
        // `previousVolumeRef` starts at the loaded volume when it is audible.
        self.restore = (self.volume.volume > 0.0).then_some(self.volume.volume);
    }

    /// The volume to write, once [`VOLUME_SAVE_DELAY`] has passed since its last change.
    pub(crate) fn take_due_volume(&mut self) -> Option<MediaVolume> {
        std::mem::take(&mut self.volume_due).then_some(self.volume)
    }

    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::Timer(id) if self.volume_save == Some(*id) => {
                self.volume_save = None;
                self.volume_due = true;
            }
            CoreEvent::User(action) => self.on_action(action, ctx.messages, effects),
            CoreEvent::Media(event) => self.on_media(event),
            CoreEvent::Gateway(GatewayEvent::MessageDelete { id, .. }) => {
                self.forget_messages(&[*id], effects);
            }
            CoreEvent::Gateway(GatewayEvent::MessageDeleteBulk { ids, .. }) => {
                self.forget_messages(ids, effects);
            }
            CoreEvent::Gateway(GatewayEvent::ChannelDelete(channel)) => {
                let gone: Vec<PlayerId> = self
                    .channels
                    .iter()
                    .filter(|(_, channel_id)| **channel_id == channel.id)
                    .map(|(id, _)| *id)
                    .collect();
                for id in gone {
                    self.close(id, effects);
                }
            }
            _ => {}
        }
    }

    fn on_action(&mut self, action: &UserAction, messages: &Messages, effects: &mut Effects<'_>) {
        match action {
            UserAction::PlayVideo(target) => self.play(*target, messages, effects),
            UserAction::PauseVideo(id) => {
                let now = self.tick();
                if let Some(player) = self.players.get_mut(id)
                    && player.state.is_playing()
                {
                    player.state = VideoState::Paused;
                    player.last_used = now;
                    self.held_ids.remove(id);
                    effects.push(Effect::Media(MediaCommand::Pause(*id)));
                }
            }
            UserAction::SeekVideo { id, to } => self.seek(*id, |_, _| Some(*to), effects),
            UserAction::SeekVideoBy { id, delta } => self.seek(
                *id,
                |position, _| {
                    let millis = i128::try_from(position.as_millis()).unwrap_or(i128::MAX)
                        + i128::from(*delta);
                    let millis = u64::try_from(millis.max(0)).unwrap_or(u64::MAX);
                    Some(Duration::from_millis(millis))
                },
                effects,
            ),
            UserAction::SeekVideoPercent { id, percent } => self.seek(
                *id,
                |_, duration| {
                    let duration = duration?;
                    let millis = duration.as_millis() * u128::from((*percent).min(100)) / 100;
                    Some(Duration::from_millis(
                        u64::try_from(millis).unwrap_or(u64::MAX),
                    ))
                },
                effects,
            ),
            UserAction::SetMediaVolume(volume) => {
                if volume.is_nan() {
                    return;
                }
                let volume = volume.clamp(0.0, 1.0);
                if volume > 0.0 {
                    self.restore = Some(volume);
                }
                self.volume = MediaVolume {
                    volume,
                    muted: volume <= 0.0,
                };
                self.apply_gain(effects);
                self.volume_save = Some(effects.schedule(VOLUME_SAVE_DELAY));
            }
            UserAction::ToggleMediaMute => {
                if self.volume.muted {
                    if self.volume.volume <= 0.0 {
                        self.volume.volume = self.restore_volume();
                    }
                    self.volume.muted = false;
                } else {
                    self.volume.muted = true;
                }
                self.apply_gain(effects);
                self.volume_save = Some(effects.schedule(VOLUME_SAVE_DELAY));
            }
            UserAction::CycleVideoRate(id) => {
                let now = self.tick();
                if let Some(player) = self.players.get_mut(id)
                    && player.kind == VideoKind::Video
                {
                    let next = VIDEO_PLAYBACK_RATES
                        .iter()
                        .position(|rate| (rate - player.rate).abs() < 1e-3)
                        .map_or(VIDEO_PLAYBACK_RATES[0], |index| {
                            VIDEO_PLAYBACK_RATES[(index + 1) % VIDEO_PLAYBACK_RATES.len()]
                        });
                    player.rate = next;
                    player.last_used = now;
                    effects.push(Effect::Media(MediaCommand::SetRate {
                        id: *id,
                        rate: next,
                    }));
                }
            }
            UserAction::ToggleVideoFullscreen(id) => {
                let Some(on) = self
                    .players
                    .get(id)
                    .filter(|player| player.kind == VideoKind::Video)
                    .map(|player| !player.fullscreen)
                else {
                    return;
                };
                for player in self.players.values_mut() {
                    player.fullscreen = on && player.id == *id;
                }
            }
            UserAction::CloseVideo(id) => self.close(*id, effects),
            UserAction::GifvView {
                target,
                url,
                visible,
                hovered,
            } => {
                if *visible && !url.is_empty() {
                    self.gifv_visible.insert(
                        *target,
                        GifvView {
                            url: url.clone(),
                            hovered: *hovered,
                        },
                    );
                } else {
                    self.gifv_visible.remove(target);
                }
            }
            UserAction::WindowVisible(visible) => self.set_visible(*visible, effects),
            _ => {}
        }
    }

    fn restore_volume(&self) -> f32 {
        self.restore.unwrap_or(1.0)
    }

    /// Opens or resumes `target`; an ended video starts over.
    fn play(&mut self, target: VideoTarget, messages: &Messages, effects: &mut Effects<'_>) {
        let now = self.tick();
        if let Some(id) = self.find_id(&target) {
            let Some(player) = self.players.get_mut(&id) else {
                return;
            };
            if player.kind != VideoKind::Video {
                return;
            }
            player.last_used = now;
            match player.state {
                VideoState::Paused => {
                    player.state = VideoState::Playing;
                    effects.push(Effect::Media(MediaCommand::Play(id)));
                }
                VideoState::Ended => {
                    player.state = VideoState::Playing;
                    player.position = Duration::ZERO;
                    effects.push(Effect::Media(MediaCommand::Seek {
                        id,
                        to: Duration::ZERO,
                    }));
                    effects.push(Effect::Media(MediaCommand::Play(id)));
                }
                // Playing already, or failed: the poster offers "Open in browser".
                _ => {}
            }
            return;
        }
        let Some((url, kind, channel)) = resolve(messages, &target) else {
            tracing::debug!("not playing a target that is not a loaded video");
            return;
        };
        if kind != VideoKind::Video {
            tracing::debug!("a GIFV plays through its view, not on request");
            return;
        }
        self.open(
            Opening {
                target,
                kind,
                url,
                channel,
                start: Duration::ZERO,
            },
            effects,
        );
    }

    /// Opens a player, making room for a video first.
    fn open(&mut self, opening: Opening, effects: &mut Effects<'_>) -> PlayerId {
        if opening.kind == VideoKind::Video {
            self.make_room(effects);
        }
        self.next_id = self.next_id.wrapping_add(1);
        let id = PlayerId(self.next_id);
        let gifv = opening.kind == VideoKind::Gifv;
        let gain = if gifv { 0.0 } else { self.volume.media_gain() };
        effects.push(Effect::Media(MediaCommand::Open {
            id,
            url: opening.url.clone(),
            kind: opening.kind,
            autoplay: true,
            looping: gifv,
            start: opening.start,
            gain,
        }));
        let last_used = self.tick();
        self.players.insert(
            id,
            VideoPlayer {
                id,
                target: opening.target,
                kind: opening.kind,
                url: opening.url,
                state: VideoState::Loading,
                position: opening.start,
                duration: None,
                size: None,
                has_audio: false,
                looping: gifv,
                rate: VIDEO_PLAYBACK_RATES[0],
                fullscreen: false,
                last_used,
            },
        );
        self.channels.insert(id, opening.channel);
        id
    }

    /// Closes a video when [`MAX_VIDEO_PLAYERS`] are open, the audio attachment's player
    /// counted: the least recently used one that is not playing, else the least recently used
    /// one.
    fn make_room(&mut self, effects: &mut Effects<'_>) {
        let videos = || {
            self.players
                .values()
                .filter(|player| player.kind == VideoKind::Video)
        };
        if videos().count() + self.audio_players < MAX_VIDEO_PLAYERS {
            return;
        }
        let victim = videos()
            .filter(|player| !player.state.is_playing())
            .min_by_key(|player| player.last_used)
            .or_else(|| videos().min_by_key(|player| player.last_used))
            .map(|player| player.id);
        if let Some(id) = victim {
            self.close(id, effects);
        }
    }

    /// An audio attachment's player is about to open (the one before it closed): a video
    /// closes if there is no room for it.
    pub(crate) fn reserve_audio(&mut self, effects: &mut Effects<'_>) {
        self.audio_players = 0;
        self.make_room(effects);
        self.audio_players = 1;
    }

    /// How many audio attachment players are open, after each event.
    pub(crate) fn set_audio_players(&mut self, count: usize) {
        self.audio_players = count;
    }

    fn close(&mut self, id: PlayerId, effects: &mut Effects<'_>) {
        if self.players.remove(&id).is_some() {
            effects.push(Effect::Media(MediaCommand::Close(id)));
        }
        self.channels.remove(&id);
        self.held_ids.remove(&id);
    }

    /// Closes every player (logging out).
    pub(crate) fn close_all(&mut self, effects: &mut Effects<'_>) {
        let ids: Vec<PlayerId> = self.players.keys().copied().collect();
        for id in ids {
            self.close(id, effects);
        }
        self.gifv_visible.clear();
    }

    fn seek(
        &mut self,
        id: PlayerId,
        to: impl FnOnce(Duration, Option<Duration>) -> Option<Duration>,
        effects: &mut Effects<'_>,
    ) {
        let now = self.tick();
        let Some(player) = self
            .players
            .get_mut(&id)
            .filter(|player| player.kind == VideoKind::Video)
        else {
            return;
        };
        let Some(mut to) = to(player.position, player.duration) else {
            return;
        };
        if let Some(duration) = player.duration {
            to = to.min(duration);
        }
        player.position = to;
        player.last_used = now;
        if player.state == VideoState::Ended {
            player.state = VideoState::Paused;
        }
        effects.push(Effect::Media(MediaCommand::Seek { id, to }));
    }

    /// The volume changed: every open video gets the new gain.
    fn apply_gain(&self, effects: &mut Effects<'_>) {
        let gain = self.volume.media_gain();
        for player in self.players.values() {
            if player.kind == VideoKind::Video {
                effects.push(Effect::Media(MediaCommand::SetGain {
                    id: player.id,
                    gain,
                }));
            }
        }
    }

    /// The hidden window holds what plays; shown again, it resumes what it held.
    fn set_visible(&mut self, visible: bool, effects: &mut Effects<'_>) {
        if visible == !self.held {
            return;
        }
        self.held = !visible;
        if self.held {
            for player in self.players.values_mut() {
                if player.kind == VideoKind::Video && player.state.is_playing() {
                    player.state = VideoState::Paused;
                    self.held_ids.insert(player.id);
                    effects.push(Effect::Media(MediaCommand::Pause(player.id)));
                }
            }
        } else {
            for id in std::mem::take(&mut self.held_ids) {
                if let Some(player) = self.players.get_mut(&id)
                    && player.state == VideoState::Paused
                {
                    player.state = VideoState::Playing;
                    effects.push(Effect::Media(MediaCommand::Play(id)));
                }
            }
        }
    }

    fn on_media(&mut self, event: &MediaEvent) {
        match event {
            MediaEvent::Opened {
                id,
                duration,
                width,
                height,
                has_audio,
            } => {
                if let Some(player) = self.players.get_mut(id) {
                    player.duration = *duration;
                    player.size = Some((*width, *height));
                    player.has_audio = *has_audio;
                    if player.state == VideoState::Loading {
                        player.state = VideoState::Playing;
                    }
                }
            }
            MediaEvent::Position { id, position } => {
                if let Some(player) = self.players.get_mut(id) {
                    player.position = *position;
                }
            }
            MediaEvent::Buffering { id, buffering } => {
                if let Some(player) = self.players.get_mut(id) {
                    player.state = match (player.state, buffering) {
                        (VideoState::Playing, true) => VideoState::Buffering,
                        (VideoState::Buffering, false) => VideoState::Playing,
                        (state, _) => state,
                    };
                }
            }
            MediaEvent::Ended(id) => {
                if let Some(player) = self.players.get_mut(id)
                    && !player.looping
                {
                    player.state = VideoState::Ended;
                    if let Some(duration) = player.duration {
                        player.position = duration;
                    }
                }
            }
            MediaEvent::Failed { id, error } => {
                if let Some(player) = self.players.get_mut(id) {
                    player.state = VideoState::Failed(*error);
                }
            }
        }
    }

    /// Deleted messages take their players and GIFVs with them.
    fn forget_messages(&mut self, ids: &[Snowflake], effects: &mut Effects<'_>) {
        let gone: Vec<PlayerId> = self
            .players
            .values()
            .filter(|player| ids.contains(&player.target.message_id()))
            .map(|player| player.id)
            .collect();
        for id in gone {
            self.close(id, effects);
        }
        self.gifv_visible
            .retain(|target, _| !ids.contains(&target.message_id()));
    }

    /// Follows what the window shows, after every event once the selection, the window
    /// focus, the thread panel and the lightbox have taken it in: players of a channel no
    /// longer shown close, the lightbox's player opens and closes with it, and the GIFVs play
    /// by their rules. The shown channels are the selected one, the thread in the side panel
    /// and the lightbox's (which can be any loaded channel).
    pub(crate) fn follow_view(
        &mut self,
        (ui, machine_ui): (&UiState, &MachineUi),
        thread_panel: Option<Snowflake>,
        media: &MediaPlayback,
        (messages, listed): (&Messages, Listed<'_>),
        gifv: GifvPolicy,
        effects: &mut Effects<'_>,
    ) {
        let shown: BTreeSet<Snowflake> = [
            ui.selected_channel,
            thread_panel,
            media.lightbox.map(|lightbox| lightbox.channel_id),
        ]
        .into_iter()
        .flatten()
        .collect();
        let left: Vec<PlayerId> = self
            .channels
            .iter()
            .filter(|(_, channel)| !shown.contains(channel))
            .map(|(id, _)| *id)
            .collect();
        for id in left {
            self.close(id, effects);
        }
        // Each GIFV in view, with the channel of its message (a shown one).
        let gifv_channels: BTreeMap<VideoTarget, Snowflake> =
            self.gifv_visible
                .keys()
                .filter_map(|target| {
                    shown
                        .iter()
                        .find(|channel| {
                            messages.by_channel.get(channel).is_some_and(|loaded| {
                                loaded.items.contains_key(&target.message_id())
                            })
                        })
                        .map(|channel| (*target, *channel))
                })
                .collect();
        self.gifv_visible
            .retain(|target, _| gifv_channels.contains_key(target));
        self.follow_lightbox(media, messages, listed, effects);
        self.follow_gifvs(machine_ui, media, gifv, &gifv_channels, effects);
    }

    fn follow_lightbox(
        &mut self,
        media: &MediaPlayback,
        messages: &Messages,
        listed: Listed<'_>,
        effects: &mut Effects<'_>,
    ) {
        // The lightbox of a listed message plays too (#849).
        let shown = media.lightbox.and_then(|lightbox| {
            let (_, message) =
                known::find(messages, listed, lightbox.channel_id, lightbox.message_id)?;
            Some((lightbox, message))
        });
        // An embed's GIFV: muted and looping, nothing to hand over (#475).
        let gifv = shown.and_then(|(lightbox, message)| match lightbox.source {
            LightboxSource::Embed(embed_index) => Some((
                lightbox,
                VideoTarget::EmbedLightbox {
                    message_id: lightbox.message_id,
                    embed_index,
                    index: lightbox.index,
                },
                lightbox_gifv(message, embed_index, lightbox.index)?,
            )),
            LightboxSource::Attachments => None,
        });
        let wanted = shown.and_then(|(lightbox, message)| {
            if lightbox.source != LightboxSource::Attachments {
                return None;
            }
            let attachment = lightbox_video(message, lightbox.index)?;
            let url = attachment_url(attachment)?;
            Some((lightbox, attachment.id, url))
        });
        let wanted_target = wanted
            .as_ref()
            .map(|(lightbox, _, _)| VideoTarget::Lightbox {
                message_id: lightbox.message_id,
                index: lightbox.index,
            })
            .or(gifv.as_ref().map(|(_, target, _)| *target));
        let wanted_url = wanted
            .as_ref()
            .map(|(_, _, url)| url)
            .or(gifv.as_ref().map(|(_, _, url)| url));
        let stale: Vec<PlayerId> = self
            .players
            .values()
            .filter(|player| {
                matches!(
                    player.target,
                    VideoTarget::Lightbox { .. } | VideoTarget::EmbedLightbox { .. }
                ) && (Some(player.target) != wanted_target || Some(&player.url) != wanted_url)
            })
            .map(|player| player.id)
            .collect();
        for id in stale {
            self.close(id, effects);
        }
        if let Some((lightbox, target, url)) = gifv {
            if self.find(&target).is_none() {
                self.open(
                    Opening {
                        target,
                        kind: VideoKind::Gifv,
                        url,
                        channel: lightbox.channel_id,
                        start: Duration::ZERO,
                    },
                    effects,
                );
            }
            return;
        }
        let (Some((lightbox, attachment_id, url)), Some(target)) = (wanted, wanted_target) else {
            return;
        };
        if self.find(&target).is_some() {
            return;
        }
        // The inline player of the same attachment hands over its position and pauses.
        let inline = VideoTarget::Attachment {
            message_id: lightbox.message_id,
            attachment_id,
        };
        let mut start = Duration::ZERO;
        let now = self.tick();
        if let Some(id) = self.find_id(&inline)
            && let Some(player) = self.players.get_mut(&id)
        {
            start = player.position;
            // Just used: making room for the lightbox must not close it.
            player.last_used = now;
            if player.state.is_playing() {
                player.state = VideoState::Paused;
                effects.push(Effect::Media(MediaCommand::Pause(id)));
            }
        }
        self.open(
            Opening {
                target,
                kind: VideoKind::Video,
                url,
                channel: lightbox.channel_id,
                start,
            },
            effects,
        );
    }

    fn follow_gifvs(
        &mut self,
        machine_ui: &MachineUi,
        media: &MediaPlayback,
        gifv: GifvPolicy,
        channels: &BTreeMap<VideoTarget, Snowflake>,
        effects: &mut Effects<'_>,
    ) {
        let mut visible: Vec<(VideoTarget, GifvView)> = self
            .gifv_visible
            .iter()
            .map(|(target, view)| (*target, view.clone()))
            .collect();
        visible.sort_by_key(|(target, _)| target.order());
        visible.truncate(MAX_GIFV_PLAYERS);
        // Players of GIFVs no longer among them close (or whose URL changed).
        let stale: Vec<PlayerId> = self
            .players
            .values()
            .filter(|player| {
                // The lightbox's GIFV follows the lightbox.
                player.kind == VideoKind::Gifv
                    && !matches!(player.target, VideoTarget::EmbedLightbox { .. })
                    && !visible
                        .iter()
                        .any(|(target, view)| *target == player.target && view.url == player.url)
            })
            .map(|player| player.id)
            .collect();
        for id in stale {
            self.close(id, effects);
        }
        let allowed =
            (machine_ui.window_focused || gifv.unfocused) && !self.held && media.lightbox.is_none();
        for (target, view) in visible {
            let play = allowed && (gifv.auto_play || view.hovered);
            match self.find_id(&target) {
                Some(id) => {
                    let Some(player) = self.players.get_mut(&id) else {
                        continue;
                    };
                    if play && player.state == VideoState::Paused {
                        player.state = VideoState::Playing;
                        effects.push(Effect::Media(MediaCommand::Play(id)));
                    } else if !play && player.state.is_playing() {
                        player.state = VideoState::Paused;
                        effects.push(Effect::Media(MediaCommand::Pause(id)));
                    }
                }
                None if play => {
                    let Some(channel) = channels.get(&target).copied() else {
                        continue;
                    };
                    self.open(
                        Opening {
                            target,
                            kind: VideoKind::Gifv,
                            url: view.url,
                            channel,
                            start: Duration::ZERO,
                        },
                        effects,
                    );
                }
                None => {}
            }
        }
    }
}

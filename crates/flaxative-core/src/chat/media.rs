//! Inline audio playback and the lightbox (Text chat spec §6.2, §6.3; Text chat 16; Daily use
//! spec §3.9, §17 Q5; Daily use 25).
//!
//! An audio attachment plays through the media player of the video attachments (Text chat
//! 64–68): `UserAction::PlayAttachment` opens a player ([`MediaCommand::Open`], streamed by
//! range, no length cap) and the playback runtime reports its length, position and end as
//! [`MediaEvent`]s. `UserAction::PauseAttachment` pauses it ([`MediaCommand::Pause`]) and keeps
//! its player and position; `PlayAttachment` on it again resumes it ([`MediaCommand::Play`], the
//! original's play/pause toggle, #576). One attachment plays at a time: starting another, or
//! `UserAction::StopAttachment`, closes the one playing or paused ([`MediaCommand::Close`]: its
//! sound leaves the mixer, #352). `SeekAttachment` seeks to a share of the length (the player's, else
//! the server's `duration`; on an attachment not playing, it sets where its player starts,
//! #577), `CycleAttachmentRate` steps through [`AUDIO_PLAYBACK_RATES`]
//! (voice messages: [`VOICE_PLAYBACK_RATES`]) and keeps the rate for every player of that kind
//! ([`PlaybackRates`], saved under `[media]` and applied when a player opens, #575). The end,
//! a failure, deleting the message or logging out close it too.
//!
//! The volume and mute are the video players' ([`MediaVolume`](super::MediaVolume), saved under
//! `[media]`). The player ids are drawn from [`PLAYER_BASE`] up, far from the video players',
//! and the attachment's player counts against [`MAX_VIDEO_PLAYERS`](super::MAX_VIDEO_PLAYERS)
//! (the playback runtime opens at most eight players for the store). The soundboard keeps the clip cache.
//!
//! The lightbox shows the `index`th media item of one message: of its image and video
//! attachments, in message order ([`media_count`], `UserAction::OpenMedia`), or of one of its
//! embeds ([`embed_items`], `UserAction::OpenEmbedMedia`, #319, #475): the embed's gallery when
//! it draws one (`AttachmentMosaic` of `RichEmbed.tsx`), else its own picture or GIFV
//! (`EmbedImage.tsx`, `EmbedGifv.tsx`: a viewer of one item).

use std::collections::BTreeMap;
use std::time::Duration;

use fluxer_proto::{
    Attachment, Embed, EmbedMedia, EmbedType, GatewayEvent, Message, MessageFlags, Snowflake,
};

use super::known::{self, Listed};
use super::video::{MediaCommand, MediaEvent, PlayerId, VideoKind, VideoPlayers};
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::effect::Effect;
use crate::event::{CoreEvent, UserAction};
use crate::messages::Messages;

/// The first player id of attachment playback; the video players count up from 1.
pub const PLAYER_BASE: u64 = 1 << 62;

/// The rates the rate button of an audio attachment cycles through (`AUDIO_PLAYBACK_RATES` of
/// `MediaConstants.ts:3`).
pub const AUDIO_PLAYBACK_RATES: [f32; 4] = [1.0, 1.5, 2.0, 0.75];

/// The rates of a voice message (`VOICE_PLAYBACK_RATE_STEPS` of `VoiceMessagePlayer.tsx:38`).
pub const VOICE_PLAYBACK_RATES: [f32; 4] = [0.75, 1.0, 1.5, 2.0];

/// File extensions played inline when the server gave no media type.
const AUDIO_EXTENSIONS: &[&str] = &["mp3", "ogg", "oga", "opus", "wav", "flac", "m4a", "aac"];

/// File extensions shown in the lightbox when the server gave no media type.
const VISUAL_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "avif", "mp4", "webm", "mov",
];

/// What plays and what is shown full size.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaPlayback {
    /// The attachment playing, one at a time.
    pub playing: Option<Playing>,
    /// The lightbox, when open.
    pub lightbox: Option<Lightbox>,
    /// The rate of each kind of player, saved (`fluxer:media:playbackRates`, #575).
    pub rates: PlaybackRates,
    /// Where attachments not playing were sought to, by (message, attachment): their player
    /// starts there (the original seeks the preloaded element, #577).
    starts: BTreeMap<(Snowflake, Snowflake), Duration>,
    /// The last player id handed out (from [`PLAYER_BASE`]).
    next_id: u64,
}

/// The playback rate of every audio file and of every voice message
/// (`fluxer:media:playbackRates` of `useMediaPlayer.ts:16,74-86`, keys `audio` and
/// `voice-message`): the last one chosen for that kind, saved under `[media]` (#575).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaybackRates {
    pub audio: f32,
    pub voice_message: f32,
}

// The rates are never NaN: everything that loads them goes through `normalized`, and the
// rate button only picks from the lists.
impl Eq for PlaybackRates {}

impl Default for PlaybackRates {
    fn default() -> Self {
        Self {
            audio: 1.0,
            voice_message: 1.0,
        }
    }
}

impl PlaybackRates {
    /// Each rate within 0.25–4, else 1 (`getStoredPlaybackRate`).
    #[must_use]
    pub fn normalized(self) -> Self {
        let rate = |rate: f32| {
            if rate.is_finite() && (0.25..=4.0).contains(&rate) {
                rate
            } else {
                1.0
            }
        };
        Self {
            audio: rate(self.audio),
            voice_message: rate(self.voice_message),
        }
    }

    /// The rate of a voice message (`voice`) or of an audio file.
    #[must_use]
    pub const fn of(&self, voice: bool) -> f32 {
        if voice {
            self.voice_message
        } else {
            self.audio
        }
    }

    const fn of_mut(&mut self, voice: bool) -> &mut f32 {
        if voice {
            &mut self.voice_message
        } else {
            &mut self.audio
        }
    }
}

/// An attachment playing inline: its player is open or opening.
#[derive(Clone, Debug, PartialEq)]
pub struct Playing {
    pub message_id: Snowflake,
    pub attachment_id: Snowflake,
    pub channel_id: Snowflake,
    pub url: String,
    pub player: PlayerId,
    /// The player reported it open.
    pub opened: bool,
    pub position: Duration,
    /// The player's length once open, else the server's.
    pub duration: Option<Duration>,
    pub rate: f32,
    /// Paused: its player stays open where it is (#576).
    pub paused: bool,
}

/// The lightbox: the `index`th media item of a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lightbox {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub index: usize,
    /// Whose items it steps through.
    pub source: LightboxSource,
}

/// Where the lightbox's items come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LightboxSource {
    /// The message's image and video attachments ([`media_count`]).
    #[default]
    Attachments,
    /// The media of the message's `n`th embed ([`embed_items`]).
    Embed(usize),
}

/// The most pictures an embed gallery shows (`MAX_GALLERY_MEDIA` of `EmbedUtils.ts`).
pub const MAX_GALLERY_MEDIA: usize = 10;

/// An embed's picture in the lightbox.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmbedItem<'m> {
    /// The embed it is of (an embed of the gallery: maybe not the one clicked).
    pub embed_index: usize,
    /// The picture: the image or thumbnail, a GIFV's poster.
    pub picture: &'m EmbedMedia,
    /// A GIFV's clip, played muted and looping in the lightbox.
    pub clip: Option<&'m EmbedMedia>,
}

/// One item of the lightbox.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightboxItem<'m> {
    Attachment(&'m Attachment),
    Embed(EmbedItem<'m>),
}

/// `isValidMedia`: a proxy URL and both dimensions.
#[must_use]
pub fn valid_embed_media(media: Option<&EmbedMedia>) -> Option<&EmbedMedia> {
    media.filter(|media| {
        media
            .proxy_url
            .as_deref()
            .is_some_and(|url| !url.is_empty())
            && media.width.is_some()
            && media.height.is_some()
    })
}

/// `normalizeUrl`: the URL as `new URL(url).href` writes it, without a trailing slash; `None`
/// for anything that does not parse.
#[must_use]
pub fn normalize_url(url: &str) -> Option<String> {
    let href = url::Url::parse(url).ok()?.to_string();
    Some(
        href.strip_suffix('/')
            .map_or_else(|| href.clone(), str::to_owned),
    )
}

/// `collectGalleryImages`: the image (else thumbnail) of every embed with `embeds[index]`'s
/// normalized URL, without repeats, at most [`MAX_GALLERY_MEDIA`], with the embed each is of.
#[must_use]
pub fn embed_gallery(embeds: &[Embed], index: usize) -> Vec<(usize, &EmbedMedia)> {
    let Some(url) = embeds
        .get(index)
        .and_then(|embed| embed.url.as_deref())
        .and_then(normalize_url)
    else {
        return Vec::new();
    };
    let mut images: Vec<(usize, &EmbedMedia)> = Vec::new();
    for (at, embed) in embeds.iter().enumerate() {
        if embed.url.as_deref().and_then(normalize_url).as_deref() != Some(url.as_str()) {
            continue;
        }
        let Some(media) = valid_embed_media(embed.image.as_ref())
            .or_else(|| valid_embed_media(embed.thumbnail.as_ref()))
        else {
            continue;
        };
        if images.len() >= MAX_GALLERY_MEDIA {
            break;
        }
        if images.iter().all(|(_, seen)| seen.url != media.url) {
            images.push((at, media));
        }
    }
    images
}

/// Whether `embeds[index]` draws its gallery (`RichEmbed.tsx` `showGallery`): more than one
/// picture, or one while the embed has no media of its own.
#[must_use]
pub fn shows_gallery(embeds: &[Embed], index: usize) -> bool {
    let Some(embed) = embeds.get(index) else {
        return false;
    };
    let any_media = valid_embed_media(embed.video.as_ref()).is_some()
        || valid_embed_media(embed.image.as_ref()).is_some()
        || valid_embed_media(embed.thumbnail.as_ref()).is_some();
    let count = embed_gallery(embeds, index).len();
    count > 1 || (!any_media && count > 0)
}

/// The items the lightbox opened on `embeds[index]` steps through: its gallery when it draws
/// one ([`shows_gallery`]), else its GIFV or its picture (image, else thumbnail). A video
/// embed has none: its player plays it inline.
#[must_use]
pub fn embed_items(embeds: &[Embed], index: usize) -> Vec<EmbedItem<'_>> {
    let Some(embed) = embeds.get(index) else {
        return Vec::new();
    };
    if shows_gallery(embeds, index) {
        return embed_gallery(embeds, index)
            .into_iter()
            .map(|(embed_index, picture)| EmbedItem {
                embed_index,
                picture,
                clip: None,
            })
            .collect();
    }
    let video = valid_embed_media(embed.video.as_ref());
    let thumbnail = valid_embed_media(embed.thumbnail.as_ref());
    if embed.r#type == EmbedType::Gifv {
        return video
            .zip(thumbnail)
            .map(|(clip, picture)| EmbedItem {
                embed_index: index,
                picture,
                clip: Some(clip),
            })
            .into_iter()
            .collect();
    }
    if video.is_some() {
        return Vec::new();
    }
    valid_embed_media(embed.image.as_ref())
        .or(thumbnail)
        .map(|picture| EmbedItem {
            embed_index: index,
            picture,
            clip: None,
        })
        .into_iter()
        .collect()
}

/// The items of `message` the lightbox from `source` steps through.
#[must_use]
pub fn lightbox_items(message: &Message, source: LightboxSource) -> Vec<LightboxItem<'_>> {
    match source {
        LightboxSource::Attachments => message
            .attachments
            .iter()
            .filter(|attachment| is_visual(attachment))
            .map(LightboxItem::Attachment)
            .collect(),
        LightboxSource::Embed(index) => embed_items(&message.embeds, index)
            .into_iter()
            .map(LightboxItem::Embed)
            .collect(),
    }
}

/// Which attachment plays, for the inline audio card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackModel {
    pub message_id: Snowflake,
    pub attachment_id: Snowflake,
    /// Where the player is, in milliseconds.
    pub position_ms: u64,
    /// Its player is open or opening and not paused (#576).
    pub playing: bool,
}

/// What the audio player of one attachment shows (`InlineAudioPlayer.tsx`,
/// `VoiceMessagePlayer.tsx`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AudioPlayerModel {
    /// It is the attachment playing (its player open or opening), paused or not.
    pub playing: bool,
    /// Its player is paused (#576).
    pub paused: bool,
    /// Where it plays; when it does not, where it was sought to (its next start), else 0.
    pub position: Duration,
    /// The player's length once open, else the server's `duration`.
    pub duration: Option<Duration>,
    /// One of [`AUDIO_PLAYBACK_RATES`] (or [`VOICE_PLAYBACK_RATES`]).
    pub rate: f32,
    /// The media volume, 0 to 1, shared with the video players.
    pub volume: f32,
    pub muted: bool,
}

/// The media items of `message` the lightbox steps through: its image and video
/// attachments, in message order.
#[must_use]
pub fn media_count(message: &Message) -> usize {
    message
        .attachments
        .iter()
        .filter(|attachment| is_visual(attachment))
        .count()
}

/// Whether the attachment plays inline as audio.
#[must_use]
pub fn is_audio(attachment: &Attachment) -> bool {
    kind_is(attachment, &["audio/"], AUDIO_EXTENSIONS)
}

/// File extensions played as video when the server gave no media type.
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "webm", "mov"];

/// Whether the attachment is a video (played by a video player, Text chat 66).
#[must_use]
pub fn is_video(attachment: &Attachment) -> bool {
    kind_is(attachment, &["video/"], VIDEO_EXTENSIONS)
}

/// Whether the attachment is an image or a video, shown in the lightbox.
#[must_use]
pub fn is_visual(attachment: &Attachment) -> bool {
    kind_is(attachment, &["image/", "video/"], VISUAL_EXTENSIONS)
}

fn kind_is(attachment: &Attachment, prefixes: &[&str], extensions: &[&str]) -> bool {
    match attachment.content_type.as_deref() {
        Some(content_type) if !content_type.is_empty() => {
            let content_type = content_type.to_ascii_lowercase();
            prefixes
                .iter()
                .any(|prefix| content_type.starts_with(prefix))
        }
        _ => attachment
            .filename
            .rsplit_once('.')
            .is_some_and(|(_, extension)| {
                let extension = extension.to_ascii_lowercase();
                extensions.contains(&extension.as_str())
            }),
    }
}

/// Whether an attachment of `message` is a voice message: the message has `VOICE_MESSAGE`,
/// the attachment is audio with a waveform (`isVoiceMessageAttachment` of `Attachment.tsx:69`).
#[must_use]
pub fn is_voice_message(message: &Message, attachment: &Attachment) -> bool {
    message.flags & MessageFlags::VOICE_MESSAGE.bits() != 0
        && is_audio(attachment)
        && attachment.waveform.is_some()
}

/// Which attachment plays, if one does.
#[must_use]
pub fn media_playback(app: &App) -> Option<PlaybackModel> {
    app.chat
        .media
        .playing
        .as_ref()
        .map(|playing| PlaybackModel {
            message_id: playing.message_id,
            attachment_id: playing.attachment_id,
            position_ms: u64::try_from(playing.position.as_millis()).unwrap_or(u64::MAX),
            playing: !playing.paused,
        })
}

/// The audio player of one attachment: playing or not, where, how long, at which rate and
/// volume.
#[must_use]
pub fn audio_player(
    app: &App,
    message_id: Snowflake,
    attachment_id: Snowflake,
) -> AudioPlayerModel {
    let media = &app.chat.media;
    let volume = app.chat.video.volume;
    let playing = media.playing.as_ref().filter(|playing| {
        playing.message_id == message_id && playing.attachment_id == attachment_id
    });
    let found = find_attachment(&app.messages, message_id, attachment_id);
    let duration = playing
        .and_then(|playing| playing.duration)
        .or_else(|| found.and_then(|(_, attachment)| server_duration(attachment)));
    let voice = found.is_some_and(|(message, attachment)| is_voice_message(message, attachment));
    AudioPlayerModel {
        playing: playing.is_some(),
        paused: playing.is_some_and(|playing| playing.paused),
        position: playing.map_or_else(
            || {
                media
                    .starts
                    .get(&(message_id, attachment_id))
                    .copied()
                    .unwrap_or_default()
            },
            |playing| playing.position,
        ),
        duration,
        rate: playing.map_or_else(|| media.rates.of(voice), |playing| playing.rate),
        volume: volume.volume,
        muted: volume.muted,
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

/// A loaded attachment and its message.
fn find_attachment(
    messages: &Messages,
    message_id: Snowflake,
    attachment_id: Snowflake,
) -> Option<(&Message, &Attachment)> {
    let message = find_message(messages, message_id)?;
    let attachment = message
        .attachments
        .iter()
        .find(|attachment| attachment.id == attachment_id)?;
    Some((message, attachment))
}

/// The length the server gave, if it is one.
fn server_duration(attachment: &Attachment) -> Option<Duration> {
    attachment
        .duration
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .and_then(|seconds| Duration::try_from_secs_f64(seconds).ok())
}

/// The rate after `rate` in `rates` (`MediaPlaybackRate.tsx`: an unknown rate goes to the
/// first).
fn next_rate(rates: &[f32], rate: f32) -> f32 {
    rates
        .iter()
        .position(|candidate| (candidate - rate).abs() < 1e-3)
        .map_or(rates[0], |index| rates[(index + 1) % rates.len()])
}

impl MediaPlayback {
    /// The saved rates, read at the startup load (#575).
    pub(crate) fn load_rates(&mut self, rates: PlaybackRates) {
        self.rates = rates.normalized();
    }

    /// The player of the attachment playing, if `id` is it.
    fn current(&mut self, id: PlayerId) -> Option<&mut Playing> {
        self.playing.as_mut().filter(|playing| playing.player == id)
    }

    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        listed: Listed<'_>,
        video: &mut VideoPlayers,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(UserAction::OpenMedia {
                channel_id,
                message_id,
                index,
            }) => self.open(
                Lightbox {
                    channel_id: *channel_id,
                    message_id: *message_id,
                    index: *index,
                    source: LightboxSource::Attachments,
                },
                ctx.messages,
                listed,
            ),
            CoreEvent::User(UserAction::OpenEmbedMedia {
                channel_id,
                message_id,
                embed_index,
                index,
            }) => self.open(
                Lightbox {
                    channel_id: *channel_id,
                    message_id: *message_id,
                    index: *index,
                    source: LightboxSource::Embed(*embed_index),
                },
                ctx.messages,
                listed,
            ),
            CoreEvent::User(action) => self.on_action(action, ctx.messages, video, effects),
            CoreEvent::Media(event) => self.on_media(event, effects),
            CoreEvent::Gateway(event) => {
                self.close_gone(event, effects);
                self.on_gateway(event, ctx.messages);
            }
            _ => {}
        }
        video.set_audio_players(usize::from(self.playing.is_some()));
    }

    fn on_action(
        &mut self,
        action: &UserAction,
        messages: &Messages,
        video: &mut VideoPlayers,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::PlayAttachment {
                message_id,
                attachment_id,
            } => self.play(*message_id, *attachment_id, messages, video, effects),
            UserAction::PauseAttachment => self.pause(effects),
            UserAction::StopAttachment => self.stop(effects),
            UserAction::SeekAttachment {
                message_id,
                attachment_id,
                fraction,
            } => self.seek(*message_id, *attachment_id, *fraction, messages, effects),
            UserAction::CycleAttachmentRate {
                message_id,
                attachment_id,
            } => self.cycle_rate(*message_id, *attachment_id, messages, effects),
            UserAction::SetMediaVolume(_) | UserAction::ToggleMediaMute => {
                if let Some(playing) = &self.playing {
                    effects.push(Effect::Media(MediaCommand::SetGain {
                        id: playing.player,
                        gain: video.volume.media_gain(),
                    }));
                }
            }
            UserAction::CloseMedia => self.lightbox = None,
            _ => {}
        }
    }

    fn play(
        &mut self,
        message_id: Snowflake,
        attachment_id: Snowflake,
        messages: &Messages,
        video: &mut VideoPlayers,
        effects: &mut Effects<'_>,
    ) {
        let Some((message, attachment)) = find_attachment(messages, message_id, attachment_id)
        else {
            tracing::debug!("not playing an attachment that is not loaded");
            return;
        };
        if !is_audio(attachment) {
            tracing::debug!("not playing an attachment that is not audio");
            return;
        }
        if let Some(playing) = self.playing.as_mut().filter(|playing| {
            playing.message_id == message_id && playing.attachment_id == attachment_id
        }) {
            // Its player is open: resume it where it was paused (#576).
            if std::mem::take(&mut playing.paused) {
                effects.push(Effect::Media(MediaCommand::Play(playing.player)));
            }
            return;
        }
        // `attachment.proxy_url ?? attachment.url`, as `Attachment.tsx` plays it.
        let Some(url) = [&attachment.proxy_url, &attachment.url]
            .into_iter()
            .find(|url| !url.is_empty())
            .cloned()
        else {
            tracing::debug!("not playing an attachment without a URL");
            return;
        };
        self.stop(effects);
        video.reserve_audio(effects);
        self.next_id = self.next_id.max(PLAYER_BASE).wrapping_add(1);
        let player = PlayerId(self.next_id);
        let rate = self.rates.of(is_voice_message(message, attachment));
        // Where it was sought to before playing (#577).
        let start = self
            .starts
            .remove(&(message_id, attachment_id))
            .unwrap_or_default();
        // An audio file plays through a `Video` player: it has sound and no picture.
        effects.push(Effect::Media(MediaCommand::Open {
            id: player,
            url: url.clone(),
            kind: VideoKind::Video,
            autoplay: true,
            looping: false,
            start,
            gain: video.volume.media_gain(),
        }));
        if (rate - 1.0).abs() > f32::EPSILON {
            effects.push(Effect::Media(MediaCommand::SetRate { id: player, rate }));
        }
        self.playing = Some(Playing {
            message_id,
            attachment_id,
            channel_id: message.channel_id,
            url,
            player,
            opened: false,
            position: start,
            duration: server_duration(attachment),
            rate,
            paused: false,
        });
    }

    /// Pauses what plays and keeps its player where it is (`toggle` of `useMediaPlayer.ts`,
    /// #576).
    fn pause(&mut self, effects: &mut Effects<'_>) {
        if let Some(playing) = self.playing.as_mut().filter(|playing| !playing.paused) {
            playing.paused = true;
            effects.push(Effect::Media(MediaCommand::Pause(playing.player)));
        }
    }

    /// Closes the player of what plays and forgets it.
    fn stop(&mut self, effects: &mut Effects<'_>) {
        if let Some(playing) = self.playing.take() {
            effects.push(Effect::Media(MediaCommand::Close(playing.player)));
        }
    }

    /// Closes what plays (logging out).
    pub(crate) fn close_all(&mut self, effects: &mut Effects<'_>) {
        self.stop(effects);
    }

    fn seek(
        &mut self,
        message_id: Snowflake,
        attachment_id: Snowflake,
        fraction: f32,
        messages: &Messages,
        effects: &mut Effects<'_>,
    ) {
        if fraction.is_nan() {
            return;
        }
        let fraction = f64::from(fraction.clamp(0.0, 1.0));
        let Some(playing) = self.playing.as_mut().filter(|playing| {
            playing.message_id == message_id && playing.attachment_id == attachment_id
        }) else {
            // Not playing: the player starts there, a share of the server's length (#577).
            let Some(duration) = find_attachment(messages, message_id, attachment_id)
                .filter(|(_, attachment)| is_audio(attachment))
                .and_then(|(_, attachment)| server_duration(attachment))
            else {
                tracing::debug!("not seeking an attachment without a known length");
                return;
            };
            let key = (message_id, attachment_id);
            let to = duration.mul_f64(fraction);
            if to.is_zero() {
                self.starts.remove(&key);
            } else {
                self.starts.insert(key, to);
            }
            return;
        };
        let Some(duration) = playing.duration else {
            return;
        };
        let to = duration.mul_f64(fraction);
        playing.position = to;
        effects.push(Effect::Media(MediaCommand::Seek {
            id: playing.player,
            to,
        }));
    }

    fn cycle_rate(
        &mut self,
        message_id: Snowflake,
        attachment_id: Snowflake,
        messages: &Messages,
        effects: &mut Effects<'_>,
    ) {
        let Some((message, attachment)) = find_attachment(messages, message_id, attachment_id)
            .filter(|(_, attachment)| is_audio(attachment))
        else {
            return;
        };
        let voice = is_voice_message(message, attachment);
        let rates: &[f32] = if voice {
            &VOICE_PLAYBACK_RATES
        } else {
            &AUDIO_PLAYBACK_RATES
        };
        let playing = self.playing.as_mut().filter(|playing| {
            playing.message_id == message_id && playing.attachment_id == attachment_id
        });
        let current = playing
            .as_ref()
            .map_or_else(|| self.rates.of(voice), |playing| playing.rate);
        let rate = next_rate(rates, current);
        if let Some(playing) = playing {
            playing.rate = rate;
            effects.push(Effect::Media(MediaCommand::SetRate {
                id: playing.player,
                rate,
            }));
        }
        // The kind's rate, for every later player of that kind (`storePlaybackRate`).
        *self.rates.of_mut(voice) = rate;
    }

    fn on_media(&mut self, event: &MediaEvent, effects: &mut Effects<'_>) {
        match event {
            MediaEvent::Opened { id, duration, .. } => {
                if let Some(playing) = self.current(*id) {
                    playing.opened = true;
                    if duration.is_some() {
                        playing.duration = *duration;
                    }
                }
            }
            MediaEvent::Position { id, position } => {
                if let Some(playing) = self.current(*id) {
                    playing.position = *position;
                }
            }
            MediaEvent::Buffering { .. } => {}
            MediaEvent::Ended(id) | MediaEvent::Failed { id, .. } => {
                if self.current(*id).is_some() {
                    self.stop(effects);
                }
            }
        }
    }

    /// Deleting the message or its channel closes what plays.
    fn close_gone(&mut self, event: &GatewayEvent, effects: &mut Effects<'_>) {
        let Some(playing) = &self.playing else {
            return;
        };
        let gone = match event {
            GatewayEvent::MessageDelete { id, .. } => *id == playing.message_id,
            GatewayEvent::MessageDeleteBulk { ids, .. } => ids.contains(&playing.message_id),
            GatewayEvent::ChannelDelete(channel) => channel.id == playing.channel_id,
            _ => false,
        };
        if gone {
            self.stop(effects);
        }
    }

    fn open(&mut self, lightbox: Lightbox, messages: &Messages, listed: Listed<'_>) {
        // A pin, a search result or an inbox entry opens too, loaded or not (#849).
        let count = known::find(messages, listed, lightbox.channel_id, lightbox.message_id)
            .map_or(0, |(_, message)| {
                lightbox_items(message, lightbox.source).len()
            });
        if lightbox.index < count {
            self.lightbox = Some(lightbox);
        }
    }

    /// The lightbox closes when its message goes, or loses the item shown.
    fn on_gateway(&mut self, event: &GatewayEvent, messages: &Messages) {
        let Some(lightbox) = self.lightbox else {
            return;
        };
        let gone = match event {
            GatewayEvent::MessageDelete { id, channel_id, .. } => {
                *id == lightbox.message_id && *channel_id == lightbox.channel_id
            }
            GatewayEvent::MessageDeleteBulk {
                ids, channel_id, ..
            } => *channel_id == lightbox.channel_id && ids.contains(&lightbox.message_id),
            GatewayEvent::ChannelDelete(channel) => channel.id == lightbox.channel_id,
            GatewayEvent::MessageUpdate(update) => {
                update.id == lightbox.message_id
                    && messages
                        .by_channel
                        .get(&lightbox.channel_id)
                        .and_then(|channel| channel.items.get(&lightbox.message_id))
                        .is_some_and(|record| {
                            lightbox_items(&record.message, lightbox.source).len() <= lightbox.index
                        })
            }
            _ => false,
        };
        if gone {
            self.lightbox = None;
        }
    }
}

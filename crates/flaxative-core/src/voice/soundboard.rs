//! The soundboard (Voice spec §5.2 "Soundboard"): the sounds of each guild, the user's
//! favourites, sending a sound, and playing the ones others send.
//!
//! A soundboard sound is not mixed into anybody's voice. The server tells every client in
//! the channel, the sender included, that a sound was played (`VOICE_CHANNEL_EFFECT_SEND`);
//! each client downloads the file and plays it locally:
//!
//! ```text
//! VOICE_CHANNEL_EFFECT_SEND ─▶ ApiRequest::FetchMedia ─▶ ApiResult::Media ─▶ AudioCommand::PlayClip
//! ```
//!
//! The store asks for the file every time. Whether a download is needed is the runtime's
//! call, because only it can ask the audio engine: when the engine still holds the decoded
//! clip under the key of the request, the runtime answers at once without fetching (see
//! [`MediaPurpose`]).
//!
//! A port of the fork's `GuildSoundboard.ts`, `SoundboardFavorites.ts`,
//! `SoundboardListenerPrefs.ts`, `SoundboardEffects.ts`, `SoundboardCommands.ts`,
//! `SoundboardPlaybackEngine.ts`, `VoiceSoundEffectPlayback.ts` and the decisions of
//! `SoundboardPicker.tsx`. The entrance sounds, which play through the same clips, are in
//! [`entrance`](super::entrance).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use fluxer_proto::{
    EntranceSoundScope, GatewayEvent, Permissions, Snowflake, SoundboardSound, Timestamp,
    UpdateSoundboardSoundRequest, VoiceChannelEffectSend,
};

use crate::app::App;
use crate::channels::Channels;
use crate::effect::{ApiRequest, Effect, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::{EffectId, TimerId};
use crate::machine::MachineVoice;
use crate::selectors::sidebar::guild_order;
use crate::voice::Voice;
use crate::voice::entrance::entrance_gain;
use crate::voice::port::{AudioCommand, AudioEvent, ClipRef, ClipTag};

/// How many sounds can be starred (the original's `MAX_FAVORITE_SOUNDS`).
pub const MAX_FAVOURITE_SOUNDS: usize = 100;
/// No clip plays louder than this, whatever its volumes multiply to (the original's
/// `MAX_GAIN`).
pub const MAX_SOUND_GAIN: f32 = 3.0;
/// The cooldown after a 429 that does not say how long to wait (the original's
/// `FALLBACK_RATE_LIMIT_COOLDOWN_MS`).
pub const SEND_COOLDOWN_FALLBACK: Duration = Duration::from_millis(2000);
/// Whoever a clip plays for shows as speaking for its duration and this long (the
/// original's `SPEAKING_RELEASE_PADDING_MS`).
pub const SOUND_SPEAKING_PADDING: Duration = Duration::from_millis(80);
/// The largest file that can be uploaded as a sound (`SOUNDBOARD_SOUND_MAX_BYTES`).
pub const MAX_SOUND_BYTES: usize = 20 * 1024 * 1024;
/// How many sounds a guild can have (`MAX_GUILD_SOUNDBOARD_SOUNDS`).
pub const MAX_GUILD_SOUNDS: usize = 200;
/// The shortest name of a sound, in characters (`SOUNDBOARD_SOUND_NAME_MIN_LENGTH`).
pub const SOUND_NAME_MIN_CHARS: usize = 2;
/// The longest name of a sound, in characters (`SOUNDBOARD_SOUND_NAME_MAX_LENGTH`).
pub const SOUND_NAME_MAX_CHARS: usize = 32;

/// The tag every preview plays under ([`UserAction::PreviewSound`],
/// [`UserAction::PreviewLocalSound`]): one preview at a time, stopped with
/// [`AudioCommand::StopClip`]. Far from the tags the soundboard counts up from 1.
pub const PREVIEW_CLIP_TAG: ClipTag = ClipTag(u64::MAX);

/// How many soundboard sounds one user may play within [`SOUND_RATE_WINDOW`] (#869). A
/// deliberate divergence: the original plays every sound the server relays and leaves
/// spam to the server's own limit (10 per 10 s). Sounds of others beyond it are dropped,
/// the user's own beyond it are not sent.
pub const SOUND_RATE_LIMIT: usize = 5;
/// The sliding window of [`SOUND_RATE_LIMIT`].
pub const SOUND_RATE_WINDOW: Duration = Duration::from_secs(2);

/// The emoji of a played sound stays over the sender at least this long (the original's
/// `MIN_EFFECT_VISIBLE_MS`)…
const EFFECT_MIN_VISIBLE: Duration = Duration::from_millis(1500);
/// …and this long after the clip ended (`EFFECT_TAIL_MS`).
const EFFECT_TAIL: Duration = Duration::from_millis(400);
/// No clip is taken to be longer than this, whatever the server says: a sound is at most
/// 30 s long, and a duration is turned into timers.
const MAX_CLIP_DURATION: Duration = Duration::from_secs(60);
/// How many sends are remembered, to tell a failed send from another failed request.
const REMEMBERED_SENDS: usize = 16;
/// The guild part of the favourite key of a default sound.
const DEFAULT_SOUND_SCOPE: &str = "default";

/// The soundboard part of the store.
#[derive(Clone, Debug, Default)]
pub struct Soundboard {
    /// The sounds of each guild whose list was asked for. A guild without an entry was
    /// never asked for: the lists are fetched when the soundboard is opened.
    pub by_guild: HashMap<Snowflake, GuildSounds>,
    /// The built-in sounds this client can play. The server lists them without a file and
    /// this client bundles none, so today this is empty.
    pub defaults: Vec<SoundboardSound>,
    /// The starred sounds as keys `"<guild id|default>:<sound id>"` ([`favourite_key`]), in
    /// the order they were starred; at most [`MAX_FAVOURITE_SOUNDS`]. Kept in the local
    /// settings and synced with the account's synced preferences (#92).
    pub favourites: Vec<String>,
    /// The favourites have been in step with the account's synced preferences at least once
    /// on this machine (kept in the local settings). From then on the account's list wins,
    /// an empty one included; before, a local list meets an empty synced one by being
    /// written up (the one-time migration of favourites kept before they were synced).
    pub favourites_synced: bool,
    /// Set while the server's rate limit forbids sending: until the timer in it fires.
    pub cooldown_until: Option<SendCooldown>,
    /// The users whose soundboard sounds this listener does not want to hear. Kept in the
    /// local settings.
    pub listener_mutes: HashSet<Snowflake>,
    /// The last send failed for another reason than the rate limit ("Could not play
    /// sound"). Cleared by the next attempt.
    pub send_failed: bool,
    /// The upload of a new sound.
    pub upload: UploadState,
    /// The edit of an existing sound ([`UserAction::EditSound`]).
    pub edit: EditState,
    /// A preview plays ([`PREVIEW_CLIP_TAG`]): set when it starts, cleared when it ends or is
    /// stopped.
    pub previewing: bool,
    /// What changed in a guild's sounds (a gateway event, an upload, edit or deletion that
    /// completed) while its list was being fetched: replayed over the answer, which may
    /// have been read before (#1573 review).
    changed_while_fetching: HashMap<Snowflake, Vec<ListChange>>,
    /// How many deletions of a sound the server refused (or that could not be sent) since
    /// the store started: Community settings → Soundboard says "Couldn't delete this sound"
    /// for each it has not shown yet (`GuildSoundboardTab.tsx`'s error modal).
    pub delete_failures: u32,
    /// How many `ClipFinished` of [`PREVIEW_CLIP_TAG`] belong to previews this store
    /// already stopped, so that they do not end the one playing now.
    stopped_previews: u32,
    /// The last key handed out for [`AudioCommand::PlayClipBytes`].
    next_local_key: u64,
    /// Whether the default sounds were asked for.
    defaults_status: Option<SoundsStatus>,
    /// The requests whose failure means something here.
    pub(crate) requests: HashMap<EffectId, Request>,
    /// The last sends, oldest first, with when they were counted against
    /// [`SOUND_RATE_LIMIT`].
    sends: VecDeque<(EffectId, Timestamp)>,
    /// What is shown over whom, with the timer that ends it.
    shown: BTreeMap<Snowflake, (ActiveEffect, TimerId)>,
    next_effect_key: u64,
    /// The clips being fetched and played, for the soundboard and the entrance sounds.
    pub(crate) player: ClipPlayer,
    /// The channel the clips, marks and emoji belong to.
    channel: Option<Snowflake>,
    /// The sounds of others this client heard, by sender, for [`SOUND_RATE_LIMIT`].
    heard: SoundRateLimit,
    /// The sounds this client sent, for [`SOUND_RATE_LIMIT`].
    sent: SoundRateLimit,
}

/// When each user's last soundboard sounds were played, on the store's clock, to hold
/// them to [`SOUND_RATE_LIMIT`] sounds in any [`SOUND_RATE_WINDOW`] (#869). Entrance sounds
/// are not counted.
#[derive(Clone, Debug, Default)]
pub(crate) struct SoundRateLimit {
    /// Unix milliseconds of the sounds still in the window, oldest first, by user.
    recent: HashMap<Snowflake, VecDeque<i64>>,
}

impl SoundRateLimit {
    /// Counts a sound of `user_id` at `now` if the window has room for it; `false` (and
    /// nothing counted) if the user already played [`SOUND_RATE_LIMIT`] sounds in the last
    /// [`SOUND_RATE_WINDOW`].
    pub(crate) fn admit(&mut self, user_id: Snowflake, now: Timestamp) -> bool {
        let now = now.unix_millis();
        let window = self.prune(user_id, now);
        if window.len() >= SOUND_RATE_LIMIT {
            return false;
        }
        window.push_back(now);
        true
    }

    /// How long until `user_id` may play again; `None` if they may now.
    pub(crate) fn wait(&mut self, user_id: Snowflake, now: Timestamp) -> Option<Duration> {
        let now = now.unix_millis();
        let window = self.prune(user_id, now);
        if window.len() < SOUND_RATE_LIMIT {
            return None;
        }
        // The oldest sound leaves the window first.
        let oldest = *window.front()?;
        let left = window_millis().saturating_sub(now.saturating_sub(oldest));
        Some(Duration::from_millis(
            u64::try_from(left.max(1)).unwrap_or(1),
        ))
    }

    /// Forgets one sound counted at `at` (of any user: the window of the user's own sends
    /// holds only theirs).
    pub(crate) fn forget(&mut self, at: Timestamp) {
        let at = at.unix_millis();
        for times in self.recent.values_mut() {
            if let Some(index) = times.iter().rposition(|known| *known == at) {
                times.remove(index);
                return;
            }
        }
    }

    /// Forgets the sounds of `user_id` that left the window by `now` (and any a clock set
    /// back left in the future); the ones still in it.
    fn prune(&mut self, user_id: Snowflake, now: i64) -> &mut VecDeque<i64> {
        self.recent.retain(|_, times| {
            times.retain(|at| *at <= now && now.saturating_sub(*at) < window_millis());
            !times.is_empty()
        });
        self.recent.entry(user_id).or_default()
    }
}

fn window_millis() -> i64 {
    i64::try_from(SOUND_RATE_WINDOW.as_millis()).unwrap_or(i64::MAX)
}

/// The sounds of one guild.
#[derive(Clone, Debug, PartialEq)]
pub struct GuildSounds {
    pub status: SoundsStatus,
    /// By sound id, which is by age. Empty until the list is [`SoundsStatus::Loaded`].
    pub sounds: Vec<SoundboardSound>,
}

/// Where the fetch of a list of sounds is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundsStatus {
    /// Asked for.
    Loading,
    /// Fetched, and kept current by the gateway since.
    Loaded,
    /// The fetch failed; opening the soundboard again tries again.
    Failed,
}

/// A pause the server's rate limit imposes on sending sounds.
///
/// The store has no clock (issue #109), so this is not a point in time: the cooldown lasts
/// from the moment it was set until `timer` fires, `duration` later. Meanwhile `tick`
/// counts `remaining` down: it fires first after the part of a second in `remaining`
/// (a whole second when there is none), then every second, so that
/// `remaining.as_millis().div_ceil(1000)` is always the original's
/// `Math.ceil(cooldownMs / 1000)`. The last second ends with `timer`, without a tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SendCooldown {
    /// Fires when the cooldown is over.
    pub timer: TimerId,
    /// How long the cooldown is in all.
    pub duration: Duration,
    /// How much of it is left, as of the last tick.
    pub remaining: Duration,
    /// The next tick (once the last second is reached, the one that already fired).
    pub tick: TimerId,
}

impl SendCooldown {
    fn start(duration: Duration, effects: &mut Effects<'_>) -> Self {
        Self {
            timer: effects.schedule(duration),
            duration,
            remaining: duration,
            tick: effects.schedule(tick_delay(duration)),
        }
    }

    /// `tick` fired: a step less is left, and the next tick is due unless the cooldown
    /// ends first.
    fn on_tick(&mut self, effects: &mut Effects<'_>) {
        self.remaining = self.remaining.saturating_sub(tick_delay(self.remaining));
        let next = tick_delay(self.remaining);
        if next < self.remaining {
            self.tick = effects.schedule(next);
        }
    }
}

/// How long until `remaining` is a whole number of seconds again: its part of a second,
/// or a whole second when it has none.
fn tick_delay(remaining: Duration) -> Duration {
    match remaining.subsec_nanos() {
        0 => Duration::from_secs(1),
        nanos => Duration::from_nanos(u64::from(nanos)),
    }
}

/// The edit of an existing sound, one dialog at a time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum EditState {
    /// Nothing is being saved, and the last save, if any, worked or changed nothing.
    #[default]
    Idle,
    /// The changes are on their way.
    Saving { sound_id: Snowflake },
    /// The changes were not sent (the name), or the server refused them.
    Failed {
        sound_id: Snowflake,
        error: UploadError,
    },
}

/// The upload of a new sound, one at a time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UploadState {
    /// Nothing is being uploaded and the last upload, if any, worked.
    #[default]
    Idle,
    /// The file is on its way.
    Uploading { guild_id: Snowflake },
    /// The last upload was not sent, or the server refused it.
    Failed(UploadError),
}

/// Why a sound was not uploaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UploadError {
    /// The name is not [`SOUND_NAME_MIN_CHARS`] to [`SOUND_NAME_MAX_CHARS`] characters long.
    NameLength,
    /// The file is larger than [`MAX_SOUND_BYTES`].
    TooLarge,
    /// The file is not an MP3, OGG, M4A or WAV file.
    UnsupportedFormat,
    /// The guild already has [`MAX_GUILD_SOUNDS`] sounds.
    TooManySounds,
    /// The server refused it, or could not be reached; its words.
    Rejected(String),
}

/// The bytes of a sound file. Cheap to clone, and `Debug` prints only how many there are:
/// actions and requests are logged, a file of megabytes should not be.
#[derive(Clone, PartialEq, Eq)]
pub struct SoundBytes(Arc<[u8]>);

impl SoundBytes {
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<Vec<u8>> for SoundBytes {
    fn from(bytes: Vec<u8>) -> Self {
        Self(bytes.into())
    }
}

impl From<SoundBytes> for Arc<[u8]> {
    fn from(bytes: SoundBytes) -> Self {
        bytes.0
    }
}

impl AsRef<[u8]> for SoundBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for SoundBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SoundBytes({} bytes)", self.0.len())
    }
}

/// The emoji shown with a sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundEmoji {
    /// A custom emoji, by id.
    Custom(Snowflake),
    /// A Unicode emoji.
    Unicode(String),
}

/// What a file fetched with [`ApiRequest::FetchMedia`] is for; echoed in
/// [`ApiResult::Media`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MediaPurpose {
    /// A clip the audio engine is about to play. The runtime keeps the bytes under `key`
    /// and hands them to the engine with the [`AudioCommand::PlayClip`] whose
    /// [`ClipRef::key`] is the same; the engine caches the decoded clip under that key.
    ///
    /// When the engine still has the clip (`AudioEngine::has_clip`), the runtime answers
    /// with [`ApiResult::Media`] at once and downloads nothing. An answer may be followed
    /// by no `PlayClip` at all (the listener was deafened meanwhile, or left): bytes that
    /// are not taken are dropped with the next answer for the same key or when the room
    /// is left.
    Clip { key: String },
    /// The text of a text or code attachment, for its inline preview
    /// ([`crate::chat::text_previews`], #377): the runtime reads at most
    /// `TEXT_PREVIEW_MAX_BYTES` and answers with [`ApiResult::AttachmentText`] instead of
    /// [`ApiResult::Media`].
    Text { attachment_id: Snowflake },
}

/// What the local settings keep of the soundboard (the `[voice.soundboard]` table).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SoundboardPrefs {
    /// As [`Soundboard::favourites`].
    pub favourites: Vec<String>,
    /// As [`Soundboard::listener_mutes`].
    pub listener_mutes: HashSet<Snowflake>,
    /// As [`Soundboard::favourites_synced`].
    pub synced: bool,
}

impl SoundboardPrefs {
    /// The preferences as loaded from the settings file, where anything can be written:
    /// only keys that are keys, each once, and at most [`MAX_FAVOURITE_SOUNDS`] of them.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        let mut seen = HashSet::new();
        self.favourites
            .retain(|key| parse_favourite_key(key).is_some() && seen.insert(key.clone()));
        self.favourites.truncate(MAX_FAVOURITE_SOUNDS);
        self
    }
}

/// The key a sound is starred under: `"<guild id>:<sound id>"`, or `"default:<sound id>"`
/// for a default sound (the original's `getSoundboardFavoriteKey`).
#[must_use]
pub fn favourite_key(guild_id: Option<Snowflake>, sound_id: Snowflake) -> String {
    match guild_id {
        Some(guild_id) => format!("{}:{}", guild_id.0, sound_id.0),
        None => format!("{DEFAULT_SOUND_SCOPE}:{}", sound_id.0),
    }
}

/// The guild (`None` for a default sound) and the sound of a [`favourite_key`]; `None` for
/// anything else.
#[must_use]
pub fn parse_favourite_key(key: &str) -> Option<(Option<Snowflake>, Snowflake)> {
    let (scope, sound) = key.split_once(':')?;
    let id = |text: &str| {
        let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
        digits
            .then(|| text.parse::<u64>().ok())
            .flatten()
            .map(Snowflake)
    };
    let sound_id = id(sound)?;
    if scope == DEFAULT_SOUND_SCOPE {
        Some((None, sound_id))
    } else {
        Some((Some(id(scope)?), sound_id))
    }
}

/// The gain a soundboard sound plays at: its own volume (0 to 1; anything that is not a
/// number counts as 1) × the soundboard volume × the output volume, both in percent, and
/// never more than [`MAX_SOUND_GAIN`] (the original's `getGain` and `clampGain`).
///
/// Unlike a participant's volume, these are plain factors, not the volume curve.
#[must_use]
pub fn soundboard_gain(sound_volume: f64, soundboard_percent: u8, output_percent: u8) -> f32 {
    let volume = if sound_volume.is_finite() {
        sound_volume.clamp(0.0, 1.0)
    } else {
        1.0
    };
    // 0 to 1: nothing is lost that a gain could show.
    #[allow(clippy::cast_possible_truncation)]
    let volume = volume as f32;
    clamp_gain(volume * percent(soundboard_percent) * percent(output_percent))
}

/// A volume in percent as a factor.
pub(crate) fn percent(value: u8) -> f32 {
    f32::from(value) / 100.0
}

pub(crate) fn clamp_gain(gain: f32) -> f32 {
    if gain.is_finite() {
        gain.clamp(0.0, MAX_SOUND_GAIN)
    } else {
        0.0
    }
}

/// A duration the server gave in milliseconds, as far as a clip can be long.
pub(crate) fn clip_duration(millis: u64) -> Duration {
    Duration::from_millis(millis).min(MAX_CLIP_DURATION)
}

/// A change to a guild's list of sounds, kept while the list is fetched.
#[derive(Clone, Debug, PartialEq)]
enum ListChange {
    Upsert(SoundboardSound),
    Remove(Snowflake),
}

/// A request whose answer or failure is told apart by its id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    Defaults,
    Guild(Snowflake),
    Upload,
    /// The edit of this sound.
    Edit(Snowflake),
    /// The deletion of this sound.
    Delete(Snowflake),
    /// The fetch of the clip with this key.
    Media(String),
    /// The fetch of the user's entrance sounds on joining a channel.
    EntranceLibrary,
    /// The fetch of the user's entrance sounds for the settings.
    EntranceLoad,
    /// The upload of an entrance sound, to be selected for this scope.
    EntranceUpload(EntranceSoundScope),
    /// A selection, rename or delete in the entrance-sound library.
    EntranceChange,
}

/// What a clip is, which decides who hears it and how loud.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ClipKind {
    /// A soundboard sound, with its own volume.
    Soundboard {
        volume: f64,
    },
    Entrance,
    /// A preview, at this gain, under [`PREVIEW_CLIP_TAG`]: heard whatever the settings,
    /// the listener mutes or deafening say, and nobody shows as speaking.
    Preview {
        gain: f32,
    },
}

/// A clip that plays once its file is there.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingClip {
    /// Who it plays for: the sender of a soundboard sound, the user who entered.
    pub(crate) user_id: Snowflake,
    pub(crate) kind: ClipKind,
    pub(crate) content_type: Option<String>,
    pub(crate) duration: Duration,
}

/// Someone shows as speaking because a clip plays for them.
#[derive(Clone, Copy, Debug)]
struct SpeakingMark {
    /// How many of their clips play.
    clips: u32,
    /// Ends the mark, whatever the engine reports: the duration of the last clip started
    /// and [`SOUND_SPEAKING_PADDING`].
    timer: TimerId,
}

/// The clips being fetched and played (the original's `VoiceSoundEffectPlayback`).
#[derive(Clone, Debug, Default)]
pub(crate) struct ClipPlayer {
    /// The clips waiting for a file, by the key it is fetched under.
    fetching: HashMap<String, Vec<PendingClip>>,
    /// Who each playing clip plays for.
    playing: HashMap<ClipTag, Snowflake>,
    speaking: HashMap<Snowflake, SpeakingMark>,
    /// The clip each user plays now: one at a time (#869). Kept until the engine reports
    /// its end, even past the speaking mark, so that a clip longer than announced is still
    /// stopped by the next one.
    current: HashMap<Snowflake, ClipTag>,
    next_tag: u64,
}

impl ClipPlayer {
    fn clear(&mut self) {
        self.fetching.clear();
        self.playing.clear();
        self.speaking.clear();
        self.current.clear();
    }

    /// The tags of the clips of the call that may still play, in order: the ones whose
    /// speaking mark runs and the one of each user the engine has not reported ended.
    fn call_clips(&self) -> Vec<ClipTag> {
        let mut tags: Vec<ClipTag> = self
            .playing
            .keys()
            .chain(self.current.values())
            .copied()
            .collect();
        tags.sort_unstable_by_key(|tag| tag.0);
        tags.dedup();
        tags
    }

    /// A new sound of `user_id` (a soundboard or entrance sound, not a preview) is on its
    /// way: theirs that plays stops, and theirs still waiting for a file never plays.
    /// Sounds of other users play on (#869, a divergence from the original, which mixes
    /// them).
    fn supersede(&mut self, user_id: Snowflake, effects: &mut Effects<'_>) {
        for waiting in self.fetching.values_mut() {
            waiting.retain(|clip| {
                clip.user_id != user_id || matches!(clip.kind, ClipKind::Preview { .. })
            });
        }
        if let Some(tag) = self.current.remove(&user_id) {
            effects.push(Effect::Audio(AudioCommand::StopClip(tag)));
        }
    }

    /// Whether `tag` is a clip of the call (a soundboard or entrance sound, not a preview)
    /// that may still play: streaming privacy plays those at no volume (Settings spec §11).
    pub(crate) fn is_call_clip(&self, tag: ClipTag) -> bool {
        self.playing.contains_key(&tag) || self.current.values().any(|current| *current == tag)
    }

    fn next_tag(&mut self) -> ClipTag {
        self.next_tag = self.next_tag.wrapping_add(1);
        ClipTag(self.next_tag)
    }

    /// The engine reports the end of a clip.
    fn finished(&mut self, tag: ClipTag) {
        self.current.retain(|_, current| *current != tag);
        let Some(user_id) = self.playing.remove(&tag) else {
            return;
        };
        if let Some(mark) = self.speaking.get_mut(&user_id) {
            mark.clips = mark.clips.saturating_sub(1);
            if mark.clips == 0 {
                self.speaking.remove(&user_id);
            }
        }
    }

    /// A timer fired: the mark it belongs to ends, and with it what its clips could still
    /// report.
    fn on_timer(&mut self, id: TimerId) {
        let before = self.speaking.len();
        self.speaking.retain(|_, mark| mark.timer != id);
        if self.speaking.len() != before {
            let speaking = &self.speaking;
            self.playing
                .retain(|_, user_id| speaking.contains_key(user_id));
        }
    }
}

impl Soundboard {
    /// Whether a clip plays for this user right now, which shows them as speaking.
    #[must_use]
    pub fn is_sounding(&self, user_id: Snowflake) -> bool {
        self.player.speaking.contains_key(&user_id)
    }

    /// One sound by guild (`None` for a default sound) and id, if its list is loaded.
    #[must_use]
    pub fn sound(
        &self,
        guild_id: Option<Snowflake>,
        sound_id: Snowflake,
    ) -> Option<&SoundboardSound> {
        let sounds = match guild_id {
            Some(guild_id) => &self.by_guild.get(&guild_id)?.sounds,
            None => &self.defaults,
        };
        sounds.iter().find(|sound| sound.sound_id == sound_id)
    }

    /// Whether a sound is starred.
    #[must_use]
    pub fn is_favourite(&self, guild_id: Option<Snowflake>, sound_id: Snowflake) -> bool {
        let key = favourite_key(guild_id, sound_id);
        self.favourites.contains(&key)
    }

    /// What the local settings keep.
    pub(crate) fn prefs(&self) -> SoundboardPrefs {
        SoundboardPrefs {
            favourites: self.favourites.clone(),
            listener_mutes: self.listener_mutes.clone(),
            synced: self.favourites_synced,
        }
    }

    pub(crate) fn load_prefs(&mut self, prefs: &SoundboardPrefs) {
        self.favourites.clone_from(&prefs.favourites);
        self.listener_mutes.clone_from(&prefs.listener_mutes);
        self.favourites_synced = prefs.synced;
    }

    /// Forgets what belongs to the account. The favourites and the muted users belong to
    /// the machine and stay.
    pub(crate) fn clear_account(&mut self) {
        let prefs = self.prefs();
        *self = Self::default();
        self.load_prefs(&prefs);
    }

    fn toggle_favourite(&mut self, key: &str) {
        if parse_favourite_key(key).is_none() {
            tracing::debug!("not starring something that is not a sound");
            return;
        }
        if let Some(index) = self.favourites.iter().position(|known| known == key) {
            self.favourites.remove(index);
        } else if self.favourites.len() < MAX_FAVOURITE_SOUNDS {
            self.favourites.push(key.to_owned());
        } else {
            tracing::warn!("the limit of {MAX_FAVOURITE_SOUNDS} favourite sounds is reached");
        }
    }

    /// Stops the preview playing, if one does.
    fn stop_preview(&mut self, effects: &mut Effects<'_>) {
        if std::mem::take(&mut self.previewing) {
            effects.push(Effect::Audio(AudioCommand::StopClip(PREVIEW_CLIP_TAG)));
            self.stopped_previews = self.stopped_previews.saturating_add(1);
        }
    }

    /// Forgets the previews still waiting for their file.
    pub(crate) fn drop_pending_previews(&mut self) {
        for waiting in self.player.fetching.values_mut() {
            waiting.retain(|clip| !matches!(clip.kind, ClipKind::Preview { .. }));
        }
    }

    /// The engine reports the end of the clip under [`PREVIEW_CLIP_TAG`].
    fn preview_finished(&mut self) {
        if self.stopped_previews > 0 {
            self.stopped_previews -= 1;
        } else {
            self.previewing = false;
        }
    }

    /// Puts a sound into its guild's list, if that list is loaded: one that was never
    /// fetched picks the sound up when it is.
    fn upsert(&mut self, sound: &SoundboardSound) {
        let Some(guild_id) = sound.guild_id else {
            return;
        };
        self.note_change(guild_id, ListChange::Upsert(sound.clone()));
        let Some(list) = self
            .by_guild
            .get_mut(&guild_id)
            .filter(|list| list.status == SoundsStatus::Loaded)
        else {
            return;
        };
        list.sounds.retain(|known| known.sound_id != sound.sound_id);
        list.sounds.push(sound.clone());
        list.sounds.sort_by_key(|sound| sound.sound_id);
    }

    fn remove(&mut self, guild_id: Snowflake, sound_id: Snowflake) {
        self.note_change(guild_id, ListChange::Remove(sound_id));
        if let Some(list) = self.by_guild.get_mut(&guild_id) {
            list.sounds.retain(|sound| sound.sound_id != sound_id);
        }
    }

    /// The default sounds arrived (the picker's fetch, or the session's probe, #1407).
    pub(crate) fn load_defaults(&mut self, sounds: &[SoundboardSound]) {
        // Only what this client can play: a default sound without a file would need a
        // bundled copy.
        self.defaults = sounds
            .iter()
            .filter(|sound| sound.url.as_deref().is_some_and(|url| !url.is_empty()))
            .cloned()
            .collect();
        self.defaults_status = Some(SoundsStatus::Loaded);
        self.requests
            .retain(|_, request| *request != Request::Defaults);
    }

    /// Keeps `change` for replay while a fetch of `guild_id`'s list is on its way.
    fn note_change(&mut self, guild_id: Snowflake, change: ListChange) {
        if self.fetching(guild_id) {
            self.changed_while_fetching
                .entry(guild_id)
                .or_default()
                .push(change);
        }
    }

    fn fetching(&self, guild_id: Snowflake) -> bool {
        self.requests
            .values()
            .any(|request| *request == Request::Guild(guild_id))
    }

    /// The list of `guild_id` arrived. What changed while it was on its way is replayed over
    /// it: the server may have read the list before a deletion, an upload or an edit that
    /// completed meanwhile (#1573 review).
    fn set_guild_sounds(&mut self, guild_id: Snowflake, mut sounds: Vec<SoundboardSound>) {
        sounds.sort_by_key(|sound| sound.sound_id);
        sounds.dedup_by_key(|sound| sound.sound_id);
        self.by_guild.insert(
            guild_id,
            GuildSounds {
                status: SoundsStatus::Loaded,
                sounds,
            },
        );
        self.requests
            .retain(|_, request| *request != Request::Guild(guild_id));
        for change in self
            .changed_while_fetching
            .remove(&guild_id)
            .unwrap_or_default()
        {
            match change {
                ListChange::Upsert(sound) => self.upsert(&sound),
                ListChange::Remove(sound_id) => self.remove(guild_id, sound_id),
            }
        }
    }

    /// Fetches the sounds of `guild_id` again (community settings' Soundboard tab), unless a
    /// fetch is on its way. A list already loaded stays shown until the answer replaces it.
    fn reload_guild(&mut self, guild_id: Snowflake, effects: &mut Effects<'_>) {
        if self.fetching(guild_id) {
            return;
        }
        let id = effects.api(ApiRequest::FetchGuildSounds { guild_id });
        self.requests.insert(id, Request::Guild(guild_id));
        let list = self.by_guild.entry(guild_id).or_insert(GuildSounds {
            status: SoundsStatus::Loading,
            sounds: Vec::new(),
        });
        if list.status == SoundsStatus::Failed {
            list.status = SoundsStatus::Loading;
        }
    }

    /// Whether a list has to be asked for: never asked, or the last fetch failed.
    fn wants_fetch(status: Option<SoundsStatus>) -> bool {
        matches!(status, None | Some(SoundsStatus::Failed))
    }

    fn remember_send(&mut self, id: EffectId, at: Timestamp) {
        if self.sends.len() >= REMEMBERED_SENDS {
            self.sends.pop_front();
        }
        self.sends.push_back((id, at));
    }
}

/// Why the soundboard cannot be used right now, in the order the original's picker checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundboardBlock {
    /// The instance does not have the soundboard, or it is not known yet whether it does
    /// ([`Session::soundboard`](crate::Session::soundboard), #1407).
    Unavailable,
    /// This client is not in a voice channel.
    NotConnected,
    /// The user lacks `USE_SOUNDBOARD` (or `CONNECT`) in the channel.
    Permission,
    /// The user lacks `SPEAK` in the channel.
    Speak,
    Deafened,
    Muted,
    /// The server's rate limit; see [`Soundboard::cooldown_until`].
    Cooldown,
}

/// What `user_id` may do in the channel with this id; nothing in a channel the client does
/// not know.
fn permissions_in(
    guilds: &Guilds,
    channels: &Channels,
    user_id: Snowflake,
    channel_id: Snowflake,
) -> Permissions {
    channels
        .by_id
        .get(&channel_id)
        .map_or(Permissions::empty(), |channel| {
            guilds.permissions_in(user_id, channel)
        })
}

impl Voice {
    /// The channel this client is in a room of, with its guild. While a move waits for the
    /// server, that is still the channel it comes from.
    fn live_target(&self) -> Option<(Option<Snowflake>, Snowflake)> {
        if !self.connection.is_live() {
            return None;
        }
        let channel_id = self.live_channel()?;
        // A move stays within its guild.
        let guild_id = self.connection.target().and_then(|target| target.guild_id);
        Some((guild_id, channel_id))
    }

    /// Why the user cannot send a sound right now; `None` if they can.
    fn soundboard_block(
        &self,
        machine: &MachineVoice,
        me: Snowflake,
        guilds: &Guilds,
        channels: &Channels,
    ) -> Option<SoundboardBlock> {
        let Some((_, channel_id)) = self.live_target() else {
            return Some(SoundboardBlock::NotConnected);
        };
        let permissions = permissions_in(guilds, channels, me, channel_id);
        if !permissions.contains(Permissions::USE_SOUNDBOARD | Permissions::CONNECT) {
            Some(SoundboardBlock::Permission)
        } else if !permissions.contains(Permissions::SPEAK) {
            Some(SoundboardBlock::Speak)
        } else if self.effective_deaf(machine) {
            Some(SoundboardBlock::Deafened)
        } else if self.effective_mute(machine) {
            Some(SoundboardBlock::Muted)
        } else if self.soundboard.cooldown_until.is_some() {
            Some(SoundboardBlock::Cooldown)
        } else {
            None
        }
    }

    /// Runs the soundboard and the entrance sounds for one event. Called only while an
    /// account is logged in, after the voice states, the connection and the live room took
    /// the event in. Without `soundboard` (the instance is not known to have it, #1407) the
    /// user's soundboard actions send nothing; entrance sounds are upstream Fluxer's and do
    /// not depend on it.
    #[expect(
        clippy::too_many_arguments,
        reason = "the parts of the store the soundboard reads, passed as the other reducers get them"
    )]
    pub(crate) fn reduce_soundboard(
        &mut self,
        machine: &MachineVoice,
        event: &CoreEvent,
        me: Snowflake,
        now: Timestamp,
        (guilds, channels): (&Guilds, &Channels),
        soundboard: bool,
        entrance_enabled: bool,
        effects: &mut Effects<'_>,
    ) {
        // What plays and shows belongs to the channel: gone when this client leaves it.
        let channel = self.live_target().map(|(_, channel_id)| channel_id);
        if self.soundboard.channel != channel {
            // Leaving the channel (hanging up, being moved or disconnected, the call or the
            // room ending, moving on to another channel) stops every soundboard and entrance
            // clip of it at once, whoever started it (#1161). The chime of leaving is no
            // clip and plays on; a preview belongs to no channel and is not stopped here.
            if self.soundboard.channel.is_some() {
                for tag in self.soundboard.player.call_clips() {
                    effects.push(Effect::Audio(AudioCommand::StopClip(tag)));
                }
            }
            self.soundboard.channel = channel;
            self.soundboard.player.clear();
            self.soundboard.shown.clear();
            // Leaving a room stops every clip; whatever ends is not waited for.
            self.soundboard.previewing = false;
            self.soundboard.stopped_previews = 0;
            self.soundboard
                .requests
                .retain(|_, request| !matches!(request, Request::Media(_)));
            self.entrance.leave_channel();
        }

        match event {
            CoreEvent::User(action) => {
                if soundboard || !needs_soundboard(action) {
                    self.on_soundboard_action(machine, action, me, now, guilds, channels, effects);
                } else {
                    tracing::debug!("the instance has no soundboard; ignoring a soundboard action");
                }
                self.on_entrance_action(machine, action, entrance_enabled, me, effects);
            }
            CoreEvent::Gateway(event) => {
                self.on_soundboard_dispatch(machine, event, me, now, effects)
            }
            CoreEvent::Api(result) => self.on_soundboard_result(machine, result, effects),
            CoreEvent::EffectFailed { id, error } => {
                self.on_soundboard_failure(*id, error, effects)
            }
            CoreEvent::Timer(id) => {
                let soundboard = &mut self.soundboard;
                if let Some(cooldown) = &mut soundboard.cooldown_until {
                    if cooldown.timer == *id {
                        soundboard.cooldown_until = None;
                    } else if cooldown.tick == *id {
                        cooldown.on_tick(effects);
                    }
                }
                soundboard.shown.retain(|_, (_, timer)| timer != id);
                soundboard.player.on_timer(*id);
                self.entrance.on_timer(*id);
            }
            CoreEvent::Audio(AudioEvent::ClipFinished { tag }) => {
                if *tag == PREVIEW_CLIP_TAG {
                    self.soundboard.preview_finished();
                } else {
                    self.soundboard.player.finished(*tag);
                }
            }
            _ => {}
        }
        self.announce_entrance(effects);
    }

    fn on_soundboard_action(
        &mut self,
        machine: &MachineVoice,
        action: &UserAction,
        me: Snowflake,
        now: Timestamp,
        guilds: &Guilds,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::OpenSoundboard => self.fetch_sounds(me, guilds, channels, effects),
            UserAction::LoadGuildSounds(guild_id) => {
                self.soundboard.reload_guild(*guild_id, effects)
            }
            UserAction::PlaySound {
                sound_id,
                source_guild_id,
            } => {
                self.soundboard.send_failed = false;
                if let Some(block) = self.soundboard_block(machine, me, guilds, channels) {
                    tracing::debug!(?block, "not sending a sound");
                    return;
                }
                let Some((_, channel_id)) = self.live_target() else {
                    return;
                };
                // This client's own limit (#869): the sound is not sent, and the picker
                // counts down until the oldest of the last sounds leaves the window, as it
                // does for the server's limit.
                let soundboard = &mut self.soundboard;
                if let Some(wait) = soundboard.sent.wait(me, now) {
                    tracing::debug!(?wait, "not sending a sound: the client's rate limit");
                    soundboard.cooldown_until = Some(SendCooldown::start(wait, effects));
                    return;
                }
                soundboard.sent.admit(me, now);
                let id = effects.api(ApiRequest::SendSound {
                    channel_id,
                    sound_id: *sound_id,
                    source_guild_id: *source_guild_id,
                });
                self.soundboard.remember_send(id, now);
            }
            UserAction::ToggleFavouriteSound(key) => self.soundboard.toggle_favourite(key),
            UserAction::SetSoundboardMute { user_id, muted } => {
                if *muted {
                    self.soundboard.listener_mutes.insert(*user_id);
                } else {
                    self.soundboard.listener_mutes.remove(user_id);
                }
            }
            UserAction::UploadSound {
                guild_id,
                name,
                bytes,
                volume,
                emoji,
            } => {
                if matches!(self.soundboard.upload, UploadState::Uploading { .. }) {
                    tracing::debug!("one sound is uploaded at a time");
                    return;
                }
                let checked = self.check_upload(*guild_id, name, bytes);
                let (name, content_type) = match checked {
                    Ok(checked) => checked,
                    Err(error) => {
                        self.soundboard.upload = UploadState::Failed(error);
                        return;
                    }
                };
                let (emoji_id, emoji_name) = match emoji {
                    Some(SoundEmoji::Custom(id)) => (Some(*id), None),
                    Some(SoundEmoji::Unicode(name)) => (None, Some(name.clone())),
                    None => (None, None),
                };
                let volume = if volume.is_finite() {
                    volume.clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let id = effects.api(ApiRequest::CreateSound {
                    guild_id: *guild_id,
                    name,
                    content_type: content_type.to_owned(),
                    bytes: bytes.clone(),
                    volume: Some(volume),
                    emoji_id,
                    emoji_name,
                });
                self.soundboard.requests.insert(id, Request::Upload);
                self.soundboard.upload = UploadState::Uploading {
                    guild_id: *guild_id,
                };
            }
            UserAction::RenameSound {
                guild_id,
                sound_id,
                name,
            } => {
                let Some(name) = checked_name(name) else {
                    tracing::debug!("not renaming a sound to a name of the wrong length");
                    return;
                };
                effects.api(ApiRequest::UpdateSound {
                    guild_id: *guild_id,
                    sound_id: *sound_id,
                    changes: UpdateSoundboardSoundRequest {
                        name: Some(name),
                        ..UpdateSoundboardSoundRequest::default()
                    },
                });
            }
            UserAction::DeleteSound { guild_id, sound_id } => {
                let id = effects.api(ApiRequest::DeleteSound {
                    guild_id: *guild_id,
                    sound_id: *sound_id,
                });
                self.soundboard
                    .requests
                    .insert(id, Request::Delete(*sound_id));
            }
            UserAction::EditSound {
                guild_id,
                sound_id,
                name,
                volume,
                emoji,
            } => self.edit_sound(*guild_id, *sound_id, name, *volume, emoji.as_ref(), effects),
            UserAction::PreviewSound {
                guild_id,
                sound_id,
                volume,
            } => self.preview_sound(machine, *guild_id, *sound_id, *volume, me, effects),
            UserAction::PreviewLocalSound {
                bytes,
                content_type,
                volume,
            } => {
                let soundboard = &mut self.soundboard;
                soundboard.drop_pending_previews();
                soundboard.stop_preview(effects);
                soundboard.next_local_key = soundboard.next_local_key.wrapping_add(1);
                let key = format!("local:{}", soundboard.next_local_key);
                let gain = soundboard_gain(
                    *volume,
                    machine.settings.soundboard_volume,
                    machine.output_volume_percent(),
                );
                effects.push(Effect::Audio(AudioCommand::PlayClipBytes {
                    key,
                    bytes: bytes.clone(),
                    content_type: content_type.clone(),
                    gain,
                    tag: PREVIEW_CLIP_TAG,
                }));
                self.soundboard.previewing = true;
            }
            UserAction::StopPreview => {
                self.soundboard.drop_pending_previews();
                self.soundboard.stop_preview(effects);
            }
            _ => {}
        }
    }

    /// Asks for the file of a sound to audition it; it plays once the file is there.
    fn preview_sound(
        &mut self,
        machine: &MachineVoice,
        guild_id: Option<Snowflake>,
        sound_id: Snowflake,
        volume: Option<f64>,
        me: Snowflake,
        effects: &mut Effects<'_>,
    ) {
        let Some(sound) = self.soundboard.sound(guild_id, sound_id) else {
            tracing::debug!("not previewing a sound this client does not know");
            return;
        };
        let Some(url) = sound.url.clone().filter(|url| !url.is_empty()) else {
            tracing::debug!("not previewing a sound without a file");
            return;
        };
        let gain = soundboard_gain(
            volume.unwrap_or(sound.volume),
            machine.settings.soundboard_volume,
            machine.output_volume_percent(),
        );
        let clip = PendingClip {
            user_id: me,
            kind: ClipKind::Preview { gain },
            content_type: sound.content_type.clone().filter(|kind| !kind.is_empty()),
            duration: clip_duration(sound.duration_ms),
        };
        let key = sound_clip_key(guild_id, sound_id, &url);
        self.soundboard.drop_pending_previews();
        self.request_clip(machine, key, &url, clip, effects);
    }

    /// Sends what the edit dialog changed of a sound.
    fn edit_sound(
        &mut self,
        guild_id: Snowflake,
        sound_id: Snowflake,
        name: &str,
        volume: f64,
        emoji: Option<&SoundEmoji>,
        effects: &mut Effects<'_>,
    ) {
        let Some(name) = checked_name(name) else {
            tracing::debug!("not saving a sound with a name of the wrong length");
            self.soundboard.edit = EditState::Failed {
                sound_id,
                error: UploadError::NameLength,
            };
            return;
        };
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let (emoji_id, emoji_name) = match emoji {
            Some(SoundEmoji::Custom(id)) => (Some(*id), None),
            Some(SoundEmoji::Unicode(name)) => (None, Some(name.clone())),
            None => (None, None),
        };
        let mut changes = UpdateSoundboardSoundRequest::default();
        let stored = self.soundboard.sound(Some(guild_id), sound_id);
        if stored.is_none_or(|sound| sound.name != name) {
            changes.name = Some(name);
        }
        if stored.is_none_or(|sound| (sound.volume - volume).abs() > VOLUME_EPSILON) {
            changes.volume = Some(volume);
        }
        if stored.is_none_or(|sound| stored_emoji(sound).as_ref() != emoji) {
            changes.emoji_id = Some(emoji_id);
            changes.emoji_name = Some(emoji_name);
        }
        if changes == UpdateSoundboardSoundRequest::default() {
            self.soundboard.edit = EditState::Idle;
            return;
        }
        let id = effects.api(ApiRequest::UpdateSound {
            guild_id,
            sound_id,
            changes,
        });
        self.soundboard.requests.insert(id, Request::Edit(sound_id));
        self.soundboard.edit = EditState::Saving { sound_id };
    }

    /// Asks for the lists the picker shows and that were not fetched yet: the defaults, the
    /// guild of the channel this client is in and, if the user may use other guilds' sounds
    /// there, every other guild.
    fn fetch_sounds(
        &mut self,
        me: Snowflake,
        guilds: &Guilds,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        let soundboard = &mut self.soundboard;
        if Soundboard::wants_fetch(soundboard.defaults_status) {
            let id = effects.api(ApiRequest::FetchDefaultSounds);
            soundboard.requests.insert(id, Request::Defaults);
            soundboard.defaults_status = Some(SoundsStatus::Loading);
        }

        let Some((current, channel_id)) = self.live_target() else {
            return;
        };
        let mut wanted: Vec<Snowflake> = current.into_iter().collect();
        let external = permissions_in(guilds, channels, me, channel_id)
            .contains(Permissions::USE_EXTERNAL_SOUNDS);
        if external {
            let mut others: Vec<Snowflake> = guilds
                .by_id
                .iter()
                .filter(|(id, record)| Some(**id) != current && !record.unavailable)
                .map(|(id, _)| *id)
                .collect();
            others.sort_unstable();
            wanted.extend(others);
        }
        let soundboard = &mut self.soundboard;
        for guild_id in wanted {
            let status = soundboard.by_guild.get(&guild_id).map(|list| list.status);
            if !Soundboard::wants_fetch(status) {
                continue;
            }
            let id = effects.api(ApiRequest::FetchGuildSounds { guild_id });
            soundboard.requests.insert(id, Request::Guild(guild_id));
            soundboard.by_guild.insert(
                guild_id,
                GuildSounds {
                    status: SoundsStatus::Loading,
                    sounds: Vec::new(),
                },
            );
        }
    }

    /// The name and the media type an upload goes out with, or why it does not go out.
    fn check_upload(
        &self,
        guild_id: Snowflake,
        name: &str,
        bytes: &SoundBytes,
    ) -> Result<(String, &'static str), UploadError> {
        let name = checked_name(name).ok_or(UploadError::NameLength)?;
        if bytes.len() > MAX_SOUND_BYTES {
            return Err(UploadError::TooLarge);
        }
        let content_type = sniff_audio(bytes.as_slice()).ok_or(UploadError::UnsupportedFormat)?;
        let full = self
            .soundboard
            .by_guild
            .get(&guild_id)
            .is_some_and(|list| list.sounds.len() >= MAX_GUILD_SOUNDS);
        if full {
            return Err(UploadError::TooManySounds);
        }
        Ok((name, content_type))
    }

    fn on_soundboard_dispatch(
        &mut self,
        machine: &MachineVoice,
        event: &GatewayEvent,
        me: Snowflake,
        now: Timestamp,
        effects: &mut Effects<'_>,
    ) {
        match event {
            // A new gateway session: what happened to the lists meanwhile was not seen.
            GatewayEvent::Ready(_) => {
                let soundboard = &mut self.soundboard;
                soundboard.by_guild.clear();
                soundboard.changed_while_fetching.clear();
                soundboard
                    .requests
                    .retain(|_, request| !matches!(request, Request::Guild(_)));
            }
            GatewayEvent::GuildDelete {
                id,
                unavailable: false,
            } => {
                self.soundboard.by_guild.remove(id);
            }
            GatewayEvent::GuildSoundboardSoundCreate(sound)
            | GatewayEvent::GuildSoundboardSoundUpdate(sound) => self.soundboard.upsert(sound),
            GatewayEvent::GuildSoundboardSoundDelete(deleted) => {
                self.soundboard.remove(deleted.guild_id, deleted.sound_id);
            }
            GatewayEvent::VoiceChannelEffectSend(effect) => {
                self.on_effect_send(machine, effect, me, now, effects);
            }
            GatewayEvent::EntranceSoundPlay(play) => self.on_entrance_play(machine, play, effects),
            GatewayEvent::VoiceStateUpdate(state) => self.on_entrance_join(machine, state, effects),
            _ => {}
        }
    }

    /// Someone played a sound in a voice channel: shown over them, and played unless the
    /// listener does not want to hear it. A sound beyond [`SOUND_RATE_LIMIT`] of its sender
    /// is dropped, neither shown nor played; the user's own were held to it when sent.
    fn on_effect_send(
        &mut self,
        machine: &MachineVoice,
        effect: &VoiceChannelEffectSend,
        me: Snowflake,
        now: Timestamp,
        effects: &mut Effects<'_>,
    ) {
        if self.soundboard.channel != Some(effect.channel_id) {
            tracing::debug!("ignoring a sound of a channel this client is not in");
            return;
        }
        if effect.user_id != me && !self.soundboard.heard.admit(effect.user_id, now) {
            tracing::debug!("dropping a sound: its sender is over the rate limit");
            return;
        }
        let duration = clip_duration(effect.duration_ms.unwrap_or(0));

        let soundboard = &mut self.soundboard;
        let sound_name = soundboard
            .sound(effect.source_guild_id, effect.sound_id)
            .map(|sound| sound.name.clone());
        soundboard.next_effect_key = soundboard.next_effect_key.wrapping_add(1);
        let timer = effects.schedule((duration + EFFECT_TAIL).max(EFFECT_MIN_VISIBLE));
        soundboard.shown.insert(
            effect.user_id,
            (
                ActiveEffect {
                    key: soundboard.next_effect_key,
                    user_id: effect.user_id,
                    channel_id: effect.channel_id,
                    sound_id: effect.sound_id,
                    source_guild_id: effect.source_guild_id,
                    sound_name,
                    emoji_id: effect.emoji_id,
                    emoji_name: effect.emoji_name.clone(),
                },
                timer,
            ),
        );

        // A default sound has no file: the original plays its bundled copy, and this
        // client bundles none.
        let Some(url) = effect.url.as_deref().filter(|url| !url.is_empty()) else {
            return;
        };
        let key = sound_clip_key(effect.source_guild_id, effect.sound_id, url);
        let clip = PendingClip {
            user_id: effect.user_id,
            kind: ClipKind::Soundboard {
                volume: effect.sound_volume.unwrap_or(1.0),
            },
            content_type: effect.content_type.clone().filter(|kind| !kind.is_empty()),
            duration,
        };
        self.request_clip(machine, key, url, clip, effects);
    }

    /// Whether the listener hears a clip, as things are now.
    fn hears(&self, machine: &MachineVoice, clip: &PendingClip) -> bool {
        // Auditioning: the user asked for it on this client.
        if matches!(clip.kind, ClipKind::Preview { .. }) {
            return true;
        }
        if self.effective_deaf(machine) {
            return false;
        }
        match clip.kind {
            ClipKind::Soundboard { .. } => {
                machine.settings.soundboard_sounds_enabled
                    && !self.soundboard.listener_mutes.contains(&clip.user_id)
            }
            ClipKind::Entrance => !self.entrance_listeners.is_muted(clip.user_id),
            ClipKind::Preview { .. } => true,
        }
    }

    /// Plays a clip once its file is there, if the listener hears it; the file is asked for
    /// unless it is already on its way.
    pub(crate) fn request_clip(
        &mut self,
        machine: &MachineVoice,
        key: String,
        url: &str,
        clip: PendingClip,
        effects: &mut Effects<'_>,
    ) {
        if !self.hears(machine, &clip) {
            return;
        }
        let soundboard = &mut self.soundboard;
        if !matches!(clip.kind, ClipKind::Preview { .. }) {
            soundboard.player.supersede(clip.user_id, effects);
        }
        if let Some(waiting) = soundboard.player.fetching.get_mut(&key) {
            waiting.push(clip);
            return;
        }
        let id = effects.api(ApiRequest::FetchMedia {
            url: url.to_owned(),
            purpose: MediaPurpose::Clip { key: key.clone() },
        });
        soundboard.requests.insert(id, Request::Media(key.clone()));
        soundboard.player.fetching.insert(key, vec![clip]);
    }

    /// The file of a clip is there: what waited for it plays, as far as the listener still
    /// hears it.
    fn on_media(&mut self, machine: &MachineVoice, key: &str, effects: &mut Effects<'_>) {
        self.soundboard
            .requests
            .retain(|_, request| !matches!(request, Request::Media(known) if known == key));
        let Some(waiting) = self.soundboard.player.fetching.remove(key) else {
            return;
        };
        for clip in waiting {
            if !self.hears(machine, &clip) {
                continue;
            }
            let output = machine.output_volume_percent();
            let gain = match clip.kind {
                ClipKind::Soundboard { volume } => {
                    soundboard_gain(volume, machine.settings.soundboard_volume, output)
                }
                ClipKind::Entrance => {
                    entrance_gain(self.entrance_listeners.volume(clip.user_id), output)
                }
                ClipKind::Preview { gain } => {
                    // Nobody shows as speaking and nothing waits for its end but the button.
                    let soundboard = &mut self.soundboard;
                    soundboard.stop_preview(effects);
                    effects.push(Effect::Audio(AudioCommand::PlayClip {
                        clip: ClipRef {
                            key: key.to_owned(),
                            content_type: clip.content_type,
                        },
                        gain: clamp_gain(gain),
                        tag: PREVIEW_CLIP_TAG,
                    }));
                    soundboard.previewing = true;
                    continue;
                }
            };
            let player = &mut self.soundboard.player;
            let tag = player.next_tag();
            effects.push(Effect::Audio(AudioCommand::PlayClip {
                clip: ClipRef {
                    key: key.to_owned(),
                    content_type: clip.content_type,
                },
                gain,
                tag,
            }));
            let timer = effects.schedule(clip.duration + SOUND_SPEAKING_PADDING);
            player.playing.insert(tag, clip.user_id);
            // One clip per user (#869): whatever of theirs still plays was stopped when
            // this one was asked for; this only covers a start nothing announced.
            if let Some(older) = player.current.insert(clip.user_id, tag) {
                effects.push(Effect::Audio(AudioCommand::StopClip(older)));
            }
            player
                .speaking
                .entry(clip.user_id)
                .and_modify(|mark| {
                    mark.clips = mark.clips.saturating_add(1);
                    mark.timer = timer;
                })
                .or_insert(SpeakingMark { clips: 1, timer });
        }
    }

    fn on_soundboard_result(
        &mut self,
        machine: &MachineVoice,
        result: &ApiResult,
        effects: &mut Effects<'_>,
    ) {
        let soundboard = &mut self.soundboard;
        match result {
            ApiResult::GuildSounds { guild_id, sounds } => {
                soundboard.set_guild_sounds(*guild_id, sounds.clone());
            }
            ApiResult::DefaultSounds(sounds) => soundboard.load_defaults(sounds),
            ApiResult::SoundCreated(sound) => {
                soundboard.upsert(sound);
                soundboard
                    .requests
                    .retain(|_, request| *request != Request::Upload);
                soundboard.upload = UploadState::Idle;
            }
            ApiResult::SoundUpdated(sound) => {
                soundboard.upsert(sound);
                soundboard
                    .requests
                    .retain(|_, request| *request != Request::Edit(sound.sound_id));
                let edited = match &soundboard.edit {
                    EditState::Idle => None,
                    EditState::Saving { sound_id } | EditState::Failed { sound_id, .. } => {
                        Some(*sound_id)
                    }
                };
                if edited == Some(sound.sound_id) {
                    soundboard.edit = EditState::Idle;
                }
            }
            ApiResult::SoundDeleted { guild_id, sound_id } => {
                soundboard.remove(*guild_id, *sound_id);
                soundboard
                    .requests
                    .retain(|_, request| *request != Request::Delete(*sound_id));
            }
            ApiResult::Media {
                purpose: MediaPurpose::Clip { key },
            } => self.on_media(machine, key, effects),
            ApiResult::EntranceSounds(library) => self.on_entrance_library(library, effects),
            ApiResult::EntranceSelectionSet { .. }
            | ApiResult::EntranceSoundUploaded(_)
            | ApiResult::EntranceSoundRenamed(_)
            | ApiResult::EntranceSoundDeleted(_) => self.on_entrance_result(result, effects),
            _ => {}
        }
    }

    fn on_soundboard_failure(
        &mut self,
        id: EffectId,
        error: &CoreError,
        effects: &mut Effects<'_>,
    ) {
        let soundboard = &mut self.soundboard;
        if let Some(index) = soundboard.sends.iter().position(|(sent, _)| *sent == id) {
            // A sound the server refused played nowhere: it does not count against this
            // client's own limit (#869).
            if let Some((_, at)) = soundboard.sends.remove(index) {
                soundboard.sent.forget(at);
            }
            let cooldown = match error {
                CoreError::RateLimited { retry_after } if !retry_after.is_zero() => {
                    Some(*retry_after)
                }
                CoreError::RateLimited { .. } | CoreError::Http { status: 429, .. } => {
                    Some(SEND_COOLDOWN_FALLBACK)
                }
                _ => None,
            };
            match cooldown {
                Some(duration) => {
                    soundboard.cooldown_until = Some(SendCooldown::start(duration, effects));
                }
                None => {
                    tracing::warn!(%error, "could not send a soundboard sound");
                    soundboard.send_failed = true;
                }
            }
            return;
        }
        match soundboard.requests.remove(&id) {
            Some(Request::Defaults) => {
                tracing::debug!(%error, "could not load the default sounds");
                soundboard.defaults_status = Some(SoundsStatus::Failed);
            }
            Some(Request::Guild(guild_id)) => {
                tracing::warn!(%error, "could not load a guild's sounds");
                soundboard.changed_while_fetching.remove(&guild_id);
                if let Some(list) = soundboard.by_guild.get_mut(&guild_id) {
                    list.status = SoundsStatus::Failed;
                }
            }
            Some(Request::Upload) => {
                soundboard.upload = UploadState::Failed(UploadError::Rejected(error.to_string()));
            }
            Some(Request::Delete(_)) => {
                tracing::warn!(%error, "could not delete a sound");
                soundboard.delete_failures = soundboard.delete_failures.wrapping_add(1);
            }
            Some(Request::Edit(sound_id)) => {
                tracing::warn!(%error, "could not save a sound");
                soundboard.edit = EditState::Failed {
                    sound_id,
                    error: UploadError::Rejected(error.to_string()),
                };
            }
            Some(Request::Media(key)) => {
                tracing::warn!(%error, "could not fetch a sound");
                soundboard.player.fetching.remove(&key);
            }
            Some(
                request @ (Request::EntranceLibrary
                | Request::EntranceLoad
                | Request::EntranceUpload(_)
                | Request::EntranceChange),
            ) => self.on_entrance_failure(&request, error),
            None => {}
        }
    }
}

/// Whether `action` talks to the server's soundboard (lists, sends, uploads, edits, the file
/// of a sound to preview); those are dropped on an instance without it. The favourites, the
/// listener mutes and the preview of a local file stay on this machine.
fn needs_soundboard(action: &UserAction) -> bool {
    matches!(
        action,
        UserAction::OpenSoundboard
            | UserAction::LoadGuildSounds(..)
            | UserAction::PlaySound { .. }
            | UserAction::UploadSound { .. }
            | UserAction::RenameSound { .. }
            | UserAction::DeleteSound { .. }
            | UserAction::EditSound { .. }
            | UserAction::PreviewSound { .. }
    )
}

/// Volumes closer than this are the same (the dialog's slider moves in whole percent).
const VOLUME_EPSILON: f64 = 1e-6;

/// The key the file of a sound is fetched and cached under, for playing and previewing
/// alike.
fn sound_clip_key(guild_id: Option<Snowflake>, sound_id: Snowflake, url: &str) -> String {
    match guild_id {
        Some(guild_id) => format!("soundboard:{}:{}:{url}", guild_id.0, sound_id.0),
        None => format!("soundboard:default:{}", sound_id.0),
    }
}

/// The emoji a stored sound shows: its custom emoji, else its Unicode one.
fn stored_emoji(sound: &SoundboardSound) -> Option<SoundEmoji> {
    match (sound.emoji_id, sound.emoji_name.as_deref()) {
        (Some(id), _) => Some(SoundEmoji::Custom(id)),
        (None, Some(name)) if !name.is_empty() => Some(SoundEmoji::Unicode(name.to_owned())),
        (None, _) => None,
    }
}

/// A name for a sound without the spaces around it, if it is of a valid length.
fn checked_name(name: &str) -> Option<String> {
    let name = name.trim();
    let length = name.chars().count();
    (SOUND_NAME_MIN_CHARS..=SOUND_NAME_MAX_CHARS)
        .contains(&length)
        .then(|| name.to_owned())
}

/// The media type of a sound file by its first bytes: MP3, OGG, M4A or WAV, the formats
/// the server takes (`SOUNDBOARD_SOUND_EXT_TO_MIME`). `None` for anything else.
pub(crate) fn sniff_audio(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"OggS") {
        Some("audio/ogg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        Some("audio/wav")
    } else if bytes.get(4..8) == Some(b"ftyp") {
        Some("audio/mp4")
    } else if bytes.starts_with(b"ID3")
        || matches!(bytes, [0xff, second, ..] if second & 0xe0 == 0xe0)
    {
        // An ID3 tag, or the frame sync of MPEG audio.
        Some("audio/mpeg")
    } else {
        None
    }
}

/// What the soundboard popout shows.
#[derive(Clone, Debug, PartialEq)]
pub struct PickerModel {
    /// Favourites first, then the guild of the channel this client is in, then the other
    /// guilds that have sounds (if the user may use external sounds), the defaults last.
    pub sections: Vec<PickerSection>,
    /// Why no sound can be sent right now; `None` if one can.
    pub blocked: Option<SoundboardBlock>,
    /// How much of the running cooldown is left, counting down every second; see
    /// [`SendCooldown`].
    pub cooldown: Option<Duration>,
}

/// One block of the picker.
#[derive(Clone, Debug, PartialEq)]
pub struct PickerSection {
    pub kind: PickerSectionKind,
    pub sounds: Vec<PickerSound>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerSectionKind {
    /// The starred sounds, in the order they were starred. Always there, even empty.
    Favourites,
    Guild {
        guild_id: Snowflake,
        name: String,
        /// The guild's icon hash.
        icon: Option<String>,
        /// The guild of the channel this client is in. Its section is there even without
        /// sounds; another guild's only with some.
        current: bool,
        /// Where the fetch of the list is; `None` if it was not asked for.
        status: Option<SoundsStatus>,
    },
    /// The built-in sounds. Always there, even empty.
    Defaults,
}

/// A sound in the picker.
#[derive(Clone, Debug, PartialEq)]
pub struct PickerSound {
    pub sound: SoundboardSound,
    /// Starred.
    pub favourite: bool,
}

/// The emoji of a sound someone played, shown over them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveEffect {
    /// Different for every play, so that a view can restart its animation when the same
    /// user plays again.
    pub key: u64,
    /// Who played it.
    pub user_id: Snowflake,
    pub channel_id: Snowflake,
    /// The sound played, and its guild (`None` for a default sound): the popout's tile of
    /// that sound is shown as playing while the effect is.
    pub sound_id: Snowflake,
    pub source_guild_id: Option<Snowflake>,
    /// The sound's name, if its list is loaded.
    pub sound_name: Option<String>,
    pub emoji_id: Option<Snowflake>,
    pub emoji_name: Option<String>,
}

/// Whether the user may use the soundboard where they are: the instance has it (#1407), and
/// the user is in a voice channel, with `CONNECT`, `SPEAK` and `USE_SOUNDBOARD` there.
#[must_use]
pub fn can_use_soundboard(app: &App) -> bool {
    if !app.session.soundboard.is_supported() {
        return false;
    }
    let (Some(user), Some((_, channel_id))) = (app.session.user(), app.voice.live_target()) else {
        return false;
    };
    permissions_in(&app.guilds, &app.channels, user.id, channel_id)
        .contains(Permissions::CONNECT | Permissions::SPEAK | Permissions::USE_SOUNDBOARD)
}

/// Whether the user may edit or delete a sound of `guild_id` (`GuildSoundboardTab.tsx`'s
/// `canModifySound`): with `MANAGE_EXPRESSIONS` in that guild, or with
/// `CREATE_EXPRESSIONS` there for a sound they uploaded themselves. Any guild the user is
/// in, not only the one of the call. `false` for a sound whose list is not loaded, and so
/// for every default sound.
#[must_use]
pub fn can_manage_sound(app: &App, guild_id: Snowflake, sound_id: Snowflake) -> bool {
    let Some(user) = app.session.user() else {
        return false;
    };
    let Some(sound) = app.voice.soundboard.sound(Some(guild_id), sound_id) else {
        return false;
    };
    let permissions = app.guilds.guild_permissions(user.id, guild_id);
    permissions.contains(Permissions::MANAGE_EXPRESSIONS)
        || (permissions.contains(Permissions::CREATE_EXPRESSIONS) && sound.user_id == Some(user.id))
}

/// Whether the user may upload a sound to `guild_id`: `CREATE_EXPRESSIONS` or
/// `MANAGE_EXPRESSIONS` there.
#[must_use]
pub fn can_upload_sound(app: &App, guild_id: Snowflake) -> bool {
    let Some(user) = app.session.user() else {
        return false;
    };
    app.guilds
        .guild_permissions(user.id, guild_id)
        .intersects(Permissions::CREATE_EXPRESSIONS | Permissions::MANAGE_EXPRESSIONS)
}

/// The sounds played in this client's channel whose emoji is still shown (at least
/// 1500 ms, and until 400 ms after the clip), by user id. One per user: playing again
/// replaces it.
#[must_use]
pub fn active_effects(app: &App) -> Vec<ActiveEffect> {
    app.voice
        .soundboard
        .shown
        .values()
        .map(|(effect, _)| effect.clone())
        .collect()
}

/// The soundboard popout (the sections of the original's `SoundboardPicker.tsx`; the search
/// is the view's).
#[must_use]
pub fn soundboard_picker(app: &App) -> PickerModel {
    let machine = &app.machine.voice;
    let soundboard = &app.voice.soundboard;
    let cooldown = soundboard.cooldown_until.map(|cooldown| cooldown.remaining);
    if !app.session.soundboard.is_supported() {
        return PickerModel {
            sections: Vec::new(),
            blocked: Some(SoundboardBlock::Unavailable),
            cooldown,
        };
    }
    let Some(user) = app.session.user() else {
        return PickerModel {
            sections: Vec::new(),
            blocked: Some(SoundboardBlock::NotConnected),
            cooldown,
        };
    };
    let target = app.voice.live_target();
    let current = target.and_then(|(guild_id, _)| guild_id);
    let external = target.is_some_and(|(_, channel_id)| {
        permissions_in(&app.guilds, &app.channels, user.id, channel_id)
            .contains(Permissions::USE_EXTERNAL_SOUNDS)
    });
    let member_of = |guild_id: Snowflake| {
        app.guilds
            .by_id
            .get(&guild_id)
            .is_some_and(|record| !record.unavailable)
    };
    let entry = |sound: &SoundboardSound| PickerSound {
        sound: sound.clone(),
        favourite: soundboard.is_favourite(sound.guild_id, sound.sound_id),
    };

    // Favourites of guilds the user left are skipped; those of other guilds need the
    // permission to use external sounds.
    let favourites = soundboard
        .favourites
        .iter()
        .filter_map(|key| parse_favourite_key(key))
        .filter(|(guild_id, _)| match guild_id {
            None => true,
            Some(guild_id) => Some(*guild_id) == current || (external && member_of(*guild_id)),
        })
        .filter_map(|(guild_id, sound_id)| soundboard.sound(guild_id, sound_id))
        .map(entry)
        .collect();
    let mut sections = vec![PickerSection {
        kind: PickerSectionKind::Favourites,
        sounds: favourites,
    }];

    let guild_section = |guild_id: Snowflake, is_current: bool| {
        let record = app.guilds.by_id.get(&guild_id)?;
        let list = soundboard.by_guild.get(&guild_id);
        Some(PickerSection {
            kind: PickerSectionKind::Guild {
                guild_id,
                name: record.guild.name.clone(),
                icon: record.guild.icon.clone(),
                current: is_current,
                status: list.map(|list| list.status),
            },
            sounds: list
                .map(|list| list.sounds.iter().map(entry).collect())
                .unwrap_or_default(),
        })
    };
    if let Some(section) = current.and_then(|guild_id| guild_section(guild_id, true)) {
        sections.push(section);
    }
    if external {
        sections.extend(
            guild_order(app)
                .into_iter()
                .filter(|guild_id| Some(*guild_id) != current && member_of(*guild_id))
                .filter_map(|guild_id| guild_section(guild_id, false))
                .filter(|section| !section.sounds.is_empty()),
        );
    }
    sections.push(PickerSection {
        kind: PickerSectionKind::Defaults,
        sounds: soundboard.defaults.iter().map(entry).collect(),
    });

    PickerModel {
        sections,
        blocked: app
            .voice
            .soundboard_block(machine, user.id, &app.guilds, &app.channels),
        cooldown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favourite_keys_round_trip() {
        for (guild_id, sound_id) in [
            (Some(Snowflake(12)), Snowflake(34)),
            (None, Snowflake(7)),
            (Some(Snowflake(u64::MAX)), Snowflake(u64::MAX)),
        ] {
            let key = favourite_key(guild_id, sound_id);
            assert_eq!(
                parse_favourite_key(&key),
                Some((guild_id, sound_id)),
                "{key}"
            );
        }
        for key in ["", ":", "1:", ":1", "1:2:3", "default", "+1:2", "1: 2"] {
            assert_eq!(parse_favourite_key(key), None, "{key:?}");
        }
    }

    #[test]
    fn audio_is_told_by_its_first_bytes() {
        assert_eq!(sniff_audio(b"OggS\0\x02"), Some("audio/ogg"));
        assert_eq!(sniff_audio(b"RIFF\0\0\0\0WAVEfmt "), Some("audio/wav"));
        assert_eq!(sniff_audio(b"RIFF\0\0\0\0AVI LIST"), None);
        assert_eq!(sniff_audio(b"\0\0\0\x18ftypmp42"), Some("audio/mp4"));
        assert_eq!(sniff_audio(b"ID3\x03\0"), Some("audio/mpeg"));
        assert_eq!(sniff_audio(&[0xff, 0xf3, 0x44]), Some("audio/mpeg"));
        assert_eq!(sniff_audio(&[0xff]), None);
        assert_eq!(sniff_audio(b""), None);
        assert_eq!(sniff_audio(b"<html>"), None);
    }

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(1_800_000_000_000 + millis).expect("a time")
    }

    #[test]
    fn rate_limit_allows_five_sounds_in_any_two_seconds() {
        let ada = Snowflake(2);
        let mut limit = SoundRateLimit::default();
        // Exactly five pass, at any pace within the window; the sixth does not, and is not
        // counted either.
        for millis in [0, 100, 200, 300, 400] {
            assert_eq!(limit.wait(ada, at(millis)), None, "{millis}");
            assert!(limit.admit(ada, at(millis)), "{millis}");
        }
        assert!(!limit.admit(ada, at(500)));
        assert!(!limit.admit(ada, at(1999)));
        // The wait lasts until the oldest leaves the window.
        assert_eq!(limit.wait(ada, at(500)), Some(Duration::from_millis(1500)));
        assert_eq!(limit.wait(ada, at(1999)), Some(Duration::from_millis(1)));
        // The window slides: 2 s after the first, one more fits, and only one.
        assert_eq!(limit.wait(ada, at(2000)), None);
        assert!(limit.admit(ada, at(2000)));
        assert!(!limit.admit(ada, at(2050)));
        assert!(limit.admit(ada, at(2100)));
        // Long after, a full window again.
        for millis in 0..5 {
            assert!(limit.admit(ada, at(10_000 + millis)));
        }
        assert!(!limit.admit(ada, at(10_005)));
    }

    #[test]
    fn rate_limit_is_per_user() {
        let (ada, bob) = (Snowflake(2), Snowflake(3));
        let mut limit = SoundRateLimit::default();
        for millis in 0..5 {
            assert!(limit.admit(ada, at(millis)));
        }
        assert!(!limit.admit(ada, at(10)));
        for millis in 0..5 {
            assert!(limit.admit(bob, at(10 + millis)), "Bob has his own window");
        }
        assert!(!limit.admit(bob, at(20)));
        assert!(limit.admit(ada, at(2000)));
        assert!(!limit.admit(bob, at(2000)));
    }

    #[test]
    fn rate_limit_survives_a_clock_set_back() {
        let ada = Snowflake(2);
        let mut limit = SoundRateLimit::default();
        for millis in 0..5 {
            assert!(limit.admit(ada, at(60_000 + millis)));
        }
        // The clock went back a minute: the sounds "in the future" do not hold Ada back.
        assert!(limit.admit(ada, at(0)));
        // Nothing is kept for users whose window emptied.
        assert!(limit.admit(Snowflake(3), at(5000)));
        assert_eq!(limit.recent.len(), 1);
    }

    #[test]
    fn names_are_trimmed_and_counted_in_characters() {
        assert_eq!(checked_name("  ok  ").as_deref(), Some("ok"));
        assert_eq!(checked_name("é!").as_deref(), Some("é!"));
        assert_eq!(checked_name("x"), None);
        assert_eq!(
            checked_name(&"é".repeat(32)).map(|name| name.chars().count()),
            Some(32)
        );
        assert_eq!(checked_name(&"é".repeat(33)), None);
    }
}

/// Community settings → Soundboard (`GuildSoundboardTab.tsx`, #1573) of one guild: its
/// sounds as last heard, those the search matches, the slot counter, and what the user
/// may do.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundboardTabModel {
    pub guild_id: Snowflake,
    /// Where the fetch of the list is; `None` before it was asked for.
    pub status: Option<SoundsStatus>,
    /// How many sounds the guild has, against [`MAX_GUILD_SOUNDS`] ("Sound slots").
    pub count: usize,
    pub limit: usize,
    /// `CREATE_EXPRESSIONS`: the slot counter, "Upload sound" and the drop zone show
    /// (`canCreateExpressions`).
    pub can_upload: bool,
    /// The sounds the search matches, best first ([`search_rank`]); all of them, by age,
    /// without a search.
    pub rows: Vec<SoundboardTabRow>,
}

impl SoundboardTabModel {
    /// Every slot is taken: "Upload sound" says so instead of opening anything.
    #[must_use]
    pub fn slots_full(&self) -> bool {
        self.count >= self.limit
    }
}

/// One sound of the tab.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundboardTabRow {
    pub sound: SoundboardSound,
    /// "Uploaded by …": the uploader as the guild names them, when this client knows them
    /// (the original's `Users.getUser`).
    pub uploader: Option<String>,
    /// Edit and delete show: `MANAGE_EXPRESSIONS`, or `CREATE_EXPRESSIONS` for one's own
    /// sound ([`can_manage_sound`]).
    pub can_modify: bool,
}

/// How well `name` matches `query` (`match-sorter`'s main ranks, case-insensitive): `0` the
/// whole name, `1` its start, `2` the start of one of its words, `3` anywhere in it; `None`
/// when it does not hold the query.
#[must_use]
pub fn search_rank(name: &str, query: &str) -> Option<u8> {
    let name = name.to_lowercase();
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Some(0);
    }
    if name == query {
        Some(0)
    } else if name.starts_with(&query) {
        Some(1)
    } else if name
        .split(|c: char| c.is_whitespace() || c == '-' || c == '_')
        .any(|word| word.starts_with(&query))
    {
        Some(2)
    } else if name.contains(&query) {
        Some(3)
    } else {
        None
    }
}

/// The Soundboard tab of `guild_id` for `query` (empty: no search). `None` for a guild the
/// user is not in or may not open the tab of (`settings_tabs`).
#[must_use]
pub fn guild_soundboard_tab(
    app: &App,
    guild_id: Snowflake,
    query: &str,
) -> Option<SoundboardTabModel> {
    use crate::admin::guild::GuildTab;
    if !crate::admin::perms::settings_tabs(app, guild_id).contains(&GuildTab::Soundboard) {
        return None;
    }
    let user = app.session.user()?;
    let list = app.voice.soundboard.by_guild.get(&guild_id);
    let sounds: &[SoundboardSound] = list.map_or(&[], |list| list.sounds.as_slice());
    let mut ranked: Vec<(u8, &SoundboardSound)> = sounds
        .iter()
        .filter_map(|sound| Some((search_rank(&sound.name, query)?, sound)))
        .collect();
    // Stable: a tie keeps the sounds' order.
    ranked.sort_by_key(|(rank, _)| *rank);
    let known = |id: Snowflake| {
        app.users.get(id).is_some()
            || app
                .guilds
                .by_id
                .get(&guild_id)
                .is_some_and(|record| record.members.contains_key(&id))
    };
    let rows = ranked
        .into_iter()
        .map(|(_, sound)| SoundboardTabRow {
            uploader: sound
                .user_id
                .filter(|id| known(*id))
                .map(|id| crate::selectors::members::display_name(app, id, Some(guild_id))),
            can_modify: can_manage_sound(app, guild_id, sound.sound_id),
            sound: sound.clone(),
        })
        .collect();
    Some(SoundboardTabModel {
        guild_id,
        status: list.map(|list| list.status),
        count: sounds.len(),
        limit: MAX_GUILD_SOUNDS,
        can_upload: app
            .guilds
            .guild_permissions(user.id, guild_id)
            .contains(Permissions::CREATE_EXPRESSIONS),
        rows,
    })
}

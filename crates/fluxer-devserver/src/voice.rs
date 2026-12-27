//! Voice without a media server: the voice states of the scenario, op 4 answered with
//! `VOICE_STATE_UPDATE` + `VOICE_SERVER_UPDATE` (a fake endpoint the client's scripted room
//! takes), DM calls, the soundboard and entrance sounds, screen shares (viewer keys checked as
//! the gateway checks them, STREAM per channel, stream previews), and the scripted steps of
//! the scenario's `[voice]` table.
//!
//! Everything here changes shared state, so every dispatch goes out while the lock is held:
//! two gateway sessions always see the changes in the same order.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use fluxer_proto::gateway::voice::{
    CallData, CallDelete, CallVoiceState, GatewayError, GatewayErrorCode, VoiceState,
    VoiceStateUpdateParams,
};
use fluxer_proto::models::soundboard::{
    ENTRANCE_SOUND_MAX_BYTES, ENTRANCE_SOUND_MAX_DURATION, ENTRANCE_SOUND_MAX_PER_USER,
    ENTRANCE_SOUND_MIN_DURATION, ENTRANCE_SOUND_NAME_MAX_CHARS,
};
use fluxer_proto::{
    Channel, ChannelType, CreateSoundboardSoundRequest, EntranceSound, EntranceSoundLibrary,
    EntranceSoundPlay, EntranceSoundRenameRequest, EntranceSoundSelection,
    EntranceSoundUploadRequest, GuildMember, GuildReadyData, PermissionOverwrite, Permissions,
    Snowflake, SoundboardSound, SoundboardSoundDelete, StreamKey, StreamScope, Timestamp,
    UpdateSoundboardSoundRequest, UserPartial, UserRef, VoiceChannelEffectSend,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast;
use tokio::time::Instant;
use url::Url;

use crate::Error;
use crate::chat::Refused;
use crate::scenario::{Broadcast, World};

/// Sends of `send-soundboard-sound` allowed per [`SEND_WINDOW`], as on the real server.
pub(crate) const SENDS_PER_WINDOW: usize = 10;
/// The window of [`SENDS_PER_WINDOW`].
pub(crate) const SEND_WINDOW: Duration = Duration::from_secs(10);
/// Played steps waiting for a slow subscriber before it starts missing them.
const STEP_BACKLOG: usize = 256;
/// Region every call of the devserver is in.
const CALL_REGION: &str = "default";
/// Largest stream preview the API accepts (`STREAM_PREVIEW_MAX_BYTES`).
pub(crate) const PREVIEW_MAX_BYTES: usize = 1_000_000;
/// How long a preview upload URL works (`PREVIEW_UPLOAD_URL_TTL_SECONDS`: one day).
const PREVIEW_UPLOAD_TTL: Duration = Duration::from_secs(86_400);
/// The only preview format (`STREAM_PREVIEW_CONTENT_TYPE_JPEG`).
pub(crate) const JPEG: &str = "image/jpeg";
/// `"type"` of a permission overwrite for a role.
const OVERWRITE_ROLE: u8 = 0;
/// `"type"` of a permission overwrite for a member.
const OVERWRITE_MEMBER: u8 = 1;
/// The user limit of a channel while a camera is on in it (`effective_user_limit`), and the
/// most users with a camera on in one channel (`VOICE_CHANNEL_CAMERA_USER_LIMIT`,
/// `LimitConstants.ts:17`; `check_camera_user_limit`).
pub(crate) const CAMERA_USER_LIMIT: usize = 25;
/// The id of the first made-up member a `fill_cameras` step brings in; the next ones count up.
const FILLER_USER_BASE: u64 = 1_554_240_000_001_000_000;

fn default_endpoint() -> String {
    "fake://room".to_owned()
}

fn default_token() -> String {
    "dev".to_owned()
}

fn yes() -> bool {
    true
}

fn full_volume() -> f64 {
    1.0
}

fn camera_user_limit() -> usize {
    CAMERA_USER_LIMIT
}

/// `[voice]` of a scenario file. Every member is optional; a scenario without the table still
/// answers op 4.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct VoiceConfig {
    /// `endpoint` of `VOICE_SERVER_UPDATE`.
    #[serde(default = "default_endpoint")]
    endpoint: String,
    /// `token` of `VOICE_SERVER_UPDATE`.
    #[serde(default = "default_token")]
    token: String,
    /// `[[voice.sound]]`: soundboard sounds.
    #[serde(default, rename = "sound")]
    sounds: Vec<SoundConfig>,
    /// `[[voice.entrance_sound]]`: the signed-in user's entrance sounds.
    #[serde(default, rename = "entrance_sound")]
    entrance_sounds: Vec<EntranceConfig>,
    /// The instance lets users upload entrance sounds: the limit
    /// `feature_voice_entrance_sounds` is 1 in the discovery document (the server's default
    /// is 0).
    #[serde(default)]
    entrance_sounds_enabled: bool,
    /// Whether this server has the soundboard and says so (#1407). By default as the fork
    /// server today: the routes served, nothing said.
    #[serde(default)]
    soundboard: SoundboardServer,
    /// The first this many `GET /soundboard-default-sounds` answer 502 with an empty body,
    /// as the edge proxy does while the API restarts (#1407).
    #[serde(default)]
    default_sounds_failures: u64,
    /// `[[voice.step]]`: scripted steps.
    #[serde(default, rename = "step")]
    steps: Vec<StepConfig>,
    /// `[[voice.preview]]`: stream previews served from the start.
    #[serde(default, rename = "preview")]
    previews: Vec<PreviewConfig>,
    /// `[[voice.video_device]]`: the cameras and capture cards of the client's machine.
    #[serde(default, rename = "video_device")]
    video_devices: Vec<LocalVideoDevice>,
    /// `[[voice.audio_input]]`: the sound inputs of the client's machine.
    #[serde(default, rename = "audio_input")]
    audio_inputs: Vec<LocalAudioInput>,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            endpoint: default_endpoint(),
            token: default_token(),
            sounds: Vec::new(),
            entrance_sounds: Vec::new(),
            entrance_sounds_enabled: false,
            soundboard: SoundboardServer::default(),
            default_sounds_failures: 0,
            steps: Vec::new(),
            previews: Vec::new(),
            video_devices: Vec::new(),
            audio_inputs: Vec::new(),
        }
    }
}

/// `[voice] soundboard`: what the server says about the soundboard and whether it serves its
/// routes (#1407), for the client's three ways of telling.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SoundboardServer {
    /// `features.soundboard: true` in the discovery document, the routes served (the key
    /// `fixtures/rest/well_known.json` has, which the UI tests read directly).
    Advertised,
    /// The routes served, no key: the fork server before it advertises the soundboard (the
    /// client probes `GET /soundboard-default-sounds` and gets a 200). The default, so that
    /// `--devserver` runs take the path real users take.
    #[default]
    Unadvertised,
    /// `features.soundboard: false`, the routes not served.
    AdvertisedOff,
    /// An upstream server: no key, and every soundboard route answers 404 as an unknown
    /// route does.
    Missing,
}

impl SoundboardServer {
    /// Whether the soundboard routes are served.
    pub(crate) fn serves_routes(self) -> bool {
        matches!(self, Self::Advertised | Self::Unadvertised)
    }

    /// Writes (or removes) `features.soundboard` of the discovery document.
    pub(crate) fn announce(self, well_known: &mut Value) {
        let advertised = match self {
            Self::Advertised => Some(true),
            Self::AdvertisedOff => Some(false),
            Self::Unadvertised | Self::Missing => None,
        };
        if !well_known["features"].is_object() {
            well_known["features"] = json!({});
        }
        let Some(features) = well_known["features"].as_object_mut() else {
            return;
        };
        match advertised {
            Some(value) => {
                features.insert("soundboard".to_owned(), json!(value));
            }
            None => {
                features.remove("soundboard");
            }
        }
    }
}

impl VoiceConfig {
    /// What the scenario's server says about the soundboard (`soundboard`).
    pub(crate) fn soundboard(&self) -> SoundboardServer {
        self.soundboard
    }

    /// How many default-sound lists answer 502 first (`default_sounds_failures`).
    pub(crate) fn default_sounds_failures(&self) -> u64 {
        self.default_sounds_failures
    }

    /// Whether the scenario turns entrance-sound uploads on (`entrance_sounds_enabled`).
    pub(crate) fn entrance_sounds_enabled(&self) -> bool {
        self.entrance_sounds_enabled
    }

    /// The client machine's devices the scenario declares.
    pub(crate) fn local_devices(&self) -> LocalDevices {
        LocalDevices {
            video: self.video_devices.clone(),
            inputs: self.audio_inputs.clone(),
        }
    }
}

/// The devices of the client's machine a scenario declares (`[[voice.video_device]]`,
/// `[[voice.audio_input]]`; the `capture-card` scenario): nothing the server serves, but what
/// the client run with `--devserver <scenario>` gives its fake cameras and virtual sound
/// devices, so that a scenario can stand for a machine with a capture card. A scenario
/// without them declares none, and the client keeps its own fakes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LocalDevices {
    /// The cameras and capture cards, in list order.
    pub video: Vec<LocalVideoDevice>,
    /// The sound inputs, added to the virtual host's own.
    pub inputs: Vec<LocalAudioInput>,
}

impl LocalDevices {
    /// Refuses two devices of one kind with the same id, an empty id or name, and a tone
    /// that is not a sound (a frequency outside 1 Hz–20 kHz, a peak outside 0–1).
    pub(crate) fn check(&self) -> Result<(), String> {
        let mut ids = HashSet::new();
        for (id, name) in self.video.iter().map(|d| (&d.id, &d.name)) {
            if id.is_empty() || name.is_empty() {
                return Err("a video device needs an id and a name".to_owned());
            }
            if !ids.insert(id) {
                return Err(format!("two video devices have the id {id:?}"));
            }
        }
        let mut ids = HashSet::new();
        for input in &self.inputs {
            if input.id.is_empty() || input.name.is_empty() {
                return Err("an audio input needs an id and a name".to_owned());
            }
            if !ids.insert(&input.id) {
                return Err(format!("two audio inputs have the id {:?}", input.id));
            }
            let sound = |[hz, peak]: [f32; 2]| {
                (1.0..=20_000.0).contains(&hz) && (0.0..=1.0).contains(&peak)
            };
            if input
                .tones
                .is_some_and(|tones| !tones.into_iter().all(sound))
            {
                return Err(format!("audio input {:?}: a tone is not a sound", input.id));
            }
        }
        Ok(())
    }
}

/// `[[voice.video_device]]`: a camera or capture card of the client's machine.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalVideoDevice {
    /// The device id, as the platform names it (a udev `by-id` path for a USB card).
    pub id: String,
    /// The name the device lists with.
    pub name: String,
    /// The modes it offers (default: a webcam's).
    #[serde(default)]
    pub modes: FakeModes,
}

/// The mode lists of the client's fake cameras (`flaxative_capture::camera::fake`) a scenario
/// can give a video device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
pub enum FakeModes {
    /// `webcam_modes`: a webcam.
    #[default]
    #[serde(rename = "webcam")]
    Webcam,
    /// `capture_card_modes`: a capture card with 1080p60 and 4K30.
    #[serde(rename = "capture_card")]
    CaptureCard,
    /// `capture_card_mjpeg_1080p60_modes`: a USB 2 card, MJPEG only.
    #[serde(rename = "capture_card_mjpeg_1080p60")]
    CaptureCardMjpeg1080p60,
    /// `capture_card_usb3_modes`: a USB 3 card, NV12 up to 1080p60 and MJPEG 4K.
    #[serde(rename = "capture_card_usb3")]
    CaptureCardUsb3,
    /// `capture_card_1080p30_modes`: a card that reaches 30 frames a second only.
    #[serde(rename = "capture_card_1080p30")]
    CaptureCard1080p30,
}

/// `[[voice.audio_input]]`: a sound input of the client's machine.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalAudioInput {
    /// The device id, as the platform names it (a PipeWire node name).
    pub id: String,
    /// The name the device lists with.
    pub name: String,
    /// A stereo input playing a tone per channel, `[left, right]`, each `[frequency in Hz,
    /// peak 0–1]` (a capture card's sound); `None`: an ordinary microphone.
    #[serde(default)]
    pub tones: Option<[[f32; 2]; 2]>,
}

/// Sets the limit `feature_voice_entrance_sounds` to 1 in the `default` rule of the
/// discovery document's `limits` (`LimitConfigService`'s wire format), adding the rule when
/// there is none.
pub(crate) fn enable_entrance_sounds(well_known: &mut Value) {
    let limits = &mut well_known["limits"];
    if !limits["rules"].is_array() {
        limits["rules"] = json!([]);
    }
    let Some(rules) = limits["rules"].as_array_mut() else {
        return;
    };
    let index = match rules.iter().position(|rule| rule["id"] == "default") {
        Some(index) => index,
        None => {
            rules.push(json!({"id": "default", "overrides": {}}));
            rules.len() - 1
        }
    };
    rules[index]["overrides"][fluxer_proto::limits::FEATURE_VOICE_ENTRANCE_SOUNDS] = json!(1);
}

/// `[[voice.preview]]`: the preview `GET /streams/{stream_key}/preview` serves until someone
/// uploads a newer one.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewConfig {
    stream_key: StreamKey,
    /// A JPEG in `fixtures/media`.
    file: String,
}

/// `[[voice.sound]]`: a soundboard sound; a default sound when it has no `guild_id`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SoundConfig {
    sound_id: Snowflake,
    #[serde(default)]
    guild_id: Option<Snowflake>,
    name: String,
    #[serde(default = "full_volume")]
    volume: f64,
    #[serde(default)]
    emoji_id: Option<Snowflake>,
    #[serde(default)]
    emoji_name: Option<String>,
    #[serde(default)]
    user_id: Option<Snowflake>,
    /// A clip in `fixtures/media`.
    file: String,
    #[serde(default)]
    duration_ms: u64,
}

/// `[[voice.entrance_sound]]`: one sound of the signed-in user's entrance-sound library.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntranceConfig {
    id: Snowflake,
    name: String,
    hash: String,
    /// A clip in `fixtures/media`.
    file: String,
    #[serde(default)]
    duration_ms: u64,
    /// Selections pointing at the sound: `"global"` or `"guild:<id>"`.
    #[serde(default)]
    scopes: Vec<String>,
}

/// `[[voice.step]]`: a step, with the name a test triggers it by and when the timeline plays
/// it.
#[derive(Clone, Debug, Deserialize)]
struct StepConfig {
    #[serde(default)]
    name: Option<String>,
    /// Milliseconds after the first `READY` of the server; absent: only on request.
    #[serde(default)]
    after_ms: Option<u64>,
    /// Played again this often after `after_ms` (at least 100 ms), until the server stops;
    /// absent: once. A step that cannot be played at a turn (its user not in voice) is
    /// skipped for that turn.
    #[serde(default)]
    every_ms: Option<u64>,
    #[serde(flatten)]
    step: VoiceStep,
}

/// The shortest period of a repeated step.
const MIN_STEP_PERIOD: Duration = Duration::from_millis(100);

/// One scripted voice step: what another member does in voice. In a scenario file it is a
/// `[[voice.step]]` whose `kind` is the variant in snake case (`effect_send`, ...).
///
/// A member that is left out is resolved when the step is played: `connection_id` to the
/// user's first voice connection, `channel_id` to the channel it is in. Subscribers
/// ([`VoiceScript::subscribe`](crate::VoiceScript::subscribe)) receive the resolved step.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum VoiceStep {
    /// The user starts (or stops) talking. Speaking travels over the media connection, so
    /// nothing is sent on the gateway: the step only reaches subscribers (the fake room of
    /// `--devserver voice`).
    Speak {
        /// Who.
        user_id: Snowflake,
        /// Which of their connections; default: the first.
        #[serde(default)]
        connection_id: Option<String>,
        /// Talking or not (default `true`).
        #[serde(default = "yes")]
        speaking: bool,
    },
    /// The user changes their own mute and deafen flags: a `VOICE_STATE_UPDATE`.
    Mute {
        /// Who.
        user_id: Snowflake,
        /// Which of their connections; default: the first.
        #[serde(default)]
        connection_id: Option<String>,
        /// Muted (default `true`).
        #[serde(default = "yes")]
        self_mute: bool,
        /// Deafened (default `false`).
        #[serde(default)]
        self_deaf: bool,
    },
    /// The user joins a guild voice channel: a `VOICE_STATE_UPDATE`.
    Join {
        /// Who.
        user_id: Snowflake,
        /// The voice channel.
        channel_id: Snowflake,
        /// The new connection's id; default: one made up by the server.
        #[serde(default)]
        connection_id: Option<String>,
        /// Joins muted.
        #[serde(default)]
        self_mute: bool,
        /// Joins deafened.
        #[serde(default)]
        self_deaf: bool,
    },
    /// The user leaves voice: a `VOICE_STATE_UPDATE` with no channel.
    Leave {
        /// Who.
        user_id: Snowflake,
        /// Which of their connections; default: the first.
        #[serde(default)]
        connection_id: Option<String>,
    },
    /// The user plays a soundboard sound: a `VOICE_CHANNEL_EFFECT_SEND`.
    EffectSend {
        /// Who.
        user_id: Snowflake,
        /// Where; default: the channel the user is in.
        #[serde(default)]
        channel_id: Option<Snowflake>,
        /// A sound of the scenario.
        sound_id: Snowflake,
    },
    /// The user's entrance sound plays: an `ENTRANCE_SOUND_PLAY`.
    EntranceSound {
        /// Who.
        user_id: Snowflake,
        /// Where; default: the channel the user is in.
        #[serde(default)]
        channel_id: Option<Snowflake>,
        /// An entrance sound of the scenario.
        sound_id: Snowflake,
    },
    /// The user calls the signed-in user in a DM: a `CALL_CREATE` ringing everyone else.
    CallCreate {
        /// The DM.
        channel_id: Snowflake,
        /// The caller.
        user_id: Snowflake,
    },
    /// The user goes live in the channel they are in: a `VOICE_STATE_UPDATE` with
    /// `self_stream` and their own stream key added to their `viewer_stream_keys`, as the
    /// original client does. Refused without STREAM there.
    StartStream {
        /// Who.
        user_id: Snowflake,
        /// Which of their connections; default: the first.
        #[serde(default)]
        connection_id: Option<String>,
    },
    /// The user stops their screen share: `self_stream` off and their own key removed.
    StopStream {
        /// Who.
        user_id: Snowflake,
        /// Which of their connections; default: the first.
        #[serde(default)]
        connection_id: Option<String>,
    },
    /// The user starts watching a stream in their channel: its key is added to their
    /// `viewer_stream_keys`.
    ViewerJoin {
        /// The viewer.
        user_id: Snowflake,
        /// The viewer's connection; default: the first.
        #[serde(default)]
        connection_id: Option<String>,
        /// The streamer.
        streamer_id: Snowflake,
        /// The streamer's connection; default: the first.
        #[serde(default)]
        streamer_connection_id: Option<String>,
    },
    /// The user stops watching a stream: its key leaves their `viewer_stream_keys`.
    ViewerLeave {
        /// The viewer.
        user_id: Snowflake,
        /// The viewer's connection; default: the first.
        #[serde(default)]
        connection_id: Option<String>,
        /// The streamer.
        streamer_id: Snowflake,
        /// The streamer's connection; default: the first.
        #[serde(default)]
        streamer_connection_id: Option<String>,
    },
    /// A moderator takes STREAM away from `@everyone` in a guild voice channel: a
    /// `CHANNEL_UPDATE` with the new overwrite, then, as the gateway does on a permission
    /// change, a `VOICE_STATE_UPDATE` with `self_stream` and `self_video` off for everyone
    /// there who was sharing and no longer may (the signed-in user included).
    RevokeStreamPermission {
        /// The voice channel.
        channel_id: Snowflake,
    },
    /// The user turns their camera on in the channel they are in: a `VOICE_STATE_UPDATE`
    /// with `self_video`. Refused without STREAM there, and when it would make more than 25
    /// users with a camera on in a guild channel, as the gateway refuses an op 4.
    StartCamera {
        /// Who.
        user_id: Snowflake,
        /// Which of their connections; default: the first.
        #[serde(default)]
        connection_id: Option<String>,
    },
    /// The user turns their camera off: `self_video` off.
    StopCamera {
        /// Who.
        user_id: Snowflake,
        /// Which of their connections; default: the first.
        #[serde(default)]
        connection_id: Option<String>,
    },
    /// Fills a guild voice channel with made-up members (`guestNN`, one connection each):
    /// the ones an earlier fill brought into the channel leave, then new ones join until
    /// `count` users other than the signed-in user are in it, counting with `camera` only
    /// the users whose camera is on (and the new members join with it on). `count = 25` with
    /// `camera` makes the signed-in user's next camera the 26th; `count = 26` without makes
    /// the channel hold more than 25 participants; `count = 0` only clears. Scripted members
    /// are not held to the channel's user limit.
    FillCameras {
        /// The voice channel.
        channel_id: Snowflake,
        /// How many users other than the signed-in user (default 25).
        #[serde(default = "camera_user_limit")]
        count: usize,
        /// Count, and bring in, users with their camera on (default `true`).
        #[serde(default = "yes")]
        camera: bool,
    },
    /// Several steps played at once, in order, as when many members change in one go (a
    /// network blip on their side). Subscribers receive each step, resolved, and not the group;
    /// the first step that cannot be played stops the rest. In a scenario file the steps are
    /// `[[voice.step.steps]]` tables.
    Together {
        /// The steps.
        steps: Vec<VoiceStep>,
    },
    /// The signed-in user's media connection drops (`connected = false`: the room starts
    /// reconnecting) or comes back. Media travels outside the gateway, so nothing is sent on
    /// it: the step only reaches subscribers (the fake room). Needs the signed-in user in voice.
    MediaConnection {
        /// Connected again (`true`) or dropped (`false`).
        connected: bool,
    },
}

impl VoiceStep {
    /// The user the step is about; `None` for a step about a channel.
    #[must_use]
    pub fn user_id(&self) -> Option<Snowflake> {
        match self {
            Self::Speak { user_id, .. }
            | Self::Mute { user_id, .. }
            | Self::Join { user_id, .. }
            | Self::Leave { user_id, .. }
            | Self::EffectSend { user_id, .. }
            | Self::EntranceSound { user_id, .. }
            | Self::CallCreate { user_id, .. }
            | Self::StartStream { user_id, .. }
            | Self::StopStream { user_id, .. }
            | Self::ViewerJoin { user_id, .. }
            | Self::ViewerLeave { user_id, .. }
            | Self::StartCamera { user_id, .. }
            | Self::StopCamera { user_id, .. } => Some(*user_id),
            Self::RevokeStreamPermission { .. }
            | Self::FillCameras { .. }
            | Self::Together { .. }
            | Self::MediaConnection { .. } => None,
        }
    }
}

/// A screen share going on right now ([`VoiceScript::streams`](crate::VoiceScript::streams)):
/// a connection with `self_stream`. The fake voice room of `--devserver screenshare` publishes
/// a test-pattern `screen_share` track (and a `screen_share_audio` tone) for each one that is
/// not the signed-in user's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveStream {
    /// The streamer.
    pub user_id: Snowflake,
    /// The guild; `None` in a DM call.
    pub guild_id: Option<Snowflake>,
    /// The voice channel or DM.
    pub channel_id: Snowflake,
    /// The streaming connection.
    pub connection_id: String,
    /// The stream's key.
    pub key: StreamKey,
    /// How many other connections list the key in their `viewer_stream_keys`.
    pub viewers: usize,
}

impl LiveStream {
    /// The streamer's LiveKit identity, `user_<user>_<connection>` as the server mints it.
    #[must_use]
    pub fn identity(&self) -> String {
        format!("user_{}_{}", self.user_id.0, self.connection_id)
    }
}

/// A camera that is on right now ([`VoiceScript::cameras`](crate::VoiceScript::cameras)): a
/// connection with `self_video`. The fake voice room of `--devserver` publishes a test-pattern
/// `camera` track for each one that is not the signed-in user's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveCamera {
    /// Whose camera.
    pub user_id: Snowflake,
    /// The guild; `None` in a DM call.
    pub guild_id: Option<Snowflake>,
    /// The voice channel or DM.
    pub channel_id: Snowflake,
    /// The connection with the camera on.
    pub connection_id: String,
}

impl LiveCamera {
    /// The connection's LiveKit identity, `user_<user>_<connection>` as the server mints it.
    #[must_use]
    pub fn identity(&self) -> String {
        format!("user_{}_{}", self.user_id.0, self.connection_id)
    }
}

/// Why a [`VoiceStep`] could not be played.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum VoiceScriptError {
    /// No step of the scenario has this name.
    #[error("the scenario has no voice step named {0:?}")]
    UnknownStep(String),
    /// The user has no voice connection (or not the one the step names).
    #[error("user {0} is not in voice")]
    NotInVoice(Snowflake),
    /// The sound is not one of the scenario.
    #[error("sound {0} is not in the scenario")]
    UnknownSound(Snowflake),
    /// The channel is not a guild voice channel of the scenario.
    #[error("channel {0} is not a voice channel")]
    NotAVoiceChannel(Snowflake),
    /// The channel is not a DM of the scenario.
    #[error("channel {0} is not a DM")]
    NotADm(Snowflake),
    /// The user may not stream in this channel (no STREAM).
    #[error("streaming is not allowed in channel {0}")]
    NoStreamPermission(Snowflake),
    /// The viewer and the streamer are not in the same channel: the gateway would refuse the
    /// key.
    #[error("user {0} is not in the viewer's channel")]
    NotInSameChannel(Snowflake),
    /// The channel already has 25 users with a camera on (`VOICE_CAMERA_USER_LIMIT`).
    #[error("channel {0} has the most cameras it may have")]
    CameraUserLimit(Snowflake),
}

/// What kind of channel an id is, as far as voice cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// A voice channel of this guild.
    Voice(Snowflake),
    /// A DM or group DM.
    Dm,
    /// Something else that exists.
    Other,
}

/// A clip served at `/media/<name>`.
#[derive(Clone, Debug)]
pub(crate) struct Clip {
    pub(crate) content_type: String,
    pub(crate) bytes: Arc<[u8]>,
}

/// A voice connection and the gateway session that owns it (`None`: a scripted member).
#[derive(Clone, Debug)]
struct Connection {
    state: VoiceState,
    session: Option<u64>,
}

/// A DM call.
#[derive(Clone, Debug, Default)]
struct Call {
    ringing: Vec<Snowflake>,
    participants: Vec<CallVoiceState>,
}

/// What changes while the server runs.
#[derive(Debug, Default)]
struct Mutable {
    connections: Vec<Connection>,
    /// Server mute and deafen set by moderation, by guild and member.
    moderated: HashMap<(Snowflake, Snowflake), (bool, bool)>,
    guild_sounds: Vec<SoundboardSound>,
    calls: BTreeMap<Snowflake, Call>,
    /// When the signed-in user's last soundboard sends went through.
    sends: VecDeque<Instant>,
    /// Clips uploaded with new sounds, by media name.
    uploads: HashMap<String, Clip>,
    /// The signed-in user's entrance sounds and their selections, one per scope.
    library: EntranceSoundLibrary,
    /// A real media server set with [`Voice::set_media_server`]: `(endpoint, token)`.
    media_server: Option<(String, String)>,
    /// Every guild channel, by id: their permission overwrites change while the server runs.
    channels: HashMap<Snowflake, Channel>,
    /// The latest preview of each stream, by key.
    previews: HashMap<String, Arc<[u8]>>,
    /// Upload URLs handed out: the token in the URL, the key it uploads to and when it
    /// expires.
    upload_urls: HashMap<String, (String, Instant)>,
    /// The connections of the made-up members `fill_cameras` brought in.
    fillers: HashSet<String>,
    /// How many made-up members `fill_cameras` has brought in so far.
    fillers_made: u64,
}

/// `viewer_stream_keys` of an op 4 as the gateway reads it: the field left out keeps the
/// list, `null` clears it, a list replaces it, and anything else is refused.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ViewerKeys {
    Keep,
    Clear,
    List(Vec<Value>),
    Invalid,
}

impl ViewerKeys {
    /// Takes `viewer_stream_keys` out of the op 4's `d`, so that the rest reads as
    /// [`VoiceStateUpdateParams`].
    pub(crate) fn take(d: &mut Value) -> Self {
        let Some(raw) = d
            .as_object_mut()
            .and_then(|d| d.remove("viewer_stream_keys"))
        else {
            return Self::Keep;
        };
        match raw {
            Value::Null => Self::Clear,
            Value::Array(keys) => Self::List(keys),
            _ => Self::Invalid,
        }
    }
}

/// The voice fields of a member `PATCH` (`MemberVoicePatch`): only those sent are set.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MemberVoice {
    pub(crate) mute: Option<bool>,
    pub(crate) deaf: Option<bool>,
    /// `Some(None)`: `channel_id: null`, a disconnect.
    pub(crate) channel: Option<Option<Snowflake>>,
    pub(crate) connection_id: Option<String>,
}

/// A REST request the server refuses.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Refusal {
    Status(u16, &'static str, &'static str),
    RateLimited(Duration),
}

/// A refused entrance-sound request: the service's `InputValidationError`, a 400
/// `INVALID_FORM_BODY` whose `errors[0]` names the field, the code and its message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EntranceRefusal {
    pub(crate) path: &'static str,
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl EntranceRefusal {
    fn new(path: &'static str, code: &'static str, message: String) -> Self {
        Self {
            path,
            code,
            message,
        }
    }
}

/// Voice of one server: its fixed data and its live state.
#[derive(Debug)]
pub(crate) struct Voice {
    endpoint: String,
    token: String,
    me: Snowflake,
    /// `<instance>/media/`.
    media_base: Url,
    /// `<instance>/stream-previews/`: where preview upload URLs point.
    upload_base: Url,
    places: HashMap<Snowflake, Place>,
    guilds: HashSet<Snowflake>,
    /// Recipients of each DM, the signed-in user excluded.
    recipients: HashMap<Snowflake, Vec<Snowflake>>,
    members: HashMap<(Snowflake, Snowflake), GuildMember>,
    /// The owner of each guild.
    owners: HashMap<Snowflake, Snowflake>,
    /// The permissions of each role, by guild and role (`@everyone` has the guild's id).
    roles: HashMap<Snowflake, HashMap<Snowflake, Permissions>>,
    default_sounds: Vec<SoundboardSound>,
    clips: HashMap<String, Clip>,
    steps: Vec<StepConfig>,
    /// The client machine's devices the scenario declares.
    local_devices: LocalDevices,
    dispatches: broadcast::Sender<Broadcast>,
    played: broadcast::Sender<VoiceStep>,
    timeline_started: AtomicBool,
    next_id: AtomicU64,
    mutable: Mutex<Mutable>,
    /// The guilds the administration routes changed, as they are now (#723): their
    /// permissions are computed from these instead of the fixtures'.
    administered: Mutex<HashMap<Snowflake, AdminAccess>>,
}

/// A guild as the administration state has it (`AdminState::view`) and its channels as
/// they are now, for the permission checks (#723).
#[derive(Debug)]
struct AdminAccess {
    view: Value,
    channels: HashMap<Snowflake, Value>,
}

/// The channels, members and voice states the voice side needs from `READY` and the timeline.
#[derive(Debug, Default)]
pub(crate) struct Directory {
    places: HashMap<Snowflake, Place>,
    guilds: HashSet<Snowflake>,
    recipients: HashMap<Snowflake, Vec<Snowflake>>,
    members: HashMap<(Snowflake, Snowflake), GuildMember>,
    owners: HashMap<Snowflake, Snowflake>,
    roles: HashMap<Snowflake, HashMap<Snowflake, Permissions>>,
    channels: HashMap<Snowflake, Channel>,
    states: Vec<VoiceState>,
}

impl Directory {
    /// Records a guild of `READY` or of a `GUILD_CREATE`.
    pub(crate) fn guild(&mut self, guild: &GuildReadyData) {
        self.guilds.insert(guild.id);
        if let Some(properties) = &guild.properties {
            self.owners.insert(guild.id, properties.owner_id);
        }
        self.roles.insert(
            guild.id,
            guild
                .roles
                .iter()
                .map(|role| (role.id, role.permissions))
                .collect(),
        );
        for channel in &guild.channels {
            let place = if channel.r#type == ChannelType::GuildVoice {
                Place::Voice(guild.id)
            } else {
                Place::Other
            };
            self.places.insert(channel.id, place);
            let mut channel = channel.clone();
            channel.guild_id = Some(guild.id);
            self.channels.insert(channel.id, channel);
        }
        for member in &guild.members {
            self.members
                .insert((guild.id, member.user.id()), member.clone());
        }
        for state in &guild.voice_states {
            self.states
                .retain(|known| known.connection_id != state.connection_id);
            let mut state = state.clone();
            state.guild_id = Some(guild.id);
            self.states.push(state);
        }
    }

    /// Records a DM of `READY`.
    pub(crate) fn dm(&mut self, channel: &fluxer_proto::Channel, me: Snowflake) {
        self.places.insert(channel.id, Place::Dm);
        let recipients = channel
            .recipients
            .iter()
            .map(|user| user.id)
            .filter(|user| *user != me)
            .collect();
        self.recipients.insert(channel.id, recipients);
    }
}

impl Voice {
    /// Builds the voice side from the scenario's `[voice]` table.
    pub(crate) fn load(
        fixtures_dir: &Path,
        scenario_path: &Path,
        config: VoiceConfig,
        directory: Directory,
        me: Snowflake,
        instance: &Url,
        dispatches: broadcast::Sender<Broadcast>,
    ) -> Result<Self, Error> {
        let join = |path: &str| {
            instance.join(path).map_err(|error| Error::Fixture {
                path: scenario_path.to_owned(),
                reason: error.to_string(),
            })
        };
        let media_base = join("media/")?;
        let upload_base = join("stream-previews/")?;
        let mut clips = HashMap::new();
        let mut clip = |file: &str| -> Result<Clip, Error> {
            if let Some(clip) = clips.get(file) {
                return Ok(Clip::clone(clip));
            }
            let valid = !file.is_empty()
                && file
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                && !file.starts_with('.');
            if !valid {
                return Err(Error::Fixture {
                    path: scenario_path.to_owned(),
                    reason: format!("{file:?} is not a file name in fixtures/media"),
                });
            }
            let path = fixtures_dir.join("media").join(file);
            let bytes = std::fs::read(&path).map_err(|source| Error::Read { path, source })?;
            let clip = Clip {
                content_type: content_type(file).to_owned(),
                bytes: bytes.into(),
            };
            clips.insert(file.to_owned(), clip.clone());
            Ok(clip)
        };

        let mut default_sounds = Vec::new();
        let mut guild_sounds = Vec::new();
        for sound in &config.sounds {
            let served = clip(&sound.file)?;
            let typed = SoundboardSound {
                sound_id: sound.sound_id,
                guild_id: sound.guild_id,
                name: sound.name.clone(),
                volume: sound.volume,
                emoji_id: sound.emoji_id,
                emoji_name: sound.emoji_name.clone(),
                user_id: sound.user_id,
                available: true,
                duration_ms: sound.duration_ms,
                content_type: Some(served.content_type),
                url: Some(media_url(&media_base, &sound.file)),
            };
            match sound.guild_id {
                Some(guild) if directory.guilds.contains(&guild) => guild_sounds.push(typed),
                Some(guild) => {
                    return Err(Error::Fixture {
                        path: scenario_path.to_owned(),
                        reason: format!("sound {}: guild {guild} is not in READY", sound.sound_id),
                    });
                }
                None => default_sounds.push(typed),
            }
        }

        let mut library = EntranceSoundLibrary::default();
        for sound in &config.entrance_sounds {
            let served = clip(&sound.file)?;
            library.sounds.push(EntranceSound {
                id: sound.id,
                name: sound.name.clone(),
                hash: sound.hash.clone(),
                extension: sound
                    .file
                    .rsplit_once('.')
                    .map_or("", |(_, extension)| extension)
                    .to_owned(),
                content_type: served.content_type,
                duration_ms: sound.duration_ms,
                size_bytes: u64::try_from(served.bytes.len()).unwrap_or(u64::MAX),
                url: media_url(&media_base, &sound.file),
                created_at: sound.id.timestamp(),
            });
            for scope in &sound.scopes {
                library.selections.push(EntranceSoundSelection {
                    scope_id: scope.clone(),
                    sound_id: sound.id,
                });
            }
        }

        let mut previews = HashMap::new();
        for preview in &config.previews {
            if !preview.stream_key.is_sendable() {
                return Err(Error::Fixture {
                    path: scenario_path.to_owned(),
                    reason: format!("preview: {} is not a stream key", preview.stream_key),
                });
            }
            let served = clip(&preview.file)?;
            if !looks_like_jpeg(&served.bytes) {
                return Err(Error::Fixture {
                    path: scenario_path.to_owned(),
                    reason: format!("preview: {} is not a JPEG", preview.file),
                });
            }
            previews.insert(preview.stream_key.to_string(), served.bytes);
        }

        let local_devices = config.local_devices();
        local_devices.check().map_err(|reason| Error::Fixture {
            path: scenario_path.to_owned(),
            reason,
        })?;

        let mut names = HashSet::new();
        for step in &config.steps {
            if let Some(name) = &step.name
                && !names.insert(name.clone())
            {
                return Err(Error::Fixture {
                    path: scenario_path.to_owned(),
                    reason: format!("two voice steps are named {name:?}"),
                });
            }
        }

        let connections = directory
            .states
            .into_iter()
            .map(|state| Connection {
                state,
                session: None,
            })
            .collect();
        let (played, _) = broadcast::channel(STEP_BACKLOG);
        Ok(Self {
            endpoint: config.endpoint,
            token: config.token,
            me,
            media_base,
            upload_base,
            places: directory.places,
            guilds: directory.guilds,
            recipients: directory.recipients,
            members: directory.members,
            owners: directory.owners,
            roles: directory.roles,
            default_sounds,
            clips,
            steps: config.steps,
            local_devices,
            dispatches,
            played,
            timeline_started: AtomicBool::new(false),
            next_id: AtomicU64::new(1),
            administered: Mutex::new(HashMap::new()),
            mutable: Mutex::new(Mutable {
                connections,
                guild_sounds,
                library,
                channels: directory.channels,
                previews,
                ..Mutable::default()
            }),
        })
    }

    // ---- the gateway side -------------------------------------------------------------

    /// The voice states of `guild`, for its entry in `READY`.
    pub(crate) fn guild_states(&self, guild: Snowflake) -> Vec<VoiceState> {
        self.lock()
            .connections
            .iter()
            .filter(|connection| connection.state.guild_id == Some(guild))
            .map(|connection| connection.state.clone())
            .collect()
    }

    /// Op 4 of gateway session `session`, with its `viewer_stream_keys` read apart. A refusal
    /// is the gateway error to send back to that session; everything else goes out as
    /// dispatches. A refused op 4 changes nothing.
    pub(crate) fn op4(
        &self,
        session: u64,
        params: VoiceStateUpdateParams,
        viewer_keys: ViewerKeys,
    ) -> Result<(), GatewayError> {
        let mut mutable = self.lock();
        let Some(channel) = params.channel_id else {
            return self.leave_op4(&mut mutable, session, &params);
        };
        let guild = match self.places.get(&channel) {
            None => return Err(refused(GatewayErrorCode::VoiceChannelNotFound)),
            Some(Place::Other) => return Err(refused(GatewayErrorCode::VoiceInvalidChannelType)),
            Some(Place::Voice(guild)) => {
                if params.guild_id.is_some_and(|asked| asked != *guild) {
                    return Err(refused(GatewayErrorCode::VoiceChannelNotFound));
                }
                Some(*guild)
            }
            Some(Place::Dm) => {
                if params.guild_id.is_some() {
                    return Err(refused(GatewayErrorCode::VoiceInvalidChannelType));
                }
                None
            }
        };

        // Everything is checked before anything changes: one bad key fails the whole op 4.
        let existing = match &params.connection_id {
            Some(id) => {
                let Some(at) = mutable.connections.iter().position(|connection| {
                    connection.state.connection_id == *id && connection.state.user_id == self.me
                }) else {
                    return Err(refused(GatewayErrorCode::VoiceConnectionNotFound));
                };
                Some(at)
            }
            None => None,
        };
        let before = existing.and_then(|at| mutable.connections[at].state.channel_id);
        let moving = existing.is_some() && before != Some(channel);
        // The gateway checks the user limit of a channel being entered
        // (`guild_voice_permissions.erl:59-121`), not of one the connection stays in.
        if (existing.is_none() || moving) && !self.has_room(&mutable, channel) {
            return Err(refused(GatewayErrorCode::VoiceChannelFull));
        }
        // The camera limit is checked on what the op 4 asks for, before STREAM strips it, and
        // before the viewer keys (`check_camera_and_viewer`).
        if params.self_video && !self.camera_fits(&mutable, self.me, channel) {
            return Err(refused(GatewayErrorCode::VoiceCameraUserLimit));
        }
        // The gateway checks the keys against the target channel before it looks at a move,
        // so a move carrying a bad key is refused whole; an accepted move starts with none.
        let kept = existing
            .and_then(|at| mutable.connections[at].state.viewer_stream_keys.clone())
            .unwrap_or_default();
        let resolved =
            resolve_viewer_keys(&mutable, viewer_keys, kept, guild, channel).map_err(refused)?;
        let viewer_stream_keys = if moving { Vec::new() } else { resolved };
        // The gateway turns both off without STREAM.
        let may_stream = self.may_stream(&mutable, self.me, channel);
        let self_stream = params.self_stream && may_stream;
        let self_video = params.self_video && may_stream;

        let (state, moved_from) = match existing {
            Some(at) => {
                let connection = &mut mutable.connections[at];
                let state = &mut connection.state;
                state.guild_id = guild;
                state.channel_id = Some(channel);
                state.self_mute = params.self_mute;
                state.self_deaf = params.self_deaf;
                state.self_video = self_video;
                state.self_stream = self_stream;
                state.viewer_stream_keys = Some(viewer_stream_keys);
                state.version = Some(state.version.map_or(0, |version| version + 1));
                state.member = guild.and_then(|guild| self.member(guild, self.me));
                connection.session = Some(session);
                (state.clone(), moving.then_some(before))
            }
            None => {
                let state = VoiceState {
                    guild_id: guild,
                    channel_id: Some(channel),
                    user_id: self.me,
                    connection_id: self.new_connection_id(),
                    session_id: Some(session_name(session)),
                    is_mobile: false,
                    mute: false,
                    deaf: false,
                    self_mute: params.self_mute,
                    self_deaf: params.self_deaf,
                    self_video,
                    self_stream,
                    viewer_stream_keys: Some(viewer_stream_keys),
                    suppress: false,
                    member: guild.and_then(|guild| self.member(guild, self.me)),
                    e2ee_capable: false,
                    p2p: false,
                    version: Some(0),
                };
                mutable.connections.push(Connection {
                    state: state.clone(),
                    session: Some(session),
                });
                (state, Some(None))
            }
        };

        let (endpoint, token, real) = match &mutable.media_server {
            Some((endpoint, token)) => (endpoint.clone(), token.clone(), true),
            None => (self.endpoint.clone(), self.token.clone(), false),
        };
        let server_update = json!({
            "token": token,
            "endpoint": endpoint,
            "connection_id": state.connection_id,
            "guild_id": guild,
            "channel_id": channel,
        });
        // A connection of a guild moved by its own op 4 to another channel of the guild: the
        // gateway takes it out of the channel it comes from first and tells everyone
        // (`guild_voice_connection_move.erl`, `disconnect_old_connection`: the state with
        // `channel_id: null`), answers with `VOICE_SERVER_UPDATE` for the new channel under
        // the same connection id, and announces the state in the new channel once the media
        // server saw the client there (issue #1540).
        if let Some(Some(before)) = moved_from
            && guild.is_some()
        {
            let mut left = state.clone();
            left.channel_id = None;
            self.send_state(&left);
            self.send(Some(session), "VOICE_SERVER_UPDATE", server_update);
            self.send_state(&state);
            self.left_call(&mut mutable, before, self.me);
            return Ok(());
        }
        // The real server answers a join with `VOICE_SERVER_UPDATE` alone and announces the
        // connection's voice state only once the media server confirmed it; with a real media
        // server the dispatches go out in that order.
        if !real {
            self.send_state(&state);
        }
        if let Some(before) = moved_from {
            self.send(Some(session), "VOICE_SERVER_UPDATE", server_update);
            if let Some(before) = before {
                self.left_call(&mut mutable, before, self.me);
            }
        }
        if real {
            self.send_state(&state);
        }
        if guild.is_none() {
            self.joined_call(&mut mutable, &state);
        }
        Ok(())
    }

    /// Whether the signed-in user may enter `channel` (`check_effective_limit`): fewer other
    /// users in it than its `user_limit` (0 or none: no limit), at most 25 while a camera is
    /// on in it.
    fn has_room(&self, mutable: &Mutable, channel: Snowflake) -> bool {
        let limit = mutable
            .channels
            .get(&channel)
            .and_then(|channel| channel.user_limit)
            .map_or(0, usize::from);
        let inside = || {
            mutable
                .connections
                .iter()
                .filter(move |connection| connection.state.channel_id == Some(channel))
        };
        let camera = inside().any(|connection| connection.state.self_video);
        let limit = match (limit, camera) {
            (0, false) => return true,
            (0, true) => CAMERA_USER_LIMIT,
            (limit, true) => limit.min(CAMERA_USER_LIMIT),
            (limit, false) => limit,
        };
        let users: HashSet<Snowflake> = inside()
            .map(|connection| connection.state.user_id)
            .collect();
        let others = users.len() - usize::from(users.contains(&self.me));
        others < limit
    }

    /// Whether `user` may have a camera on in `channel` (`check_camera_user_limit`): the
    /// distinct users with `self_video` there, `user` added, are at most 25. Each user counts
    /// once, however many of their connections have a camera on. Only guild voice channels are
    /// limited, as on the gateway (DM calls do not go through that check).
    fn camera_fits(&self, mutable: &Mutable, user: Snowflake, channel: Snowflake) -> bool {
        if !matches!(self.places.get(&channel), Some(Place::Voice(_))) {
            return true;
        }
        let mut users: HashSet<Snowflake> = mutable
            .connections
            .iter()
            .map(|connection| &connection.state)
            .filter(|state| state.channel_id == Some(channel) && state.self_video)
            .map(|state| state.user_id)
            .collect();
        users.insert(user);
        users.len() <= CAMERA_USER_LIMIT
    }

    /// Op 4 with no channel: leaves one connection, or every one of this session.
    fn leave_op4(
        &self,
        mutable: &mut Mutable,
        session: u64,
        params: &VoiceStateUpdateParams,
    ) -> Result<(), GatewayError> {
        let leaving: Vec<String> = match &params.connection_id {
            Some(id) => {
                let mine = mutable.connections.iter().any(|connection| {
                    connection.state.connection_id == *id && connection.state.user_id == self.me
                });
                if !mine {
                    return Err(refused(GatewayErrorCode::VoiceConnectionNotFound));
                }
                vec![id.clone()]
            }
            None => mutable
                .connections
                .iter()
                .filter(|connection| {
                    connection.session == Some(session)
                        && (params.guild_id.is_none()
                            || connection.state.guild_id == params.guild_id)
                })
                .map(|connection| connection.state.connection_id.clone())
                .collect(),
        };
        for id in leaving {
            self.remove(mutable, &id);
        }
        Ok(())
    }

    /// A gateway session ended: its connections leave, as on the real server.
    pub(crate) fn session_closed(&self, session: u64) {
        let mut mutable = self.lock();
        let leaving: Vec<String> = mutable
            .connections
            .iter()
            .filter(|connection| connection.session == Some(session))
            .map(|connection| connection.state.connection_id.clone())
            .collect();
        for id in leaving {
            self.remove(&mut mutable, &id);
        }
    }

    /// Removes a connection and tells everyone.
    fn remove(&self, mutable: &mut Mutable, connection_id: &str) -> Option<VoiceState> {
        let at = mutable
            .connections
            .iter()
            .position(|connection| connection.state.connection_id == connection_id)?;
        let mut state = mutable.connections.remove(at).state;
        let channel = state.channel_id.take();
        state.version = Some(state.version.map_or(0, |version| version + 1));
        self.send_state(&state);
        if let Some(channel) = channel {
            self.left_call(mutable, channel, state.user_id);
        }
        Some(state)
    }

    /// The user left `guild`: their connections there end.
    pub(crate) fn leave_guild(&self, guild: Snowflake) {
        let mut mutable = self.lock();
        let mine: Vec<String> = mutable
            .connections
            .iter()
            .filter(|connection| {
                connection.state.user_id == self.me && connection.state.guild_id == Some(guild)
            })
            .map(|connection| connection.state.connection_id.clone())
            .collect();
        for id in mine {
            self.remove(&mut mutable, &id);
        }
    }

    /// The voice fields of `PATCH /guilds/{guild}/members/{target}` sent by the signed-in
    /// user (`GuildMemberOperationsService.ts:886-957`): every permission is checked, then
    /// the move (`channel_id` with an optional `connection_id`; `null` disconnects) and the
    /// server mute and deafen, each change a `VOICE_STATE_UPDATE`. A target without a voice
    /// connection in the guild is `USER_NOT_IN_VOICE`. A refused request changes nothing.
    /// The answer is the member, as `GuildMemberResponse`.
    pub(crate) fn moderate(
        &self,
        guild: Snowflake,
        target: Snowflake,
        patch: &MemberVoice,
    ) -> Result<Value, Refused> {
        if !self.guilds.contains(&guild) {
            return Err(Refused::new(
                404,
                "UNKNOWN_GUILD",
                "Community wasn't found.",
            ));
        }
        let Some(member) = self.members.get(&(guild, target)) else {
            return Err(Refused::new(
                404,
                "UNKNOWN_MEMBER",
                "Member wasn't found in this community.",
            ));
        };
        let allowed = self.guild_level_permissions(guild, self.me);
        for (asked, needed) in [
            (patch.mute.is_some(), Permissions::MUTE_MEMBERS),
            (patch.deaf.is_some(), Permissions::DEAFEN_MEMBERS),
            (patch.channel.is_some(), Permissions::MOVE_MEMBERS),
        ] {
            if asked && !allowed.contains(needed) {
                return Err(Refused::new(
                    403,
                    "MISSING_PERMISSIONS",
                    "Missing Permissions",
                ));
            }
        }
        let mut mutable = self.lock();
        if let Some(Some(channel)) = patch.channel {
            let in_guild = mutable
                .channels
                .get(&channel)
                .is_some_and(|known| known.guild_id == Some(guild));
            if !in_guild {
                return Err(Refused::form("channel_id", "CHANNEL_DOES_NOT_EXIST"));
            }
            if self.places.get(&channel) != Some(&Place::Voice(guild)) {
                return Err(Refused::form("channel_id", "CHANNEL_MUST_BE_VOICE"));
            }
        }
        let connected: Vec<(String, Option<Snowflake>)> = mutable
            .connections
            .iter()
            .filter(|connection| {
                connection.state.user_id == target
                    && connection.state.guild_id == Some(guild)
                    && connection.state.channel_id.is_some()
            })
            .map(|connection| {
                (
                    connection.state.connection_id.clone(),
                    connection.state.channel_id,
                )
            })
            .collect();
        let not_in_voice = || Refused::new(400, "USER_NOT_IN_VOICE", "This user isn't in voice.");
        let moving: Vec<&String> = connected
            .iter()
            .map(|(id, _)| id)
            .filter(|id| {
                patch
                    .connection_id
                    .as_ref()
                    .is_none_or(|wanted| wanted == *id)
            })
            .collect();
        if patch.channel.is_some() && moving.is_empty() {
            return Err(not_in_voice());
        }
        let muting = patch.mute.is_some() || patch.deaf.is_some();
        if muting && connected.is_empty() {
            return Err(not_in_voice());
        }

        if let Some(destination) = patch.channel {
            for id in moving {
                match destination {
                    Some(channel) => self.change(&mut mutable, id, |state| {
                        state.channel_id = Some(channel);
                        state.viewer_stream_keys = Some(Vec::new());
                    }),
                    None => {
                        self.remove(&mut mutable, id);
                    }
                }
            }
        }
        let (mut mute, mut deaf) = mutable
            .moderated
            .get(&(guild, target))
            .copied()
            .unwrap_or((member.mute, member.deaf));
        if muting {
            mute = patch.mute.unwrap_or(mute);
            deaf = patch.deaf.unwrap_or(deaf);
            mutable.moderated.insert((guild, target), (mute, deaf));
            for (id, _) in &connected {
                self.change(&mut mutable, id, |state| {
                    state.mute = mute;
                    state.deaf = deaf;
                });
            }
        }
        let mut answer = to_json(member);
        answer["mute"] = json!(mute);
        answer["deaf"] = json!(deaf);
        Ok(answer)
    }

    /// A user's permissions in a guild, without channel overwrites: everything for the owner
    /// and for `ADMINISTRATOR`, else `@everyone` and their roles.
    fn guild_level_permissions(&self, guild: Snowflake, user: Snowflake) -> Permissions {
        if let Some(access) = self.administered_lock().get(&guild) {
            return crate::permissions::guild_permissions(&access.view, user);
        }
        if self.owners.get(&guild) == Some(&user) {
            return Permissions::all();
        }
        let Some(roles) = self.roles.get(&guild) else {
            return Permissions::empty();
        };
        let mut permissions = roles.get(&guild).copied().unwrap_or_default();
        if let Some(member) = self.members.get(&(guild, user)) {
            for role in &member.roles {
                permissions |= roles.get(role).copied().unwrap_or_default();
            }
        }
        if permissions.contains(Permissions::ADMINISTRATOR) {
            Permissions::all()
        } else {
            permissions
        }
    }

    // ---- the script --------------------------------------------------------------------

    /// The client machine's devices the scenario declares.
    pub(crate) fn local_devices(&self) -> LocalDevices {
        self.local_devices.clone()
    }

    /// The names of the scenario's steps, in file order.
    pub(crate) fn step_names(&self) -> Vec<String> {
        self.steps
            .iter()
            .filter_map(|step| step.name.clone())
            .collect()
    }

    /// The named step.
    pub(crate) fn named(&self, name: &str) -> Option<VoiceStep> {
        self.steps
            .iter()
            .find(|step| step.name.as_deref() == Some(name))
            .map(|step| step.step.clone())
    }

    /// Subscribes to the steps played from now on.
    /// Points the `VOICE_SERVER_UPDATE`s of later joins at a real media server: `endpoint`
    /// and the access `token` to join it with (one token for every join, so one identity).
    pub(crate) fn set_media_server(&self, endpoint: String, token: String) {
        self.lock().media_server = Some((endpoint, token));
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<VoiceStep> {
        self.played.subscribe()
    }

    /// Starts the timed steps, once per server: they play relative to the first `READY`.
    pub(crate) fn start_timeline(world: &Arc<World>) {
        let voice = &world.voice;
        if voice.timeline_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut timed: Vec<(Duration, VoiceStep)> = Vec::new();
        let mut repeated: Vec<(Duration, Duration, VoiceStep)> = Vec::new();
        for step in &voice.steps {
            let Some(after) = step.after_ms.map(Duration::from_millis) else {
                continue;
            };
            match step.every_ms {
                Some(every) => repeated.push((
                    after,
                    Duration::from_millis(every).max(MIN_STEP_PERIOD),
                    step.step.clone(),
                )),
                None => timed.push((after, step.step.clone())),
            }
        }
        timed.sort_by_key(|(after, _)| *after);
        let started = Instant::now();
        for (after, every, step) in repeated {
            let world = Arc::clone(world);
            let mut shutdown = world.shutdown.clone();
            tokio::spawn(async move {
                let play = async {
                    let mut next = started + after;
                    loop {
                        tokio::time::sleep_until(next).await;
                        if let Err(error) = world.voice.run(&step) {
                            tracing::debug!(%error, ?step, "a repeated voice step was skipped");
                        }
                        next += every;
                    }
                };
                tokio::select! {
                    () = play => {}
                    _ = shutdown.changed() => {}
                }
            });
        }
        if timed.is_empty() {
            return;
        }
        let world = Arc::clone(world);
        let mut shutdown = world.shutdown.clone();
        tokio::spawn(async move {
            let play = async {
                for (after, step) in timed {
                    tokio::time::sleep_until(started + after).await;
                    if let Err(error) = world.voice.run(&step) {
                        tracing::warn!(%error, ?step, "a timed voice step could not be played");
                    }
                }
            };
            tokio::select! {
                () = play => {}
                _ = shutdown.changed() => {}
            }
        });
    }

    /// Plays one step.
    pub(crate) fn run(&self, step: &VoiceStep) -> Result<(), VoiceScriptError> {
        let mut mutable = self.lock();
        let resolved = match step {
            VoiceStep::Speak {
                user_id,
                connection_id,
                speaking,
            } => {
                let state = find(&mutable, *user_id, connection_id.as_deref())?;
                VoiceStep::Speak {
                    user_id: *user_id,
                    connection_id: Some(state.connection_id.clone()),
                    speaking: *speaking,
                }
            }
            VoiceStep::Mute {
                user_id,
                connection_id,
                self_mute,
                self_deaf,
            } => {
                let id = find(&mutable, *user_id, connection_id.as_deref())?
                    .connection_id
                    .clone();
                let Some(connection) = mutable
                    .connections
                    .iter_mut()
                    .find(|connection| connection.state.connection_id == id)
                else {
                    return Err(VoiceScriptError::NotInVoice(*user_id));
                };
                let state = &mut connection.state;
                state.self_mute = *self_mute;
                state.self_deaf = *self_deaf;
                state.version = Some(state.version.map_or(0, |version| version + 1));
                let state = state.clone();
                self.send_state(&state);
                VoiceStep::Mute {
                    user_id: *user_id,
                    connection_id: Some(id),
                    self_mute: *self_mute,
                    self_deaf: *self_deaf,
                }
            }
            VoiceStep::Join {
                user_id,
                channel_id,
                connection_id,
                self_mute,
                self_deaf,
            } => {
                let Some(Place::Voice(guild)) = self.places.get(channel_id).copied() else {
                    return Err(VoiceScriptError::NotAVoiceChannel(*channel_id));
                };
                let id = connection_id
                    .clone()
                    .unwrap_or_else(|| self.new_connection_id());
                // Joining with a connection id that exists moves that connection.
                mutable
                    .connections
                    .retain(|connection| connection.state.connection_id != id);
                let state = VoiceState {
                    guild_id: Some(guild),
                    channel_id: Some(*channel_id),
                    user_id: *user_id,
                    connection_id: id.clone(),
                    session_id: None,
                    is_mobile: false,
                    mute: false,
                    deaf: false,
                    self_mute: *self_mute,
                    self_deaf: *self_deaf,
                    self_video: false,
                    self_stream: false,
                    viewer_stream_keys: Some(Vec::new()),
                    suppress: false,
                    member: self.member(guild, *user_id),
                    e2ee_capable: false,
                    p2p: false,
                    version: Some(0),
                };
                mutable.connections.push(Connection {
                    state: state.clone(),
                    session: None,
                });
                self.send_state(&state);
                VoiceStep::Join {
                    user_id: *user_id,
                    channel_id: *channel_id,
                    connection_id: Some(id),
                    self_mute: *self_mute,
                    self_deaf: *self_deaf,
                }
            }
            VoiceStep::Leave {
                user_id,
                connection_id,
            } => {
                let id = find(&mutable, *user_id, connection_id.as_deref())?
                    .connection_id
                    .clone();
                self.remove(&mut mutable, &id);
                VoiceStep::Leave {
                    user_id: *user_id,
                    connection_id: Some(id),
                }
            }
            VoiceStep::EffectSend {
                user_id,
                channel_id,
                sound_id,
            } => {
                let channel = channel_of(&mutable, *user_id, *channel_id)?;
                let sound = sound(&self.default_sounds, &mutable.guild_sounds, *sound_id)
                    .ok_or(VoiceScriptError::UnknownSound(*sound_id))?;
                self.send_effect(*user_id, channel, &sound);
                VoiceStep::EffectSend {
                    user_id: *user_id,
                    channel_id: Some(channel),
                    sound_id: *sound_id,
                }
            }
            VoiceStep::EntranceSound {
                user_id,
                channel_id,
                sound_id,
            } => {
                let channel = channel_of(&mutable, *user_id, *channel_id)?;
                let sound = Self::entrance_sound(&mutable, *sound_id)
                    .ok_or(VoiceScriptError::UnknownSound(*sound_id))?;
                self.send_entrance(*user_id, channel, &sound);
                VoiceStep::EntranceSound {
                    user_id: *user_id,
                    channel_id: Some(channel),
                    sound_id: *sound_id,
                }
            }
            VoiceStep::CallCreate {
                channel_id,
                user_id,
            } => {
                let Some(recipients) = self.recipients.get(channel_id) else {
                    return Err(VoiceScriptError::NotADm(*channel_id));
                };
                let ringing = std::iter::once(self.me)
                    .chain(recipients.iter().copied())
                    .filter(|user| user != user_id)
                    .collect();
                // The caller's client joins the call, as on the real server: the recipients
                // see her voice state in the DM (#1080). It is a connection of its own, as
                // from another device of hers, so that one she has elsewhere (Hangout) stays
                // and the steps that make her speak there go on.
                let in_call = mutable.connections.iter().find(|connection| {
                    connection.state.user_id == *user_id
                        && connection.state.channel_id == Some(*channel_id)
                });
                let caller = match in_call {
                    Some(connection) => connection.state.clone(),
                    None => {
                        let state = VoiceState {
                            guild_id: None,
                            channel_id: Some(*channel_id),
                            user_id: *user_id,
                            connection_id: self.new_connection_id(),
                            session_id: None,
                            is_mobile: false,
                            mute: false,
                            deaf: false,
                            self_mute: false,
                            self_deaf: false,
                            self_video: false,
                            self_stream: false,
                            viewer_stream_keys: Some(Vec::new()),
                            suppress: false,
                            member: None,
                            e2ee_capable: false,
                            p2p: false,
                            version: Some(0),
                        };
                        mutable.connections.push(Connection {
                            state: state.clone(),
                            session: None,
                        });
                        self.send_state(&state);
                        state
                    }
                };
                let call = Call {
                    ringing,
                    participants: vec![call_state(&caller)],
                };
                self.send_call("CALL_CREATE", *channel_id, &call);
                mutable.calls.insert(*channel_id, call);
                step.clone()
            }
            VoiceStep::StartStream {
                user_id,
                connection_id,
            } => {
                let state = find(&mutable, *user_id, connection_id.as_deref())?;
                let id = state.connection_id.clone();
                let channel = state
                    .channel_id
                    .ok_or(VoiceScriptError::NotInVoice(*user_id))?;
                if !self.may_stream(&mutable, *user_id, channel) {
                    return Err(VoiceScriptError::NoStreamPermission(channel));
                }
                self.change(&mut mutable, &id, |state| {
                    state.self_stream = true;
                    let own = stream_key(state).to_string();
                    let keys = state.viewer_stream_keys.get_or_insert_with(Vec::new);
                    if !keys.contains(&own) {
                        keys.push(own);
                    }
                });
                VoiceStep::StartStream {
                    user_id: *user_id,
                    connection_id: Some(id),
                }
            }
            VoiceStep::StopStream {
                user_id,
                connection_id,
            } => {
                let id = find(&mutable, *user_id, connection_id.as_deref())?
                    .connection_id
                    .clone();
                self.change(&mut mutable, &id, |state| {
                    state.self_stream = false;
                    let own = stream_key(state).to_string();
                    if let Some(keys) = &mut state.viewer_stream_keys {
                        keys.retain(|key| *key != own);
                    }
                });
                VoiceStep::StopStream {
                    user_id: *user_id,
                    connection_id: Some(id),
                }
            }
            VoiceStep::ViewerJoin {
                user_id,
                connection_id,
                streamer_id,
                streamer_connection_id,
            }
            | VoiceStep::ViewerLeave {
                user_id,
                connection_id,
                streamer_id,
                streamer_connection_id,
            } => {
                let joins = matches!(step, VoiceStep::ViewerJoin { .. });
                let viewer = find(&mutable, *user_id, connection_id.as_deref())?;
                let (id, channel) = (viewer.connection_id.clone(), viewer.channel_id);
                let streamer = find(&mutable, *streamer_id, streamer_connection_id.as_deref())?;
                if streamer.channel_id != channel {
                    return Err(VoiceScriptError::NotInSameChannel(*streamer_id));
                }
                let streamer_connection = streamer.connection_id.clone();
                let key = stream_key(streamer).to_string();
                self.change(&mut mutable, &id, |state| {
                    let keys = state.viewer_stream_keys.get_or_insert_with(Vec::new);
                    keys.retain(|watched| *watched != key);
                    if joins {
                        keys.push(key);
                    }
                });
                let (user_id, streamer_id) = (*user_id, *streamer_id);
                let (connection_id, streamer_connection_id) = (Some(id), Some(streamer_connection));
                if joins {
                    VoiceStep::ViewerJoin {
                        user_id,
                        connection_id,
                        streamer_id,
                        streamer_connection_id,
                    }
                } else {
                    VoiceStep::ViewerLeave {
                        user_id,
                        connection_id,
                        streamer_id,
                        streamer_connection_id,
                    }
                }
            }
            VoiceStep::RevokeStreamPermission { channel_id } => {
                let Some(Place::Voice(guild)) = self.places.get(channel_id).copied() else {
                    return Err(VoiceScriptError::NotAVoiceChannel(*channel_id));
                };
                let Some(channel) = mutable.channels.get_mut(channel_id) else {
                    return Err(VoiceScriptError::NotAVoiceChannel(*channel_id));
                };
                let overwrites = &mut channel.permission_overwrites;
                match overwrites
                    .iter_mut()
                    .find(|overwrite| overwrite.kind == OVERWRITE_ROLE && overwrite.id == guild)
                {
                    Some(everyone) => {
                        everyone.deny |= Permissions::STREAM;
                        everyone.allow -= Permissions::STREAM;
                    }
                    None => overwrites.push(PermissionOverwrite {
                        id: guild,
                        kind: OVERWRITE_ROLE,
                        allow: Permissions::empty(),
                        deny: Permissions::STREAM,
                    }),
                }
                let channel = channel.clone();
                self.send(None, "CHANNEL_UPDATE", to_json(&channel));
                // `maybe_clear_self_stream` of the gateway's permission sync.
                let losing: Vec<String> = mutable
                    .connections
                    .iter()
                    .map(|connection| &connection.state)
                    .filter(|state| {
                        state.channel_id == Some(*channel_id)
                            && (state.self_stream || state.self_video)
                            && !self.may_stream(&mutable, state.user_id, *channel_id)
                    })
                    .map(|state| state.connection_id.clone())
                    .collect();
                for id in losing {
                    self.change(&mut mutable, &id, |state| {
                        state.self_stream = false;
                        state.self_video = false;
                    });
                }
                step.clone()
            }
            VoiceStep::StartCamera {
                user_id,
                connection_id,
            } => {
                let state = find(&mutable, *user_id, connection_id.as_deref())?;
                let id = state.connection_id.clone();
                let channel = state
                    .channel_id
                    .ok_or(VoiceScriptError::NotInVoice(*user_id))?;
                if !self.may_stream(&mutable, *user_id, channel) {
                    return Err(VoiceScriptError::NoStreamPermission(channel));
                }
                if !self.camera_fits(&mutable, *user_id, channel) {
                    return Err(VoiceScriptError::CameraUserLimit(channel));
                }
                self.change(&mut mutable, &id, |state| state.self_video = true);
                VoiceStep::StartCamera {
                    user_id: *user_id,
                    connection_id: Some(id),
                }
            }
            VoiceStep::StopCamera {
                user_id,
                connection_id,
            } => {
                let id = find(&mutable, *user_id, connection_id.as_deref())?
                    .connection_id
                    .clone();
                self.change(&mut mutable, &id, |state| state.self_video = false);
                VoiceStep::StopCamera {
                    user_id: *user_id,
                    connection_id: Some(id),
                }
            }
            VoiceStep::FillCameras {
                channel_id,
                count,
                camera,
            } => {
                self.fill(&mut mutable, *channel_id, *count, *camera)?;
                step.clone()
            }
            VoiceStep::MediaConnection { .. } => {
                find(&mutable, self.me, None)?;
                step.clone()
            }
            VoiceStep::Together { steps } => {
                // Each step takes the lock and tells the subscribers itself.
                drop(mutable);
                return steps.iter().try_for_each(|step| self.run(step));
            }
        };
        drop(mutable);
        // No subscriber is fine.
        let _ = self.played.send(resolved);
        Ok(())
    }

    /// `fill_cameras`: the made-up members of `channel` leave, then new ones join until
    /// `count` users other than the signed-in user are in it (with `camera`, counting only
    /// those with a camera on, and joining with it on).
    fn fill(
        &self,
        mutable: &mut Mutable,
        channel: Snowflake,
        count: usize,
        camera: bool,
    ) -> Result<(), VoiceScriptError> {
        let Some(Place::Voice(guild)) = self.places.get(&channel).copied() else {
            return Err(VoiceScriptError::NotAVoiceChannel(channel));
        };
        // A made-up member has no role: `@everyone` and the overwrites decide.
        let first = Snowflake(FILLER_USER_BASE + mutable.fillers_made + 1);
        if camera && count > 0 && !self.may_stream(mutable, first, channel) {
            return Err(VoiceScriptError::NoStreamPermission(channel));
        }
        let leaving: Vec<String> = mutable
            .connections
            .iter()
            .map(|connection| &connection.state)
            .filter(|state| {
                state.channel_id == Some(channel) && mutable.fillers.contains(&state.connection_id)
            })
            .map(|state| state.connection_id.clone())
            .collect();
        for id in leaving {
            mutable.fillers.remove(&id);
            self.remove(mutable, &id);
        }
        let present: HashSet<Snowflake> = mutable
            .connections
            .iter()
            .map(|connection| &connection.state)
            .filter(|state| {
                state.channel_id == Some(channel)
                    && state.user_id != self.me
                    && (!camera || state.self_video)
            })
            .map(|state| state.user_id)
            .collect();
        for _ in present.len()..count {
            mutable.fillers_made += 1;
            let n = mutable.fillers_made;
            let user = Snowflake(FILLER_USER_BASE + n);
            let state = VoiceState {
                guild_id: Some(guild),
                channel_id: Some(channel),
                user_id: user,
                connection_id: format!("guest-{n}"),
                session_id: None,
                is_mobile: false,
                mute: false,
                deaf: false,
                self_mute: true,
                self_deaf: false,
                self_video: camera,
                self_stream: false,
                viewer_stream_keys: Some(Vec::new()),
                suppress: false,
                member: Some(Box::new(filler_member(user, n))),
                e2ee_capable: false,
                p2p: false,
                version: Some(0),
            };
            mutable.fillers.insert(state.connection_id.clone());
            mutable.connections.push(Connection {
                state: state.clone(),
                session: None,
            });
            self.send_state(&state);
        }
        Ok(())
    }

    /// Changes connection `id` with `change`, counts a new version and tells everyone.
    fn change(&self, mutable: &mut Mutable, id: &str, change: impl FnOnce(&mut VoiceState)) {
        let Some(connection) = mutable
            .connections
            .iter_mut()
            .find(|connection| connection.state.connection_id == id)
        else {
            return;
        };
        let state = &mut connection.state;
        change(state);
        state.version = Some(state.version.map_or(0, |version| version + 1));
        let state = state.clone();
        self.send_state(&state);
    }

    /// Every screen share going on now, in the order the connections joined.
    pub(crate) fn streams(&self) -> Vec<LiveStream> {
        let mutable = self.lock();
        mutable
            .connections
            .iter()
            .map(|connection| &connection.state)
            .filter(|state| state.self_stream)
            .filter_map(|state| {
                let channel_id = state.channel_id?;
                let key = stream_key(state);
                let text = key.to_string();
                let viewers = mutable
                    .connections
                    .iter()
                    .map(|connection| &connection.state)
                    .filter(|other| {
                        other.connection_id != state.connection_id
                            && other
                                .viewer_stream_keys
                                .iter()
                                .flatten()
                                .any(|watched| *watched == text)
                    })
                    .count();
                Some(LiveStream {
                    user_id: state.user_id,
                    guild_id: state.guild_id,
                    channel_id,
                    connection_id: state.connection_id.clone(),
                    key,
                    viewers,
                })
            })
            .collect()
    }

    /// Every camera that is on now, in the order the connections joined.
    pub(crate) fn cameras(&self) -> Vec<LiveCamera> {
        self.lock()
            .connections
            .iter()
            .map(|connection| &connection.state)
            .filter(|state| state.self_video)
            .filter_map(|state| {
                Some(LiveCamera {
                    user_id: state.user_id,
                    guild_id: state.guild_id,
                    channel_id: state.channel_id?,
                    connection_id: state.connection_id.clone(),
                })
            })
            .collect()
    }

    // ---- REST ----------------------------------------------------------------------------

    /// A clip under `/media/`.
    pub(crate) fn clip(&self, name: &str) -> Option<Clip> {
        self.clips
            .get(name)
            .cloned()
            .or_else(|| self.lock().uploads.get(name).cloned())
    }

    /// `GET /soundboard-default-sounds`.
    pub(crate) fn default_sounds(&self) -> Vec<SoundboardSound> {
        self.default_sounds.clone()
    }

    /// `GET /guilds/{id}/soundboard-sounds`; `None` for an unknown guild.
    pub(crate) fn guild_sounds(&self, guild: Snowflake) -> Option<Vec<SoundboardSound>> {
        self.guilds.contains(&guild).then(|| {
            self.lock()
                .guild_sounds
                .iter()
                .filter(|sound| sound.guild_id == Some(guild))
                .cloned()
                .collect()
        })
    }

    /// `POST /guilds/{id}/soundboard-sounds`; the audio is the request's data URI.
    pub(crate) fn create_sound(
        &self,
        guild: Snowflake,
        request: CreateSoundboardSoundRequest,
    ) -> Result<SoundboardSound, Refusal> {
        if !self.guilds.contains(&guild) {
            return Err(unknown_guild());
        }
        let name = request.name.trim().to_owned();
        if name.is_empty() {
            return Err(Refusal::Status(
                400,
                "INVALID_FORM_BODY",
                "A sound needs a name",
            ));
        }
        let Some((content_type, audio)) = decode_data_uri(&request.sound) else {
            return Err(Refusal::Status(
                400,
                "INVALID_FORM_BODY",
                "The sound must be a base64 data URI",
            ));
        };
        let CreateSoundboardSoundRequest {
            volume,
            emoji_id,
            emoji_name,
            ..
        } = request;
        let mut mutable = self.lock();
        let sound_id = self.new_snowflake();
        let media = format!("upload-{sound_id}.{}", extension(&content_type));
        let sound = SoundboardSound {
            sound_id,
            guild_id: Some(guild),
            name,
            volume: volume.unwrap_or(1.0).clamp(0.0, 1.0),
            emoji_id,
            emoji_name,
            user_id: Some(self.me),
            available: true,
            duration_ms: 0,
            content_type: Some(content_type.clone()),
            url: Some(media_url(&self.media_base, &media)),
        };
        mutable.uploads.insert(
            media,
            Clip {
                content_type,
                bytes: audio.into(),
            },
        );
        mutable.guild_sounds.push(sound.clone());
        self.send(None, "GUILD_SOUNDBOARD_SOUND_CREATE", to_json(&sound));
        Ok(sound)
    }

    /// `PATCH /guilds/{id}/soundboard-sounds/{id}`.
    pub(crate) fn update_sound(
        &self,
        guild: Snowflake,
        sound_id: Snowflake,
        update: UpdateSoundboardSoundRequest,
    ) -> Result<SoundboardSound, Refusal> {
        if !self.guilds.contains(&guild) {
            return Err(unknown_guild());
        }
        let mut mutable = self.lock();
        let Some(sound) = mutable
            .guild_sounds
            .iter_mut()
            .find(|sound| sound.sound_id == sound_id && sound.guild_id == Some(guild))
        else {
            return Err(unknown_sound());
        };
        if let Some(name) = update.name {
            sound.name = name;
        }
        if let Some(volume) = update.volume {
            sound.volume = volume.clamp(0.0, 1.0);
        }
        if let Some(emoji_id) = update.emoji_id {
            sound.emoji_id = emoji_id;
        }
        if let Some(emoji_name) = update.emoji_name {
            sound.emoji_name = emoji_name;
        }
        let sound = sound.clone();
        self.send(None, "GUILD_SOUNDBOARD_SOUND_UPDATE", to_json(&sound));
        Ok(sound)
    }

    /// `DELETE /guilds/{id}/soundboard-sounds/{id}`.
    pub(crate) fn delete_sound(
        &self,
        guild: Snowflake,
        sound_id: Snowflake,
    ) -> Result<(), Refusal> {
        if !self.guilds.contains(&guild) {
            return Err(unknown_guild());
        }
        let mut mutable = self.lock();
        let before = mutable.guild_sounds.len();
        mutable
            .guild_sounds
            .retain(|sound| !(sound.sound_id == sound_id && sound.guild_id == Some(guild)));
        if mutable.guild_sounds.len() == before {
            return Err(unknown_sound());
        }
        let deleted = SoundboardSoundDelete {
            guild_id: guild,
            sound_id,
        };
        self.send(None, "GUILD_SOUNDBOARD_SOUND_DELETE", to_json(&deleted));
        Ok(())
    }

    /// `POST /channels/{id}/send-soundboard-sound` by the signed-in user.
    pub(crate) fn send_sound(
        &self,
        channel: Snowflake,
        sound_id: Snowflake,
    ) -> Result<(), Refusal> {
        match self.places.get(&channel) {
            None => {
                return Err(Refusal::Status(404, "UNKNOWN_CHANNEL", "Unknown channel"));
            }
            Some(Place::Voice(_)) => {}
            Some(_) => {
                return Err(Refusal::Status(
                    400,
                    "INVALID_CHANNEL_TYPE",
                    "Sounds can only be played in a voice channel",
                ));
            }
        }
        let mut mutable = self.lock();
        let in_channel = mutable.connections.iter().any(|connection| {
            connection.state.user_id == self.me && connection.state.channel_id == Some(channel)
        });
        if !in_channel {
            return Err(Refusal::Status(
                400,
                "USER_NOT_IN_VOICE",
                "You must be in this voice channel to play a sound",
            ));
        }
        let Some(sound) = sound(&self.default_sounds, &mutable.guild_sounds, sound_id) else {
            return Err(unknown_sound());
        };
        let now = Instant::now();
        while mutable
            .sends
            .front()
            .is_some_and(|sent| now.duration_since(*sent) >= SEND_WINDOW)
        {
            mutable.sends.pop_front();
        }
        if mutable.sends.len() >= SENDS_PER_WINDOW
            && let Some(oldest) = mutable.sends.front()
        {
            let wait = (*oldest + SEND_WINDOW).saturating_duration_since(now);
            return Err(Refusal::RateLimited(wait.max(Duration::from_millis(1))));
        }
        mutable.sends.push_back(now);
        self.send_effect(self.me, channel, &sound);
        Ok(())
    }

    /// `GET /users/@me/entrance-sounds`.
    pub(crate) fn entrance_library(&self) -> EntranceSoundLibrary {
        self.lock().library.clone()
    }

    /// `POST /users/@me/entrance-sounds` (`EntranceSoundService.upload`): checked in the
    /// service's order (name, quota, base64, size, format, duration), then stored and its
    /// clip served under `/media/`.
    pub(crate) fn upload_entrance_sound(
        &self,
        request: &EntranceSoundUploadRequest,
    ) -> Result<EntranceSound, EntranceRefusal> {
        let name = entrance_name(&request.name)?;
        let mut mutable = self.lock();
        if mutable.library.sounds.len() >= ENTRANCE_SOUND_MAX_PER_USER {
            return Err(EntranceRefusal::new(
                "audio",
                "ENTRANCE_SOUND_QUOTA_REACHED",
                format!(
                    "You've reached the limit of {} saved entrance sounds.",
                    ENTRANCE_SOUND_MAX_PER_USER
                ),
            ));
        }
        // A `data:` prefix is cut off, as the service does.
        let payload = request
            .audio
            .split_once(',')
            .map_or(request.audio.as_str(), |(_, payload)| payload);
        let bytes = decode_base64(payload)
            .filter(|bytes| !bytes.is_empty())
            .ok_or_else(|| {
                EntranceRefusal::new(
                    "audio",
                    "INVALID_BASE64_FORMAT",
                    "The provided value is in an invalid format.".to_owned(),
                )
            })?;
        if bytes.len() > ENTRANCE_SOUND_MAX_BYTES {
            return Err(EntranceRefusal::new(
                "audio",
                "ENTRANCE_SOUND_SIZE_EXCEEDS_LIMIT",
                format!(
                    "Entrance sounds can be at most {} bytes.",
                    thousands(ENTRANCE_SOUND_MAX_BYTES as u64)
                ),
            ));
        }
        let invalid_format = || {
            EntranceRefusal::new(
                "audio",
                "ENTRANCE_SOUND_INVALID_FORMAT",
                "Entrance sounds must be MP3, OGG, M4A, or WAV audio.".to_owned(),
            )
        };
        let extension = sniff_audio(&bytes).ok_or_else(invalid_format)?;
        // The server measures every format with ffprobe; the devserver reads a WAV header
        // and takes the others as they come, with no duration.
        let duration_ms = if extension == "wav" {
            let duration_ms = wav_duration_ms(&bytes).ok_or_else(invalid_format)?;
            let max = ENTRANCE_SOUND_MAX_DURATION.as_millis() as u64;
            if duration_ms > max {
                return Err(EntranceRefusal::new(
                    "audio",
                    "ENTRANCE_SOUND_DURATION_EXCEEDS_LIMIT",
                    format!("Entrance sounds can be at most {}ms long.", thousands(max)),
                ));
            }
            if duration_ms < ENTRANCE_SOUND_MIN_DURATION.as_millis() as u64 {
                return Err(EntranceRefusal::new(
                    "audio",
                    "ENTRANCE_SOUND_DURATION_EXCEEDS_LIMIT",
                    format!("Entrance sounds can be at most {}ms long.", thousands(max)),
                ));
            }
            duration_ms
        } else {
            0
        };
        let hash = content_hash(&bytes);
        let content_type = match extension {
            "mp3" => "audio/mpeg",
            "ogg" => "audio/ogg",
            "m4a" => "audio/mp4",
            _ => "audio/wav",
        };
        // The server's URL is `<media>/entrance-sounds/<user>/<hash>.<ext>`; `/media/` of the
        // devserver serves flat names.
        let media = format!("entrance-{hash}.{extension}");
        let id = self.new_snowflake();
        let sound = EntranceSound {
            id,
            name,
            hash,
            extension: extension.to_owned(),
            content_type: content_type.to_owned(),
            duration_ms,
            size_bytes: bytes.len() as u64,
            url: media_url(&self.media_base, &media),
            created_at: id.timestamp(),
        };
        mutable.uploads.insert(
            media,
            Clip {
                content_type: content_type.to_owned(),
                bytes: bytes.into(),
            },
        );
        mutable.library.sounds.push(sound.clone());
        Ok(sound)
    }

    /// `PATCH /users/@me/entrance-sounds/{id}` (`EntranceSoundService.rename`).
    pub(crate) fn rename_entrance_sound(
        &self,
        sound_id: Snowflake,
        request: &EntranceSoundRenameRequest,
    ) -> Result<EntranceSound, EntranceRefusal> {
        let name = entrance_name(&request.name)?;
        let mut mutable = self.lock();
        let sound = mutable
            .library
            .sounds
            .iter_mut()
            .find(|sound| sound.id == sound_id)
            .ok_or_else(entrance_not_found)?;
        sound.name = name;
        Ok(sound.clone())
    }

    /// `DELETE /users/@me/entrance-sounds/{id}` (`EntranceSoundService.delete`): the sound
    /// and every selection of it; an unknown sound is not an error.
    pub(crate) fn delete_entrance_sound(&self, sound_id: Snowflake) {
        let mut mutable = self.lock();
        let library = &mut mutable.library;
        library
            .selections
            .retain(|selection| selection.sound_id != sound_id);
        library.sounds.retain(|sound| sound.id != sound_id);
    }

    /// `PUT /users/@me/entrance-sound-selections` (`EntranceSoundService.setSelection`): one
    /// selection per scope; `None` clears the scope.
    pub(crate) fn set_entrance_selection(
        &self,
        scope_id: &str,
        sound_id: Option<Snowflake>,
    ) -> Result<(), EntranceRefusal> {
        if !is_valid_scope_id(scope_id) {
            return Err(EntranceRefusal::new(
                "scope_id",
                "ENTRANCE_SOUND_INVALID_SCOPE",
                "Invalid entrance sound scope.".to_owned(),
            ));
        }
        let mut mutable = self.lock();
        let library = &mut mutable.library;
        let Some(sound_id) = sound_id else {
            library
                .selections
                .retain(|selection| selection.scope_id != scope_id);
            return Ok(());
        };
        if !library.sounds.iter().any(|sound| sound.id == sound_id) {
            return Err(EntranceRefusal {
                path: "sound_id",
                ..entrance_not_found()
            });
        }
        match library
            .selections
            .iter_mut()
            .find(|selection| selection.scope_id == scope_id)
        {
            Some(selection) => selection.sound_id = sound_id,
            None => library.selections.push(EntranceSoundSelection {
                scope_id: scope_id.to_owned(),
                sound_id,
            }),
        }
        Ok(())
    }

    /// `POST /voice/channels/{id}/entrance-sound` by the signed-in user.
    pub(crate) fn play_entrance(
        &self,
        channel: Snowflake,
        sound_id: Snowflake,
    ) -> Result<(), Refusal> {
        match self.places.get(&channel) {
            None => Err(Refusal::Status(404, "UNKNOWN_CHANNEL", "Unknown channel")),
            Some(Place::Other) => Err(Refusal::Status(
                400,
                "INVALID_CHANNEL_TYPE",
                "Entrance sounds only play in voice channels",
            )),
            Some(Place::Voice(_) | Place::Dm) => {
                let mutable = self.lock();
                let sound = Self::entrance_sound(&mutable, sound_id).ok_or(Refusal::Status(
                    404,
                    "UNKNOWN_ENTRANCE_SOUND",
                    "Unknown entrance sound",
                ))?;
                self.send_entrance(self.me, channel, &sound);
                drop(mutable);
                Ok(())
            }
        }
    }

    /// Whether `channel` is a DM (calls) and exists.
    pub(crate) fn is_dm(&self, channel: Snowflake) -> bool {
        self.places.get(&channel) == Some(&Place::Dm)
    }

    /// `POST /channels/{id}/call/ring`: rings `recipients` (default: everyone in the DM).
    pub(crate) fn ring(&self, channel: Snowflake, recipients: Option<Vec<Snowflake>>) {
        let everyone = self.recipients.get(&channel).cloned().unwrap_or_default();
        let ring = recipients.unwrap_or(everyone);
        let mut mutable = self.lock();
        let existing = mutable.calls.contains_key(&channel);
        let me = self.me_in_call(&mutable, channel);
        let call = mutable.calls.entry(channel).or_insert_with(|| Call {
            ringing: Vec::new(),
            participants: me.into_iter().collect(),
        });
        for user in ring {
            if !call.ringing.contains(&user) && user != self.me {
                call.ringing.push(user);
            }
        }
        let call = call.clone();
        let t = if existing {
            "CALL_UPDATE"
        } else {
            "CALL_CREATE"
        };
        self.send_call(t, channel, &call);
    }

    /// `POST /channels/{id}/call/stop-ringing`: stops ringing `recipients` (default: all).
    pub(crate) fn stop_ringing(
        &self,
        channel: Snowflake,
        recipients: Option<Vec<Snowflake>>,
    ) -> Result<(), Refusal> {
        let mut mutable = self.lock();
        let Some(call) = mutable.calls.get_mut(&channel) else {
            return Err(unknown_call());
        };
        match recipients {
            Some(stop) => call.ringing.retain(|user| !stop.contains(user)),
            None => call.ringing.clear(),
        }
        let call = call.clone();
        self.send_call("CALL_UPDATE", channel, &call);
        Ok(())
    }

    /// `POST /channels/{id}/call/end`: the call ends for everyone.
    pub(crate) fn end_call(&self, channel: Snowflake) -> Result<(), Refusal> {
        let mut mutable = self.lock();
        if mutable.calls.remove(&channel).is_none() {
            return Err(unknown_call());
        }
        let in_call: Vec<String> = mutable
            .connections
            .iter()
            .filter(|connection| connection.state.channel_id == Some(channel))
            .map(|connection| connection.state.connection_id.clone())
            .collect();
        for id in in_call {
            self.remove(&mut mutable, &id);
        }
        self.send(
            None,
            "CALL_DELETE",
            to_json(&CallDelete {
                channel_id: channel,
            }),
        );
        Ok(())
    }

    // ---- stream previews ---------------------------------------------------------------------

    /// `GET /streams/{key}/preview`: the stream's latest preview, if there is one.
    pub(crate) fn preview(&self, key: &str) -> Option<Arc<[u8]>> {
        self.lock().previews.get(key).cloned()
    }

    /// `POST /streams/{key}/preview/upload-url`: the answer, with a new upload URL of this
    /// server (`PUT /stream-previews/{token}`, [`Voice::put_preview`]) that works for a day.
    pub(crate) fn preview_upload_url(
        &self,
        key: &str,
        channel: Snowflake,
        content_type: Option<&str>,
    ) -> Result<Value, Refusal> {
        let mut mutable = self.lock();
        let key = self.check_preview_owner(&mutable, key, channel)?;
        if content_type.is_some_and(|content_type| !is_jpeg_type(content_type)) {
            return Err(must_be_jpeg());
        }
        let counter = self.next_id.fetch_add(1, Ordering::Relaxed);
        let random = std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), counter);
        let token = format!("{random:016x}{counter:08x}");
        let upload_url = self
            .upload_base
            .join(&token)
            .map_err(|_| Refusal::Status(500, "INTERNAL_ERROR", "No upload URL"))?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .unwrap_or(0);
        let ttl_ms = i64::try_from(PREVIEW_UPLOAD_TTL.as_millis()).unwrap_or(i64::MAX);
        let expires_at = Timestamp::from_unix_millis(now.saturating_add(ttl_ms));
        mutable.upload_urls.insert(
            token,
            (key.to_string(), Instant::now() + PREVIEW_UPLOAD_TTL),
        );
        Ok(json!({
            "upload_url": upload_url.as_str(),
            "method": "PUT",
            "content_type": JPEG,
            "expires_at": expires_at,
            "expires_in": PREVIEW_UPLOAD_TTL.as_secs(),
            "max_bytes": PREVIEW_MAX_BYTES,
        }))
    }

    /// `PUT /stream-previews/{token}`: the upload to a URL of [`Voice::preview_upload_url`],
    /// with no token (the URL is the credential), like the storage behind the real one.
    pub(crate) fn put_preview(
        &self,
        token: &str,
        content_type: Option<&str>,
        body: &[u8],
    ) -> Result<(), Refusal> {
        let mut mutable = self.lock();
        let key = match mutable.upload_urls.get(token) {
            Some((key, expires)) if Instant::now() < *expires => key.clone(),
            _ => {
                return Err(Refusal::Status(
                    403,
                    "ACCESS_DENIED",
                    "This upload URL is not valid",
                ));
            }
        };
        check_preview(content_type, body)?;
        mutable.previews.insert(key, body.into());
        Ok(())
    }

    /// `POST /streams/{key}/preview`: the preview inline, base64 in `thumbnail`.
    pub(crate) fn post_preview(
        &self,
        key: &str,
        channel: Snowflake,
        thumbnail: &str,
        content_type: Option<&str>,
    ) -> Result<(), Refusal> {
        let mut mutable = self.lock();
        let key = self.check_preview_owner(&mutable, key, channel)?;
        let Some(jpeg) = decode_base64(thumbnail) else {
            return Err(Refusal::Status(
                400,
                "INVALID_FORM_BODY",
                "The thumbnail must be base64",
            ));
        };
        check_preview(content_type, &jpeg)?;
        mutable.previews.insert(key.to_string(), jpeg.into());
        Ok(())
    }

    /// The checks of a preview mutation (`assertStreamMutationAccess` of the API): a key of
    /// three parts, for `channel`, of the channel's scope; STREAM there; and the key's
    /// connection is the signed-in user's, in that channel.
    fn check_preview_owner(
        &self,
        mutable: &Mutable,
        key: &str,
        channel: Snowflake,
    ) -> Result<StreamKey, Refusal> {
        let Some(key) = key.parse::<StreamKey>().ok().filter(StreamKey::is_sendable) else {
            return Err(Refusal::Status(
                400,
                "INVALID_STREAM_KEY_FORMAT",
                "Invalid stream key",
            ));
        };
        if key.channel_id != Some(channel) {
            return Err(Refusal::Status(
                400,
                "STREAM_KEY_CHANNEL_MISMATCH",
                "The stream key is not for this channel",
            ));
        }
        let scope_ok = match self.places.get(&channel) {
            None => return Err(Refusal::Status(404, "UNKNOWN_CHANNEL", "Unknown channel")),
            Some(Place::Other) => {
                return Err(Refusal::Status(
                    400,
                    "INVALID_CHANNEL_TYPE",
                    "Streams only exist in voice channels",
                ));
            }
            Some(Place::Voice(guild)) => key.scope == StreamScope::Guild(*guild),
            Some(Place::Dm) => key.scope == StreamScope::Dm,
        };
        if !scope_ok {
            return Err(Refusal::Status(
                400,
                "STREAM_KEY_SCOPE_MISMATCH",
                "The stream key does not match the channel",
            ));
        }
        if !self.may_stream(mutable, self.me, channel) {
            return Err(Refusal::Status(
                403,
                "MISSING_PERMISSIONS",
                "Missing permissions",
            ));
        }
        let owns = mutable.connections.iter().any(|connection| {
            let state = &connection.state;
            state.user_id == self.me
                && state.channel_id == Some(channel)
                && state.connection_id == key.connection_id
        });
        if !owns {
            return Err(Refusal::Status(403, "ACCESS_DENIED", "Access denied"));
        }
        Ok(key)
    }

    // ---- helpers ---------------------------------------------------------------------------

    fn lock(&self) -> MutexGuard<'_, Mutable> {
        self.mutable.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn member(&self, guild: Snowflake, user: Snowflake) -> Option<Box<GuildMember>> {
        self.members.get(&(guild, user)).cloned().map(Box::new)
    }

    /// Whether `user` has STREAM in `channel` (`compute_voice_permissions` of the gateway:
    /// STREAM or `ADMINISTRATOR`). Always in a DM. The guild permissions are the fork's
    /// `computePermissions`: owner, `@everyone` and the member's roles, then the channel's
    /// overwrites for `@everyone`, the member's roles and the member.
    fn may_stream(&self, mutable: &Mutable, user: Snowflake, channel: Snowflake) -> bool {
        let Some(Place::Voice(guild)) = self.places.get(&channel).copied() else {
            return true;
        };
        self.permissions_in(mutable, guild, user, channel)
            .contains(Permissions::STREAM)
    }

    /// The administration routes changed `guild` (#723): from now on its permissions are
    /// computed from `view` (`AdminState::view`: properties, roles, members) and `channels`
    /// (its channels as they are now) instead of the fixtures.
    pub(crate) fn set_administered(&self, guild: Snowflake, view: Value, channels: Vec<Value>) {
        let channels = channels
            .into_iter()
            .filter_map(|channel| Some((crate::chat::snowflake(&channel["id"])?, channel)))
            .collect();
        self.administered_lock()
            .insert(guild, AdminAccess { view, channels });
    }

    fn administered_lock(&self) -> MutexGuard<'_, HashMap<Snowflake, AdminAccess>> {
        self.administered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The permissions of `user` in a guild channel (`None` for a channel that is not a guild
    /// channel of the scenario), computed as the fork's `computePermissions`; the text chat
    /// endpoints check theirs with it. Everything for the owner and for `ADMINISTRATOR`.
    pub(crate) fn guild_permissions(
        &self,
        user: Snowflake,
        channel: Snowflake,
    ) -> Option<Permissions> {
        let mutable = self.lock();
        let guild = mutable.channels.get(&channel)?.guild_id?;
        Some(self.permissions_in(&mutable, guild, user, channel))
    }

    fn permissions_in(
        &self,
        mutable: &Mutable,
        guild: Snowflake,
        user: Snowflake,
        channel: Snowflake,
    ) -> Permissions {
        if let Some(access) = self.administered_lock().get(&guild) {
            let channel = access.channels.get(&channel).cloned().unwrap_or_else(|| {
                // A channel the administration does not list: its overrides as here.
                let overwrites = mutable
                    .channels
                    .get(&channel)
                    .map_or(&[][..], |channel| channel.permission_overwrites.as_slice());
                json!({"permission_overwrites": overwrites})
            });
            return crate::admin::channel_permissions(&access.view, &channel, user);
        }
        if self.owners.get(&guild) == Some(&user) {
            return Permissions::all();
        }
        let roles = self.roles.get(&guild);
        let role = |id: &Snowflake| {
            roles
                .and_then(|roles| roles.get(id))
                .copied()
                .unwrap_or_default()
        };
        let member = self.members.get(&(guild, user));
        let member_roles = member.map_or(&[][..], |member| member.roles.as_slice());
        let mut permissions = role(&guild);
        for id in member_roles {
            permissions |= role(id);
        }
        if permissions.contains(Permissions::ADMINISTRATOR) {
            return Permissions::all();
        }
        let overwrites: &[PermissionOverwrite] = mutable
            .channels
            .get(&channel)
            .map_or(&[], |channel| channel.permission_overwrites.as_slice());
        if let Some(everyone) = overwrites
            .iter()
            .find(|overwrite| overwrite.kind == OVERWRITE_ROLE && overwrite.id == guild)
        {
            permissions = (permissions - everyone.deny) | everyone.allow;
        }
        if member.is_some() {
            let mut allow = Permissions::empty();
            let mut deny = Permissions::empty();
            for overwrite in overwrites.iter().filter(|overwrite| {
                overwrite.kind == OVERWRITE_ROLE && member_roles.contains(&overwrite.id)
            }) {
                allow |= overwrite.allow;
                deny |= overwrite.deny;
            }
            permissions = (permissions - deny) | allow;
            if let Some(own) = overwrites
                .iter()
                .find(|overwrite| overwrite.kind == OVERWRITE_MEMBER && overwrite.id == user)
            {
                permissions = (permissions - own.deny) | own.allow;
            }
        }
        permissions
    }

    fn entrance_sound(mutable: &Mutable, sound_id: Snowflake) -> Option<EntranceSound> {
        mutable
            .library
            .sounds
            .iter()
            .find(|sound| sound.id == sound_id)
            .cloned()
    }

    fn new_connection_id(&self) -> String {
        format!("devserver-{}", self.next_id.fetch_add(1, Ordering::Relaxed))
    }

    /// An id for something created at run time, newer than every fixture id.
    fn new_snowflake(&self) -> Snowflake {
        let counter = self.next_id.fetch_add(1, Ordering::Relaxed);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
            .unwrap_or(fluxer_proto::FLUXER_EPOCH);
        Snowflake((now.saturating_sub(fluxer_proto::FLUXER_EPOCH) << 22) | (counter & 0xfff))
    }

    fn me_in_call(&self, mutable: &Mutable, channel: Snowflake) -> Option<CallVoiceState> {
        mutable
            .connections
            .iter()
            .find(|connection| {
                connection.state.user_id == self.me && connection.state.channel_id == Some(channel)
            })
            .map(|connection| call_state(&connection.state))
    }

    /// Someone's connection is now in DM `state.channel_id`: they join its call (a new call
    /// when there is none), and stop ringing.
    fn joined_call(&self, mutable: &mut Mutable, state: &VoiceState) {
        let Some(channel) = state.channel_id else {
            return;
        };
        let existing = mutable.calls.contains_key(&channel);
        let call = mutable.calls.entry(channel).or_default();
        call.ringing.retain(|user| *user != state.user_id);
        call.participants
            .retain(|other| other.user_id != state.user_id);
        call.participants.push(call_state(state));
        let call = call.clone();
        let t = if existing {
            "CALL_UPDATE"
        } else {
            "CALL_CREATE"
        };
        self.send_call(t, channel, &call);
    }

    /// `user` left `channel`; if it is a call they were in, the others are told.
    fn left_call(&self, mutable: &mut Mutable, channel: Snowflake, user: Snowflake) {
        let Some(call) = mutable.calls.get_mut(&channel) else {
            return;
        };
        let before = call.participants.len();
        call.participants.retain(|other| other.user_id != user);
        if call.participants.len() != before {
            let call = call.clone();
            self.send_call("CALL_UPDATE", channel, &call);
        }
    }

    fn send_state(&self, state: &VoiceState) {
        self.send(None, "VOICE_STATE_UPDATE", to_json(state));
    }

    fn send_call(&self, t: &str, channel: Snowflake, call: &Call) {
        let data = CallData {
            channel_id: channel,
            message_id: None,
            region: Some(CALL_REGION.to_owned()),
            ringing: call.ringing.clone(),
            voice_states: call.participants.clone(),
        };
        self.send(None, t, to_json(&data));
    }

    fn send_effect(&self, user: Snowflake, channel: Snowflake, sound: &SoundboardSound) {
        let effect = VoiceChannelEffectSend {
            channel_id: channel,
            guild_id: self.guild_of(channel),
            user_id: user,
            sound_id: sound.sound_id,
            source_guild_id: sound.guild_id,
            sound_volume: Some(sound.volume),
            emoji_id: sound.emoji_id,
            emoji_name: sound.emoji_name.clone(),
            url: sound.url.clone(),
            duration_ms: Some(sound.duration_ms),
            content_type: sound.content_type.clone(),
        };
        self.send(None, "VOICE_CHANNEL_EFFECT_SEND", to_json(&effect));
    }

    fn send_entrance(&self, user: Snowflake, channel: Snowflake, sound: &EntranceSound) {
        let play = EntranceSoundPlay {
            user_id: user,
            channel_id: channel,
            guild_id: self.guild_of(channel),
            sound_id: sound.id,
            hash: sound.hash.clone(),
            url: sound.url.clone(),
            duration_ms: sound.duration_ms,
            content_type: sound.content_type.clone(),
        };
        self.send(None, "ENTRANCE_SOUND_PLAY", to_json(&play));
    }

    fn guild_of(&self, channel: Snowflake) -> Option<Snowflake> {
        match self.places.get(&channel) {
            Some(Place::Voice(guild)) => Some(*guild),
            _ => None,
        }
    }

    /// A dispatch for every gateway session, or only for `to`.
    fn send(&self, to: Option<u64>, t: &str, d: Value) {
        // No receiver just means no gateway session is connected.
        let _ = self.dispatches.send(Broadcast {
            t: t.to_owned(),
            d,
            to,
            persona: None,
        });
    }
}

/// `viewer_stream_keys` of an op 4 resolved as the gateway does
/// (`resolve_viewer_stream_keys` and `validate_dm_viewer_stream_keys`): `kept` when the field
/// is left out, empty for `null`, otherwise every key checked, and the first bad one fails
/// them all.
fn resolve_viewer_keys(
    mutable: &Mutable,
    keys: ViewerKeys,
    kept: Vec<String>,
    guild: Option<Snowflake>,
    channel: Snowflake,
) -> Result<Vec<String>, GatewayErrorCode> {
    match keys {
        // Guilds and DMs alike keep the list (a new connection has none to keep).
        ViewerKeys::Keep => Ok(kept),
        ViewerKeys::Clear => Ok(Vec::new()),
        ViewerKeys::Invalid => Err(GatewayErrorCode::VoiceInvalidState),
        ViewerKeys::List(keys) => keys
            .iter()
            .map(|key| check_viewer_key(mutable, key, guild, channel))
            .collect(),
    }
}

/// One viewer key of an op 4 for `channel` (`validate_single_key` of the gateway): a stream
/// key of this channel, of the right scope, naming a connection that is in it.
fn check_viewer_key(
    mutable: &Mutable,
    raw: &Value,
    guild: Option<Snowflake>,
    channel: Snowflake,
) -> Result<String, GatewayErrorCode> {
    let invalid = GatewayErrorCode::VoiceInvalidState;
    let Some(text) = raw.as_str() else {
        return Err(invalid);
    };
    let key: StreamKey = text.parse().map_err(|_| invalid.clone())?;
    if key.channel_id != Some(channel) {
        return Err(invalid);
    }
    let scope_ok = match (key.scope, guild) {
        (StreamScope::Guild(of_key), Some(guild)) => of_key == guild,
        (StreamScope::Dm, None) => true,
        _ => false,
    };
    if !scope_ok {
        return Err(invalid);
    }
    // The gateway looks the connection up among the guild's (or the DM's) voice states.
    let streamer = mutable.connections.iter().find(|connection| {
        let state = &connection.state;
        state.connection_id == key.connection_id
            && match guild {
                Some(guild) => state.guild_id == Some(guild),
                None => state.channel_id == Some(channel),
            }
    });
    match streamer {
        None => Err(GatewayErrorCode::VoiceConnectionNotFound),
        Some(streamer) if streamer.state.channel_id == Some(channel) => Ok(text.to_owned()),
        Some(_) => Err(invalid),
    }
}

/// The key of the stream `state`'s connection shares (or would share).
fn stream_key(state: &VoiceState) -> StreamKey {
    StreamKey::new(
        state.guild_id,
        state.channel_id,
        state.connection_id.clone(),
    )
}

/// Whether `bytes` start like a JPEG (`looksLikeJpeg` of the API).
pub(crate) fn looks_like_jpeg(bytes: &[u8]) -> bool {
    bytes.len() > 3 && bytes.starts_with(&[0xff, 0xd8, 0xff])
}

/// The member of a made-up `fill_cameras` user: `guestNN`, no roles, no avatar.
fn filler_member(user: Snowflake, n: u64) -> GuildMember {
    GuildMember {
        user: UserRef::Full(UserPartial {
            id: user,
            username: format!("guest{n:02}"),
            discriminator: "0000".to_owned(),
            global_name: Some(format!("Guest {n}")),
            avatar: None,
            avatar_color: None,
            bot: false,
            system: false,
            flags: 0,
            mention_flags: None,
            mention_reply_flags: None,
            tag: None,
        }),
        nick: None,
        avatar: None,
        banner: None,
        accent_color: None,
        roles: Vec::new(),
        joined_at: user.timestamp(),
        mute: false,
        deaf: false,
        communication_disabled_until: None,
        profile_flags: None,
        mention_flags: None,
        mention_reply_flags: None,
        cosmetics: None,
    }
}

/// The connection `connection_id` of `user`, or their first one.
fn find<'a>(
    mutable: &'a Mutable,
    user: Snowflake,
    connection_id: Option<&str>,
) -> Result<&'a VoiceState, VoiceScriptError> {
    mutable
        .connections
        .iter()
        .map(|connection| &connection.state)
        .find(|state| {
            state.user_id == user && connection_id.is_none_or(|id| state.connection_id == id)
        })
        .ok_or(VoiceScriptError::NotInVoice(user))
}

/// `channel`, or the channel `user` is in.
fn channel_of(
    mutable: &Mutable,
    user: Snowflake,
    channel: Option<Snowflake>,
) -> Result<Snowflake, VoiceScriptError> {
    match channel {
        Some(channel) => Ok(channel),
        None => find(mutable, user, None)?
            .channel_id
            .ok_or(VoiceScriptError::NotInVoice(user)),
    }
}

fn sound(
    defaults: &[SoundboardSound],
    guild_sounds: &[SoundboardSound],
    sound_id: Snowflake,
) -> Option<SoundboardSound> {
    defaults
        .iter()
        .chain(guild_sounds)
        .find(|sound| sound.sound_id == sound_id)
        .cloned()
}

fn call_state(state: &VoiceState) -> CallVoiceState {
    CallVoiceState {
        user_id: state.user_id,
        channel_id: state.channel_id,
        session_id: state.session_id.clone(),
        self_mute: state.self_mute,
        self_deaf: state.self_deaf,
        self_video: state.self_video,
        self_stream: state.self_stream,
    }
}

fn refused(code: GatewayErrorCode) -> GatewayError {
    let message = match code {
        GatewayErrorCode::VoiceChannelNotFound => "Unknown voice channel",
        GatewayErrorCode::VoiceInvalidChannelType => "This channel is not a voice channel",
        GatewayErrorCode::VoiceConnectionNotFound => "Unknown voice connection",
        GatewayErrorCode::VoiceChannelFull => "Voice channel is full",
        _ => "Voice request refused",
    };
    GatewayError {
        code,
        message: message.to_owned(),
    }
}

fn unknown_guild() -> Refusal {
    Refusal::Status(404, "UNKNOWN_GUILD", "Unknown guild")
}

fn unknown_sound() -> Refusal {
    Refusal::Status(404, "UNKNOWN_SOUNDBOARD_SOUND", "Unknown soundboard sound")
}

fn must_be_jpeg() -> Refusal {
    Refusal::Status(400, "PREVIEW_MUST_BE_JPEG", "The preview must be a JPEG")
}

/// Whether a content type names JPEG (`includes('jpeg') || includes('jpg')` in the API).
fn is_jpeg_type(content_type: &str) -> bool {
    let content_type = content_type.to_ascii_lowercase();
    content_type.contains("jpeg") || content_type.contains("jpg")
}

/// `assertJpeg` of the API, stricter: the bytes must look like a JPEG *and* the content type,
/// when there is one, must name JPEG (the API takes either), so that a client sending
/// anything else is caught here. At most [`PREVIEW_MAX_BYTES`].
fn check_preview(content_type: Option<&str>, bytes: &[u8]) -> Result<(), Refusal> {
    if !looks_like_jpeg(bytes)
        || content_type.is_some_and(|content_type| !is_jpeg_type(content_type))
    {
        return Err(must_be_jpeg());
    }
    if bytes.len() > PREVIEW_MAX_BYTES {
        return Err(Refusal::Status(
            400,
            "FILE_SIZE_TOO_LARGE",
            "The preview is too large",
        ));
    }
    Ok(())
}

fn unknown_call() -> Refusal {
    Refusal::Status(404, "UNKNOWN_CALL", "There is no call in this channel")
}

/// `session_id` of the voice states of gateway session `session`.
fn session_name(session: u64) -> String {
    format!("{session:032x}")
}

fn media_url(base: &Url, name: &str) -> String {
    base.join(name)
        .map_or_else(|_| base.to_string(), String::from)
}

/// Content type of a clip, from its file name.
fn content_type(file: &str) -> &'static str {
    match file.rsplit_once('.').map(|(_, extension)| extension) {
        Some("wav") => "audio/wav",
        Some("mp3") => "audio/mpeg",
        Some("ogg" | "opus") => "audio/ogg",
        Some("flac") => "audio/flac",
        Some("jpg" | "jpeg") => JPEG,
        _ => "application/octet-stream",
    }
}

/// File extension for an uploaded clip of `content_type`.
fn extension(content_type: &str) -> &'static str {
    match content_type {
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/flac" => "flac",
        _ => "bin",
    }
}

/// The name of an entrance sound (`EntranceSoundService.normalizeName`): trimmed, 1 to 32
/// characters (the server counts UTF-16 units; the same for every name the client sends).
fn entrance_name(raw: &str) -> Result<String, EntranceRefusal> {
    let name = raw.trim();
    let length = name.encode_utf16().count();
    if length == 0 || length > ENTRANCE_SOUND_NAME_MAX_CHARS {
        return Err(EntranceRefusal::new(
            "name",
            "ENTRANCE_SOUND_NAME_LENGTH_INVALID",
            format!(
                "Entrance sound names must be between 1 and {ENTRANCE_SOUND_NAME_MAX_CHARS} characters."
            ),
        ));
    }
    Ok(name.to_owned())
}

fn entrance_not_found() -> EntranceRefusal {
    EntranceRefusal::new(
        "sound_id",
        "ENTRANCE_SOUND_NOT_FOUND",
        "Entrance sound not found.".to_owned(),
    )
}

/// `isValidEntranceSoundScopeId` of `EntranceSoundConstants.ts`: `global`, `guilds`, `dms`
/// or `guild:` and 1 to 20 digits.
fn is_valid_scope_id(scope_id: &str) -> bool {
    if matches!(scope_id, "global" | "guilds" | "dms") {
        return true;
    }
    scope_id.strip_prefix("guild:").is_some_and(|digits| {
        (1..=20).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// The extension of an entrance sound from its first bytes (the server asks its media
/// proxy for the format): `wav`, `ogg`, `mp3` or `m4a`.
fn sniff_audio(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        Some("wav")
    } else if bytes.starts_with(b"OggS") {
        Some("ogg")
    } else if bytes.starts_with(b"ID3")
        || (bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0)
    {
        Some("mp3")
    } else if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" {
        Some("m4a")
    } else {
        None
    }
}

/// How long a RIFF/WAVE file plays: its `data` chunk over the byte rate of its `fmt `
/// chunk, rounded to the millisecond as the service rounds. `None` for a broken header.
fn wav_duration_ms(bytes: &[u8]) -> Option<u64> {
    let u32_at = |at: usize| -> Option<u32> {
        Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    };
    let mut at = 12;
    let mut byte_rate = None;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32_at(at + 4)? as usize;
        let body = at + 8;
        if id == b"fmt " {
            byte_rate = Some(u32_at(body + 8)?);
        } else if id == b"data" {
            let rate = u64::from(byte_rate.filter(|rate| *rate > 0)?);
            let size = size.min(bytes.len() - body) as u64;
            return Some((size * 1000 + rate / 2) / rate);
        }
        at = body.checked_add(size)?.checked_add(size % 2)?;
    }
    None
}

/// 16 hex digits naming a clip's content (the service uses the first 16 of its MD5; the
/// devserver has no MD5, so FNV-1a 64).
fn content_hash(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// `{n, number}` of the server's messages in English: digits grouped by thousands.
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn to_json<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// Decodes the payload of a `data:<type>;base64,<payload>` URI: the content type and bytes.
pub(crate) fn decode_data_uri(uri: &str) -> Option<(String, Vec<u8>)> {
    let rest = uri.strip_prefix("data:")?;
    let (content_type, payload) = rest.split_once(";base64,")?;
    if content_type.is_empty() {
        return None;
    }
    Some((content_type.to_owned(), decode_base64(payload)?))
}

/// Standard base64 with padding.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    fn value(byte: u8) -> Option<u32> {
        Some(u32::from(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        }))
    }
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let last = index + 1 == bytes.len() / 4;
        let padding = chunk.iter().rev().take_while(|byte| **byte == b'=').count();
        if padding > 2 || (padding > 0 && !last) {
            return None;
        }
        let mut word = 0_u32;
        for byte in &chunk[..4 - padding] {
            word = (word << 6) | value(*byte)?;
        }
        word <<= 6 * u32::try_from(padding).ok()?;
        let [_, a, b, c] = word.to_be_bytes();
        out.extend_from_slice(&[a, b, c][..3 - padding]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_data_uris_decode() {
        assert_eq!(
            decode_data_uri("data:audio/wav;base64,UklGRg=="),
            Some(("audio/wav".to_owned(), b"RIFF".to_vec()))
        );
        assert_eq!(decode_base64("YWJj"), Some(b"abc".to_vec()));
        assert_eq!(decode_base64("YWI="), Some(b"ab".to_vec()));
        assert_eq!(decode_base64(""), Some(Vec::new()));
        assert_eq!(decode_base64("YW=I"), None);
        assert_eq!(decode_base64("YWJ"), None);
        assert_eq!(decode_base64("Y===",), None);
        assert_eq!(decode_data_uri("audio/wav;base64,UklGRg=="), None);
        assert_eq!(decode_data_uri("data:;base64,UklGRg=="), None);
    }

    #[test]
    fn steps_read_from_toml_with_their_defaults() {
        #[derive(Deserialize)]
        struct File {
            step: Vec<StepConfig>,
        }
        let file: File = toml::from_str(
            r#"
            [[step]]
            name = "a"
            after_ms = 5
            kind = "speak"
            user_id = "2"

            [[step]]
            kind = "mute"
            user_id = "3"
            connection_id = "x"

            [[step]]
            kind = "effect_send"
            user_id = "2"
            sound_id = "9"
            after_ms = 10
            every_ms = 2000
            "#,
        )
        .unwrap();
        assert_eq!(file.step[0].name.as_deref(), Some("a"));
        assert_eq!(file.step[0].after_ms, Some(5));
        assert_eq!(file.step[0].every_ms, None);
        assert_eq!(file.step[2].every_ms, Some(2000));
        assert_eq!(
            file.step[0].step,
            VoiceStep::Speak {
                user_id: Snowflake(2),
                connection_id: None,
                speaking: true
            }
        );
        assert_eq!(
            file.step[1].step,
            VoiceStep::Mute {
                user_id: Snowflake(3),
                connection_id: Some("x".to_owned()),
                self_mute: true,
                self_deaf: false
            }
        );
        assert_eq!(
            file.step[2].step,
            VoiceStep::EffectSend {
                user_id: Snowflake(2),
                channel_id: None,
                sound_id: Snowflake(9)
            }
        );
        let camera: File = toml::from_str(
            r#"
            [[step]]
            kind = "fill_cameras"
            channel_id = "7"

            [[step]]
            kind = "start_camera"
            user_id = "2"
            "#,
        )
        .unwrap();
        assert_eq!(
            camera.step[0].step,
            VoiceStep::FillCameras {
                channel_id: Snowflake(7),
                count: CAMERA_USER_LIMIT,
                camera: true
            }
        );
        assert_eq!(
            camera.step[1].step,
            VoiceStep::StartCamera {
                user_id: Snowflake(2),
                connection_id: None
            }
        );
        let overlay: File = toml::from_str(
            r#"
            [[step]]
            name = "both"
            kind = "together"

            [[step.steps]]
            kind = "leave"
            user_id = "2"

            [[step.steps]]
            kind = "mute"
            user_id = "3"

            [[step]]
            kind = "media_connection"
            connected = false
            "#,
        )
        .unwrap();
        assert_eq!(
            overlay.step[0].step,
            VoiceStep::Together {
                steps: vec![
                    VoiceStep::Leave {
                        user_id: Snowflake(2),
                        connection_id: None
                    },
                    VoiceStep::Mute {
                        user_id: Snowflake(3),
                        connection_id: None,
                        self_mute: true,
                        self_deaf: false
                    },
                ]
            }
        );
        assert_eq!(
            overlay.step[1].step,
            VoiceStep::MediaConnection { connected: false }
        );
        assert!(
            toml::from_str::<File>("[[step]]\nkind = \"media_connection\"\n").is_err(),
            "`connected` is required"
        );
        let typo = toml::from_str::<File>(
            r#"
            [[step]]
            kind = "speak"
            user_id = "2"
            speakin = false
            "#,
        );
        assert!(typo.is_err());
    }

    /// `[[voice.video_device]]` and `[[voice.audio_input]]` read with their defaults; a
    /// mode list or a member the client does not know is refused.
    #[test]
    fn local_devices_read_from_toml() {
        let config: VoiceConfig = toml::from_str(
            r#"
            [[video_device]]
            id = "card"
            name = "Card"
            modes = "capture_card_mjpeg_1080p60"

            [[video_device]]
            id = "cam"
            name = "Cam"

            [[audio_input]]
            id = "card-sound"
            name = "Card sound"
            tones = [[440.0, 0.5], [880.0, 0.25]]

            [[audio_input]]
            id = "mic"
            name = "Mic"
            "#,
        )
        .unwrap();
        assert_eq!(
            config.local_devices(),
            LocalDevices {
                video: vec![
                    LocalVideoDevice {
                        id: "card".to_owned(),
                        name: "Card".to_owned(),
                        modes: FakeModes::CaptureCardMjpeg1080p60,
                    },
                    LocalVideoDevice {
                        id: "cam".to_owned(),
                        name: "Cam".to_owned(),
                        modes: FakeModes::Webcam,
                    },
                ],
                inputs: vec![
                    LocalAudioInput {
                        id: "card-sound".to_owned(),
                        name: "Card sound".to_owned(),
                        tones: Some([[440.0, 0.5], [880.0, 0.25]]),
                    },
                    LocalAudioInput {
                        id: "mic".to_owned(),
                        name: "Mic".to_owned(),
                        tones: None,
                    },
                ],
            }
        );
        for wrong in [
            "[[video_device]]\nid = \"a\"\nname = \"A\"\nmodes = \"8k\"",
            "[[video_device]]\nid = \"a\"\nname = \"A\"\nfps = 60",
            "[[audio_input]]\nid = \"a\"\nname = \"A\"\nchannels = 2",
        ] {
            assert!(toml::from_str::<VoiceConfig>(wrong).is_err(), "{wrong}");
        }
    }

    fn fixtures() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
    }

    /// The `capture-card` scenario (Capture card plan, Task 7): the camera scenario's guild,
    /// two video devices (the card first), two inputs (the card's, stereo with a tone per
    /// side, then a microphone) and a watcher.
    #[tokio::test]
    async fn capture_card_scenario_has_two_devices_two_inputs_and_a_watcher() {
        let server = crate::DevServer::spawn(&fixtures(), "capture-card");
        let script = server.voice_script();
        let devices = script.local_devices();
        let names = |names: Vec<&str>| names.join(", ");
        assert_eq!(
            names(devices.video.iter().map(|d| d.name.as_str()).collect()),
            "USB Video, Integrated Camera"
        );
        assert_eq!(devices.video[0].modes, FakeModes::CaptureCardUsb3);
        assert_eq!(devices.video[1].modes, FakeModes::Webcam);
        assert_eq!(
            names(devices.inputs.iter().map(|d| d.name.as_str()).collect()),
            "Digital Audio Interface (USB Video), USB Microphone"
        );
        assert_eq!(devices.inputs[0].tones, Some([[440.0, 0.5], [880.0, 0.5]]));
        assert_eq!(devices.inputs[1].tones, None);
        // The card's sound carries the card's USB serial: pairing finds it (spec §5.1).
        assert!(devices.inputs[0].id.contains("usb-Fake_USB_Video_0001"));
        assert!(devices.video[0].id.contains("usb-Fake_USB_Video_0001"));
        assert_eq!(
            script.names(),
            ["hedy-watches-charlie", "hedy-stops-watching"]
        );
    }

    /// A scenario without devices has none: the client keeps its own fakes.
    #[tokio::test]
    async fn other_scenarios_declare_no_devices() {
        let server = crate::DevServer::spawn(&fixtures(), "camera");
        assert_eq!(
            server.voice_script().local_devices(),
            LocalDevices::default()
        );
    }

    /// Two devices of one kind with the same id, or a tone that is not a sound, are refused.
    #[test]
    fn local_devices_are_checked() {
        let check = |text: &str| {
            toml::from_str::<VoiceConfig>(text)
                .unwrap()
                .local_devices()
                .check()
        };
        assert!(check("[[video_device]]\nid = \"a\"\nname = \"A\"").is_ok());
        assert!(
            check("[[video_device]]\nid = \"a\"\nname = \"A\"\n[[video_device]]\nid = \"a\"\nname = \"B\"")
                .is_err()
        );
        assert!(check("[[audio_input]]\nid = \"\"\nname = \"A\"").is_err());
        assert!(
            check("[[audio_input]]\nid = \"a\"\nname = \"A\"\ntones = [[0.0, 0.5], [880.0, 0.5]]")
                .is_err()
        );
        assert!(
            check(
                "[[audio_input]]\nid = \"a\"\nname = \"A\"\ntones = [[440.0, 1.5], [880.0, 0.5]]"
            )
            .is_err()
        );
    }
}

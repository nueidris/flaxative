//! The voice and audio ports (Voice spec §5.3): what the store asks the LiveKit session and
//! the audio engine to do, and what they report back.
//!
//! [`VoiceCommand`]s travel in [`Effect::Voice`](crate::Effect::Voice) to `flaxative-voice`,
//! [`AudioCommand`]s in [`Effect::Audio`](crate::Effect::Audio) to `flaxative-audio`; the
//! runtime sends their answers as [`CoreEvent::Voice`](crate::CoreEvent::Voice) and
//! [`CoreEvent::Audio`](crate::CoreEvent::Audio). [`CaptureCommand`]s travel in
//! [`Effect::Capture`](crate::Effect::Capture) to the screen capture backend
//! (`flaxative-capture`), which answers with [`CoreEvent::Capture`](crate::CoreEvent::Capture)
//! (Screen share spec §6.4). Nothing here names a LiveKit, `cpal` or `flaxative-capture` type:
//! the runtime converts.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use fluxer_proto::rtc::CodecName;
use secrecy::SecretString;
use url::Url;

use crate::voice::camera::ports::HashedId;
use crate::voice::camera::{CameraEncode, CameraId, LocalPublication, device_hash};
use crate::voice::details::{DetailsTarget, TrackStats};
use crate::voice::soundboard::SoundBytes;

/// An instruction for the LiveKit session.
#[derive(Clone, Debug)]
pub enum VoiceCommand {
    /// Join the room at `url` (the endpoint of `VOICE_SERVER_UPDATE`, path included). While
    /// a room is up, this replaces it without a
    /// [`VoiceEvent::Disconnected`] in between.
    Connect {
        url: Url,
        /// The LiveKit access token. Not printed by `Debug`.
        token: SecretString,
        /// The shared key of an end-to-end encrypted channel. Not printed by `Debug`.
        e2ee_key: Option<SecretString>,
        /// The microphone track's bitrate ceiling in bit/s: the channel's, by the original's
        /// `resolveVoiceChannelBitrate` ([`mic_bitrate`](crate::voice::mic_bitrate)).
        max_bitrate: u32,
        /// Whether the microphone track is published in two channels (#1562, the original's
        /// `forceStereo`): stereo capture on and a channel of 64 kbit/s or more.
        stereo: bool,
    },
    /// Leave the room. Harmless when there is none.
    Disconnect,
    /// Mute or unmute the published microphone track. The track stays published.
    SetMicrophoneMuted(bool),
    /// Change the published microphone track's bitrate ceiling, in bit/s, in place: the
    /// channel of the call got another bitrate, or the guild another maximum (#1561, the
    /// original's `refreshMicrophonePublishSettings`). Applies to the next room too.
    SetMicrophoneBitrate(u32),
    /// Publish the microphone track again, in two channels or in one (#1562): the stereo
    /// setting changed, or the channel's bitrate crossed 64 kbit/s. The track keeps its
    /// mute; listeners see a new track. Applies to the next room too.
    SetMicrophoneStereo(bool),
    /// Start or stop receiving one track of a participant.
    SetSubscribed {
        identity: String,
        source: TrackSource,
        subscribed: bool,
    },
    /// Send a data packet to the room.
    PublishData {
        topic: String,
        payload: Vec<u8>,
        reliable: bool,
    },
    /// Publish this client's screen share: the frames the capture backend delivers, as a
    /// `screen_share` video track with `codec` and `params`, and with `with_audio` a
    /// `screen_share_audio` track fed by the stream audio capture. Answered with
    /// [`VoiceEvent::LocalTrackPublished`] for each track, carrying
    /// [`LocalPublication::Share`] with `share`.
    PublishScreenShare {
        /// The share this publication belongs to; its tracks are reported with it.
        share: ShareId,
        codec: VideoCodec,
        params: EncodeParams,
        with_audio: bool,
    },
    /// Change the encoding of the published screen share in place (resolution, frame rate,
    /// bitrate, degradation preference).
    UpdateScreenShareEncoding(EncodeParams),
    /// Publish the screen share again with another codec: unpublish, then publish the same
    /// capture (break-before-make, as the original does).
    RepublishScreenShare { codec: VideoCodec },
    /// Unpublish the screen share's video and audio tracks. Harmless when there are none.
    UnpublishScreenShare,
    /// Mute or unmute the published `screen_share_audio` track. The track stays published.
    SetScreenShareAudioMuted(bool),
    /// Publish this client's camera: the frames the camera capture delivers, as a `camera`
    /// video track with `codec` and `encode` (Camera spec §8.1). Answered with
    /// [`VoiceEvent::LocalTrackPublished`] carrying [`LocalPublication::Camera`] with `id`.
    PublishCamera {
        /// The camera publication this is; its track is reported with it.
        id: CameraId,
        codec: VideoCodec,
        encode: CameraEncode,
    },
    /// Unpublish the camera track. Harmless when there is none.
    UnpublishCamera,
    /// Change the encoding of the published camera in place (another device or quality).
    UpdateCameraEncoding(CameraEncode),
    /// Read the RTC statistics of one video once, for the stream details panel (#1166);
    /// answered with [`VoiceEvent::StreamStats`]. Harmless when the video is not there.
    ReadStreamStats(DetailsTarget),
}

/// Names one screen share of this client, from its [`VoiceCommand::PublishScreenShare`] on.
/// A publication that lands after its share ended is told from the next share's by it
/// (#923). The store hands out each id once per process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShareId(pub u64);

/// Something the LiveKit session reports.
#[derive(Clone, Debug, PartialEq)]
pub enum VoiceEvent {
    /// The room asked for with [`VoiceCommand::Connect`] is joined.
    Connected,
    /// The connection to the room dropped and the session is trying to restore it.
    Reconnecting,
    /// The connection to the room is back.
    Reconnected,
    /// The room is gone for good: left, removed, or reconnecting failed.
    Disconnected {
        reason: DisconnectReason,
    },
    /// [`VoiceCommand::Connect`] did not reach the room.
    ConnectFailed {
        error: String,
    },
    ParticipantJoined {
        identity: String,
    },
    ParticipantLeft {
        identity: String,
    },
    TrackPublished {
        identity: String,
        sid: String,
        source: TrackSource,
    },
    TrackUnpublished {
        identity: String,
        sid: String,
    },
    TrackMuted {
        identity: String,
        sid: String,
        muted: bool,
    },
    /// The identities LiveKit currently considers speaking.
    ActiveSpeakers(Vec<String>),
    /// A data packet from a participant.
    Data {
        identity: String,
        topic: String,
        payload: Vec<u8>,
    },
    /// Round-trip time of the signalling connection.
    Rtt(Duration),
    /// Whether frames of a participant decrypt (end-to-end encrypted channels only).
    E2eeState {
        identity: String,
        ok: bool,
    },
    /// One of this client's own tracks is published.
    LocalTrackPublished {
        sid: String,
        source: TrackSource,
        /// The share whose [`VoiceCommand::PublishScreenShare`], or the camera publication
        /// whose [`VoiceCommand::PublishCamera`], the track belongs to (also when the room
        /// published it again: a republish, a reconnect).
        publication: LocalPublication,
    },
    /// One of this client's own tracks is no longer published.
    LocalTrackUnpublished {
        sid: String,
    },
    /// What this build can encode (and whether in hardware) and decode. Sent once per
    /// process, before or after the first room.
    CodecCapabilities {
        encode: Vec<CodecCap>,
        decode: Vec<VideoCodec>,
    },
    /// The GPUs of this machine and their hardware encoders, for the "Encoding GPU"
    /// setting (#857). Sent once per process, with [`Self::CodecCapabilities`].
    EncoderGpus(Vec<crate::voice::gpu::EncoderGpu>),
    /// A subscribed video track delivered its first frame, or a frame of another size.
    VideoFrameInfo {
        identity: String,
        sid: String,
        width: u32,
        height: u32,
    },
    /// The room could not receive a track it was asked to ([`VoiceCommand::SetSubscribed`]);
    /// `error` is the session's words.
    SubscriptionFailed {
        identity: String,
        sid: String,
        error: String,
    },
    /// What the encoder of this client's screen share is doing, about once a second.
    EncoderStats {
        codec: VideoCodec,
        /// The encoder's name as WebRTC reports it (`libvpx`, `OpenH264`, `VAAPI`, …).
        implementation: String,
        hardware: bool,
        fps: f32,
        /// Bits per second.
        bitrate: u32,
    },
    /// A hardware encoder of this client's screen share was given up (#229, Windows): it
    /// failed its self-test, errored, stalled or produced a stream that would not decode.
    /// `to` names the encoder that takes over, `None` the software encoder.
    HardwareEncoderFallback {
        codec: VideoCodec,
        from: String,
        reason: String,
        to: Option<String>,
    },
    /// The answer to [`VoiceCommand::ReadStreamStats`]: what the statistics say of the
    /// video, `None` when the room has no such video or the statistics did not come.
    StreamStats {
        target: DetailsTarget,
        stats: Option<TrackStats>,
    },
}

/// What a published track carries (the original's `'microphone'`, `'camera'`,
/// `'screen_share'` and `'screen_share_audio'`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrackSource {
    Microphone,
    Camera,
    ScreenShare,
    ScreenShareAudio,
    /// A source this client does not know.
    Unknown,
}

/// Why the room ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisconnectReason {
    /// This client left ([`VoiceCommand::Disconnect`]).
    ClientInitiated,
    /// The same identity joined the room from elsewhere.
    DuplicateIdentity,
    /// The server removed this participant from the room.
    ParticipantRemoved,
    /// The server closed the room.
    RoomDeleted,
    /// The media server is shutting down.
    ServerShutdown,
    /// The connection was lost and could not be restored.
    ConnectionLost,
    /// Anything else, in the session's words.
    Other(String),
}

impl fmt::Display for DisconnectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ClientInitiated => "left the room",
            Self::DuplicateIdentity => "the connection joined from elsewhere",
            Self::ParticipantRemoved => "removed from the room",
            Self::RoomDeleted => "the room was closed",
            Self::ServerShutdown => "the voice server is shutting down",
            Self::ConnectionLost => "the connection was lost",
            Self::Other(reason) => reason,
        })
    }
}

/// An instruction for the audio engine.
#[derive(Clone, Debug, PartialEq)]
pub enum AudioCommand {
    /// List the devices again; answered with [`AudioEvent::Devices`].
    RefreshDevices,
    SetInputDevice(DeviceId),
    SetOutputDevice(DeviceId),
    /// Where every sound except the voices plays (#933, #1000: watched streams, chimes, the
    /// soundboard, media): `None` with the voices, on the output device; `Some` on this
    /// device, a second output.
    SetStreamOutputDevice(Option<DeviceId>),
    /// Open the microphone and feed the room.
    StartCapture(CaptureConfig),
    StopCapture,
    /// Change the microphone processing while capturing.
    SetCaptureConfig(CaptureConfig),
    /// Set the playback gain of one source (1.0 leaves it as received).
    SetGain {
        source: PlaybackSource,
        gain: f32,
    },
    /// Play a clip (a soundboard or entrance sound); answered with
    /// [`AudioEvent::ClipFinished`] carrying `tag`.
    PlayClip {
        clip: ClipRef,
        gain: f32,
        tag: ClipTag,
    },
    /// Play a sound file the store was handed rather than fetched (a sound being trimmed or
    /// edited before it is uploaded); answered with [`AudioEvent::ClipFinished`] carrying
    /// `tag`. `key` is fresh for every playback, so the engine never serves an older clip
    /// cached under it. The bytes are not printed by `Debug`.
    PlayClipBytes {
        key: String,
        bytes: SoundBytes,
        content_type: String,
        gain: f32,
        tag: ClipTag,
    },
    /// Stop the clip playing under `tag` (started with [`AudioCommand::PlayClip`] or
    /// [`AudioCommand::PlayClipBytes`]); the engine reports [`AudioEvent::ClipFinished`] for
    /// it. Other clips and the chimes play on. Harmless when nothing plays under `tag`.
    StopClip(ClipTag),
    /// Play one of the bundled sounds.
    PlayChime(Chime),
    /// Stop every playback of this bundled sound at once (a join sound that an entrance
    /// sound replaces, #781). Other chimes and the clips play on. Harmless when it is not
    /// playing.
    StopChime(Chime),
    /// Loop the microphone to the output, for the settings' microphone test.
    StartMicTest,
    StopMicTest,
    /// [`PlayChime`](Self::PlayChime) at `gain` times the output volume: the notification
    /// sounds' master volume when it is not 100 % (Desktop shell 14,
    /// [`shell::notif_prefs`](crate::shell::notif_prefs)), and their preview.
    PlayChimeAt {
        chime: Chime,
        gain: f32,
    },
    /// Play one registered cue from a selected notification pack at `gain` times output volume.
    PlayChimeInPackAt {
        chime: Chime,
        pack: NotificationSoundPack,
        gain: f32,
    },
    /// Audition a complete notification pack in registry order at the supplied gain.
    PreviewNotificationSoundPack {
        pack: NotificationSoundPack,
        gain: f32,
    },
    /// Open `device` as the "line input" of a device share (Capture card spec §5.2): a
    /// second capture stream, 48 kHz stereo, that bypasses the microphone's processing and
    /// feeds the share's `screen_share_audio` track only. With `monitor` it also plays
    /// locally on the sounds output ("Listen to this device", §5.4). Answered with
    /// [`AudioEvent::LineInputStarted`] or [`AudioEvent::LineInputFailed`]. Replaces a line
    /// input already open.
    OpenLineInput {
        device: DeviceId,
        monitor: bool,
    },
    /// Close the line input. Harmless when there is none.
    CloseLineInput,
    /// Play the open line input locally, or stop doing so.
    SetLineMonitor(bool),
}

/// Something the audio engine reports.
#[derive(Clone, Debug, PartialEq)]
pub enum AudioEvent {
    /// The devices, at startup and whenever they change.
    Devices(AudioDevices),
    /// The device in use disappeared; the engine fell back to the default one.
    DeviceLost {
        input: bool,
    },
    /// Level of the processed microphone signal, about 20 times a second.
    LocalLevel {
        rms: f32,
        gate_open: bool,
        /// What the voice-activity gate compared and its threshold; `None` without a gate.
        gate: Option<GateLevel>,
    },
    /// Levels of the remote participants by identity, about 20 times a second.
    RemoteLevels(Vec<(String, f32)>),
    /// A clip started with [`AudioCommand::PlayClip`] or [`AudioCommand::PlayClipBytes`]
    /// ended, or was stopped.
    ClipFinished {
        tag: ClipTag,
    },
    Error(String),
    /// What the microphone's noise suppression does: when capture starts with a backend and
    /// whenever that changes (#868).
    Denoise(DenoiseStatus),
    /// The line input asked for with [`AudioCommand::OpenLineInput`] delivers; `name` is the
    /// device's name, for the log and the summary.
    LineInputStarted {
        name: String,
    },
    /// The open line input's device went away; the engine closed it and opens nothing by
    /// itself.
    LineInputLost,
    /// The line input could not be opened, in the engine's words (no sample data).
    LineInputFailed(String),
}

/// Names an input or output device, as the audio engine listed it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DeviceId(pub String);

impl DeviceId {
    /// The original's `'default'`: whatever the system's default device is at the time.
    #[must_use]
    pub fn system_default() -> Self {
        Self("default".to_owned())
    }

    /// Whether this is [`DeviceId::system_default`].
    #[must_use]
    pub fn is_system_default(&self) -> bool {
        self.0 == "default"
    }
}

impl Default for DeviceId {
    fn default() -> Self {
        Self::system_default()
    }
}

/// One input or output device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: DeviceId,
    /// The name to show in the settings.
    pub name: String,
    /// Whether the system uses it by default.
    pub is_default: bool,
}

/// The devices the audio engine found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioDevices {
    pub inputs: Vec<AudioDevice>,
    pub outputs: Vec<AudioDevice>,
}

/// Something the mixer plays, whose gain can be set.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PlaybackSource {
    /// The audio of a remote participant, by LiveKit identity
    /// (`user_<user id>_<connection id>`).
    Participant(String),
    /// A playing clip.
    Clip(ClipTag),
    /// The screen-share audio of a remote participant, by LiveKit identity; separate from
    /// the same participant's microphone ([`PlaybackSource::Participant`]).
    Stream(String),
    /// An audio attachment played inline in a message, by its URL. Unused: Text chat 16
    /// plays attachments as clips (`ApiRequest::FetchMedia`, then `AudioCommand::PlayClip`,
    /// gain through [`PlaybackSource::Clip`]), so the runtime needs no arm for it.
    Attachment(String),
}

/// Names a clip to play: the key under which the runtime holds its fetched bytes and the
/// audio engine caches the decoded sound.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClipRef {
    pub key: String,
    /// The media type the server gave, as a hint for decoding.
    pub content_type: Option<String>,
}

/// Identifies one playback of a clip, chosen by the store and echoed in
/// [`AudioEvent::ClipFinished`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClipTag(pub u64);

/// The bundled sounds (the original's `SoundUtils.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Chime {
    /// Someone else joined this client's channel, or this client itself did (the original's
    /// self-join chime is the same `user-join` sound).
    UserJoin,
    UserLeave,
    /// This client moved itself to another channel of the guild (`user-move`).
    UserMove,
    Mute,
    Unmute,
    Deafen,
    Undeafen,
    VoiceDisconnect,
    ViewerJoin,
    ViewerLeave,
    IncomingCall,
    /// This client started sharing its screen.
    ScreenShareStart,
    /// This client stopped sharing its screen.
    ScreenShareStop,
    /// This client turned its camera on (`camera-on`).
    CameraOn,
    /// This client turned its camera off (`camera-off`).
    CameraOff,
    /// Someone else in this client's channel started streaming (#1527, a Flaxative addition:
    /// the original plays no sound for others' streams). The original's `stream-start`
    /// sound, with a switch of its own.
    UserStreamStart,
    /// A stream of someone else in this client's channel ended while they stayed in it
    /// (#1527): the original's `stream-stop` sound, with a switch of its own.
    UserStreamStop,
}

/// A complete notification sound pack. Original remains the default and keeps its current
/// bundled assets; the other packs are selected by the existing chime registry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NotificationSoundPack {
    #[default]
    Original,
    Crystal,
    Cozy,
    Retro,
}

impl NotificationSoundPack {
    /// Every whole-pack selection, in settings order.
    pub const ALL: [Self; 4] = [Self::Original, Self::Crystal, Self::Cozy, Self::Retro];

    /// Name shown in the sound-pack selector.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::Crystal => "Crystal",
            Self::Cozy => "Cozy",
            Self::Retro => "Retro",
        }
    }

    /// The pack's persistent local-settings value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Crystal => "crystal",
            Self::Cozy => "cozy",
            Self::Retro => "retro",
        }
    }

    /// The pack stored in settings; unknown strings remain ignored.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|pack| pack.as_str() == text)
    }
}

/// Noise suppression of the microphone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Denoise {
    /// RNNoise, the original's default backend.
    #[default]
    Rnnoise,
    /// DeepFilterNet3 (`deep_filter`).
    DeepFilter,
    /// None (studio mode, or the user's choice).
    None,
}

/// What the microphone's noise suppression does, as the audio engine reports it (#868).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum DenoiseStatus {
    /// The requested backend runs.
    Running(Denoise),
    /// The requested backend is loading; `standing_in` runs meanwhile.
    Starting {
        requested: Denoise,
        standing_in: Denoise,
    },
    /// The requested backend could not start, or stopped; `standing_in` runs instead.
    Failed {
        requested: Denoise,
        standing_in: Denoise,
        /// Why, in plain words, to follow "… could not start: ".
        reason: String,
    },
}

/// What the voice-activity gate compared over the last report (`flaxative_audio::GateLevel`):
/// its input's highest 2.5 ms RMS level (after the gain control and the noise suppression,
/// before the gate and the input volume) and the RMS level it opens at now. On one scale, so
/// that the level reaching the threshold is the gate opening; the mic test's meter shows
/// both (a Flaxative addition, Charles 2026-11-27).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GateLevel {
    pub level_rms: f32,
    pub threshold_rms: f32,
}

/// How the voice-activity gate decides that someone is speaking.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum GateThreshold {
    /// Follow the room's noise floor ("automatic sensitivity", the default).
    #[default]
    Auto,
    /// Open at or above this RMS level.
    Manual { threshold_rms: f32 },
}

/// How the microphone is captured and processed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureConfig {
    pub denoise: Denoise,
    /// The voice-activity gate; `None` for none (push-to-talk, studio mode, stereo).
    pub gate: Option<GateThreshold>,
    pub auto_gain: bool,
    pub echo_cancellation: bool,
    /// Capture two channels.
    pub stereo: bool,
    /// Microphone volume, 0–200 %.
    pub input_volume_percent: f32,
}

impl Default for CaptureConfig {
    /// The original's "voice" processing mode with its default settings.
    fn default() -> Self {
        Self {
            denoise: Denoise::Rnnoise,
            gate: Some(GateThreshold::Auto),
            auto_gain: true,
            echo_cancellation: true,
            stereo: false,
            input_volume_percent: 100.0,
        }
    }
}

/// A video codec a screen share can be encoded in (the original's `av1`, `h265`, `h264`,
/// `vp9` and `vp8`), in the original's preference order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum VideoCodec {
    Av1,
    H265,
    H264,
    Vp9,
    Vp8,
}

impl VideoCodec {
    /// Every codec, in the original's default ranking.
    pub const ALL: [Self; 5] = [Self::Av1, Self::H265, Self::H264, Self::Vp9, Self::Vp8];

    /// The codec as the RTC protocol names it.
    #[must_use]
    pub const fn codec_name(self) -> CodecName {
        match self {
            Self::Av1 => CodecName::Av1,
            Self::H265 => CodecName::H265,
            Self::H264 => CodecName::H264,
            Self::Vp9 => CodecName::Vp9,
            Self::Vp8 => CodecName::Vp8,
        }
    }

    /// The video codec of an RTC protocol name; `None` for `opus`.
    #[must_use]
    pub const fn from_codec_name(name: CodecName) -> Option<Self> {
        match name {
            CodecName::Opus => None,
            CodecName::Av1 => Some(Self::Av1),
            CodecName::H265 => Some(Self::H265),
            CodecName::H264 => Some(Self::H264),
            CodecName::Vp9 => Some(Self::Vp9),
            CodecName::Vp8 => Some(Self::Vp8),
        }
    }
}

/// A codec this build can encode, and whether in hardware.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CodecCap {
    pub codec: VideoCodec,
    pub hardware: bool,
}

/// What the encoder gives up first when the link or the machine cannot keep up (WebRTC's
/// degradation preference).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Degradation {
    /// Keep the resolution, drop frames (text and detail).
    MaintainResolution,
    /// Keep the frame rate, lower the resolution (motion).
    #[default]
    MaintainFramerate,
    /// Give up some of each (a device share, Capture card spec §4.4: the original's
    /// `balanced`).
    Balanced,
}

/// Which encoder implementation a screen share uses ("Encoder path" of the advanced media
/// settings).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EncoderBackend {
    /// Hardware where the build has it, software otherwise.
    #[default]
    Auto,
    PreferHardware,
    PreferSoftware,
}

/// How a screen share is encoded (spec §3.3, §6.3 "Encode parameters").
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EncodeParams {
    /// Pixels; even.
    pub width: u32,
    /// Pixels; even.
    pub height: u32,
    /// Frames per second.
    pub fps: u32,
    /// Bits per second.
    pub max_bitrate: u32,
    pub degradation: Degradation,
    /// `L1T3` or `L1T1` for AV1 and VP9, `None` for the other codecs.
    pub scalability_mode: Option<String>,
    pub backend: EncoderBackend,
    /// The GPU picked in "Encoding GPU" ([`EncoderGpu::id`](crate::voice::gpu::EncoderGpu)),
    /// when it is there and the backend is not "Prefer software": its encoder is tried
    /// alone, then software. `None`: the automatic order (#857).
    pub encoder_gpu: Option<String>,
    /// The picture is motion (a game through a capture device, Capture card spec §4.4): it
    /// is published from a source that is not a screencast. False for every screen and
    /// window share.
    pub motion: bool,
}

/// What to capture.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum SourceChoice {
    /// A screen or window from [`CaptureSources`], by its id.
    Source(String),
    /// Whatever the user picks in the system's own picker (the ScreenCast portal on
    /// Wayland).
    SystemPicker,
    /// A video capture device (a capture card, a camera) of the camera's device list, by
    /// its id (Capture card spec §3). `Debug` prints the id as a short hash.
    Device(DeviceId),
}

impl fmt::Debug for SourceChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Source(id) => f.debug_tuple("Source").field(id).finish(),
            Self::SystemPicker => f.write_str("SystemPicker"),
            Self::Device(device) => f.debug_tuple("Device").field(&HashedId(device)).finish(),
        }
    }
}

/// The size and rate frames are delivered at: scaled down to fit, aspect kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CaptureTarget {
    pub max_width: u32,
    pub max_height: u32,
    pub fps: u32,
}

/// Whose sound the stream audio carries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum AudioMode {
    /// Everything the system plays, except this client.
    #[default]
    System,
    /// Only these applications.
    Applications(Vec<AppMatch>),
}

/// Picks an application for [`AudioMode::Applications`].
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum AppMatch {
    /// The process and its children.
    Pid(u32),
    /// The application name it gives the sound server.
    Name(String),
    /// The name of its executable.
    Binary(String),
    /// Sound-server properties a stream (or, with `fluxer.target.objects`, the sink it
    /// plays to) must all have: an entry of the "Include apps" list, `fluxer.display.*`
    /// keys already dropped (audio spec §3.3).
    Props(BTreeMap<String, String>),
}

impl fmt::Debug for AppMatch {
    /// The kind only, never the value: a quick share's rule holds the game's process ids
    /// and executable (Game activity spec §9.4, #1149).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pid(_) => f.write_str("Pid(..)"),
            Self::Name(_) => f.write_str("Name(..)"),
            Self::Binary(_) => f.write_str("Binary(..)"),
            Self::Props(props) => write!(f, "Props({} keys)", props.len()),
        }
    }
}

/// Which sound goes into the stream audio (spec §9; the fork's Linux routing rule).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AudioRule {
    pub mode: AudioMode,
    /// Only streams that play to speakers.
    pub only_speakers: bool,
    /// Only streams that play to the default speakers.
    pub only_default_speakers: bool,
    /// Leave out device nodes.
    pub ignore_devices: bool,
    /// Leave out streams that are themselves captures.
    pub ignore_input_media: bool,
    /// Leave out virtual sinks.
    pub ignore_virtual: bool,
    /// Streams never routed, whatever the mode: the "Exclude from system" list as
    /// sound-server property patterns, `fluxer.display.*` keys already dropped.
    pub exclude: Vec<BTreeMap<String, String>>,
}

impl Default for AudioRule {
    /// The fork's defaults (`VoiceSettings.ts`).
    fn default() -> Self {
        Self {
            mode: AudioMode::System,
            only_speakers: true,
            only_default_speakers: true,
            ignore_devices: true,
            ignore_input_media: true,
            ignore_virtual: false,
            exclude: Vec::new(),
        }
    }
}

/// What a capture source is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceKind {
    Screen,
    Window,
    /// Stands for the system's own picker.
    SystemPicker,
    /// A video capture device (Capture card spec §3).
    Device,
}

/// A screen or window the capture backend can capture. Its thumbnail, if it has one, is in
/// the runtime's frame bus under the source id; the store never sees pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureSourceInfo {
    pub id: String,
    pub kind: SourceKind,
    pub title: String,
    pub app_name: Option<String>,
    /// The owning process, for application audio.
    pub pid: Option<u32>,
    /// A window's state where the OS tells it (quick share chooses among a game's windows
    /// by it).
    pub hints: WindowHints,
}

/// A window's state where the OS tells it; unknown is `None` / `false`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WindowHints {
    /// The window's size in pixels.
    pub size: Option<(u32, u32)>,
    pub fullscreen: bool,
    pub minimized: bool,
    pub active: bool,
}

/// What the capture backend can do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CaptureCapabilities {
    /// Sources can be listed for an in-app picker; without it the system's picker is used
    /// ([`SourceChoice::SystemPicker`]).
    pub in_app_picker: bool,
    /// The sound of one application (a window's process) can be captured.
    pub window_audio: bool,
}

/// The answer to [`CaptureCommand::ListSources`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaptureSources {
    pub sources: Vec<CaptureSourceInfo>,
    pub capabilities: CaptureCapabilities,
}

/// Why a capture ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EndReason {
    /// The captured window closed, or the screen went away.
    SourceClosed,
    /// The system ended the capture session (the portal was stopped from the tray).
    SessionEnded,
    /// The user cancelled the system picker.
    Cancelled,
}

/// An instruction for the capture backend, in [`Effect::Capture`](crate::Effect::Capture).
/// `Debug` prints device ids as short hashes.
#[derive(Clone, PartialEq, Eq)]
pub enum CaptureCommand {
    /// List the screens and windows; answered with [`CaptureEvent::Sources`]. With
    /// `thumbnails`, each gets one into the frame bus.
    ListSources { thumbnails: bool },
    /// Start capturing `source`, and with `audio` the stream audio by that rule. Answered
    /// with [`CaptureEvent::Started`], or [`CaptureEvent::Ended`] when the user cancels the
    /// system picker.
    Start {
        source: SourceChoice,
        target: CaptureTarget,
        audio: Option<AudioRule>,
    },
    /// Capture another source in the same session, without ending it.
    Switch { source: SourceChoice },
    /// Change the size, rate or audio rule while capturing; `audio: None` stops the stream
    /// audio.
    Update {
        target: CaptureTarget,
        audio: Option<AudioRule>,
    },
    /// Stop capturing. Harmless when nothing is captured.
    Stop,
    /// List the sound server's routable nodes for the "Audio sources" submenu; answered
    /// with [`CaptureEvent::AudioTargets`].
    ListAudioTargets,
    /// Open this capture device for the picker's preview (frames to the preview's own key,
    /// never to the room), closing the one previewed before; `None` closes the preview
    /// (Capture card spec §3). Answered like a start, with [`CaptureEvent::DeviceMode`].
    PreviewDevice(Option<DeviceId>),
}

impl fmt::Debug for CaptureCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ListSources { thumbnails } => f
                .debug_struct("ListSources")
                .field("thumbnails", thumbnails)
                .finish(),
            Self::Start {
                source,
                target,
                audio,
            } => f
                .debug_struct("Start")
                .field("source", source)
                .field("target", target)
                .field("audio", audio)
                .finish(),
            Self::Switch { source } => f.debug_struct("Switch").field("source", source).finish(),
            Self::Update { target, audio } => f
                .debug_struct("Update")
                .field("target", target)
                .field("audio", audio)
                .finish(),
            Self::Stop => f.write_str("Stop"),
            Self::ListAudioTargets => f.write_str("ListAudioTargets"),
            Self::PreviewDevice(device) => f
                .debug_tuple("PreviewDevice")
                .field(&device.as_ref().map(HashedId))
                .finish(),
        }
    }
}

/// Something the capture backend reports, as [`CoreEvent::Capture`](crate::CoreEvent::Capture).
/// `Debug` prints device ids as short hashes.
#[derive(Clone, PartialEq, Eq)]
pub enum CaptureEvent {
    Sources(CaptureSources),
    /// The first frame arrived, at this size.
    Started {
        width: u32,
        height: u32,
    },
    /// No new frame for 3 s.
    Stalled,
    /// Frames again after [`CaptureEvent::Stalled`].
    Resumed,
    Ended {
        reason: EndReason,
    },
    Error(String),
    /// The stream audio a share asked for could not start, and why (the backend's error,
    /// for the log). The original then ends the share and says so
    /// (`ScreenShareStartFlow.ts` `failRequestedAudioCapture`).
    AudioFailed(String),
    /// The answer to [`CaptureCommand::ListAudioTargets`]: the routable nodes, or `None`
    /// when there is no PipeWire (the submenu is hidden).
    AudioTargets(Option<Vec<AudioNode>>),
    /// The mode a capture device delivers in, once it started (for a share or the
    /// preview): the stream runs at the device's rate when it is below the setting's
    /// (Capture card spec §4.2).
    DeviceMode {
        width: u32,
        height: u32,
        fps: u32,
    },
    /// The audio input that belongs to each video device that has one (Capture card spec
    /// §5.1), by the camera's device id and the audio engine's input id; computed when
    /// either list changes. A device without a pair is not listed.
    DevicePairs(Vec<(DeviceId, String)>),
}

impl fmt::Debug for CaptureEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sources(sources) => f.debug_tuple("Sources").field(sources).finish(),
            Self::Started { width, height } => f
                .debug_struct("Started")
                .field("width", width)
                .field("height", height)
                .finish(),
            Self::Stalled => f.write_str("Stalled"),
            Self::Resumed => f.write_str("Resumed"),
            Self::Ended { reason } => f.debug_struct("Ended").field("reason", reason).finish(),
            Self::Error(error) => f.debug_tuple("Error").field(error).finish(),
            Self::AudioFailed(error) => f.debug_tuple("AudioFailed").field(error).finish(),
            Self::AudioTargets(nodes) => f.debug_tuple("AudioTargets").field(nodes).finish(),
            Self::DeviceMode { width, height, fps } => f
                .debug_struct("DeviceMode")
                .field("width", width)
                .field("height", height)
                .field("fps", fps)
                .finish(),
            Self::DevicePairs(pairs) => f
                .debug_tuple("DevicePairs")
                .field(
                    &pairs
                        .iter()
                        .map(|(video, input)| (HashedId(video), device_hash(input)))
                        .collect::<Vec<_>>(),
                )
                .finish(),
        }
    }
}

/// One node of the sound server (a playback stream, a sink, …) as the capture backend
/// lists it: its properties, projected to the fields the original asks for
/// (`LinuxAudioCapture.ts:43-58`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct AudioNode(pub BTreeMap<String, String>);

#[cfg(test)]
mod app_match_tests {
    use super::*;

    #[test]
    fn app_match_debug_names_no_process_and_no_executable() {
        // Game activity spec §9.4 (#1149): a quick share's audio rule carries the game's
        // process ids and executable; its `Debug` prints neither.
        let rule = AudioMode::Applications(vec![
            AppMatch::Pid(31_337),
            AppMatch::Binary("examplequest.exe".to_owned()),
            AppMatch::Name("Example Quest".to_owned()),
            AppMatch::Props(BTreeMap::from([(
                "application.name".to_owned(),
                "Example Quest".to_owned(),
            )])),
        ]);
        let printed = format!("{rule:?}");
        for secret in ["31337", "examplequest", "Example Quest", "application.name"] {
            assert!(!printed.contains(secret), "{secret:?} in {printed}");
        }
        assert!(printed.contains("Pid"), "{printed}");
        assert!(printed.contains("Binary"), "{printed}");
        assert!(printed.contains("Props"), "{printed}");
    }
}

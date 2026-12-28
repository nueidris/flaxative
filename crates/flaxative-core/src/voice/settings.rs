//! The voice settings (the original's persisted `VoiceSettings` store, facts §8), what they
//! make of the microphone ([`capture_config`]) and which devices they select.
//!
//! The settings belong to this machine: they are kept in the local settings, apply to every
//! account and are changed with [`UserAction::SetVoiceSetting`],
//! [`UserAction::SetInputDevice`] and [`UserAction::SetOutputDevice`]. The screen-share
//! fields of [`VideoSettings`] decide how a share is captured and encoded
//! ([`stream::params`](crate::voice::stream::params)); the camera fields decide how the
//! camera is captured, encoded and shown ([`camera`](crate::voice::camera), sub-project 5).
//!
//! Two things are kept in step with the settings, each told only when it changed:
//!
//! - the audio engine captures with [`capture_config`] while a call or a microphone test
//!   runs ([`AudioCommand::SetCaptureConfig`]);
//! - the audio engine uses the selected devices. A selected device the engine does not
//!   list (unplugged) is replaced by the system default for as long as it is missing; the
//!   stored choice stays, and the device is used again when it comes back.
//!
//! Differences from the original: one processing mode for every microphone (the original
//! remembers one per device label), and only RNNoise or nothing as noise suppression (the
//! other backends are kept as a choice and resolve to RNNoise).

use std::collections::BTreeMap;

use crate::admin::channel::{BITRATE_DEFAULT, BITRATE_MIN, max_bitrate};
use crate::app::App;
use crate::channels::Channels;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, SettingsTab, UserAction};
use crate::machine::MachineVoice;
use crate::persist::PersistResult;
use crate::voice::Voice;
use crate::voice::port::{
    AudioCommand, AudioDevice, AudioEvent, CaptureConfig, Denoise, DeviceId, GateLevel,
    GateThreshold, VoiceEvent,
};
use crate::voice::speaking::DEFAULT_VAD_THRESHOLD;
use crate::voice::stream::LocalCodecs;
use crate::voice::transmit::{
    PTT_RELEASE_DELAY_DEFAULT_MS, PTT_RELEASE_DELAY_MAX_MS, PTT_RELEASE_DELAY_MIN_MS, TransmitMode,
};
use crate::voice::volumes::{DEFAULT_VOLUME_PERCENT, MAX_VOLUME_PERCENT};

/// The highest position of the sensitivity slider (`vadThreshold`).
pub const MAX_VAD_THRESHOLD: u8 = 100;
/// The highest soundboard volume, in percent (the original's `clampSoundboardVolume`).
pub const MAX_SOUNDBOARD_VOLUME: u8 = 100;
/// The range of [`VideoSettings::frame_rate`] (the original's `VIDEO_FRAME_RATE_MIN` and
/// `_MAX`).
pub const VIDEO_FRAME_RATE_MIN: u8 = 15;
pub const VIDEO_FRAME_RATE_MAX: u8 = 120;
/// A stored push-to-talk key name as the window matches it (the DOM's
/// `KeyboardEvent.code`): the logo keys an earlier recorder stored as `SuperLeft` /
/// `SuperRight` (iced's names) read as `MetaLeft` / `MetaRight`; any other name as it is.
fn dom_key_name(name: &str) -> String {
    match name {
        "SuperLeft" => "MetaLeft".to_owned(),
        "SuperRight" => "MetaRight".to_owned(),
        name => name.to_owned(),
    }
}

/// The longest key name [`VoiceSettings::ptt_key`] keeps, in bytes.
pub const MAX_PTT_KEY_BYTES: usize = 64;
/// The longest [`VideoSettings::encoder_gpu`] kept, in bytes (an id is about 22).
pub const MAX_ENCODER_GPU_ID_BYTES: usize = 128;
/// The longest [`VideoSettings::device_audio_input`] kept, in bytes (a sound server's node
/// name or a Windows endpoint id is well under it).
pub const MAX_DEVICE_AUDIO_INPUT_BYTES: usize = 512;
/// The stored name of [`VideoSettings::device_audio_mode`]. A file without it is from before
/// device shares had audio settings of their own.
const DEVICE_AUDIO_MODE_KEY: &str = "device_share_audio_source_mode";

/// A microphone can send two channels from this channel bitrate on (the original's
/// `STEREO_VOICE_MIN_AUDIO_BITRATE_BPS`).
const STEREO_MIN_BITRATE_BPS: u32 = 64_000;

/// The gate's manual threshold at the ends and the middle of the sensitivity slider (the
/// original's `LOCAL_MIN_RMS`, `LOCAL_DEFAULT_RMS` and `LOCAL_MAX_RMS`).
const GATE_MIN_RMS: f32 = 0.0003;
const GATE_DEFAULT_RMS: f32 = 0.008;
const GATE_MAX_RMS: f32 = 0.04;

/// Defines an enum of the original's string constants, with its spelling in the settings
/// file.
macro_rules! stored_enum {
    (
        $(#[$meta:meta])*
        $name:ident { $( $(#[$variant_meta:meta])* $variant:ident => $text:literal, )+ }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub enum $name {
            $( $(#[$variant_meta])* $variant, )+
        }

        impl $name {
            /// Every value, in the original's order.
            pub const ALL: &'static [Self] = &[ $( Self::$variant, )+ ];

            /// The original's name of the value, which is also how it is stored.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $( Self::$variant => $text, )+
                }
            }

            /// The value with this name; `None` for anything else.
            #[must_use]
            pub fn parse(text: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|value| value.as_str() == text)
            }
        }
    };
}

stored_enum! {
    /// How the microphone is processed (`voiceProcessingMode`).
    VoiceProcessingMode {
        /// Echo cancellation and RNNoise always, automatic gain as set, the gate automatic.
        #[default]
        Voice => "voice",
        /// Nothing is done to the signal: no processing, no gate, no push-to-talk.
        Studio => "studio",
        /// Every switch is the user's.
        Custom => "custom",
    }
}

stored_enum! {
    /// A noise suppression backend of the original (`VoiceNoiseSuppressionBackend`). The
    /// native client has [`Self::None`], [`Self::Rnnoise`] and [`Self::DeepFilter`]; the
    /// others can be chosen, as in the original's settings, and resolve to RNNoise
    /// ([`Self::resolve`]).
    NoiseSuppressionBackend {
        None => "none",
        Standard => "standard",
        Gate => "gate",
        Speex => "speex",
        #[default]
        Rnnoise => "rnnoise",
        Gtcrn => "gtcrn",
        DeepFilter => "deep_filter",
    }
}

impl NoiseSuppressionBackend {
    /// What the audio engine runs for this choice.
    #[must_use]
    pub const fn resolve(self) -> Denoise {
        match self {
            Self::None => Denoise::None,
            Self::DeepFilter => Denoise::DeepFilter,
            Self::Rnnoise | Self::Standard | Self::Gate | Self::Speex | Self::Gtcrn => {
                Denoise::Rnnoise
            }
        }
    }

    /// Whether the native client has this backend itself rather than a stand-in.
    #[must_use]
    pub const fn is_implemented(self) -> bool {
        matches!(self, Self::None | Self::Rnnoise | Self::DeepFilter)
    }
}

stored_enum! {
    /// `cameraResolution`.
    CameraResolution {
        Low => "low",
        #[default]
        Medium => "medium",
        High => "high",
    }
}

stored_enum! {
    /// `screenshareResolution`.
    ScreenshareResolution {
        Low240p => "low_240p",
        Low480p => "low_480p",
        #[default]
        Medium => "medium",
        High => "high",
        Ultra => "ultra",
        Source => "source",
    }
}

stored_enum! {
    /// `streamingMode`.
    StreamingMode {
        Gaming => "gaming",
        #[default]
        Screenshare => "screenshare",
        Custom => "custom",
    }
}

stored_enum! {
    /// `preferredVideoCodec` and `preferredScreenShareCodec`.
    CodecPreference {
        #[default]
        Auto => "auto",
        Av1 => "av1",
        H265 => "h265",
        H264 => "h264",
        Vp9 => "vp9",
        Vp8 => "vp8",
    }
}

stored_enum! {
    /// `screenShareContentHint` ("Content hint" of the encoder controls): what the encoder
    /// is told the custom mode shares. The other modes have their own.
    ScreenShareContentHint {
        Auto => "auto",
        Detail => "detail",
        Motion => "motion",
        #[default]
        Text => "text",
    }
}

stored_enum! {
    /// The corner the picture-in-picture card sits in (`PiPCorner` of
    /// `features/ui/state/PiP.ts`, stored there as `pip_corner`). The user moves it by
    /// dragging the card ([`crate::voice::call_view::PipBounds::snap`]).
    PipCorner {
        TopLeft => "top-left",
        TopRight => "top-right",
        #[default]
        BottomRight => "bottom-right",
        BottomLeft => "bottom-left",
    }
}

stored_enum! {
    /// How the call view lays out the call while streams are watched (`LayoutMode` of
    /// `features/voice/state/VoiceCallLayout.ts`, "Grid view" of the More options menu).
    CallLayout {
        /// The pinned stream large, the others in a mini grid (today's layout).
        #[default]
        Focus => "focus",
        /// Every tile alike, the watched streams included.
        Grid => "grid",
    }
}

stored_enum! {
    /// `screenShareEncoderMode` ("Encoder path" of the encoder controls).
    ScreenShareEncoderMode {
        #[default]
        Auto => "auto",
        Hardware => "hardware",
        Software => "software",
    }
}

stored_enum! {
    /// `screenShareScalabilityMode` ("SVC mode" of the encoder controls): the layers of an
    /// AV1 or VP9 share.
    ScreenShareScalabilityMode {
        /// Temporal layers (`L1T3`), as the original chooses.
        #[default]
        Auto => "auto",
        /// One layer (`L1T1`).
        SingleLayer => "single_layer",
        /// Temporal layers (`L1T3`).
        Temporal => "temporal",
    }
}

stored_enum! {
    /// `screenShareAudioSourceMode`: where the stream audio of a screen comes from.
    ScreenShareAudioSourceMode {
        /// No stream audio.
        None => "none",
        /// Everything the system plays, except this client.
        #[default]
        System => "system",
        /// The sources of [`VideoSettings::audio_include_sources`].
        Specific => "specific",
    }
}

stored_enum! {
    /// Where the stream audio of an application share comes from: a window, or the game of
    /// "Stream <game>" (not in the original, whose "Shared window audio" scope lasts one
    /// share). Kept apart from [`ScreenShareAudioSourceMode`], so that a choice made for
    /// window shares does not change what screen shares send, and the other way round.
    WindowShareAudioMode {
        /// The shared application's own sound: its process and the processes it started.
        #[default]
        SharedWindow => "shared_window",
        /// Everything the system plays, except this client and the "Exclude from system"
        /// list.
        System => "system",
        /// The sources of [`VideoSettings::window_audio_include_sources`].
        Specific => "specific",
    }
}

stored_enum! {
    /// Where the stream audio of a capture device share comes from. Kept apart from
    /// [`ScreenShareAudioSourceMode`] and [`WindowShareAudioMode`], so that a choice made for
    /// one kind of share does not change what another sends. A source with nothing to send
    /// is silent: none is replaced by the system's sound or a microphone.
    DeviceShareAudioMode {
        /// The input paired with the video device ("Device audio only").
        #[default]
        Device => "device",
        /// The input chosen in "Audio device" ([`VideoSettings::device_audio_input`]).
        Microphone => "microphone",
        /// Everything the system plays, except this client and the sources of
        /// [`VideoSettings::device_audio_exclude_sources`] (Linux).
        System => "system",
        /// The sources of [`VideoSettings::device_audio_include_sources`] (Linux).
        Apps => "apps",
    }
}

impl DeviceShareAudioMode {
    /// The capture backend routes the sound ([`Self::System`], [`Self::Apps`]); otherwise it
    /// is an audio input.
    #[must_use]
    pub const fn is_routed(self) -> bool {
        matches!(self, Self::System | Self::Apps)
    }
}

/// One entry of the stream audio's include or exclude list (the original's
/// `Record<string, string>`): sound-server properties a stream must all have, such as
/// `application.name`. Kept sorted by property name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct AudioSourceMatch(pub BTreeMap<String, String>);

impl AudioSourceMatch {
    /// An entry with these properties.
    pub fn from_props<K: Into<String>, V: Into<String>>(
        props: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        Self(
            props
                .into_iter()
                .map(|(key, value)| (key.into(), value.into()))
                .collect(),
        )
    }

    /// Whether the entry can be kept in the settings file: at least one property, no empty
    /// name, no `=` in a name and none of the two separators anywhere.
    fn is_storable(&self) -> bool {
        let clean = |text: &str| !text.contains([ENTRY_SEPARATOR, PROP_SEPARATOR]);
        !self.0.is_empty()
            && self.0.iter().all(|(key, value)| {
                !key.is_empty() && !key.contains('=') && clean(key) && clean(value)
            })
    }
}

/// Separates the entries of a stored source list (ASCII record separator).
const ENTRY_SEPARATOR: char = '\u{1e}';
/// Separates the `name=value` properties of a stored entry (ASCII unit separator).
const PROP_SEPARATOR: char = '\u{1f}';

/// A source list as one text of the settings file: entries separated by U+001E, their
/// `name=value` properties by U+001F. Entries that cannot be written so are left out.
fn store_sources(list: &[AudioSourceMatch]) -> String {
    list.iter()
        .filter(|entry| entry.is_storable())
        .map(|entry| {
            entry
                .0
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join(&PROP_SEPARATOR.to_string())
        })
        .collect::<Vec<_>>()
        .join(&ENTRY_SEPARATOR.to_string())
}

/// Reads [`store_sources`]' text back; an unreadable entry is dropped, at most
/// [`MAX_AUDIO_SOURCES`] are kept.
fn load_sources(text: &str) -> Vec<AudioSourceMatch> {
    text.split(ENTRY_SEPARATOR)
        .filter_map(|entry| {
            let props: Option<BTreeMap<String, String>> = entry
                .split(PROP_SEPARATOR)
                .map(|prop| {
                    let (key, value) = prop.split_once('=')?;
                    Some((key.to_owned(), value.to_owned()))
                })
                .collect();
            props
                .map(AudioSourceMatch)
                .filter(AudioSourceMatch::is_storable)
        })
        .take(MAX_AUDIO_SOURCES)
        .collect()
}

/// The most entries a stream audio source list keeps.
pub const MAX_AUDIO_SOURCES: usize = 64;

/// The seven "Audio settings" switches of the Linux stream settings menu (the original's
/// `linuxAudioCapture*`, `VoiceSettings.ts:491-497`): how the stream audio of a screen share
/// is routed, and what the "Audio sources" submenu offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(clippy::struct_excessive_bools)] // Seven independent switches, as the original.
pub struct LinuxAudioCapture {
    /// "Only speakers": the system mix takes only streams that play to a sink.
    pub only_speakers: bool,
    /// "Only default speakers": only streams that play to the default sink.
    pub only_default_speakers: bool,
    /// "Ignore input media": leave out capture streams.
    pub ignore_input_media: bool,
    /// "Ignore virtual": leave out virtual nodes, and do not offer them as sources.
    pub ignore_virtual: bool,
    /// "Ignore hardware devices": leave out device nodes. Excludes `device_select`.
    pub ignore_devices: bool,
    /// "Granular selection": offer sources by process, media name and class too.
    pub granular_select: bool,
    /// "Device selection": offer sinks as sources. Excludes `ignore_devices`.
    pub device_select: bool,
}

impl Default for LinuxAudioCapture {
    fn default() -> Self {
        Self {
            only_speakers: true,
            only_default_speakers: true,
            ignore_input_media: true,
            ignore_virtual: false,
            ignore_devices: true,
            granular_select: false,
            device_select: false,
        }
    }
}

impl LinuxAudioCapture {
    /// Takes one switch in. Turning "Ignore hardware devices" on turns "Device selection"
    /// off and the reverse (`StreamSettingsMenuContent.tsx:1130-1160`).
    fn apply(&mut self, change: LinuxAudioCaptureChange) {
        match change {
            LinuxAudioCaptureChange::OnlySpeakers(on) => self.only_speakers = on,
            LinuxAudioCaptureChange::OnlyDefaultSpeakers(on) => self.only_default_speakers = on,
            LinuxAudioCaptureChange::IgnoreInputMedia(on) => self.ignore_input_media = on,
            LinuxAudioCaptureChange::IgnoreVirtual(on) => self.ignore_virtual = on,
            LinuxAudioCaptureChange::IgnoreDevices(on) => {
                self.ignore_devices = on;
                if on {
                    self.device_select = false;
                }
            }
            LinuxAudioCaptureChange::GranularSelect(on) => self.granular_select = on,
            LinuxAudioCaptureChange::DeviceSelect(on) => {
                self.device_select = on;
                if on {
                    self.ignore_devices = false;
                }
            }
        }
    }
}

/// One switch of [`LinuxAudioCapture`], in [`VoiceSettingChange::LinuxAudioCapture`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LinuxAudioCaptureChange {
    OnlySpeakers(bool),
    OnlyDefaultSpeakers(bool),
    IgnoreInputMedia(bool),
    IgnoreVirtual(bool),
    /// `true` also turns `device_select` off.
    IgnoreDevices(bool),
    GranularSelect(bool),
    /// `true` also turns `ignore_devices` off.
    DeviceSelect(bool),
}

/// The voice settings, with the original's defaults. Its `Debug` never prints the
/// push-to-talk key (desktop shell spec §12, #919).
#[derive(Clone, PartialEq, Eq)]
pub struct VoiceSettings {
    /// The microphone the user chose. [`Voice::input_device`] is the one in use.
    pub input_device: DeviceId,
    /// The speakers the user chose. [`Voice::output_device`] is the one in use.
    pub output_device: DeviceId,
    /// "Sounds and streams output device" (#933, #1000): where every sound except the voices
    /// plays (watched streams, chimes, the soundboard, media). `None` for "Same as output
    /// device", the default; otherwise the device the user chose for it. Stored as
    /// `stream_output_device`, its name from when it carried the streams only.
    /// [`Voice::stream_output_device`] is where it plays. The native client's own setting:
    /// the original has one output device.
    pub stream_output_device: Option<DeviceId>,
    /// The camera the user chose ([`CameraDeviceInfo::id`]); the system default is the
    /// system's camera.
    ///
    /// [`CameraDeviceInfo::id`]: crate::voice::camera::CameraDeviceInfo::id
    pub video_device: DeviceId,
    /// Microphone volume in percent, 0–200.
    pub input_volume: u8,
    /// Volume of everything that is heard, in percent, 0–200.
    pub output_volume: u8,
    /// Asked for in the custom mode; the voice mode has it on and the studio mode off.
    /// Stored, but without effect until something cancels echo (#90).
    pub echo_cancellation: bool,
    /// Applies in the voice and custom modes.
    pub auto_gain_control: bool,
    /// The backend the user chose for the custom mode (`noiseSuppressionBackendPrefV1`);
    /// `None` for no choice, which is RNNoise.
    pub noise_suppression: Option<NoiseSuppressionBackend>,
    /// Whether the user wants to send two channels (`stereoMicrophonePrefV1`); `None` for
    /// no choice, which is one.
    pub stereo_microphone: Option<bool>,
    pub processing_mode: VoiceProcessingMode,
    /// The sensitivity slider, 0–100: the level from which someone counts as speaking, and
    /// in the custom mode with `vad_auto_sensitivity` off the level that opens the gate.
    pub vad_threshold: u8,
    /// The gate follows the room's noise floor. Applies in the custom mode; the voice mode
    /// always does.
    pub vad_auto_sensitivity: bool,
    pub show_connection_avatar_stack: bool,
    /// Show the connection ids of a user's devices (`showVoiceConnectionIdPrefV2`).
    pub show_connection_id: bool,
    pub show_connection_volume_controls: bool,
    pub soundboard_sounds_enabled: bool,
    /// Soundboard volume in percent, 0–100.
    pub soundboard_volume: u8,
    pub prioritize_speaking_participants: bool,
    /// The original keeps this, the delay and the key in its `Keybind` store.
    pub transmit_mode: TransmitMode,
    /// How long the microphone stays live after the push-to-talk key is released, in
    /// milliseconds, 20–2000.
    pub ptt_release_delay_ms: u16,
    /// The push-to-talk key, in whatever spelling the UI uses for keys; `None` for none.
    /// Without a key push-to-talk does not apply (see [`MachineVoice::ptt_active`](crate::machine::MachineVoice::ptt_active)).
    pub ptt_key: Option<String>,
    /// Camera and screen share settings.
    pub video: VideoSettings,
    /// Advanced → Experimental: take part in end-to-end encrypted voice (Voice spec §8).
    /// Off by default, until the native frames are verified against the original's: off,
    /// the client identifies as not capable (`e2ee_capable: false`) and ignores a channel
    /// key. The native client's own setting; the original is always capable.
    pub experimental_e2ee: bool,
    /// Privacy & Safety → "Disable stream previews" (the original's
    /// `PrivacyPreferences.disableStreamPreviews`): this client's shares upload no preview
    /// thumbnail. Switching it on stops the uploads of a running share at once.
    pub disable_stream_previews: bool,
}

impl std::fmt::Debug for VoiceSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceSettings")
            .field("input_device", &self.input_device)
            .field("output_device", &self.output_device)
            .field("stream_output_device", &self.stream_output_device)
            .field("video_device", &self.video_device)
            .field("input_volume", &self.input_volume)
            .field("output_volume", &self.output_volume)
            .field("echo_cancellation", &self.echo_cancellation)
            .field("auto_gain_control", &self.auto_gain_control)
            .field("noise_suppression", &self.noise_suppression)
            .field("stereo_microphone", &self.stereo_microphone)
            .field("processing_mode", &self.processing_mode)
            .field("vad_threshold", &self.vad_threshold)
            .field("vad_auto_sensitivity", &self.vad_auto_sensitivity)
            .field("show_connection_avatar_stack", &self.show_connection_avatar_stack)
            .field("show_connection_id", &self.show_connection_id)
            .field("show_connection_volume_controls", &self.show_connection_volume_controls)
            .field("soundboard_sounds_enabled", &self.soundboard_sounds_enabled)
            .field("soundboard_volume", &self.soundboard_volume)
            .field("prioritize_speaking_participants", &self.prioritize_speaking_participants)
            .field("transmit_mode", &self.transmit_mode)
            .field("ptt_release_delay_ms", &self.ptt_release_delay_ms)
            // Whether a key is set, never which.
            .field("ptt_key", &self.ptt_key.as_ref().map(|_| crate::shell::REDACTED_KEY))
            .field("video", &self.video)
            .field("experimental_e2ee", &self.experimental_e2ee)
            .field("disable_stream_previews", &self.disable_stream_previews)
            .finish()
    }
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self {
            input_device: DeviceId::system_default(),
            output_device: DeviceId::system_default(),
            stream_output_device: None,
            video_device: DeviceId::system_default(),
            input_volume: DEFAULT_VOLUME_PERCENT,
            output_volume: DEFAULT_VOLUME_PERCENT,
            echo_cancellation: true,
            auto_gain_control: true,
            noise_suppression: None,
            stereo_microphone: None,
            processing_mode: VoiceProcessingMode::Voice,
            vad_threshold: DEFAULT_VAD_THRESHOLD,
            vad_auto_sensitivity: true,
            show_connection_avatar_stack: true,
            show_connection_id: true,
            show_connection_volume_controls: false,
            soundboard_sounds_enabled: true,
            soundboard_volume: MAX_SOUNDBOARD_VOLUME,
            prioritize_speaking_participants: false,
            transmit_mode: TransmitMode::VoiceActivity,
            ptt_release_delay_ms: PTT_RELEASE_DELAY_DEFAULT_MS,
            ptt_key: None,
            video: VideoSettings::default(),
            experimental_e2ee: false,
            disable_stream_previews: false,
        }
    }
}

/// The original's camera and screen share settings that the voice settings screen shows.
/// They are stored and loaded; sub-projects 3 (screen share) and 5 (camera) use them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoSettings {
    pub camera_resolution: CameraResolution,
    pub mirror_camera: bool,
    pub screenshare_resolution: ScreenshareResolution,
    /// Frames per second, 15–120.
    pub frame_rate: u8,
    pub streaming_mode: StreamingMode,
    pub hide_stream_preview: bool,
    pub mute_stream_audio: bool,
    pub share_app_audio: bool,
    pub share_desktop_audio: bool,
    pub share_device_audio: bool,
    pub preferred_video_codec: CodecPreference,
    pub preferred_screen_share_codec: CodecPreference,
    /// "Allow AV1 for screen sharing", on by default (#1535; the original's
    /// `screenShareAv1OptIn` is off by default). "Automatic" still uses AV1 only where it is
    /// encoded in hardware ([`rank_codecs`](crate::voice::stream::rank_codecs)); off, AV1 is
    /// never used, pinned or not. Stored as `screen_share_av1`.
    pub screen_share_av1: bool,
    pub screen_share_hevc_opt_in: bool,
    /// Bits per second; `None` lets the client choose. Used only with the quality
    /// entitlement.
    pub screen_share_bitrate: Option<u32>,
    /// Show this client's own stream tile (`showMyOwnScreenShare`).
    pub show_my_own_screen_share: bool,
    /// Pause the own stream's preview while the window is not focused
    /// (`pauseOwnScreenSharePreviewOnUnfocus`).
    pub pause_own_preview_on_unfocus: bool,
    /// No picture-in-picture overlay while watching from elsewhere
    /// (`disablePictureInPicturePopoutScreenShare`).
    pub disable_pip_popout: bool,
    /// Where the picture-in-picture card sits (#934; the original's `pip_corner`).
    pub pip_corner: PipCorner,
    /// "Grid view" of the call's More options menu (#935). The original does not keep it
    /// across restarts; here it is stored.
    pub call_layout: CallLayout,
    /// "Show non-video participants" of the call's More options menu
    /// (`showNonVideoParticipants`, on by default). Off, the call grid leaves out the
    /// tiles of participants without a camera; the stream tiles stay.
    pub show_non_video_participants: bool,
    pub content_hint: ScreenShareContentHint,
    pub encoder_mode: ScreenShareEncoderMode,
    /// "Encoding GPU" (#857, not in the original): the [`EncoderGpu::id`] of the GPU whose
    /// encoder a share tries first; `None` for "Automatic". A GPU that is not there counts
    /// as "Automatic". Stored on this machine only, like every voice setting.
    ///
    /// [`EncoderGpu::id`]: crate::voice::gpu::EncoderGpu::id
    pub encoder_gpu: Option<String>,
    pub scalability_mode: ScreenShareScalabilityMode,
    pub audio_source_mode: ScreenShareAudioSourceMode,
    /// The sources the stream audio takes in the "specific" mode
    /// (`screenShareAudioIncludeSources`).
    pub audio_include_sources: Vec<AudioSourceMatch>,
    /// The sources the stream audio leaves out (`screenShareAudioExcludeSources`).
    pub audio_exclude_sources: Vec<AudioSourceMatch>,
    /// Where an application share's sound comes from (a native addition, stored as
    /// `window_share_audio_source_mode`).
    pub window_audio_mode: WindowShareAudioMode,
    /// The sources an application share sends in [`WindowShareAudioMode::Specific`]
    /// (`window_share_audio_include_sources`).
    pub window_audio_include_sources: Vec<AudioSourceMatch>,
    /// The "Audio settings" switches of the stream settings menu (Linux).
    pub linux_capture: LinuxAudioCapture,
    /// Show this client's own camera tile (`showMyOwnCamera`, More options).
    pub show_my_own_camera: bool,
    /// Hide the own camera without asking first (the "Don't ask again" of
    /// `HideOwnCameraConfirmModal`, the original's `VoicePrompts`).
    pub skip_hide_own_camera_confirm: bool,
    /// "Audio device" of a device share (Capture card spec §5.1; the original's
    /// `screenShareAudioDeviceId`): the audio engine's id of the input chosen for the
    /// stream's sound; `None` for "Device audio only" (the input paired with the video
    /// device, or no sound). Stored as `screen_share_audio_device_id`.
    pub device_audio_input: Option<String>,
    /// "Listen to this device" (Capture card spec §5.4, a native addition): a device
    /// share's sound also plays locally. Off by default.
    pub device_audio_monitor: bool,
    /// Where a device share's sound comes from (`device_share_audio_source_mode`).
    /// A migrated microphone without an explicit input stays silent until one is picked.
    pub device_audio_mode: DeviceShareAudioMode,
    /// The sources a device share sends in [`DeviceShareAudioMode::Apps`]
    /// (`device_share_audio_include_sources`).
    pub device_audio_include_sources: Vec<AudioSourceMatch>,
    /// The sources a device share leaves out in [`DeviceShareAudioMode::System`]
    /// (`device_share_audio_exclude_sources`).
    pub device_audio_exclude_sources: Vec<AudioSourceMatch>,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            camera_resolution: CameraResolution::Medium,
            mirror_camera: true,
            screenshare_resolution: ScreenshareResolution::Medium,
            frame_rate: 30,
            streaming_mode: StreamingMode::Screenshare,
            hide_stream_preview: false,
            mute_stream_audio: false,
            share_app_audio: true,
            share_desktop_audio: true,
            share_device_audio: true,
            preferred_video_codec: CodecPreference::Auto,
            preferred_screen_share_codec: CodecPreference::Auto,
            screen_share_av1: true,
            screen_share_hevc_opt_in: false,
            screen_share_bitrate: None,
            show_my_own_screen_share: true,
            pause_own_preview_on_unfocus: true,
            disable_pip_popout: false,
            pip_corner: PipCorner::BottomRight,
            call_layout: CallLayout::Focus,
            show_non_video_participants: true,
            content_hint: ScreenShareContentHint::Text,
            encoder_mode: ScreenShareEncoderMode::Auto,
            encoder_gpu: None,
            scalability_mode: ScreenShareScalabilityMode::Auto,
            audio_source_mode: ScreenShareAudioSourceMode::System,
            audio_include_sources: Vec::new(),
            audio_exclude_sources: Vec::new(),
            window_audio_mode: WindowShareAudioMode::SharedWindow,
            window_audio_include_sources: Vec::new(),
            linux_capture: LinuxAudioCapture::default(),
            show_my_own_camera: true,
            skip_hide_own_camera_confirm: false,
            device_audio_input: None,
            device_audio_monitor: false,
            device_audio_mode: DeviceShareAudioMode::Device,
            device_audio_include_sources: Vec::new(),
            device_audio_exclude_sources: Vec::new(),
        }
    }
}

impl VideoSettings {
    /// A legacy microphone choice without a specific input must not open the default.
    #[must_use]
    pub fn needs_device_microphone(&self) -> bool {
        self.device_audio_mode == DeviceShareAudioMode::Microphone
            && self.device_audio_input.is_none()
    }

    /// The device share audio settings of a file from before they were kept apart (the
    /// original's `VoiceSettings.ts` migration). The old microphone switch takes priority
    /// over selected applications, then the normalized input or paired device applies.
    fn migrate_device_audio(&mut self, routes_applications: bool, microphone: bool) {
        self.device_audio_exclude_sources
            .clone_from(&self.audio_exclude_sources);
        if microphone {
            self.device_audio_mode = DeviceShareAudioMode::Microphone;
        } else if routes_applications
            && self.audio_source_mode == ScreenShareAudioSourceMode::Specific
            && !self.audio_include_sources.is_empty()
        {
            self.device_audio_mode = DeviceShareAudioMode::Apps;
            self.device_audio_include_sources
                .clone_from(&self.audio_include_sources);
        }
    }

    /// Takes in a screen-share change of [`VoiceSettingChange`]; the others are not its.
    fn apply(&mut self, change: &VoiceSettingChange) {
        match change {
            VoiceSettingChange::StreamingMode(mode) => self.streaming_mode = *mode,
            VoiceSettingChange::ScreenshareResolution(resolution) => {
                self.screenshare_resolution = *resolution;
            }
            VoiceSettingChange::VideoFrameRate(rate) => self.frame_rate = *rate,
            VoiceSettingChange::ScreenShareBitrate(bitrate) => self.screen_share_bitrate = *bitrate,
            VoiceSettingChange::HideStreamPreview(on) => self.hide_stream_preview = *on,
            VoiceSettingChange::ShareAppAudio(on) => self.share_app_audio = *on,
            VoiceSettingChange::ShareDesktopAudio(on) => self.share_desktop_audio = *on,
            VoiceSettingChange::PreferredScreenShareCodec(codec) => {
                self.preferred_screen_share_codec = *codec;
            }
            VoiceSettingChange::ScreenShareAv1(on) => self.screen_share_av1 = *on,
            VoiceSettingChange::ScreenShareHevcOptIn(on) => self.screen_share_hevc_opt_in = *on,
            VoiceSettingChange::ShowMyOwnScreenShare(on) => self.show_my_own_screen_share = *on,
            VoiceSettingChange::PauseOwnPreviewOnUnfocus(on) => {
                self.pause_own_preview_on_unfocus = *on;
            }
            VoiceSettingChange::DisablePipPopout(on) => self.disable_pip_popout = *on,
            VoiceSettingChange::PipCorner(corner) => self.pip_corner = *corner,
            VoiceSettingChange::CallLayout(layout) => self.call_layout = *layout,
            VoiceSettingChange::ShowNonVideoParticipants(on) => {
                self.show_non_video_participants = *on;
            }
            VoiceSettingChange::ContentHint(hint) => self.content_hint = *hint,
            VoiceSettingChange::EncoderMode(mode) => self.encoder_mode = *mode,
            VoiceSettingChange::EncoderGpu(gpu) => self.encoder_gpu.clone_from(gpu),
            VoiceSettingChange::ScalabilityMode(mode) => self.scalability_mode = *mode,
            VoiceSettingChange::AudioSourceMode(mode) => self.audio_source_mode = *mode,
            VoiceSettingChange::AudioIncludeSources(list) => {
                self.audio_include_sources.clone_from(list);
            }
            VoiceSettingChange::AudioExcludeSources(list) => {
                self.audio_exclude_sources.clone_from(list);
            }
            VoiceSettingChange::WindowAudioMode(mode) => self.window_audio_mode = *mode,
            VoiceSettingChange::WindowAudioIncludeSources(list) => {
                self.window_audio_include_sources.clone_from(list);
            }
            VoiceSettingChange::LinuxAudioCapture(change) => self.linux_capture.apply(*change),
            VoiceSettingChange::CameraResolution(resolution) => {
                self.camera_resolution = *resolution;
            }
            VoiceSettingChange::MirrorCamera(on) => self.mirror_camera = *on,
            VoiceSettingChange::ShowMyOwnCamera(on) => self.show_my_own_camera = *on,
            VoiceSettingChange::SkipHideOwnCameraConfirm(on) => {
                self.skip_hide_own_camera_confirm = *on;
            }
            VoiceSettingChange::ShareDeviceAudio(on) => self.share_device_audio = *on,
            VoiceSettingChange::DeviceAudioInput(input) => {
                self.device_audio_input.clone_from(input);
                self.device_audio_mode = DeviceShareAudioMode::Device;
            }
            VoiceSettingChange::DeviceAudioMonitor(on) => self.device_audio_monitor = *on,
            VoiceSettingChange::DeviceAudioMode(mode) => {
                self.device_audio_mode = *mode;
                if *mode == DeviceShareAudioMode::Device {
                    self.device_audio_input = None;
                }
            }
            VoiceSettingChange::DeviceAudioIncludeSources(list) => {
                self.device_audio_include_sources.clone_from(list);
            }
            VoiceSettingChange::DeviceAudioExcludeSources(list) => {
                self.device_audio_exclude_sources.clone_from(list);
            }
            _ => {}
        }
    }

    /// Every value usable: the frame rate in range, the retired 240p as 480p (the
    /// original's `RETIRED_SCREENSHARE_RESOLUTION_REPLACEMENT`), no zero bitrate, only
    /// source entries the settings file can hold.
    fn normalize(&mut self) {
        self.frame_rate = self
            .frame_rate
            .clamp(VIDEO_FRAME_RATE_MIN, VIDEO_FRAME_RATE_MAX);
        if self.screenshare_resolution == ScreenshareResolution::Low240p {
            self.screenshare_resolution = ScreenshareResolution::Low480p;
        }
        if self.screen_share_bitrate == Some(0) {
            self.screen_share_bitrate = None;
        }
        if self
            .encoder_gpu
            .as_ref()
            .is_some_and(|id| id.is_empty() || id.len() > MAX_ENCODER_GPU_ID_BYTES)
        {
            self.encoder_gpu = None;
        }
        // The original's "default" is no choice, as is an empty id.
        if self.device_audio_input.as_ref().is_some_and(|id| {
            id.is_empty() || id == "default" || id.len() > MAX_DEVICE_AUDIO_INPUT_BYTES
        }) {
            self.device_audio_input = None;
        }
        if self.device_audio_mode == DeviceShareAudioMode::Device
            && self.device_audio_input.is_some()
        {
            self.device_audio_mode = DeviceShareAudioMode::Microphone;
        }
        for list in [
            &mut self.audio_include_sources,
            &mut self.audio_exclude_sources,
            &mut self.window_audio_include_sources,
            &mut self.device_audio_include_sources,
            &mut self.device_audio_exclude_sources,
        ] {
            list.retain(AudioSourceMatch::is_storable);
            list.truncate(MAX_AUDIO_SOURCES);
        }
    }
}

/// One change to the [`VoiceSettings`], carried by [`UserAction::SetVoiceSetting`]. Numbers
/// outside a setting's range are brought into it. The devices have their own actions
/// ([`UserAction::SetInputDevice`], [`UserAction::SetOutputDevice`]), because the audio
/// engine is told about them.
/// Its `Debug` never prints the push-to-talk key (desktop shell spec §12, #919).
#[derive(Clone, PartialEq, Eq)]
pub enum VoiceSettingChange {
    /// 0–200 %.
    InputVolume(u8),
    /// 0–200 %.
    OutputVolume(u8),
    EchoCancellation(bool),
    AutoGainControl(bool),
    /// `None` goes back to no choice.
    NoiseSuppression(Option<NoiseSuppressionBackend>),
    /// `None` goes back to no choice.
    StereoMicrophone(Option<bool>),
    ProcessingMode(VoiceProcessingMode),
    /// 0–100.
    VadThreshold(u8),
    VadAutoSensitivity(bool),
    ShowConnectionAvatarStack(bool),
    ShowConnectionId(bool),
    ShowConnectionVolumeControls(bool),
    SoundboardSoundsEnabled(bool),
    /// 0–100 %.
    SoundboardVolume(u8),
    PrioritizeSpeakingParticipants(bool),
    TransmitMode(TransmitMode),
    /// 20–2000 ms.
    PttReleaseDelayMs(u16),
    /// The key the shortcut recorder captured, or `None` to clear it.
    PttKey(Option<String>),
    /// Advanced → Experimental → end-to-end encrypted voice. Changing it identifies to the
    /// gateway again (see [`VoiceSettings::experimental_e2ee`]).
    ExperimentalE2ee(bool),
    /// Privacy & Safety → stream previews (see [`VoiceSettings::disable_stream_previews`]).
    DisableStreamPreviews(bool),
    // Screen share (Screen share spec §10, §11). While a share runs, a change that alters
    // its encoding updates the capture and the encoder.
    StreamingMode(StreamingMode),
    /// The retired `low_240p` is stored as `low_480p`.
    ScreenshareResolution(ScreenshareResolution),
    /// 15–120 frames per second.
    VideoFrameRate(u8),
    /// Bits per second; `None` (or 0) lets the client choose.
    ScreenShareBitrate(Option<u32>),
    HideStreamPreview(bool),
    ShareAppAudio(bool),
    ShareDesktopAudio(bool),
    PreferredScreenShareCodec(CodecPreference),
    ScreenShareAv1(bool),
    ScreenShareHevcOptIn(bool),
    ShowMyOwnScreenShare(bool),
    PauseOwnPreviewOnUnfocus(bool),
    DisablePipPopout(bool),
    /// The picture-in-picture card was dropped in this corner.
    PipCorner(PipCorner),
    /// "Grid view" on or off.
    CallLayout(CallLayout),
    /// "Show non-video participants" on or off.
    ShowNonVideoParticipants(bool),
    ContentHint(ScreenShareContentHint),
    EncoderMode(ScreenShareEncoderMode),
    /// "Encoding GPU": a GPU's [`EncoderGpu::id`](crate::voice::gpu::EncoderGpu::id), or
    /// `None` for "Automatic" (#857).
    EncoderGpu(Option<String>),
    ScalabilityMode(ScreenShareScalabilityMode),
    AudioSourceMode(ScreenShareAudioSourceMode),
    AudioIncludeSources(Vec<AudioSourceMatch>),
    AudioExcludeSources(Vec<AudioSourceMatch>),
    /// Where an application share's sound comes from.
    WindowAudioMode(WindowShareAudioMode),
    /// The sources an application share sends in [`WindowShareAudioMode::Specific`].
    WindowAudioIncludeSources(Vec<AudioSourceMatch>),
    /// One of the "Audio settings" switches (Linux).
    LinuxAudioCapture(LinuxAudioCaptureChange),
    // Camera (Camera spec §5.3, §10.4). While the camera is on, a quality or device change
    // restarts the capture and keeps the publication (Camera plan, Task 7).
    CameraResolution(CameraResolution),
    MirrorCamera(bool),
    /// The camera to use; the system default, or an empty id, for the system's camera.
    VideoDevice(DeviceId),
    ShowMyOwnCamera(bool),
    SkipHideOwnCameraConfirm(bool),
    // Capture devices (Capture card spec §5). While a device share runs, a change of the
    // input or the switch opens, closes or replaces its line input.
    /// "Audio device": an audio input's id, or `None` for "Device audio only". Either is
    /// also where the sound comes from then ([`DeviceShareAudioMode::Microphone`] or
    /// [`DeviceShareAudioMode::Device`]).
    DeviceAudioInput(Option<String>),
    /// "Listen to this device".
    DeviceAudioMonitor(bool),
    /// Where a device share's sound comes from. [`DeviceShareAudioMode::Device`] forgets the
    /// chosen input.
    DeviceAudioMode(DeviceShareAudioMode),
    /// The sources a device share sends in [`DeviceShareAudioMode::Apps`].
    DeviceAudioIncludeSources(Vec<AudioSourceMatch>),
    /// The sources a device share leaves out in [`DeviceShareAudioMode::System`].
    DeviceAudioExcludeSources(Vec<AudioSourceMatch>),
    /// "Capture device audio" (`share_device_audio`).
    ShareDeviceAudio(bool),
}

impl std::fmt::Debug for VoiceSettingChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        macro_rules! variants {
            ($($variant:ident),* $(,)?) => {
                match self {
                    // Whether a key is set, never which (desktop shell spec §12, #919).
                    Self::PttKey(key) => f
                        .debug_tuple("PttKey")
                        .field(&key.as_ref().map(|_| crate::shell::REDACTED_KEY))
                        .finish(),
                    $(Self::$variant(value) => {
                        f.debug_tuple(stringify!($variant)).field(value).finish()
                    })*
                }
            };
        }
        variants!(
            InputVolume,
            OutputVolume,
            EchoCancellation,
            AutoGainControl,
            NoiseSuppression,
            StereoMicrophone,
            ProcessingMode,
            VadThreshold,
            VadAutoSensitivity,
            ShowConnectionAvatarStack,
            ShowConnectionId,
            ShowConnectionVolumeControls,
            SoundboardSoundsEnabled,
            SoundboardVolume,
            PrioritizeSpeakingParticipants,
            TransmitMode,
            PttReleaseDelayMs,
            ExperimentalE2ee,
            DisableStreamPreviews,
            StreamingMode,
            ScreenshareResolution,
            VideoFrameRate,
            ScreenShareBitrate,
            HideStreamPreview,
            ShareAppAudio,
            ShareDesktopAudio,
            PreferredScreenShareCodec,
            ScreenShareAv1,
            ScreenShareHevcOptIn,
            ShowMyOwnScreenShare,
            PauseOwnPreviewOnUnfocus,
            DisablePipPopout,
            PipCorner,
            CallLayout,
            ShowNonVideoParticipants,
            ContentHint,
            EncoderMode,
            EncoderGpu,
            ScalabilityMode,
            AudioSourceMode,
            AudioIncludeSources,
            AudioExcludeSources,
            WindowAudioMode,
            WindowAudioIncludeSources,
            LinuxAudioCapture,
            CameraResolution,
            MirrorCamera,
            VideoDevice,
            ShowMyOwnCamera,
            SkipHideOwnCameraConfirm,
            DeviceAudioInput,
            DeviceAudioMonitor,
            DeviceAudioMode,
            DeviceAudioIncludeSources,
            DeviceAudioExcludeSources,
            ShareDeviceAudio,
        )
    }
}

/// A value of the settings file: what [`VoiceSettings::stored`] hands to `flaxative-platform`
/// and [`VoiceSettings::from_stored`] takes back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoredValue {
    Bool(bool),
    Int(i64),
    Text(String),
}

impl StoredValue {
    fn bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// The number, brought into `min..=max`.
    fn clamped(&self, min: u16, max: u16) -> Option<u16> {
        match self {
            Self::Int(value) => u16::try_from((*value).clamp(i64::from(min), i64::from(max))).ok(),
            _ => None,
        }
    }

    fn percent(&self, max: u8) -> Option<u8> {
        self.clamped(0, u16::from(max))
            .and_then(|value| u8::try_from(value).ok())
    }

    fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    fn device(&self) -> Option<DeviceId> {
        self.text()
            .filter(|id| !id.is_empty())
            .map(|id| DeviceId(id.to_owned()))
    }
}

impl VoiceSettings {
    /// Takes one change in, with its number brought into range.
    pub(crate) fn apply(&mut self, change: &VoiceSettingChange) {
        match change {
            VoiceSettingChange::InputVolume(percent) => self.input_volume = *percent,
            VoiceSettingChange::OutputVolume(percent) => self.output_volume = *percent,
            VoiceSettingChange::EchoCancellation(on) => self.echo_cancellation = *on,
            VoiceSettingChange::AutoGainControl(on) => self.auto_gain_control = *on,
            VoiceSettingChange::NoiseSuppression(backend) => self.noise_suppression = *backend,
            VoiceSettingChange::StereoMicrophone(stereo) => self.stereo_microphone = *stereo,
            VoiceSettingChange::ProcessingMode(mode) => self.processing_mode = *mode,
            VoiceSettingChange::VadThreshold(slider) => self.vad_threshold = *slider,
            VoiceSettingChange::VadAutoSensitivity(on) => self.vad_auto_sensitivity = *on,
            VoiceSettingChange::ShowConnectionAvatarStack(on) => {
                self.show_connection_avatar_stack = *on;
            }
            VoiceSettingChange::ShowConnectionId(on) => self.show_connection_id = *on,
            VoiceSettingChange::ShowConnectionVolumeControls(on) => {
                self.show_connection_volume_controls = *on;
            }
            VoiceSettingChange::SoundboardSoundsEnabled(on) => {
                self.soundboard_sounds_enabled = *on;
            }
            VoiceSettingChange::SoundboardVolume(percent) => self.soundboard_volume = *percent,
            VoiceSettingChange::PrioritizeSpeakingParticipants(on) => {
                self.prioritize_speaking_participants = *on;
            }
            VoiceSettingChange::TransmitMode(mode) => self.transmit_mode = *mode,
            VoiceSettingChange::PttReleaseDelayMs(delay) => self.ptt_release_delay_ms = *delay,
            VoiceSettingChange::PttKey(key) => self.ptt_key.clone_from(key),
            VoiceSettingChange::ExperimentalE2ee(on) => self.experimental_e2ee = *on,
            VoiceSettingChange::DisableStreamPreviews(on) => self.disable_stream_previews = *on,
            VoiceSettingChange::VideoDevice(device) => self.video_device.clone_from(device),
            change => self.video.apply(change),
        }
        self.normalize();
    }

    /// The settings as loaded, where anything can be written: every number within its
    /// range, and no empty or endless names.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        self.normalize();
        self
    }

    fn normalize(&mut self) {
        self.input_volume = self.input_volume.min(MAX_VOLUME_PERCENT);
        self.output_volume = self.output_volume.min(MAX_VOLUME_PERCENT);
        self.vad_threshold = self.vad_threshold.min(MAX_VAD_THRESHOLD);
        self.soundboard_volume = self.soundboard_volume.min(MAX_SOUNDBOARD_VOLUME);
        self.ptt_release_delay_ms = self
            .ptt_release_delay_ms
            .clamp(PTT_RELEASE_DELAY_MIN_MS, PTT_RELEASE_DELAY_MAX_MS);
        if self
            .ptt_key
            .as_ref()
            .is_some_and(|key| key.is_empty() || key.len() > MAX_PTT_KEY_BYTES)
        {
            self.ptt_key = None;
        }
        for device in [
            &mut self.input_device,
            &mut self.output_device,
            &mut self.video_device,
        ] {
            if device.0.is_empty() {
                *device = DeviceId::system_default();
            }
        }
        if self
            .stream_output_device
            .as_ref()
            .is_some_and(|device| device.0.is_empty())
        {
            self.stream_output_device = None;
        }
        self.video.normalize();
    }

    /// The settings as names and values, for the settings file. A choice the user never
    /// made (`None`) has no entry.
    #[must_use]
    pub fn stored(&self) -> Vec<(&'static str, StoredValue)> {
        let text = |text: &str| StoredValue::Text(text.to_owned());
        let int = |value: u8| StoredValue::Int(i64::from(value));
        let video = &self.video;
        let mut entries = vec![
            ("input_device", text(&self.input_device.0)),
            ("output_device", text(&self.output_device.0)),
            ("video_device", text(&self.video_device.0)),
            ("input_volume", int(self.input_volume)),
            ("output_volume", int(self.output_volume)),
            (
                "echo_cancellation",
                StoredValue::Bool(self.echo_cancellation),
            ),
            (
                "auto_gain_control",
                StoredValue::Bool(self.auto_gain_control),
            ),
            ("processing_mode", text(self.processing_mode.as_str())),
            ("vad_threshold", int(self.vad_threshold)),
            (
                "vad_auto_sensitivity",
                StoredValue::Bool(self.vad_auto_sensitivity),
            ),
            (
                "show_connection_avatar_stack",
                StoredValue::Bool(self.show_connection_avatar_stack),
            ),
            (
                "show_connection_id",
                StoredValue::Bool(self.show_connection_id),
            ),
            (
                "show_connection_volume_controls",
                StoredValue::Bool(self.show_connection_volume_controls),
            ),
            (
                "soundboard_sounds_enabled",
                StoredValue::Bool(self.soundboard_sounds_enabled),
            ),
            ("soundboard_volume", int(self.soundboard_volume)),
            (
                "prioritize_speaking_participants",
                StoredValue::Bool(self.prioritize_speaking_participants),
            ),
            ("transmit_mode", text(self.transmit_mode.as_str())),
            (
                "ptt_release_delay_ms",
                StoredValue::Int(i64::from(self.ptt_release_delay_ms)),
            ),
            ("camera_resolution", text(video.camera_resolution.as_str())),
            ("mirror_camera", StoredValue::Bool(video.mirror_camera)),
            (
                "screenshare_resolution",
                text(video.screenshare_resolution.as_str()),
            ),
            ("video_frame_rate", int(video.frame_rate)),
            ("streaming_mode", text(video.streaming_mode.as_str())),
            (
                "hide_stream_preview",
                StoredValue::Bool(video.hide_stream_preview),
            ),
            (
                "mute_stream_audio",
                StoredValue::Bool(video.mute_stream_audio),
            ),
            ("share_app_audio", StoredValue::Bool(video.share_app_audio)),
            (
                "share_desktop_audio",
                StoredValue::Bool(video.share_desktop_audio),
            ),
            (
                "share_device_audio",
                StoredValue::Bool(video.share_device_audio),
            ),
            (
                "preferred_video_codec",
                text(video.preferred_video_codec.as_str()),
            ),
            (
                "preferred_screen_share_codec",
                text(video.preferred_screen_share_codec.as_str()),
            ),
            (
                "screen_share_av1",
                StoredValue::Bool(video.screen_share_av1),
            ),
            (
                "screen_share_hevc_opt_in",
                StoredValue::Bool(video.screen_share_hevc_opt_in),
            ),
            (
                "experimental_e2ee",
                StoredValue::Bool(self.experimental_e2ee),
            ),
            (
                "disable_stream_previews",
                StoredValue::Bool(self.disable_stream_previews),
            ),
        ];
        if let Some(device) = &self.stream_output_device {
            entries.push(("stream_output_device", text(&device.0)));
        }
        if let Some(backend) = self.noise_suppression {
            entries.push(("noise_suppression", text(backend.as_str())));
        }
        if let Some(stereo) = self.stereo_microphone {
            entries.push(("stereo_microphone", StoredValue::Bool(stereo)));
        }
        if let Some(key) = &self.ptt_key {
            entries.push(("ptt_key", text(key)));
        }
        if let Some(bitrate) = video.screen_share_bitrate {
            entries.push(("screen_share_bitrate", StoredValue::Int(i64::from(bitrate))));
        }
        if let Some(gpu) = &video.encoder_gpu {
            entries.push(("screen_share_encoder_gpu", text(gpu)));
        }
        entries.extend([
            (
                "show_my_own_screen_share",
                StoredValue::Bool(video.show_my_own_screen_share),
            ),
            (
                "pause_own_screen_share_preview_on_unfocus",
                StoredValue::Bool(video.pause_own_preview_on_unfocus),
            ),
            (
                "disable_pip_popout_screen_share",
                StoredValue::Bool(video.disable_pip_popout),
            ),
            ("pip_corner", text(video.pip_corner.as_str())),
            ("call_layout", text(video.call_layout.as_str())),
            (
                "show_non_video_participants",
                StoredValue::Bool(video.show_non_video_participants),
            ),
            (
                "screen_share_content_hint",
                text(video.content_hint.as_str()),
            ),
            (
                "screen_share_encoder_mode",
                text(video.encoder_mode.as_str()),
            ),
            (
                "screen_share_scalability_mode",
                text(video.scalability_mode.as_str()),
            ),
            (
                "screen_share_audio_source_mode",
                text(video.audio_source_mode.as_str()),
            ),
            (
                "window_share_audio_source_mode",
                text(video.window_audio_mode.as_str()),
            ),
            (
                DEVICE_AUDIO_MODE_KEY,
                text(video.device_audio_mode.as_str()),
            ),
        ]);
        let linux = &video.linux_capture;
        entries.extend([
            (
                "linux_audio_capture_only_speakers",
                StoredValue::Bool(linux.only_speakers),
            ),
            (
                "linux_audio_capture_only_default_speakers",
                StoredValue::Bool(linux.only_default_speakers),
            ),
            (
                "linux_audio_capture_ignore_input_media",
                StoredValue::Bool(linux.ignore_input_media),
            ),
            (
                "linux_audio_capture_ignore_virtual",
                StoredValue::Bool(linux.ignore_virtual),
            ),
            (
                "linux_audio_capture_ignore_devices",
                StoredValue::Bool(linux.ignore_devices),
            ),
            (
                "linux_audio_capture_granular_select",
                StoredValue::Bool(linux.granular_select),
            ),
            (
                "linux_audio_capture_device_select",
                StoredValue::Bool(linux.device_select),
            ),
        ]);
        if !video.audio_include_sources.is_empty() {
            entries.push((
                "screen_share_audio_include_sources",
                StoredValue::Text(store_sources(&video.audio_include_sources)),
            ));
        }
        if !video.audio_exclude_sources.is_empty() {
            entries.push((
                "screen_share_audio_exclude_sources",
                StoredValue::Text(store_sources(&video.audio_exclude_sources)),
            ));
        }
        if !video.window_audio_include_sources.is_empty() {
            entries.push((
                "window_share_audio_include_sources",
                StoredValue::Text(store_sources(&video.window_audio_include_sources)),
            ));
        }
        if !video.device_audio_include_sources.is_empty() {
            entries.push((
                "device_share_audio_include_sources",
                StoredValue::Text(store_sources(&video.device_audio_include_sources)),
            ));
        }
        if !video.device_audio_exclude_sources.is_empty() {
            entries.push((
                "device_share_audio_exclude_sources",
                StoredValue::Text(store_sources(&video.device_audio_exclude_sources)),
            ));
        }
        entries.extend([
            (
                "show_my_own_camera",
                StoredValue::Bool(video.show_my_own_camera),
            ),
            (
                "skip_hide_own_camera_confirm",
                StoredValue::Bool(video.skip_hide_own_camera_confirm),
            ),
            (
                "device_audio_monitor",
                StoredValue::Bool(video.device_audio_monitor),
            ),
        ]);
        if let Some(input) = &video.device_audio_input {
            entries.push(("screen_share_audio_device_id", text(input)));
        }
        entries
    }

    /// The settings from what the file holds. A name that is missing (a file from an older
    /// version), not known (one from a newer version) or has a value that cannot be used
    /// leaves that setting at its default; numbers are brought into range.
    #[must_use]
    pub fn from_stored<'a>(entries: impl IntoIterator<Item = (&'a str, StoredValue)>) -> Self {
        let mut settings = Self::default();
        let mut has_device_audio_mode = false;
        let mut microphone = false;
        for (name, value) in entries {
            if matches!(
                name,
                "screen_share_device_audio_uses_microphone"
                    | "screenShareDeviceAudioUsesMicrophone"
            ) {
                microphone = value.bool().unwrap_or(false);
                continue;
            }
            has_device_audio_mode |= name == DEVICE_AUDIO_MODE_KEY;
            settings.take_stored(name, &value);
        }
        settings.normalize();
        if !has_device_audio_mode {
            settings
                .video
                .migrate_device_audio(cfg!(target_os = "linux"), microphone);
        }
        settings
    }

    fn take_stored(&mut self, name: &str, value: &StoredValue) {
        /// Assigns the value if it has one, and leaves the default otherwise.
        fn put<T>(slot: &mut T, value: Option<T>) {
            if let Some(value) = value {
                *slot = value;
            }
        }
        let video = &mut self.video;
        match name {
            "input_device" => put(&mut self.input_device, value.device()),
            "output_device" => put(&mut self.output_device, value.device()),
            "stream_output_device" => self.stream_output_device = value.device(),
            "video_device" => put(&mut self.video_device, value.device()),
            "input_volume" => put(&mut self.input_volume, value.percent(MAX_VOLUME_PERCENT)),
            "output_volume" => put(&mut self.output_volume, value.percent(MAX_VOLUME_PERCENT)),
            "echo_cancellation" => put(&mut self.echo_cancellation, value.bool()),
            "auto_gain_control" => put(&mut self.auto_gain_control, value.bool()),
            "noise_suppression" => {
                self.noise_suppression = value.text().and_then(NoiseSuppressionBackend::parse);
            }
            "stereo_microphone" => self.stereo_microphone = value.bool(),
            "processing_mode" => put(
                &mut self.processing_mode,
                value.text().and_then(VoiceProcessingMode::parse),
            ),
            "vad_threshold" => put(&mut self.vad_threshold, value.percent(MAX_VAD_THRESHOLD)),
            "vad_auto_sensitivity" => put(&mut self.vad_auto_sensitivity, value.bool()),
            "show_connection_avatar_stack" => {
                put(&mut self.show_connection_avatar_stack, value.bool());
            }
            "show_connection_id" => put(&mut self.show_connection_id, value.bool()),
            "show_connection_volume_controls" => {
                put(&mut self.show_connection_volume_controls, value.bool());
            }
            "soundboard_sounds_enabled" => put(&mut self.soundboard_sounds_enabled, value.bool()),
            "soundboard_volume" => put(
                &mut self.soundboard_volume,
                value.percent(MAX_SOUNDBOARD_VOLUME),
            ),
            "prioritize_speaking_participants" => {
                put(&mut self.prioritize_speaking_participants, value.bool());
            }
            "transmit_mode" => put(
                &mut self.transmit_mode,
                value.text().and_then(TransmitMode::parse),
            ),
            "ptt_release_delay_ms" => put(
                &mut self.ptt_release_delay_ms,
                value.clamped(PTT_RELEASE_DELAY_MIN_MS, PTT_RELEASE_DELAY_MAX_MS),
            ),
            "ptt_key" => self.ptt_key = value.text().map(dom_key_name),
            "camera_resolution" => put(
                &mut video.camera_resolution,
                value.text().and_then(CameraResolution::parse),
            ),
            "mirror_camera" => put(&mut video.mirror_camera, value.bool()),
            "screenshare_resolution" => put(
                &mut video.screenshare_resolution,
                value.text().and_then(ScreenshareResolution::parse),
            ),
            "video_frame_rate" => put(
                &mut video.frame_rate,
                value
                    .clamped(
                        u16::from(VIDEO_FRAME_RATE_MIN),
                        u16::from(VIDEO_FRAME_RATE_MAX),
                    )
                    .and_then(|rate| u8::try_from(rate).ok()),
            ),
            "streaming_mode" => put(
                &mut video.streaming_mode,
                value.text().and_then(StreamingMode::parse),
            ),
            "hide_stream_preview" => put(&mut video.hide_stream_preview, value.bool()),
            "mute_stream_audio" => put(&mut video.mute_stream_audio, value.bool()),
            "share_app_audio" => put(&mut video.share_app_audio, value.bool()),
            "share_desktop_audio" => put(&mut video.share_desktop_audio, value.bool()),
            "share_device_audio" => put(&mut video.share_device_audio, value.bool()),
            "preferred_video_codec" => put(
                &mut video.preferred_video_codec,
                value.text().and_then(CodecPreference::parse),
            ),
            "preferred_screen_share_codec" => put(
                &mut video.preferred_screen_share_codec,
                value.text().and_then(CodecPreference::parse),
            ),
            "screen_share_av1" => put(&mut video.screen_share_av1, value.bool()),
            // #1535: the opt-in AV1 had until AV1 was turned on by default. Every profile
            // has it `false` only because that was its default, so it is not read: AV1 is
            // on for them too. It stays in old files until they are next written.
            "screen_share_av1_opt_in" => {}
            "screen_share_hevc_opt_in" => put(&mut video.screen_share_hevc_opt_in, value.bool()),
            "experimental_e2ee" => put(&mut self.experimental_e2ee, value.bool()),
            "disable_stream_previews" => put(&mut self.disable_stream_previews, value.bool()),
            "screen_share_bitrate" => {
                video.screen_share_bitrate = match value {
                    StoredValue::Int(bitrate) => u32::try_from(*bitrate).ok().filter(|b| *b > 0),
                    _ => None,
                };
            }
            "show_my_own_screen_share" => put(&mut video.show_my_own_screen_share, value.bool()),
            "pause_own_screen_share_preview_on_unfocus" => {
                put(&mut video.pause_own_preview_on_unfocus, value.bool());
            }
            "disable_pip_popout_screen_share" => put(&mut video.disable_pip_popout, value.bool()),
            "pip_corner" => put(
                &mut video.pip_corner,
                value.text().and_then(PipCorner::parse),
            ),
            "call_layout" => put(
                &mut video.call_layout,
                value.text().and_then(CallLayout::parse),
            ),
            "show_non_video_participants" => {
                put(&mut video.show_non_video_participants, value.bool());
            }
            "screen_share_content_hint" => put(
                &mut video.content_hint,
                value.text().and_then(ScreenShareContentHint::parse),
            ),
            "screen_share_encoder_mode" => put(
                &mut video.encoder_mode,
                value.text().and_then(ScreenShareEncoderMode::parse),
            ),
            "screen_share_encoder_gpu" => {
                video.encoder_gpu = value
                    .text()
                    .filter(|id| !id.is_empty() && id.len() <= MAX_ENCODER_GPU_ID_BYTES)
                    .map(str::to_owned);
            }
            "screen_share_scalability_mode" => put(
                &mut video.scalability_mode,
                value.text().and_then(ScreenShareScalabilityMode::parse),
            ),
            "screen_share_audio_source_mode" => put(
                &mut video.audio_source_mode,
                value.text().and_then(ScreenShareAudioSourceMode::parse),
            ),
            "screen_share_audio_include_sources" => {
                video.audio_include_sources = value.text().map(load_sources).unwrap_or_default();
            }
            "screen_share_audio_exclude_sources" => {
                video.audio_exclude_sources = value.text().map(load_sources).unwrap_or_default();
            }
            "window_share_audio_source_mode" => put(
                &mut video.window_audio_mode,
                value.text().and_then(WindowShareAudioMode::parse),
            ),
            "window_share_audio_include_sources" => {
                video.window_audio_include_sources =
                    value.text().map(load_sources).unwrap_or_default();
            }
            "linux_audio_capture_only_speakers" => {
                put(&mut video.linux_capture.only_speakers, value.bool());
            }
            "linux_audio_capture_only_default_speakers" => {
                put(&mut video.linux_capture.only_default_speakers, value.bool());
            }
            "linux_audio_capture_ignore_input_media" => {
                put(&mut video.linux_capture.ignore_input_media, value.bool());
            }
            "linux_audio_capture_ignore_virtual" => {
                put(&mut video.linux_capture.ignore_virtual, value.bool());
            }
            "linux_audio_capture_ignore_devices" => {
                put(&mut video.linux_capture.ignore_devices, value.bool());
            }
            "linux_audio_capture_granular_select" => {
                put(&mut video.linux_capture.granular_select, value.bool());
            }
            "linux_audio_capture_device_select" => {
                put(&mut video.linux_capture.device_select, value.bool());
            }
            "show_my_own_camera" => put(&mut video.show_my_own_camera, value.bool()),
            "skip_hide_own_camera_confirm" => {
                put(&mut video.skip_hide_own_camera_confirm, value.bool());
            }
            "screen_share_audio_device_id" => {
                video.device_audio_input = value.text().map(str::to_owned);
            }
            "device_audio_monitor" => put(&mut video.device_audio_monitor, value.bool()),
            DEVICE_AUDIO_MODE_KEY => put(
                &mut video.device_audio_mode,
                value.text().and_then(DeviceShareAudioMode::parse),
            ),
            "device_share_audio_include_sources" => {
                video.device_audio_include_sources =
                    value.text().map(load_sources).unwrap_or_default();
            }
            "device_share_audio_exclude_sources" => {
                video.device_audio_exclude_sources =
                    value.text().map(load_sources).unwrap_or_default();
            }
            _ => tracing::debug!(name, "ignoring an unknown voice setting"),
        }
    }
}

/// The level of the processed microphone signal the audio engine last reported, for the
/// settings' level meter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputLevel {
    pub rms: f32,
    /// Whether the voice-activity gate lets the signal through.
    pub gate_open: bool,
    /// What the gate compared and the threshold it opens at; `None` without a gate.
    pub gate: Option<GateLevel>,
}

/// What the audio engine was last told, so that it is told again only when something
/// changed.
#[derive(Clone, Debug, Default)]
pub(crate) struct EngineLink {
    /// The engine listed its devices at least once.
    pub(crate) devices_reported: bool,
    /// The devices the engine is on. It starts on the system default ones.
    input: DeviceId,
    output: DeviceId,
    /// Where the engine plays the sound of watched streams: `None` with everything else,
    /// where it starts.
    stream_output: Option<DeviceId>,
    /// The capture configuration the engine has; `None` if it was given none.
    pub(crate) capture: Option<CaptureConfig>,
}

/// The RMS level that opens the voice-activity gate when the sensitivity is manual, for a
/// position of the sensitivity slider (the original's `getLocalSpeakingThresholdRms`):
/// 0.0003 at 0, rising logarithmically to 0.008 at 50, then linearly to 0.04 at 100.
#[must_use]
pub fn gate_threshold_rms(slider: u8) -> f32 {
    let slider = f32::from(slider.min(MAX_VAD_THRESHOLD));
    let middle = f32::from(DEFAULT_VAD_THRESHOLD);
    if slider <= middle {
        GATE_MIN_RMS * (GATE_DEFAULT_RMS / GATE_MIN_RMS).powf(slider / middle)
    } else {
        GATE_DEFAULT_RMS
            + (GATE_MAX_RMS - GATE_DEFAULT_RMS)
                * ((slider - middle) / (f32::from(MAX_VAD_THRESHOLD) - middle))
    }
}

/// The processing a profile applies to the microphone.
struct Processing {
    denoise: Denoise,
    echo_cancellation: bool,
    auto_gain: bool,
    /// The microphone is captured in stereo, if the channel carries it.
    stereo_capture: bool,
}

impl Processing {
    fn of(settings: &VoiceSettings) -> Self {
        let mode = settings.processing_mode;
        let (denoise, echo_cancellation, auto_gain) = match mode {
            VoiceProcessingMode::Voice => (Denoise::Rnnoise, true, settings.auto_gain_control),
            VoiceProcessingMode::Studio => (Denoise::None, false, false),
            VoiceProcessingMode::Custom => (
                settings.noise_suppression.unwrap_or_default().resolve(),
                settings.echo_cancellation,
                settings.auto_gain_control,
            ),
        };
        // The original's `resolveStereoCapture`: what the profile allows and the user wants.
        // Its echo cancellation condition is left out while nothing cancels echo (#90).
        let stereo_capture = mode != VoiceProcessingMode::Voice
            && !auto_gain
            && denoise == Denoise::None
            && settings.stereo_microphone == Some(true);
        Self {
            denoise,
            echo_cancellation,
            auto_gain,
            stereo_capture,
        }
    }
}

/// The voice-activity gate the settings capture the microphone with (the call's and the mic
/// test's, [`capture_config`]): `None` for none (push-to-talk, the studio profile, a stereo
/// microphone), the automatic threshold for the voice profile and for the custom one with
/// "Auto-set activity threshold", else the "Activity threshold" slider's
/// ([`gate_threshold_rms`]).
#[must_use]
pub fn gate_threshold(settings: &VoiceSettings) -> Option<GateThreshold> {
    let mode = settings.processing_mode;
    let gated = settings.transmit_mode == TransmitMode::VoiceActivity
        && mode != VoiceProcessingMode::Studio
        && !Processing::of(settings).stereo_capture;
    gated.then(|| {
        if mode != VoiceProcessingMode::Custom || settings.vad_auto_sensitivity {
            GateThreshold::Auto
        } else {
            GateThreshold::Manual {
                threshold_rms: gate_threshold_rms(settings.vad_threshold),
            }
        }
    })
}

/// The microphone's bitrate ceiling in a channel of `channel_bitrate` in a guild with
/// `features`, in bit/s (the original's `resolveVoiceChannelBitrate`, which the microphone
/// is published and updated with): the default 64 kbit/s for a channel without one (a DM
/// call) or with none that makes sense, else the channel's, from 8 kbit/s to the guild's
/// maximum. Opus's own 510 kbit/s cap is the room's.
#[must_use]
pub fn mic_bitrate(channel_bitrate: Option<i32>, features: &[String]) -> u32 {
    match channel_bitrate.and_then(|bitrate| u32::try_from(bitrate).ok()) {
        Some(bitrate) if bitrate > 0 => {
            bitrate.clamp(BITRATE_MIN, max_bitrate(features).max(BITRATE_MIN))
        }
        _ => BITRATE_DEFAULT,
    }
}

/// Whether a microphone of this bitrate ceiling ([`mic_bitrate`]) sends two channels (the
/// original's `sendsStereoMicrophone` of `resolveMicrophoneChannelBitrate`).
fn carries_stereo(mic_bitrate: u32) -> bool {
    mic_bitrate >= STEREO_MIN_BITRATE_BPS
}

/// Whether the microphone is captured and sent in two channels at a bitrate ceiling of
/// `mic_bitrate` ([`mic_bitrate`]): the user asked for it, the profile allows it, and the
/// channel carries it (the original's `sendsStereoMicrophone`, which decides both the
/// capture's `channelCount` and the publish's `forceStereo`, #1562).
#[must_use]
pub(crate) fn sends_stereo(settings: &VoiceSettings, mic_bitrate: u32) -> bool {
    Processing::of(settings).stereo_capture && carries_stereo(mic_bitrate)
}

/// How the microphone is captured and processed right now (the original's
/// `resolveVoiceProcessing` and `resolveVoiceInputConfig`):
///
/// | mode | noise suppression | echo cancellation | automatic gain | gate |
/// |---|---|---|---|---|
/// | voice | RNNoise | on | as set | automatic |
/// | studio | none | off | off | none |
/// | custom | as chosen (RNNoise for a backend the client lacks) | as set | as set | automatic or the slider's threshold |
///
/// There is no gate with push-to-talk either, nor on two channels. Two channels are
/// captured when the user asked for them, the mode is not "voice", nothing in the chain
/// works on one channel only (automatic gain, RNNoise) and the bitrate of the channel this
/// client is in is at least 64 kbit/s. The input volume applies in every mode.
///
/// Echo cancellation is only the request: nothing carries it out yet (#90).
#[must_use]
pub fn capture_config(app: &App) -> CaptureConfig {
    let machine = &app.machine.voice;
    app.voice.capture_config(machine, &app.channels)
}

impl Voice {
    /// [`capture_config`], given the channels to look the bitrate up in.
    pub(crate) fn capture_config(
        &self,
        machine: &MachineVoice,
        channels: &Channels,
    ) -> CaptureConfig {
        // `None` outside a call: no channel to carry two; a channel without a bitrate (a DM
        // call) is at the default, as `resolveVoiceChannelBitrate` has it.
        let bitrate = self
            .live_channel()
            .map(|channel_id| channels.by_id.get(&channel_id).and_then(|c| c.bitrate));
        self.capture_config_at(machine, bitrate)
    }

    fn capture_config_at(
        &self,
        machine: &MachineVoice,
        channel_bitrate: Option<Option<i32>>,
    ) -> CaptureConfig {
        let settings = &machine.settings;
        let processing = Processing::of(settings);
        // The guild's maximum is 96 kbit/s at least, so it never takes a channel below the
        // stereo threshold: the channel's own bitrate decides.
        let stereo = channel_bitrate
            .is_some_and(|bitrate| sends_stereo(settings, mic_bitrate(bitrate, &[])));
        CaptureConfig {
            denoise: processing.denoise,
            gate: gate_threshold(settings),
            auto_gain: processing.auto_gain,
            echo_cancellation: processing.echo_cancellation,
            stereo,
            input_volume_percent: f32::from(settings.input_volume),
        }
    }

    /// The microphone in use: the selected one, or the system default while the audio
    /// engine does not list the selected one.
    #[must_use]
    pub fn input_device(&self, machine: &MachineVoice) -> DeviceId {
        self.usable(machine, &machine.settings.input_device, true)
    }

    /// The speakers in use: the selected ones, or the system default while the audio
    /// engine does not list the selected ones.
    #[must_use]
    pub fn output_device(&self, machine: &MachineVoice) -> DeviceId {
        self.usable(machine, &machine.settings.output_device, false)
    }

    /// Where every sound except the voices plays (#933, #1000): `None` with the voices, on
    /// [`Voice::output_device`]; `Some` on a second output device. See
    /// [`stream_output_route`].
    #[must_use]
    pub fn stream_output_device(&self, machine: &MachineVoice) -> Option<DeviceId> {
        stream_output_route(
            self.stream_output_choice(machine).as_ref(),
            &self.output_device(machine),
            &machine.devices.outputs,
        )
    }

    /// The sounds and streams output device the settings page shows: the user's choice, or `None`
    /// ("Same as output device") while it is not set or the audio engine does not list it.
    #[must_use]
    pub fn stream_output_choice(&self, machine: &MachineVoice) -> Option<DeviceId> {
        let chosen = machine.settings.stream_output_device.as_ref()?;
        let listed = chosen.is_system_default()
            || !self.engine.devices_reported
            || machine
                .devices
                .outputs
                .iter()
                .any(|device| device.id == *chosen);
        listed.then(|| chosen.clone())
    }

    fn usable(&self, machine: &MachineVoice, selected: &DeviceId, input: bool) -> DeviceId {
        let listed = if input {
            &machine.devices.inputs
        } else {
            &machine.devices.outputs
        };
        // Before the engine has listed anything, nothing can be called missing.
        if selected.is_system_default()
            || !self.engine.devices_reported
            || listed.iter().any(|device| device.id == *selected)
        {
            selected.clone()
        } else {
            DeviceId::system_default()
        }
    }

    /// Takes the settings, the devices and the microphone test in. Called for every event,
    /// logged in or not: the settings belong to the machine, and the audio engine lists its
    /// devices before anyone logs in.
    pub(crate) fn reduce_settings(
        &mut self,
        machine: &mut MachineVoice,
        event: &CoreEvent,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(action) => self.on_settings_action(machine, action, channels, effects),
            // What this build encodes and decodes belongs to the process, logged in or not.
            CoreEvent::Voice(VoiceEvent::CodecCapabilities { encode, decode }) => {
                self.streams.codecs = Some(LocalCodecs {
                    encode: encode.clone(),
                    decode: decode.clone(),
                });
                return;
            }
            // The GPUs belong to the machine too (#857).
            CoreEvent::Voice(VoiceEvent::EncoderGpus(gpus)) => {
                self.streams.encoder_gpus.clone_from(gpus);
                return;
            }
            CoreEvent::Audio(AudioEvent::Devices(devices)) => {
                machine.devices.clone_from(devices);
                self.engine.devices_reported = true;
            }
            // The engine went to the default device on its own.
            CoreEvent::Audio(AudioEvent::DeviceLost { input }) => {
                let on = if *input {
                    &mut self.engine.input
                } else {
                    &mut self.engine.output
                };
                *on = DeviceId::system_default();
                return;
            }
            // Kept for the settings page, which says what runs instead and why (#868).
            CoreEvent::Audio(AudioEvent::Denoise(status)) => {
                machine.denoise_status = Some(status.clone());
                return;
            }
            CoreEvent::Audio(AudioEvent::LocalLevel {
                rms,
                gate_open,
                gate,
            }) => {
                if machine.mic_test || self.is_capturing() {
                    machine.input_level = Some(InputLevel {
                        rms: *rms,
                        gate_open: *gate_open,
                        gate: *gate,
                    });
                }
                return;
            }
            // The stored choice waits for the engine's list: until then nothing can be
            // checked against it.
            CoreEvent::Persisted(PersistResult::Loaded { .. }) if self.engine.devices_reported => {}
            _ => return,
        }
        self.sync_devices(machine, effects);
    }

    fn on_settings_action(
        &mut self,
        machine: &mut MachineVoice,
        action: &UserAction,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::SetVoiceSetting(change) => {
                let was_ptt = machine.settings.transmit_mode;
                machine.settings.apply(change);
                if machine.settings.transmit_mode != was_ptt {
                    // The original's `handlePushToTalkModeChange`: the key starts over.
                    machine.transmit.reset();
                }
            }
            UserAction::SetInputDevice(id) => {
                machine.settings.input_device.clone_from(id);
                machine.settings.normalize();
            }
            UserAction::SetOutputDevice(id) => {
                machine.settings.output_device.clone_from(id);
                machine.settings.normalize();
            }
            UserAction::SetStreamOutputDevice(id) => {
                machine.settings.stream_output_device.clone_from(id);
                machine.settings.normalize();
            }
            UserAction::StartMicTest if !machine.mic_test => {
                machine.mic_test = true;
                // The test runs with the configuration a call would: the engine gets it
                // first, unless a call gave it already.
                let config = self.capture_config(machine, channels);
                if self.engine.capture != Some(config) {
                    effects.push(Effect::Audio(AudioCommand::SetCaptureConfig(config)));
                    self.engine.capture = Some(config);
                }
                effects.push(Effect::Audio(AudioCommand::StartMicTest));
            }
            UserAction::StopMicTest | UserAction::CloseSettings => {
                self.stop_mic_test(machine, effects)
            }
            // Leaving the page ends the test, as unmounting the original's `useMicTest` does:
            // a test left running would keep the microphone from the call (#1353).
            UserAction::OpenSettings(Some(tab)) if *tab != SettingsTab::VoiceVideo => {
                self.stop_mic_test(machine, effects);
            }
            // Watching one stream alone pins it, which is the focus layout
            // (`applyStreamWatchFocus`, the tile's `handleWatch`); "Add stream" leaves the
            // layout as it is (#935).
            UserAction::WatchStream(_) => machine.settings.video.call_layout = CallLayout::Focus,
            _ => {}
        }
    }

    /// Ends a running microphone test.
    pub(crate) fn stop_mic_test(&mut self, machine: &mut MachineVoice, effects: &mut Effects<'_>) {
        if !machine.mic_test {
            return;
        }
        machine.mic_test = false;
        effects.push(Effect::Audio(AudioCommand::StopMicTest));
        if !self.is_capturing() {
            machine.input_level = None;
        }
    }

    /// Puts the audio engine on the devices in use, if it is not on them.
    fn sync_devices(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        let (input, output) = (self.input_device(machine), self.output_device(machine));
        if self.engine.input != input {
            effects.push(Effect::Audio(AudioCommand::SetInputDevice(input.clone())));
            self.engine.input = input;
        }
        if self.engine.output != output {
            effects.push(Effect::Audio(AudioCommand::SetOutputDevice(output.clone())));
            self.engine.output = output;
        }
        let stream = self.stream_output_device(machine);
        if self.engine.stream_output != stream {
            effects.push(Effect::Audio(AudioCommand::SetStreamOutputDevice(
                stream.clone(),
            )));
            self.engine.stream_output = stream;
        }
    }

    /// Gives the audio engine the capture configuration when it changed while the
    /// microphone is open (a call or a microphone test). Called after every reducer.
    pub(crate) fn sync_capture(
        &mut self,
        machine: &mut MachineVoice,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        if !self.is_capturing() && !machine.mic_test {
            // The next capture starts with its own configuration.
            self.engine.capture = None;
            machine.input_level = None;
            return;
        }
        let config = self.capture_config(machine, channels);
        if self.engine.capture != Some(config) {
            effects.push(Effect::Audio(AudioCommand::SetCaptureConfig(config)));
            self.engine.capture = Some(config);
        }
    }
}

/// Where every sound except the voices plays (#933, #1000), from the sounds and streams
/// output device the user chose and is listed (`chosen`, `None` for "Same as output
/// device"), the output device in use and the listed outputs: `None` with the voices,
/// `Some(device)` on a second output. Only a choice that is another device than the output
/// device's gets a second output: the system default and the device the system uses by
/// default are the same device. An unlisted choice is passed as `None`: the sounds then stay
/// with the voices (on the output device), not on the system default.
#[must_use]
pub fn stream_output_route(
    chosen: Option<&DeviceId>,
    output: &DeviceId,
    outputs: &[AudioDevice],
) -> Option<DeviceId> {
    let chosen = chosen?;
    // The system default, as the device it is now; itself when the list does not say.
    let resolve = |id: &DeviceId| {
        if id.is_system_default() {
            outputs
                .iter()
                .find(|device| device.is_default)
                .map_or_else(|| id.clone(), |device| device.id.clone())
        } else {
            id.clone()
        }
    };
    (resolve(chosen) != resolve(output)).then(|| chosen.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Which output each sound goes to (#933), for every combination of the two settings
    /// and the listed devices: `None` is the output device, `Some` a second output.
    #[test]
    fn stream_output_route_for_every_setting_and_device() {
        let id = |id: &str| DeviceId(id.to_owned());
        let output = |id: &str, is_default| AudioDevice {
            id: DeviceId(id.to_owned()),
            name: id.to_owned(),
            is_default,
        };
        let default = DeviceId::system_default();
        let listed = [output("speakers", true), output("headset", false)];
        let route = |chosen: Option<&str>, main: &DeviceId, outputs: &[AudioDevice]| {
            stream_output_route(chosen.map(id).as_ref(), main, outputs)
        };

        // "Same as output device": always with the rest, whatever the output device.
        assert_eq!(route(None, &default, &listed), None);
        assert_eq!(route(None, &id("headset"), &listed), None);
        assert_eq!(route(None, &id("speakers"), &[]), None);

        // The device the output device is: one output.
        assert_eq!(route(Some("headset"), &id("headset"), &listed), None);
        assert_eq!(route(Some("default"), &default, &listed), None);
        // The system default is the device the system uses by default, both ways round.
        assert_eq!(route(Some("speakers"), &default, &listed), None);
        assert_eq!(route(Some("default"), &id("speakers"), &listed), None);

        // Another device: a second output.
        assert_eq!(
            route(Some("headset"), &default, &listed),
            Some(id("headset"))
        );
        assert_eq!(
            route(Some("headset"), &id("speakers"), &listed),
            Some(id("headset"))
        );
        assert_eq!(
            route(Some("default"), &id("headset"), &listed),
            Some(default.clone())
        );
        assert_eq!(
            route(Some("speakers"), &id("headset"), &listed),
            Some(id("speakers"))
        );

        // No default listed (or nothing listed yet): the system default is only itself.
        assert_eq!(route(Some("speakers"), &default, &[]), Some(id("speakers")));
        assert_eq!(route(Some("default"), &default, &[]), None);

        // The system default moved to the headset: the same choices route the other way.
        let moved = [output("speakers", false), output("headset", true)];
        assert_eq!(route(Some("headset"), &default, &moved), None);
        assert_eq!(
            route(Some("speakers"), &default, &moved),
            Some(id("speakers"))
        );
    }

    #[test]
    fn stored_enums_read_their_own_spelling() {
        for mode in VoiceProcessingMode::ALL {
            assert_eq!(VoiceProcessingMode::parse(mode.as_str()), Some(*mode));
        }
        for backend in NoiseSuppressionBackend::ALL {
            assert_eq!(
                NoiseSuppressionBackend::parse(backend.as_str()),
                Some(*backend)
            );
            assert_eq!(
                backend.is_implemented(),
                matches!(backend.as_str(), "none" | "rnnoise" | "deep_filter")
            );
        }
        assert_eq!(NoiseSuppressionBackend::ALL.len(), 7);
        assert_eq!(VoiceProcessingMode::parse("Voice"), None);
        assert_eq!(CodecPreference::parse("h265"), Some(CodecPreference::H265));
        assert_eq!(ScreenshareResolution::parse("4k"), None);
    }

    #[test]
    fn stereo_follows_the_original_bitrate_rule() {
        // `sendsStereoMicrophone(resolveMicrophoneChannelBitrate(…))`: the resolved bitrate,
        // so a channel without one (a DM call) is at the default 64 kbit/s, and a value of a
        // few hundred is bits per second, clamped up to 8 kbit/s.
        for (bitrate, stereo) in [
            (None, true),
            (Some(0), true),
            (Some(-64_000), true),
            (Some(8), false),
            (Some(64), false),
            (Some(512), false),
            (Some(63_999), false),
            (Some(64_000), true),
            (Some(i32::MAX), true),
        ] {
            assert_eq!(
                carries_stereo(mic_bitrate(bitrate, &[])),
                stereo,
                "{bitrate:?}"
            );
        }
    }

    #[test]
    fn mic_bitrate_is_resolve_voice_channel_bitrate() {
        let features =
            |names: &[&str]| -> Vec<String> { names.iter().map(|&name| name.to_owned()).collect() };
        for (bitrate, features, bits) in [
            (None, features(&[]), 64_000),
            (Some(0), features(&[]), 64_000),
            (Some(-1), features(&[]), 64_000),
            (Some(7_999), features(&[]), 8_000),
            (Some(8_000), features(&[]), 8_000),
            (Some(96_000), features(&[]), 96_000),
            // Above the guild's maximum: the maximum.
            (Some(256_000), features(&[]), 96_000),
            (
                Some(256_000),
                features(&["AUDIO_BITRATE_128_KBPS"]),
                128_000,
            ),
            (
                Some(256_000),
                features(&["AUDIO_BITRATE_384_KBPS"]),
                256_000,
            ),
            (
                Some(i32::MAX),
                features(&["AUDIO_BITRATE_384_KBPS"]),
                384_000,
            ),
        ] {
            assert_eq!(
                mic_bitrate(bitrate, &features),
                bits,
                "{bitrate:?} {features:?}"
            );
        }
    }

    /// A push-to-talk key stored before the recorder named the logo keys as the DOM does
    /// (`SuperLeft`, iced's name) reads as the DOM's `MetaLeft`, which the window matches.
    #[test]
    fn stored_logo_key_reads_as_the_dom_code() {
        for (stored, read) in [
            ("SuperLeft", "MetaLeft"),
            ("SuperRight", "MetaRight"),
            ("MetaLeft", "MetaLeft"),
            ("KeyF", "KeyF"),
        ] {
            let settings =
                VoiceSettings::from_stored([("ptt_key", StoredValue::Text(stored.to_owned()))]);
            assert_eq!(settings.ptt_key.as_deref(), Some(read), "{stored}");
        }
    }

    fn sources(names: &[&str]) -> Vec<AudioSourceMatch> {
        names
            .iter()
            .map(|name| AudioSourceMatch::from_props([("application.name", *name)]))
            .collect()
    }

    /// The device share settings of a file without a mode: the original's order (picked
    /// applications, the chosen input, the device), applications only where they can be
    /// captured, the lists copied apart, the system never.
    #[test]
    fn device_audio_migrates_from_the_screen_settings_and_the_input() {
        use DeviceShareAudioMode as To;
        use ScreenShareAudioSourceMode as Screen;
        let (mic, default) = (Some("mic"), Some("default"));
        let rows: [(Screen, &[&str], Option<&str>, To, To); 8] = [
            (Screen::System, &["mpv"], None, To::Device, To::Device),
            (Screen::None, &["mpv"], None, To::Device, To::Device),
            (Screen::Specific, &[], None, To::Device, To::Device),
            (Screen::Specific, &["mpv"], None, To::Apps, To::Device),
            (Screen::System, &[], mic, To::Microphone, To::Microphone),
            (Screen::Specific, &["mpv"], mic, To::Apps, To::Microphone),
            (Screen::System, &[], default, To::Device, To::Device),
            (Screen::System, &[], Some(""), To::Device, To::Device),
        ];
        for (screen, apps, input, linux, elsewhere) in rows {
            for (routes, expected) in [(true, linux), (false, elsewhere)] {
                let mut settings = VoiceSettings::default();
                settings.video.audio_source_mode = screen;
                settings.video.audio_include_sources = sources(apps);
                settings.video.audio_exclude_sources = sources(&["game"]);
                settings.video.device_audio_input = input.map(str::to_owned);
                settings.normalize();
                settings.video.migrate_device_audio(routes, false);
                let video = &settings.video;
                let row = format!("{screen:?} {apps:?} {input:?} {routes}");
                assert_eq!(video.device_audio_mode, expected, "{row}");
                assert_eq!(video.device_audio_exclude_sources, sources(&["game"]));
                let copied = if expected == To::Apps { apps } else { &[] };
                assert_eq!(video.device_audio_include_sources, sources(copied), "{row}");
                // The screen's own settings stay.
                assert_eq!(video.audio_source_mode, screen, "{row}");
                assert_eq!(video.audio_include_sources, sources(apps), "{row}");
            }
        }
    }

    /// A file that has the mode is taken as it is: the screen's lists are not copied again,
    /// and the lists come back as stored.
    #[test]
    fn stored_device_audio_is_not_migrated_again() {
        for mode in DeviceShareAudioMode::ALL {
            let mut settings = VoiceSettings::default();
            settings.video.audio_source_mode = ScreenShareAudioSourceMode::Specific;
            settings.video.audio_include_sources = sources(&["mpv"]);
            settings.video.audio_exclude_sources = sources(&["game"]);
            settings.video.device_audio_mode = *mode;
            settings.video.device_audio_include_sources = sources(&["Firefox"]);
            if *mode == DeviceShareAudioMode::Microphone {
                settings.video.device_audio_input = Some("mic".to_owned());
            }
            let read = VoiceSettings::from_stored(settings.stored());
            assert_eq!(read, settings, "{mode:?}");
        }
        // A mode of a newer version is the default, not a reason to migrate.
        let unknown = VoiceSettings::from_stored([
            (DEVICE_AUDIO_MODE_KEY, StoredValue::Text("later".to_owned())),
            (
                "screen_share_audio_source_mode",
                StoredValue::Text("specific".to_owned()),
            ),
            (
                "screen_share_audio_include_sources",
                StoredValue::Text(store_sources(&sources(&["mpv"]))),
            ),
        ]);
        assert_eq!(
            unknown.video.device_audio_mode,
            DeviceShareAudioMode::Device
        );
        assert!(unknown.video.device_audio_include_sources.is_empty());
    }

    #[test]
    fn legacy_microphone_precedes_apps_and_survives_without_an_input() {
        let mut settings = VoiceSettings::default();
        settings.video.audio_source_mode = ScreenShareAudioSourceMode::Specific;
        settings.video.audio_include_sources = sources(&["mpv"]);
        settings.video.migrate_device_audio(true, true);
        assert_eq!(
            settings.video.device_audio_mode,
            DeviceShareAudioMode::Microphone
        );
        let mut entries = settings.stored();
        entries.retain(|(name, _)| *name != DEVICE_AUDIO_MODE_KEY);
        entries.push((
            "screenShareDeviceAudioUsesMicrophone",
            StoredValue::Bool(true),
        ));
        let read = VoiceSettings::from_stored(entries);
        assert_eq!(read, settings);
        assert_eq!(VoiceSettings::from_stored(read.stored()), settings);
        let mut entries = read.stored();
        entries.push((
            DEVICE_AUDIO_MODE_KEY,
            StoredValue::Text("device".to_owned()),
        ));
        entries.push((
            "screen_share_device_audio_uses_microphone",
            StoredValue::Bool(true),
        ));
        assert_eq!(
            VoiceSettings::from_stored(entries).video.device_audio_mode,
            DeviceShareAudioMode::Device
        );
    }

    /// Picking an input or "Device audio only" also picks where the sound comes from.
    #[test]
    fn device_audio_mode_goes_with_the_input() {
        use DeviceShareAudioMode as Mode;
        let mut settings = VoiceSettings::default();
        let mut set = |change: VoiceSettingChange| {
            settings.apply(&change);
            (
                settings.video.device_audio_mode,
                settings.video.device_audio_input.clone(),
            )
        };
        let mic = || Some("mic".to_owned());
        assert_eq!(
            set(VoiceSettingChange::DeviceAudioMode(Mode::Microphone)),
            (Mode::Microphone, None)
        );
        assert_eq!(
            set(VoiceSettingChange::DeviceAudioMode(Mode::System)),
            (Mode::System, None)
        );
        assert_eq!(
            set(VoiceSettingChange::DeviceAudioInput(mic())),
            (Mode::Microphone, mic())
        );
        assert_eq!(
            set(VoiceSettingChange::DeviceAudioMode(Mode::Apps)),
            (Mode::Apps, mic())
        );
        assert_eq!(
            set(VoiceSettingChange::DeviceAudioMode(Mode::Microphone)),
            (Mode::Microphone, mic())
        );
        assert_eq!(
            set(VoiceSettingChange::DeviceAudioMode(Mode::Device)),
            (Mode::Device, None)
        );
        assert_eq!(
            set(VoiceSettingChange::DeviceAudioInput(Some(
                "default".to_owned()
            ))),
            (Mode::Device, None)
        );
    }

    #[test]
    fn unusable_names_are_dropped() {
        let settings = VoiceSettings {
            ptt_key: Some(String::new()),
            input_device: DeviceId(String::new()),
            ..VoiceSettings::default()
        }
        .normalized();
        assert_eq!(settings, VoiceSettings::default());
        let long = VoiceSettings {
            ptt_key: Some("k".repeat(MAX_PTT_KEY_BYTES + 1)),
            ..VoiceSettings::default()
        }
        .normalized();
        assert_eq!(long.ptt_key, None);
    }
}

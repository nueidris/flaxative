//! Voice: who is in which voice channel, this client's own connection, its settings and
//! the live room. Everything here is decided by reducers; the audio and the LiveKit room
//! live in other crates.

pub mod afk;
pub mod call_view;
pub mod calls;
pub mod camera;
pub mod codec_advert;
pub mod confirm;
pub mod connection;
pub mod details;
pub mod entrance;
pub mod gpu;
pub mod live;
pub mod local;
pub mod moderation;
pub mod port;
pub mod settings;
pub mod soundboard;
pub mod speaking;
pub mod states;
pub mod stream;
pub mod transmit;
pub mod volumes;

use fluxer_proto::gateway::GatewayErrorCode;
use fluxer_proto::{GatewayEvent, Snowflake};

use crate::App;
use crate::channels::Channels;
use crate::effect::Effects;
use crate::machine::MachineVoice;
use crate::persist::LocalSettings;

pub use afk::AFK_CHECK_INTERVAL;
pub use calls::{Call, Calls, RING_PERIOD, RingingCall, ring_label, ringing};
pub use camera::{CameraState, LocalPublication};
pub use codec_advert::CodecAdvertiser;
pub use confirm::{ConnectionConfirmModal, VoiceConnectionChoice, connection_confirm};
pub use connection::{
    E2EE_REQUIRED_MESSAGE, JOIN_TIMEOUT, MovingFrom, UNSUPPORTED_MESSAGE, VoiceConnection,
    VoiceFailure, VoiceTarget,
};
pub use entrance::{
    DEFAULT_ENTRANCE_SOUND_NAME, ENTRANCE_CHIME_DEADLINE, EntranceError, EntranceLibrary,
    EntranceListenerPrefs, EntranceOp, EntranceResolved, EntranceRow, EntranceSettingsModel,
    LibraryStatus, ScopeTile, entrance_gain, entrance_settings, entrance_sounds_enabled,
};
pub use gpu::{
    EncoderGpu, EncoderOrder, GpuKind, OrderRule, describe_order, encoder_order,
    gpu_choice_offered, picked_gpu,
};
pub use live::{
    JOIN_CHIME_WINDOW, LiveParticipant, LiveRoom, LiveTrack, RTT_HISTORY_LEN, parse_identity,
};
pub use local::{LocalVoiceState, effective_deaf, effective_mute};
pub use moderation::{
    MODERATION_FAILURE_GENERIC_BODY, MemberModerationFailure, MemberVoiceChange,
    ModerationFailureModal, moderation_failure,
};
pub use port::{
    AppMatch, AudioCommand, AudioDevice, AudioDevices, AudioEvent, AudioMode, AudioNode, AudioRule,
    CaptureCapabilities, CaptureCommand, CaptureConfig, CaptureEvent, CaptureSourceInfo,
    CaptureSources, CaptureTarget, Chime, ClipRef, ClipTag, CodecCap, Degradation, Denoise,
    DenoiseStatus, DeviceId, DisconnectReason, EncodeParams, EncoderBackend, EndReason, GateLevel,
    GateThreshold, NotificationSoundPack, PlaybackSource, ShareId, SourceChoice, SourceKind,
    TrackSource, VideoCodec, VoiceCommand, VoiceEvent, WindowHints,
};
pub use settings::{
    AudioSourceMatch, CallLayout, CameraResolution, CodecPreference, DeviceShareAudioMode,
    InputLevel, LinuxAudioCapture, LinuxAudioCaptureChange, MAX_AUDIO_SOURCES,
    MAX_ENCODER_GPU_ID_BYTES, MAX_PTT_KEY_BYTES, MAX_SOUNDBOARD_VOLUME, MAX_VAD_THRESHOLD,
    NoiseSuppressionBackend, PipCorner, ScreenShareAudioSourceMode, ScreenShareContentHint,
    ScreenShareEncoderMode, ScreenShareScalabilityMode, ScreenshareResolution, StoredValue,
    StreamingMode, VIDEO_FRAME_RATE_MAX, VIDEO_FRAME_RATE_MIN, VideoSettings, VoiceProcessingMode,
    VoiceSettingChange, VoiceSettings, WindowShareAudioMode, capture_config, gate_threshold,
    gate_threshold_rms, mic_bitrate, stream_output_route,
};
pub use soundboard::{
    ActiveEffect, EditState, GuildSounds, MAX_FAVOURITE_SOUNDS, MAX_GUILD_SOUNDS, MAX_SOUND_BYTES,
    MAX_SOUND_GAIN, MediaPurpose, PREVIEW_CLIP_TAG, PickerModel, PickerSection, PickerSectionKind,
    PickerSound, SEND_COOLDOWN_FALLBACK, SOUND_NAME_MAX_CHARS, SOUND_NAME_MIN_CHARS,
    SOUND_RATE_LIMIT, SOUND_RATE_WINDOW, SOUND_SPEAKING_PADDING, SendCooldown, SoundBytes,
    SoundEmoji, Soundboard, SoundboardBlock, SoundboardPrefs, SoundsStatus, UploadError,
    UploadState, favourite_key, parse_favourite_key, soundboard_gain,
};
pub use speaking::{
    DEFAULT_VAD_THRESHOLD, LEVEL_REPORT_INTERVAL, LevelDetector, SPEAKING_ATTACK, SPEAKING_RELEASE,
    speaking_threshold_rms,
};
pub use states::VoiceStates;
pub use stream::Streams;
pub use transmit::{
    HoldSource, PTT_RELEASE_DELAY_DEFAULT_MS, PTT_RELEASE_DELAY_MAX_MS, PTT_RELEASE_DELAY_MIN_MS,
    Transmit, TransmitMode,
};
pub use volumes::{
    DEFAULT_VOLUME_PERCENT, MAX_VOLUME_PERCENT, ParticipantVolumes, participant_gain, volume_gain,
};

/// The account's part of voice (Voice spec §5.1). The machine's part (own mute and deafen,
/// settings, devices, transmit, the microphone test and level) is
/// [`MachineVoice`](crate::machine::MachineVoice), in `app.machine.voice` (multi-instance
/// spec §5.2).
#[derive(Clone, Debug, Default)]
pub struct Voice {
    /// Every voice state the gateway has reported, one per connection.
    pub states: VoiceStates,
    /// This client's own connection.
    pub connection: VoiceConnection,
    /// How loud the user wants to hear each other user, and whom not at all; kept in the
    /// local settings.
    pub volumes: ParticipantVolumes,
    /// The codec advertisement of the room this client is in.
    pub advert: CodecAdvertiser,
    /// The LiveKit room this client is in: its participants, their tracks, who speaks and
    /// the round-trip time. Empty outside a room.
    pub live: LiveRoom,
    /// DM calls: who is being rung, and the incoming call.
    pub calls: Calls,
    /// The soundboard: the sounds, the favourites, the clips playing. The favourites and
    /// the muted senders are kept in the local settings.
    pub soundboard: Soundboard,
    /// Screen shares: what this connection watches, the stream volumes (kept in the local
    /// settings) and what the capture backend listed.
    pub streams: Streams,
    /// The user's entrance-sound library: the sounds, which plays in which scope, and the
    /// change waiting for the server.
    pub entrance_library: EntranceLibrary,
    /// How loud other people's entrance sounds play, and whose not at all; kept in the
    /// local settings.
    pub entrance_listeners: EntranceListenerPrefs,
    /// This client's own entrance, and other people's entrance sounds waiting for them.
    pub(crate) entrance: entrance::Entrance,
    /// What the room, the audio engine and the gateway were last told.
    pub(crate) link: connection::Link,
    /// What the audio engine was last told about devices and capture.
    pub(crate) engine: settings::EngineLink,
    /// A join refused while the connection stayed as it was: a channel at its user limit
    /// (refused before any op 4) or a move the gateway refused. Shown by [`voice_refusal`]
    /// until [`UserAction::DismissVoiceError`](crate::UserAction::DismissVoiceError).
    pub(crate) refusal: Option<GatewayErrorCode>,
    /// The stream audio of a share could not start, so the share ended: "Screen share audio
    /// couldn't start" shows until
    /// [`UserAction::DismissVoiceError`](crate::UserAction::DismissVoiceError).
    pub(crate) stream_audio_failed: bool,
    /// A share asked for the hardware encoder ("Prefer hardware") and runs on the software
    /// one, because the hardware encoder could not start (#764): "Hardware encoder
    /// unavailable" shows until
    /// [`UserAction::DismissVoiceError`](crate::UserAction::DismissVoiceError).
    pub(crate) encoder_fallback: bool,
    /// [`Self::encoder_fallback`] was shown in this run: it is said once, not at every share.
    pub(crate) encoder_fallback_told: bool,
    /// [`Self::encoder_fallback`] is of a GPU picked in "Encoding GPU" (#857), not of
    /// "Prefer hardware".
    pub(crate) encoder_fallback_picked_gpu: bool,
    /// [`Self::encoder_fallback`] is of a hardware encoder given up by the share itself
    /// (#229, Windows: a failed self-test, an error, a stall, a rejected stream).
    pub(crate) encoder_fallback_failed: bool,
    /// The member updates in flight and the failure modal of a refused one.
    pub(crate) moderation: moderation::Moderation,
    /// The camera: this client's own, the remote ones it receives, the cameras listed
    /// (Camera spec §5.3).
    pub camera: camera::CameraState,
    /// The stream details panel: which video it is about and what was read of it (#1166).
    pub details: details::StreamDetails,
    /// "Voice connection confirmation" (#1539): the join waiting for the user's answer, and
    /// what tells this client's own stale connections from another device's.
    pub(crate) confirm: confirm::Confirm,
    /// The move to the server's AFK channel after its AFK timeout idle (#1554).
    pub(crate) afk: afk::AfkCheck,
}

/// Which of the original's refusal modals a voice join ends with (spec §3.8).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RefusalKind {
    /// `VOICE_CHANNEL_FULL`, or the channel is at its user limit before joining.
    Full,
    /// `VOICE_MEMBER_TIMED_OUT`.
    TimedOut,
    /// `VOICE_CONNECTION_LIMIT_REACHED`.
    ConnectionLimit,
    /// The channel or its guild is gone (`VOICE_CHANNEL_NOT_FOUND`,
    /// `VOICE_INVALID_CHANNEL_TYPE`, `VOICE_GUILD_NOT_FOUND`).
    Unavailable,
    /// A refusal with a modal of its own beside those: the peer-to-peer ones.
    Other,
    /// Not a join: the stream audio of a screen share could not start, and the share ended.
    StreamAudio,
    /// Not a join: a share that prefers the hardware encoder runs on the software one.
    EncoderFallback,
}

/// The refusal modal: the original's generic error modal with these strings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefusalModal {
    pub kind: RefusalKind,
    pub title: &'static str,
    pub body: &'static str,
}

/// The title of every refusal modal but "Voice channel full" (`CommonMessageDescriptors.ts:291`).
const SOMETHING_WENT_WRONG: &str = "Something went wrong";

impl RefusalModal {
    /// The modal a gateway refusal shows, as the original's
    /// `selectMediaEngineGatewayErrorDecision` and `handleGatewayError` decide
    /// (`MediaEngineFacadeStateMachine.ts:395-497`, `MediaEngineFacade.ts:2625-2698`, strings
    /// from `VoiceChannelFullModal.tsx`, `media_engine_facade/shared.ts` and
    /// `VoiceMessageDescriptors.ts:437-444`). `None` for `VOICE_PERMISSION_DENIED` (aborted
    /// silently) and for the codes the original shows nothing for. The account gate of
    /// `VOICE_UNCLAIMED_ACCOUNT` and `VOICE_ACCOUNT_VERIFICATION_REQUIRED` is not built.
    #[must_use]
    pub fn for_code(code: &GatewayErrorCode) -> Option<Self> {
        let (kind, title, body) = match code {
            GatewayErrorCode::VoiceChannelFull => (
                RefusalKind::Full,
                "Voice channel full",
                "This voice channel has reached its user limit. Try again later or join a \
                 different channel.",
            ),
            GatewayErrorCode::VoiceMemberTimedOut => (
                RefusalKind::TimedOut,
                SOMETHING_WENT_WRONG,
                "You can't join while you're timed out.",
            ),
            GatewayErrorCode::VoiceConnectionLimitReached => (
                RefusalKind::ConnectionLimit,
                SOMETHING_WENT_WRONG,
                "You've reached this voice channel's connection limit.",
            ),
            GatewayErrorCode::VoiceChannelNotFound
            | GatewayErrorCode::VoiceInvalidChannelType
            | GatewayErrorCode::VoiceGuildNotFound => (
                RefusalKind::Unavailable,
                SOMETHING_WENT_WRONG,
                "This voice channel is no longer available.",
            ),
            GatewayErrorCode::VoiceP2pUnavailable => (
                RefusalKind::Other,
                SOMETHING_WENT_WRONG,
                "P2P calls are unavailable right now.",
            ),
            GatewayErrorCode::VoiceP2pConsentRequired => (
                RefusalKind::Other,
                SOMETHING_WENT_WRONG,
                "Couldn't join the P2P call. Try again.",
            ),
            _ => return None,
        };
        Some(Self { kind, title, body })
    }

    /// The modal of a share whose stream audio could not start
    /// (`ScreenSharePickerModal.tsx` `SCREEN_SHARE_AUDIO_UNAVAILABLE_*`).
    pub const STREAM_AUDIO: Self = Self {
        kind: RefusalKind::StreamAudio,
        title: "Screen share audio couldn't start",
        body: "Turn off audio sharing for this source or try again in a moment.",
    };

    /// The notice of a "Prefer hardware" share whose hardware encoder could not start, so
    /// it runs on the software encoder (#764). The original has no such notice (its
    /// browser picks the encoder); the words follow its "Encoder path" setting
    /// (`AdvancedVideoControlsState.ts`, `ENCODER_PATH_NO_HARDWARE_DESCRIPTOR`).
    pub const ENCODER_FALLBACK: Self = Self {
        kind: RefusalKind::EncoderFallback,
        title: "Hardware encoder unavailable",
        body: "The hardware encoder couldn't start for this screen share, so it uses the \
               software encoder. Prefer hardware works like Automatic for now.",
    };

    /// The notice of a share whose hardware encoder was given up (#229, Windows): it failed
    /// its check before the first use, or failed, stalled or produced a broken stream during
    /// the share. Names the escape hatch, "Encoder path" → "Prefer software". Not in the
    /// original (its browser picks the encoder).
    pub const ENCODER_FAILED: Self = Self {
        kind: RefusalKind::EncoderFallback,
        title: "Hardware encoder unavailable",
        body: "The hardware encoder failed its check or stopped working, so this screen share \
               uses another encoder (the software encoder if no other works). To always use \
               the software encoder, set Encoder path to Prefer software under Settings → \
               Advanced → Media → Screen share encoder controls.",
    };

    /// The notice of a share whose GPU picked in "Encoding GPU" could not start its
    /// encoder or broke mid-share, so it runs on the software encoder (#857). Not in the
    /// original (it has no such setting).
    pub const ENCODER_GPU_FALLBACK: Self = Self {
        kind: RefusalKind::EncoderFallback,
        title: "Hardware encoder unavailable",
        body: "The encoder of the GPU picked under Encoding GPU couldn't start for this \
               screen share, so it uses the software encoder.",
    };

    /// The modal a failed connection shows: only gateway refusals have one.
    #[must_use]
    pub fn for_failure(failure: &VoiceFailure) -> Option<Self> {
        match failure {
            VoiceFailure::Gateway(code) => Self::for_code(code),
            VoiceFailure::Timeout
            | VoiceFailure::Room(_)
            | VoiceFailure::E2eeRequired
            | VoiceFailure::Unsupported => None,
        }
    }
}

/// The refusal modal to show: a join refused while the connection stayed, else the
/// gateway refusal the connection failed with. Shown until
/// [`UserAction::DismissVoiceError`](crate::UserAction::DismissVoiceError).
#[must_use]
pub fn voice_refusal(app: &App) -> Option<RefusalModal> {
    if app.voice.stream_audio_failed {
        return Some(RefusalModal::STREAM_AUDIO);
    }
    if app.voice.encoder_fallback {
        return Some(if app.voice.encoder_fallback_failed {
            RefusalModal::ENCODER_FAILED
        } else if app.voice.encoder_fallback_picked_gpu {
            RefusalModal::ENCODER_GPU_FALLBACK
        } else {
            RefusalModal::ENCODER_FALLBACK
        });
    }
    if let Some(code) = &app.voice.refusal {
        return RefusalModal::for_code(code);
    }
    match &app.voice.connection {
        VoiceConnection::Failed { reason, .. } => RefusalModal::for_failure(reason),
        _ => None,
    }
}

/// The most users the voice channel `channel_id` admits (`Channel.user_limit`; 0, absent
/// and channels outside a guild mean no limit, as `VoiceChannelConnector.tsx:55-63` reads
/// it). The one source of the limit: the join pre-check and the sidebar badge read it.
#[must_use]
pub fn user_limit(app: &App, channel_id: Snowflake) -> Option<u32> {
    channel_user_limit(&app.channels, channel_id)
}

pub(crate) fn channel_user_limit(channels: &Channels, channel_id: Snowflake) -> Option<u32> {
    channels
        .by_id
        .get(&channel_id)
        .filter(|channel| channel.guild_id.is_some())
        .and_then(|channel| channel.user_limit)
        .filter(|limit| *limit > 0)
        .map(u32::from)
}

impl Voice {
    /// Keeps the voice states current. Called only while an account is logged in.
    ///
    /// This client's own connection is never dropped as a stale connection of its session
    /// ([`VoiceStates::apply_keeping`], #1543).
    pub(crate) fn reduce(&mut self, event: &GatewayEvent) {
        let own = self.connection.connection_id().map(str::to_owned);
        let own = own.as_deref();
        let listed_before = own.and_then(|id| self.states.by_connection(id)?.channel_id);
        match event {
            GatewayEvent::Ready(ready) => {
                // Its connections are this client's, never another device's (#1539).
                self.confirm.remember_session(&ready.session_id);
                // A new gateway session: whatever was known may have changed unseen.
                self.states.clear();
                for guild in &ready.guilds {
                    self.states
                        .replace_guild_keeping(guild.id, &guild.voice_states, own);
                }
            }
            GatewayEvent::GuildCreate(guild) | GatewayEvent::GuildSync(guild) => {
                self.states
                    .replace_guild_keeping(guild.id, &guild.voice_states, own);
            }
            // Left, removed or an outage: either way nobody can be shown in its channels.
            GatewayEvent::GuildDelete { id, .. } => self.states.remove_guild(*id),
            GatewayEvent::VoiceStateUpdate(state) => self.states.apply_keeping(state, own),
            // A guild followed passively (Daily use 24, `MediaEngine.handlePassiveVoiceStates`):
            // its changed connections, each in the update's guild unless it names one.
            GatewayEvent::PassiveUpdates(update) => {
                for state in &update.voice_states {
                    let mut state = state.clone();
                    state.guild_id = state.guild_id.or(Some(update.guild_id));
                    self.states.apply_keeping(&state, own);
                }
            }
            _ => {}
        }
        log_own_listing(event, own, listed_before, &self.states);
    }

    /// Takes over what the settings file holds for voice, at startup.
    pub(crate) fn load_settings(&mut self, machine: &mut MachineVoice, settings: &LocalSettings) {
        machine.local = settings.voice;
        self.volumes = (*settings.participant_volumes).clone();
        machine.settings = (*settings.voice_settings).clone();
        self.soundboard.load_prefs(&settings.soundboard);
        self.streams.audio_prefs = (*settings.stream_audio).clone();
        self.entrance_listeners = (*settings.entrance).clone();
    }

    /// Forgets what belongs to the account, when it logs out, and leaves the room. The
    /// mute and deafen switches, the settings and the volumes (the entrance volumes and
    /// mutes too) belong to the machine and stay.
    /// `machine_too`: the account answers for the machine's half (it owns the call or is in
    /// front, [`App::owns_machine_voice`](crate::App)): the microphone test ends and
    /// push-to-talk resets with it.
    pub(crate) fn clear_account(
        &mut self,
        machine: &mut MachineVoice,
        machine_too: bool,
        effects: &mut Effects<'_>,
    ) {
        // The camera first: its capture stops before anything else is told.
        self.drop_own_camera(effects);
        self.states.clear();
        self.calls = Calls::default();
        self.soundboard.clear_account();
        self.clear_streams(effects);
        self.entrance = entrance::Entrance::default();
        self.entrance_library = EntranceLibrary::default();
        self.refusal = None;
        self.stream_audio_failed = false;
        self.encoder_fallback = false;
        self.moderation = moderation::Moderation::default();
        self.details = details::StreamDetails::default();
        self.confirm = confirm::Confirm::default();
        self.afk = afk::AfkCheck::default();
        self.end_session(effects);
        if machine_too {
            self.stop_mic_test(machine, effects);
            machine.transmit.reset();
        }
    }
}

/// Logs (at `info`, in the voice lifecycle log) when this client's own connection appears
/// in a channel of the sidebar, moves, or stops being listed, and which dispatch did it
/// (#1543): the user's own row comes only from the server's voice states, so a row that
/// never shows up, or goes, is explained by these lines. Connection and channel ids only.
fn log_own_listing(
    event: &GatewayEvent,
    own: Option<&str>,
    before: Option<Snowflake>,
    states: &VoiceStates,
) {
    let Some(own) = own else {
        return;
    };
    let after = states.by_connection(own).and_then(|state| state.channel_id);
    if before == after {
        return;
    }
    let by = match event {
        GatewayEvent::Ready(_) => "READY",
        GatewayEvent::GuildCreate(_) => "GUILD_CREATE",
        GatewayEvent::GuildSync(_) => "GUILD_SYNC",
        GatewayEvent::GuildDelete { .. } => "GUILD_DELETE",
        GatewayEvent::VoiceStateUpdate(state) if state.connection_id == own => "VOICE_STATE_UPDATE",
        GatewayEvent::VoiceStateUpdate(_) => "VOICE_STATE_UPDATE of another connection",
        GatewayEvent::PassiveUpdates(_) => "PASSIVE_UPDATES",
        _ => "another dispatch",
    };
    match after {
        Some(channel) => tracing::info!(
            connection_id = %own,
            %channel,
            by,
            "voice: own voice state listed"
        ),
        None => tracing::info!(
            connection_id = %own,
            by,
            "voice: own voice state no longer listed"
        ),
    }
}

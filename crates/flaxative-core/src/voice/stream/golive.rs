//! This client's own screen share (spec §3.1, §6.3 "Go live", "Stop", "Change stream" and
//! "Sharer audio mute").
//!
//! ```text
//! Idle --OpenScreenSharePicker--> Picking --StartScreenShare: Capture Start--> Starting
//!   ^     (no in-app picker: the capture starts at once) ----------------------^   |
//!   |                                  capture Started: PublishScreenShare         v
//!   +--video unpublished / STOP_TIMEOUT-- Stopping <--stop-- Live (video_sid None -> Some)
//! ```
//!
//! - The gateway hears of the share only once the room confirmed the video publication:
//!   op 4 `self_stream: true`, then op 4 adding the own key to `viewer_stream_keys`, then the
//!   start chime. Every later op 4 carries both while the share is published
//!   ([`Voice::own_stream_key`]).
//! - Stopping says `self_stream: false` first (the own key still listed), then unpublishes,
//!   stops the capture, removes the own key (op 4) and plays the stop chime.
//! - A share ends when the user stops it, when the capture ends, when STREAM is gone (seen in
//!   the permissions, or the gateway clearing the flag it had accepted), and with the
//!   connection: leaving, moving (the move's op 4 already says `self_stream: false`), the
//!   room being lost or replaced.
//! - A share that ends before the room confirmed its video is over at once: the gateway was
//!   never told, and the `UnpublishScreenShare` it sends reaches the session after the
//!   `PublishScreenShare`, so it takes down the publication when that lands (#921). Its
//!   late confirmation changes nothing, also when the next share already waits for its own:
//!   each publication carries the id of the share that asked for it ([`ShareId`]), and
//!   only the running share's count (#923).
//! - A capture that has not started [`START_TIMEOUT`] after it was asked for, or that the
//!   user cancels in the system picker, returns to `Idle` with nothing sent.
//! - "Change stream" switches the capture's source; the publication stays.
//! - "Stream <game>" (Game activity spec §10, [`Voice::quick_share`]) starts from `Idle`
//!   on the game's one window, or opens the picker, or the system's dialog; the share
//!   carries the game's [`ShareProfile`] (the gaming preset, the game's sound) until it ends.
//! - A capture device is a source like a screen (Capture card spec §3): picked in the
//!   picker's Devices tab (or the Devices-only picker of
//!   [`UserAction::OpenDevicePicker`]), started with `audio: None`, its sound the line
//!   input of [`device`](crate::voice::stream::device), or, on Linux, applications or the
//!   system mix: a rule the capture gets once the share is live and the backend is known to
//!   route applications ([`device_audio`]); refused while it is the camera's.
//!
//! The capture target and the encoding follow the stream settings ([`params`]): a settings
//! change while live tells the capture its new target (`CaptureCommand::Update`) and the
//! encoder its new parameters (`VoiceCommand::UpdateScreenShareEncoding`), each only when
//! they changed; a new frame size from the capture updates the encoder. The codec is the
//! codec negotiation's ([`codec`]): selected when the capture starts, and changed by a
//! republish under a new publication id while the share goes on.
//!
//! [`params`]: crate::voice::stream::params
//! [`codec`]: crate::voice::stream::codec

use std::time::Duration;

use fluxer_proto::gateway::VoiceState;
use fluxer_proto::stream::StreamKey;
use fluxer_proto::{GatewayEvent, Permissions, Snowflake};

use crate::app::App;
use crate::channels::Channels;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::TimerId;
use crate::machine::MachineVoice;
use crate::voice::Voice;
use crate::voice::camera::{CameraCommand, LocalPublication};
use crate::voice::connection::{VoiceConnection, VoiceTarget};
use crate::voice::port::{
    AudioCommand, AudioRule, CaptureCommand, CaptureEvent, CaptureSourceInfo, CaptureSources,
    CaptureTarget, Chime, EncodeParams, EncoderBackend, EndReason, ShareId, SourceChoice,
    SourceKind, TrackSource, VideoCodec, VoiceCommand, VoiceEvent,
};
use crate::voice::stream::audio_sources::{
    AudioReason, AudioTarget, ShareAudio, SharedApplication, application_audio, device_audio,
    screen_audio,
};
use crate::voice::stream::device::DeviceNotice;
use crate::voice::stream::entitlement::QualityEntitlement;
use crate::voice::stream::params::{ShareContext, ShareProfile};
use crate::voice::stream::state::{AudioTargets, Streams};

/// How long a capture may take to start, the system picker's dialog included.
pub const START_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a stopping share waits for the room to confirm that the video is unpublished.
pub const STOP_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a listing of the audio sources may stay unanswered (the capture backend crashed
/// or dropped it) before the submenu stops waiting and a refresh may ask again (#357).
pub const AUDIO_TARGETS_TIMEOUT: Duration = Duration::from_secs(5);

/// This client's own share (spec §6.1). There is at most one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum GoLive {
    /// Not sharing.
    #[default]
    Idle,
    /// The in-app picker is open. With `switch` a share runs and the picker changes its
    /// source; the share stays published meanwhile.
    Picking { switch: bool },
    /// The capture was asked to start (with the system picker: its dialog may be open).
    Starting {
        source: SourceChoice,
        /// Fires [`START_TIMEOUT`] after the start.
        since: TimerId,
    },
    /// The capture runs; the share is published, or being published.
    Live {
        source: SourceChoice,
        /// The video publication; `None` until the room confirmed it. The gateway hears of
        /// the share only once it is `Some`.
        video_sid: Option<String>,
        /// The sound's publication, once the room confirmed it.
        audio_sid: Option<String>,
        codec: VideoCodec,
        params: EncodeParams,
    },
    /// Stopped; waiting for the room to confirm the unpublication.
    Stopping,
}

impl GoLive {
    /// Whether the room confirmed the share's video, so that the gateway is told
    /// `self_stream`.
    #[must_use]
    pub fn is_published(&self) -> bool {
        matches!(
            self,
            Self::Live {
                video_sid: Some(_),
                ..
            }
        )
    }
}

impl Streams {
    /// The id of the own share, from its publication on, while it runs (#923): the room's
    /// reports of its tracks carry it.
    #[must_use]
    pub fn own_share(&self) -> Option<ShareId> {
        self.golive.share
    }

    /// The share was started with sound, so its publication has an audio track.
    pub(crate) const fn golive_with_audio(&self) -> bool {
        self.golive.with_audio
    }

    /// What the own share's stream audio sends, from its start on.
    #[must_use]
    pub fn own_share_audio(&self) -> Option<AudioTarget> {
        self.golive.audio_target
    }

    /// The size of the frames the own share's capture last reported.
    pub(crate) const fn captured_size(&self) -> Option<(u32, u32)> {
        self.golive.captured
    }

    /// The stream audio rule the own share's capture was last given.
    pub(crate) const fn share_audio_rule(&self) -> Option<&AudioRule> {
        self.golive.audio.as_ref()
    }
}

/// Whether the running share (or the one being started) shows one application: a listed
/// window, or the game of "Stream <game>" through the system's dialog. Its stream audio
/// follows the window share setting ([`application_audio`]).
#[must_use]
pub fn is_application_share(app: &App) -> bool {
    let source = match &app.voice.streams.outgoing {
        GoLive::Live { source, .. } | GoLive::Starting { source, .. } => source,
        GoLive::Picking { switch: true } => match app.voice.running_share() {
            Some(GoLive::Live { source, .. }) => source,
            _ => return false,
        },
        _ => return false,
    };
    match source {
        SourceChoice::Device(_) => false,
        SourceChoice::Source(id) => app
            .voice
            .streams
            .capture_sources
            .as_ref()
            .and_then(|listed| listed.sources.iter().find(|info| info.id == *id))
            .is_some_and(|info| info.kind == SourceKind::Window),
        SourceChoice::SystemPicker => {
            matches!(app.voice.share_profile(), ShareProfile::Game { .. })
        }
    }
}

/// Whether the running share's capture sends no new frames (the capture's `Stalled`, until
/// `Resumed` or the share ends): the own stream tile's "What you're sharing isn't updating"
/// (`MediaEngine.isScreenShareCapturePaused`).
#[must_use]
pub fn own_capture_stalled(app: &App) -> bool {
    app.voice.streams.golive.stalled && app.voice.running_share().is_some()
}

/// Why this client cannot share its screen right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CannotStream {
    /// Not in a voice room.
    NotConnected,
    /// Neither STREAM nor ADMINISTRATOR in the channel ("You can't share your screen in this
    /// channel").
    NoPermission,
}

/// Whether this client can start a share: it is in a voice room and has STREAM (`1 << 9`)
/// or ADMINISTRATOR in its channel.
///
/// # Errors
///
/// [`CannotStream`] says why not.
pub fn can_stream(app: &App) -> Result<(), CannotStream> {
    let me = app.session.user().ok_or(CannotStream::NotConnected)?.id;
    app.voice.stream_block(me, &app.guilds, &app.channels)
}

/// What the go-live machine keeps besides [`GoLive`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GoLiveLink {
    /// Where the share is, from the picker's opening on: it ends when the connection is
    /// anywhere else.
    channel: Option<VoiceTarget>,
    /// The running share while the switch picker is open.
    suspended: Option<Box<GoLive>>,
    /// The capture was started with stream audio, so the share publishes it.
    with_audio: bool,
    /// The gateway reported `self_stream: true` for this connection: a later `false` from it
    /// means it took the share away (STREAM lost).
    confirmed: bool,
    /// The video publication a stopping share waits to see go, and the timer that ends the
    /// wait.
    stopping: Option<(String, TimerId)>,
    /// What the capture was last asked to deliver.
    target: Option<CaptureTarget>,
    /// The stream audio rule the capture was last given (`None`: no stream audio).
    audio: Option<AudioRule>,
    /// The size of the frames the capture last reported.
    captured: Option<(u32, u32)>,
    /// The share's id, from its publication on: only the room's answers carrying it are
    /// the share's (#923).
    share: Option<ShareId>,
    /// What the share is encoded and heard as: a quick share's game from the action on
    /// (Game activity spec §10). It ends with the share.
    profile: ShareProfile,
    /// A quick share waits for the listing of the sources; the timer ends the wait, so that
    /// a late listing never starts a share by itself.
    quick: Option<TimerId>,
    /// The shared application's sound could not be captured: the share has the whole
    /// system's sound instead.
    app_audio_failed: bool,
    /// The rule of a device share the capture could not serve: not given again until the
    /// choice or the source changes.
    device_audio_failed: Option<AudioRule>,
    /// The backend was asked whether it routes applications, for this device share.
    device_audio_asked: bool,
    /// What the stream audio the capture was last given sends.
    audio_target: Option<AudioTarget>,
    /// The running share's capture sends no new frames (`Stalled`, until `Resumed`): the
    /// own tile shows "What you're sharing isn't updating". It ends with the share.
    stalled: bool,
}

impl Voice {
    /// Why a share cannot start now; see [`can_stream`].
    pub(crate) fn stream_block(
        &self,
        me: Snowflake,
        guilds: &Guilds,
        channels: &Channels,
    ) -> Result<(), CannotStream> {
        let VoiceConnection::Connected { target, .. } = &self.connection else {
            return Err(CannotStream::NotConnected);
        };
        if may_stream(*target, me, guilds, channels) {
            Ok(())
        } else {
            Err(CannotStream::NoPermission)
        }
    }

    /// The share as it runs: [`GoLive::Live`], also while the switch picker is open.
    pub(crate) fn running_share(&self) -> Option<&GoLive> {
        match &self.streams.outgoing {
            live @ GoLive::Live { .. } => Some(live),
            GoLive::Picking { switch: true } => self.streams.golive.suspended.as_deref(),
            _ => None,
        }
    }

    fn running_share_mut(&mut self) -> Option<&mut GoLive> {
        match &mut self.streams.outgoing {
            live @ GoLive::Live { .. } => Some(live),
            GoLive::Picking { switch: true } => self.streams.golive.suspended.as_deref_mut(),
            _ => None,
        }
    }

    /// The own stream key that an op 4 for a connection in `target` lists, which also makes
    /// it say `self_stream: true`: only while the share is published, and only in its
    /// channel.
    pub(crate) fn own_stream_key(&self, target: VoiceTarget) -> Option<String> {
        if !self.running_share().is_some_and(GoLive::is_published)
            || self.streams.golive.channel != Some(target)
        {
            return None;
        }
        let connection_id = self.connection.connection_id()?;
        Some(StreamKey::new(target.guild_id, Some(target.channel_id), connection_id).to_string())
    }

    /// Runs the go-live machine for one event, after the connection machine took it in.
    /// Called only while an account is logged in.
    pub(crate) fn reduce_golive(
        &mut self,
        machine: &mut MachineVoice,
        event: &CoreEvent,
        me: Snowflake,
        guilds: &Guilds,
        channels: &Channels,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(action) => {
                self.on_golive_action(machine, action, me, guilds, channels, quality, effects);
                // The settings took the change in already.
                if matches!(action, UserAction::SetVoiceSetting(_)) {
                    self.refresh_share(machine, quality, effects);
                }
            }
            CoreEvent::Capture(event) => self.on_capture(machine, event, me, quality, effects),
            CoreEvent::Voice(event) => self.on_local_track(machine, event, effects),
            CoreEvent::Timer(id) => self.on_golive_timer(*id, effects),
            CoreEvent::Gateway(GatewayEvent::VoiceStateUpdate(state)) => {
                self.on_own_stream_state(machine, state, me, effects);
            }
            // About 40 level reports a second; none changes what may be shared.
            CoreEvent::Audio(_) => return,
            _ => {}
        }
        self.enforce_share(machine, me, guilds, channels, effects);
    }

    /// The own share's profile ([`params::share_profile`]).
    pub(crate) fn share_profile(&self) -> &ShareProfile {
        &self.streams.golive.profile
    }

    /// "Stream <game>" (Game activity spec §10; `UserAction::QuickShareGame`, the profile
    /// from [`games::rules::quick_share`](crate::games::rules::quick_share)): only while no
    /// share runs and one may start. With an in-app picker the sources are listed (without
    /// thumbnails) and the game's one window is started when they come
    /// ([`Self::on_quick_share_sources`]); without one the system's dialog opens at once.
    /// The share carries `profile` until it ends.
    pub(crate) fn quick_share(
        &mut self,
        machine: &MachineVoice,
        profile: ShareProfile,
        me: Snowflake,
        guilds: &Guilds,
        channels: &Channels,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        if self.streams.outgoing != GoLive::Idle || self.stream_block(me, guilds, channels).is_err()
        {
            return;
        }
        self.streams.golive = GoLiveLink {
            channel: self.connection.target(),
            profile,
            ..GoLiveLink::default()
        };
        if self.known_in_app_picker() == Some(false) {
            self.start_capture(machine, SourceChoice::SystemPicker, quality, effects);
        } else {
            effects.push(Effect::Capture(CaptureCommand::ListSources {
                thumbnails: false,
            }));
            self.streams.golive.quick = Some(effects.schedule(START_TIMEOUT));
        }
    }

    /// A waiting quick share is dropped (another share flow started, or the wait ended).
    fn cancel_quick_share(&mut self) {
        if self.streams.outgoing == GoLive::Idle {
            self.streams.golive = GoLiveLink::default();
        }
    }

    /// The sources a quick share waited for: the game's window ([`game_window`]) is
    /// shared; no window of the game, or several that no rule tells apart, open the picker
    /// (on its Applications tab). Without an in-app picker after all, the system's dialog.
    /// Nothing when the connection left the share's room meanwhile.
    fn on_quick_share_sources(
        &mut self,
        machine: &MachineVoice,
        sources: &CaptureSources,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        self.streams.golive.quick = None;
        let in_room = matches!(
            &self.connection,
            VoiceConnection::Connected { target, .. }
                if Some(*target) == self.streams.golive.channel
        );
        let ShareProfile::Game { pids, .. } = &self.streams.golive.profile else {
            return;
        };
        if !in_room {
            self.cancel_quick_share();
            return;
        }
        if !sources.capabilities.in_app_picker {
            self.start_capture(machine, SourceChoice::SystemPicker, quality, effects);
            return;
        }
        match game_window(&sources.sources, pids) {
            GameWindow::One(window) => {
                tracing::info!(
                    windows = sources
                        .sources
                        .iter()
                        .filter(|info| is_game_window(info, pids))
                        .count(),
                    "quick share: the game's window starts without the picker"
                );
                let source = SourceChoice::Source(window.id.clone());
                self.start_capture(machine, source, quality, effects);
            }
            outcome => {
                tracing::info!(
                    ?outcome,
                    "quick share: no single window of the game; the picker opens"
                );
                effects.push(Effect::Capture(CaptureCommand::ListSources {
                    thumbnails: true,
                }));
                self.streams.outgoing = GoLive::Picking { switch: false };
            }
        }
    }

    fn on_golive_action(
        &mut self,
        machine: &mut MachineVoice,
        action: &UserAction,
        me: Snowflake,
        guilds: &Guilds,
        channels: &Channels,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::RefreshAudioSources => self.list_audio_targets(effects),
            UserAction::OpenScreenSharePicker { switch: false } => {
                if self.streams.outgoing != GoLive::Idle
                    || self.stream_block(me, guilds, channels).is_err()
                {
                    return;
                }
                self.cancel_quick_share();
                self.streams.golive.channel = self.connection.target();
                if self.known_in_app_picker() == Some(false) {
                    self.start_capture(machine, SourceChoice::SystemPicker, quality, effects);
                } else {
                    effects.push(Effect::Capture(CaptureCommand::ListSources {
                        thumbnails: true,
                    }));
                    self.streams.outgoing = GoLive::Picking { switch: false };
                }
            }
            UserAction::OpenDevicePicker { switch } => {
                let allowed = if *switch {
                    matches!(self.streams.outgoing, GoLive::Live { .. })
                } else {
                    self.streams.outgoing == GoLive::Idle
                        && self.stream_block(me, guilds, channels).is_ok()
                };
                if !allowed {
                    return;
                }
                // The list is the camera's, refreshed as the tab opens; it opens nothing.
                effects.push(Effect::Camera(CameraCommand::List));
                self.streams.device.only_devices = true;
                if *switch {
                    let live = std::mem::replace(
                        &mut self.streams.outgoing,
                        GoLive::Picking { switch: true },
                    );
                    self.streams.golive.suspended = Some(Box::new(live));
                } else {
                    self.cancel_quick_share();
                    self.streams.golive.channel = self.connection.target();
                    self.streams.outgoing = GoLive::Picking { switch: false };
                }
            }
            UserAction::OpenScreenSharePicker { switch: true } => {
                if !matches!(self.streams.outgoing, GoLive::Live { .. }) {
                    return;
                }
                if self.known_in_app_picker() == Some(false) {
                    self.switch_source(machine, SourceChoice::SystemPicker, quality, effects);
                } else {
                    effects.push(Effect::Capture(CaptureCommand::ListSources {
                        thumbnails: true,
                    }));
                    let live = std::mem::replace(
                        &mut self.streams.outgoing,
                        GoLive::Picking { switch: true },
                    );
                    self.streams.golive.suspended = Some(Box::new(live));
                }
            }
            UserAction::CloseScreenSharePicker => match self.streams.outgoing {
                GoLive::Picking { switch: false } => self.share_over(),
                GoLive::Picking { switch: true } => self.resume_share(),
                _ => {}
            },
            UserAction::StartScreenShare(SourceChoice::Device(device))
                if self.device_is_camera(machine, device) =>
            {
                tracing::info!("voice: the device is the camera's; not streamed");
            }
            UserAction::StartScreenShare(source) => match self.streams.outgoing {
                GoLive::Picking { switch: true } => {
                    self.switch_source(machine, source.clone(), quality, effects)
                }
                GoLive::Picking { switch: false } => {
                    self.start_capture(machine, source.clone(), quality, effects)
                }
                GoLive::Idle if self.stream_block(me, guilds, channels).is_ok() => {
                    self.cancel_quick_share();
                    self.streams.golive.channel = self.connection.target();
                    self.start_capture(machine, source.clone(), quality, effects);
                }
                _ => {}
            },
            UserAction::ChangeScreenShareSource(SourceChoice::Device(device))
                if self.device_is_camera(machine, device) => {}
            UserAction::ChangeScreenShareSource(source) => {
                if self.running_share().is_some() {
                    self.switch_source(machine, source.clone(), quality, effects);
                }
            }
            UserAction::StopScreenShare => self.stop_share(machine, effects),
            UserAction::SetMuteStreamAudio(muted) => {
                machine.settings.video.mute_stream_audio = *muted;
                if let Some(GoLive::Live {
                    audio_sid: Some(_), ..
                }) = self.running_share()
                {
                    effects.push(Effect::Voice(VoiceCommand::SetScreenShareAudioMuted(
                        *muted,
                    )));
                }
            }
            _ => {}
        }
    }

    /// Asks the capture backend for the audio sources, unless an answer is outstanding.
    fn list_audio_targets(&mut self, effects: &mut Effects<'_>) {
        if self.streams.audio_targets != AudioTargets::Loading {
            self.streams.audio_targets = AudioTargets::Loading;
            self.streams.audio_targets_timer = Some(effects.schedule(AUDIO_TARGETS_TIMEOUT));
            effects.push(Effect::Capture(CaptureCommand::ListAudioTargets));
        }
    }

    /// Whether the capture backend has an in-app picker, once it has listed its sources.
    fn known_in_app_picker(&self) -> Option<bool> {
        self.streams
            .capture_sources
            .as_ref()
            .map(|sources| sources.capabilities.in_app_picker)
    }

    /// Asks the capture backend to start; the share waits [`START_TIMEOUT`] for it.
    fn start_capture(
        &mut self,
        machine: &MachineVoice,
        source: SourceChoice,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        // The previewed device's capture is the share's when it is the same device.
        let device = match &source {
            SourceChoice::Device(device) => Some(device.clone()),
            _ => None,
        };
        self.release_device_preview(device.as_ref(), effects);
        self.streams.device.preview = None;
        let share_audio = self.share_audio(machine, &source);
        if let Some(share_audio) = &share_audio {
            log_share_audio(share_audio, "starts with");
        }
        self.streams.golive.audio_target = share_audio.as_ref().map(|audio| audio.target);
        let audio = share_audio.and_then(|audio| audio.rule);
        // A device's sound comes once it is live (Capture card spec §5.2).
        self.streams.golive.with_audio = if device.is_some() {
            machine.settings.video.share_device_audio
        } else {
            audio.is_some()
        };
        self.streams.golive.audio.clone_from(&audio);
        let target = self
            .share_params_context(machine, quality, Some(&source))
            .capture_target(self.starting_codec(machine));
        self.streams.golive.target = Some(target);
        self.streams.golive.captured = None;
        effects.push(Effect::Capture(CaptureCommand::Start {
            source: source.clone(),
            target,
            audio,
        }));
        self.streams.outgoing = GoLive::Starting {
            source,
            since: effects.schedule(START_TIMEOUT),
        };
    }

    /// The stream audio of a share of `source`: an application share — a window, or the game
    /// of "Stream <game>" — sends that application's sound by default
    /// ([`application_audio`]); a screen, or whatever the system's picker chose outside a
    /// quick share, the screen share settings ([`screen_audio`]); a device
    /// [`Self::routed_device_audio`].
    fn share_audio(&self, machine: &MachineVoice, source: &SourceChoice) -> Option<ShareAudio> {
        let video = &machine.settings.video;
        let failed = self.streams.golive.app_audio_failed;
        let game = match &self.streams.golive.profile {
            ShareProfile::Game { pids, exe, .. } => Some((pids, exe)),
            ShareProfile::Settings => None,
        };
        let app = match source {
            SourceChoice::Device(_) => return self.routed_device_audio(machine),
            SourceChoice::Source(id) => {
                let info = self
                    .streams
                    .capture_sources
                    .as_ref()
                    .and_then(|sources| sources.sources.iter().find(|info| info.id == *id))
                    .filter(|info| info.kind == SourceKind::Window);
                let Some(info) = info else {
                    return Some(screen_audio(video));
                };
                match (game, info.pid) {
                    _ if failed => SharedApplication::Unknown { failed },
                    // The game's window: the game's processes, all of them.
                    (Some((pids, exe)), Some(pid)) if pids.contains(&pid) => {
                        SharedApplication::Game {
                            pids: pids.clone(),
                            exe: exe.clone(),
                        }
                    }
                    (_, Some(pid)) => SharedApplication::Window(pid),
                    (_, None) => SharedApplication::Unknown { failed },
                }
            }
            SourceChoice::SystemPicker => match game {
                // A quick share through the system's dialog: the game, whatever was picked.
                Some(_) if failed => SharedApplication::Unknown { failed },
                Some((pids, exe)) => SharedApplication::Game {
                    pids: pids.clone(),
                    exe: exe.clone(),
                },
                None => return Some(screen_audio(video)),
            },
        };
        Some(application_audio(video, &app))
    }

    /// The stream audio of a live device share ([`device_audio`]), once the backend is
    /// known to route applications: one that cannot would send the whole system instead.
    /// `None` while the share starts, for an audio input, and for a rule that failed.
    fn routed_device_audio(&self, machine: &MachineVoice) -> Option<ShareAudio> {
        if !self.device_share_is_live() || self.streams.routes_audio != Some(true) {
            return None;
        }
        device_audio(&machine.settings.video)
            .filter(|audio| audio.rule != self.streams.golive.device_audio_failed)
    }

    fn device_share_is_live(&self) -> bool {
        matches!(
            self.running_share(),
            Some(GoLive::Live {
                source: SourceChoice::Device(_),
                ..
            })
        )
    }

    /// The stream audio of the running share; none when it was started without sound.
    fn running_share_audio(
        &self,
        machine: &MachineVoice,
        source: &SourceChoice,
    ) -> Option<ShareAudio> {
        if self.streams.golive.with_audio {
            self.share_audio(machine, source)
        } else {
            None
        }
    }

    /// Gives the running share's capture its target and stream audio, when one changed.
    fn update_capture(
        &mut self,
        target: CaptureTarget,
        share_audio: Option<&ShareAudio>,
        effects: &mut Effects<'_>,
    ) {
        let audio = share_audio.and_then(|audio| audio.rule.clone());
        if self.streams.golive.audio != audio
            && let Some(share_audio) = share_audio
        {
            log_share_audio(share_audio, "changes to");
        }
        self.streams.golive.audio_target = share_audio.map(|audio| audio.target);
        if self.streams.golive.target == Some(target) && self.streams.golive.audio == audio {
            return;
        }
        if audio.is_some() {
            // Both feed the share's one sound track.
            self.close_line_input(effects);
        }
        self.streams.golive.target = Some(target);
        self.streams.golive.audio.clone_from(&audio);
        effects.push(Effect::Capture(CaptureCommand::Update { target, audio }));
    }

    /// Brings the routed sound of a live device share in line with the settings and the
    /// backend, which is first asked whether it routes applications. Until it answers, and
    /// when it does not, the share is silent.
    pub(crate) fn sync_device_audio(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        if !self.device_share_is_live() || !self.streams.golive.with_audio {
            return;
        }
        let Some(target) = self.streams.golive.target else {
            return;
        };
        let wanted = device_audio(&machine.settings.video);
        if self.streams.golive.device_audio_failed.as_ref()
            != wanted.as_ref().and_then(|audio| audio.rule.as_ref())
        {
            self.streams.golive.device_audio_failed = None;
        }
        if wanted.is_some()
            && self.streams.routes_audio.is_none()
            && !self.streams.golive.device_audio_asked
        {
            self.streams.golive.device_audio_asked = true;
            self.list_audio_targets(effects);
        }
        let allowed = self.streams.routes_audio == Some(true)
            && self.streams.golive.device_audio_failed.is_none();
        self.update_capture(target, wanted.as_ref().filter(|_| allowed), effects);
    }

    /// The routed sound of a live device share failed: the share goes on without it, as
    /// without a line input. `false` when that is not what failed.
    fn device_audio_lost(&mut self) -> bool {
        if !self.device_share_is_live() || self.streams.golive.audio.is_none() {
            return false;
        }
        tracing::warn!("voice: the device share's routed sound failed; it goes on without");
        self.streams
            .golive
            .device_audio_failed
            .clone_from(&self.streams.golive.audio);
        self.streams.device.notice = Some(DeviceNotice::RoutedAudioFailed);
        true
    }

    /// "Change stream": the capture takes another source; the publication stays.
    fn switch_source(
        &mut self,
        machine: &MachineVoice,
        source: SourceChoice,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        let context_changed = self
            .running_share()
            .and_then(|share| match share {
                GoLive::Live {
                    source: current, ..
                } => Some(current),
                _ => None,
            })
            .is_some_and(|current| ShareContext::of(current) != ShareContext::of(&source));
        let device = match &source {
            SourceChoice::Device(device) => Some(device.clone()),
            _ => None,
        };
        self.release_device_preview(device.as_ref(), effects);
        self.streams.device.preview = None;
        self.streams.device.mode = None;
        self.streams.device.no_picture = false;
        // The capture drops the stream audio when it switches from or to a device: it is
        // told again, also when the rule stays the same.
        let audio_dropped = self.streams.golive.audio.is_some()
            && (device.is_some() || self.device_share_is_live());
        if audio_dropped {
            self.streams.golive.target = None;
        }
        self.streams.golive.device_audio_failed = None;
        self.resume_share();
        if let Some(GoLive::Live {
            source: current, ..
        }) = self.running_share_mut()
        {
            current.clone_from(&source);
            effects.push(Effect::Capture(CaptureCommand::Switch { source }));
        }
        // Between a screen and a device the quality, the encoding and the sound change
        // (Capture card spec §3); between screens and windows nothing more is said.
        if context_changed || audio_dropped {
            self.refresh_share(machine, quality, effects);
        }
    }

    /// Closes the switch picker: the share runs on as it was.
    fn resume_share(&mut self) {
        if self.streams.outgoing == (GoLive::Picking { switch: true }) {
            self.streams.outgoing = self
                .streams
                .golive
                .suspended
                .take()
                .map_or(GoLive::Idle, |live| *live);
        }
    }

    fn on_capture(
        &mut self,
        machine: &MachineVoice,
        event: &CaptureEvent,
        me: Snowflake,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CaptureEvent::Sources(sources) => {
                self.streams.capture_sources = Some(sources.clone());
                if self.streams.golive.quick.is_some() && self.streams.outgoing == GoLive::Idle {
                    self.on_quick_share_sources(machine, sources, quality, effects);
                    return;
                }
                // No in-app picker after all: the system's picker chooses (not for the
                // Devices-only picker, which is the app's own).
                if !sources.capabilities.in_app_picker && !self.streams.device.only_devices {
                    match self.streams.outgoing {
                        GoLive::Picking { switch: false } => {
                            self.start_capture(
                                machine,
                                SourceChoice::SystemPicker,
                                quality,
                                effects,
                            );
                        }
                        GoLive::Picking { switch: true } => {
                            self.switch_source(
                                machine,
                                SourceChoice::SystemPicker,
                                quality,
                                effects,
                            );
                        }
                        _ => {}
                    }
                }
            }
            CaptureEvent::Started { width, height } => {
                if !matches!(self.streams.outgoing, GoLive::Starting { .. })
                    && self.running_share().is_none()
                {
                    return;
                }
                self.streams.golive.captured = Some((*width, *height));
                if let GoLive::Starting { source, .. } = &self.streams.outgoing {
                    let source = source.clone();
                    let codec = self.select_starting_codec(machine, me, effects);
                    let context = self.share_params_context(machine, quality, Some(&source));
                    let params = context.encode_params(*width, *height, codec);
                    let (resolution, fps) = context.configured();
                    if context.software_h264_clamped(codec)
                        && (fps > 30
                            || crate::voice::stream::params::preset_size(resolution).1 > 720)
                    {
                        // What the original logs (`Screen share target clamped to the
                        // software H.264 budget`); the own pill shows the sent size (#876).
                        tracing::warn!(
                            ?codec,
                            setting = ?resolution,
                            setting_fps = fps,
                            sent_width = params.width,
                            sent_height = params.height,
                            sent_fps = params.fps,
                            "voice: screen share held to 720p30: the codec probe found no \
                             hardware H.264 encoder"
                        );
                    }
                    tracing::info!(
                        ?codec,
                        captured_width = *width,
                        captured_height = *height,
                        sent_width = params.width,
                        sent_height = params.height,
                        sent_fps = params.fps,
                        setting = ?resolution,
                        setting_fps = fps,
                        "voice: screen share size"
                    );
                    let share = ShareId(self.streams.last_share.0 + 1);
                    self.streams.last_share = share;
                    self.streams.golive.share = Some(share);
                    effects.push(Effect::Voice(VoiceCommand::PublishScreenShare {
                        share,
                        codec,
                        params: params.clone(),
                        with_audio: self.streams.golive.with_audio,
                    }));
                    self.streams.outgoing = GoLive::Live {
                        source,
                        video_sid: None,
                        audio_sid: None,
                        codec,
                        params,
                    };
                } else {
                    // Frames of another size: a window resized, another source, or the
                    // capture following a new target.
                    self.refresh_encoding(machine, quality, effects);
                }
            }
            // The user closed the system picker without choosing. A cancelled switch leaves
            // the share on its source.
            CaptureEvent::Ended {
                reason: EndReason::Cancelled,
            } => {
                if matches!(self.streams.outgoing, GoLive::Starting { .. }) {
                    tracing::debug!("the screen share was cancelled in the system picker");
                    self.share_over();
                }
            }
            CaptureEvent::Ended { .. } => {
                if self.streams.outgoing != GoLive::Idle {
                    tracing::debug!("the captured screen or window went away");
                }
                self.stop_share(machine, effects);
            }
            CaptureEvent::Error(error) => {
                if self.streams.outgoing != GoLive::Idle {
                    tracing::warn!(%error, "the screen capture failed");
                }
                self.stop_share(machine, effects);
            }
            CaptureEvent::AudioFailed(error) => {
                // An application share whose application's sound could not be captured
                // takes the whole system's instead (Game activity spec §10).
                // The backend's error is not logged here: it may name the process.
                if self.app_audio_fallback(machine, effects) || self.device_audio_lost() {
                    return;
                }
                // As the original: a share that asked for its sound does not go on without
                // it unannounced; it ends and says so.
                if self.streams.outgoing != GoLive::Idle && self.streams.golive.audio.is_some() {
                    tracing::warn!(%error, "the screen share's audio could not start; ending the share");
                    self.stream_audio_failed = true;
                    self.stop_share(machine, effects);
                }
            }
            CaptureEvent::AudioTargets(nodes) => {
                self.streams.audio_targets_timer = None;
                // A listing that fails later does not take a running share's sound away.
                self.streams.routes_audio =
                    Some(nodes.is_some() || self.streams.routes_audio == Some(true));
                self.streams.audio_targets = nodes
                    .clone()
                    .map_or(AudioTargets::Unavailable, AudioTargets::Listed);
            }
            CaptureEvent::DeviceMode { .. } => {
                self.on_device_capture(event);
                // A device slower than the setting: the encoder follows its rate.
                self.refresh_encoding(machine, quality, effects);
            }
            CaptureEvent::Stalled => {
                if self.running_share().is_some() {
                    self.streams.golive.stalled = true;
                }
                self.on_device_capture(event);
            }
            CaptureEvent::Resumed => {
                self.streams.golive.stalled = false;
                self.on_device_capture(event);
            }
            CaptureEvent::DevicePairs(_) => self.on_device_capture(event),
        }
    }

    /// An application share's own sound failed (the shared window's or the game's): the
    /// capture is given the whole system's sound for the share's source (none when its sound
    /// switch is off), and the share goes on. `false` when the share does not send an
    /// application's own sound, or already fell back.
    fn app_audio_fallback(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) -> bool {
        let app_sound = !self.streams.golive.app_audio_failed
            && self.streams.golive.audio.is_some()
            && self.streams.golive.audio_target == Some(AudioTarget::SharedApplication);
        let (Some(source), Some(target)) =
            (self.share_source().cloned(), self.streams.golive.target)
        else {
            return false;
        };
        if !app_sound {
            return false;
        }
        self.streams.golive.app_audio_failed = true;
        let share_audio = self.share_audio(machine, &source);
        if let Some(share_audio) = &share_audio {
            log_share_audio(share_audio, "falls back to");
        }
        self.streams.golive.audio_target = share_audio.as_ref().map(|audio| audio.target);
        let audio = share_audio.and_then(|audio| audio.rule);
        if audio.is_none() && matches!(self.streams.outgoing, GoLive::Starting { .. }) {
            // Not published yet: it is published without a sound track.
            self.streams.golive.with_audio = false;
        }
        self.streams.golive.audio.clone_from(&audio);
        effects.push(Effect::Capture(CaptureCommand::Update { target, audio }));
        true
    }

    /// Whether the room's report of a publication belongs to the running share: one that
    /// lands after its share ended is not the next share's (#923).
    pub(crate) fn is_own_publication(&self, share: ShareId) -> bool {
        self.streams.golive.share == Some(share) && self.running_share().is_some()
    }

    fn on_local_track(
        &mut self,
        machine: &MachineVoice,
        event: &VoiceEvent,
        effects: &mut Effects<'_>,
    ) {
        match event {
            // The camera's publications are the camera's (Camera plan, Task 7).
            VoiceEvent::LocalTrackPublished {
                publication: LocalPublication::Camera(_),
                ..
            } => {}
            VoiceEvent::LocalTrackPublished {
                publication: LocalPublication::Share(share),
                ..
            } if !self.is_own_publication(*share) => {
                tracing::debug!(
                    ?share,
                    "voice: ignored the publication of a screen share that is over"
                );
            }
            VoiceEvent::LocalTrackPublished {
                sid,
                source: TrackSource::ScreenShare,
                ..
            } => self.on_video_published(machine, sid, effects),
            VoiceEvent::LocalTrackPublished {
                sid,
                source: TrackSource::ScreenShareAudio,
                ..
            } => {
                let muted = machine.settings.video.mute_stream_audio;
                if let Some(GoLive::Live { audio_sid, .. }) = self.running_share_mut() {
                    *audio_sid = Some(sid.clone());
                    if muted {
                        effects.push(Effect::Voice(VoiceCommand::SetScreenShareAudioMuted(true)));
                    }
                }
            }
            VoiceEvent::LocalTrackUnpublished { sid } => {
                let awaited = self
                    .streams
                    .golive
                    .stopping
                    .as_ref()
                    .is_some_and(|(stopping, _)| stopping == sid);
                if self.streams.outgoing == GoLive::Stopping && awaited {
                    self.share_over();
                } else if let Some(GoLive::Live { audio_sid, .. }) = self.running_share_mut()
                    && audio_sid.as_ref() == Some(sid)
                {
                    *audio_sid = None;
                }
            }
            VoiceEvent::EncoderStats {
                codec,
                implementation,
                hardware: false,
                ..
            } => self.on_software_encoder(*codec, implementation),
            VoiceEvent::HardwareEncoderFallback {
                codec,
                from,
                reason,
                to,
            } => self.on_hardware_encoder_given_up(*codec, from, reason, to.as_deref()),
            _ => {}
        }
    }

    /// The share's encoder statistics name a software encoder. When the share asked for the
    /// hardware encoder ("Prefer hardware") and this build has one for the codec, that
    /// encoder could not start and WebRTC fell back to software (#764): said once per run.
    fn on_software_encoder(&mut self, codec: VideoCodec, implementation: &str) {
        if self.encoder_fallback_told || implementation.is_empty() {
            return;
        }
        let Some(GoLive::Live {
            codec: live_codec,
            params,
            ..
        }) = self.running_share()
        else {
            return;
        };
        let hardware_listed = self.streams.codecs.as_ref().is_some_and(|codecs| {
            codecs
                .encode
                .iter()
                .any(|cap| cap.codec == codec && cap.hardware)
        });
        // #857: a GPU picked in "Encoding GPU" is tried alone, then software.
        let picked_gpu = params.encoder_gpu.is_some();
        if *live_codec == codec
            && (params.backend == EncoderBackend::PreferHardware || picked_gpu)
            && hardware_listed
        {
            tracing::warn!(
                ?codec,
                implementation,
                picked_gpu = ?params.encoder_gpu,
                "the hardware encoder could not start; the screen share uses the software encoder"
            );
            self.encoder_fallback = true;
            self.encoder_fallback_told = true;
            self.encoder_fallback_picked_gpu = picked_gpu;
        }
    }

    /// A hardware encoder of the share was given up (#229): logged, and said once per run,
    /// with the way to turn hardware encoding off.
    fn on_hardware_encoder_given_up(
        &mut self,
        codec: VideoCodec,
        from: &str,
        reason: &str,
        to: Option<&str>,
    ) {
        tracing::warn!(
            ?codec,
            from,
            reason,
            to = to.unwrap_or("software encoder"),
            "a hardware encoder of the screen share was given up"
        );
        if self.encoder_fallback_told || self.running_share().is_none() {
            return;
        }
        self.encoder_fallback = true;
        self.encoder_fallback_told = true;
        self.encoder_fallback_failed = true;
    }

    /// The room confirmed the share's video: the gateway hears `self_stream: true`, then the
    /// own key, then the start chime plays. A republished share (another codec) only takes
    /// the new publication's id.
    fn on_video_published(&mut self, machine: &MachineVoice, sid: &str, effects: &mut Effects<'_>) {
        let Some(GoLive::Live { video_sid, .. }) = self.running_share_mut() else {
            return;
        };
        if let Some(published) = video_sid {
            published.clear();
            published.push_str(sid);
            return;
        }
        *video_sid = Some(sid.to_owned());
        if let Some(target) = self.connection.target()
            && self.connection.connection_id().is_some()
            && let Some(own_key) = self.own_stream_key(target)
        {
            let mut streaming = self.announced(machine, target);
            streaming.viewer_stream_keys.retain(|key| *key != own_key);
            self.send_announced(target, streaming, effects);
            self.sync_announced(machine, effects);
        }
        effects.push(Effect::Audio(AudioCommand::PlayChime(
            Chime::ScreenShareStart,
        )));
    }

    /// Ends the share, in the original's order: op 4 `self_stream: false`, unpublish, stop
    /// the capture, op 4 without the own key, the stop chime.
    pub(crate) fn stop_share(&mut self, machine: &MachineVoice, effects: &mut Effects<'_>) {
        self.resume_share();
        let video_sid = match &self.streams.outgoing {
            GoLive::Idle | GoLive::Picking { .. } => {
                self.share_over();
                return;
            }
            GoLive::Stopping => return,
            GoLive::Starting { .. } => {
                effects.push(Effect::Capture(CaptureCommand::Stop));
                self.share_over();
                return;
            }
            GoLive::Live { video_sid, .. } => video_sid.clone(),
        };
        // A device share's sound closes before its unpublish (Capture card spec §5.2).
        self.close_line_input(effects);
        // The gateway was told of the share: it hears that it ends, the own key still
        // listed.
        if let Some(target) = self.connection.target()
            && self.connection.connection_id().is_some()
            && self.sent_self_stream()
        {
            let mut ending = self.announced(machine, target);
            ending.self_stream = false;
            self.send_announced(target, ending, effects);
        }
        effects.push(Effect::Voice(VoiceCommand::UnpublishScreenShare));
        effects.push(Effect::Capture(CaptureCommand::Stop));
        let channel = self.streams.golive.channel;
        self.share_over();
        if let Some(sid) = video_sid.clone()
            && self.connection.is_live()
        {
            self.streams.golive.channel = channel;
            self.streams.golive.stopping = Some((sid, effects.schedule(STOP_TIMEOUT)));
            self.streams.outgoing = GoLive::Stopping;
        }
        self.sync_announced(machine, effects);
        // The start chime played with the publication.
        if video_sid.is_some() {
            effects.push(Effect::Audio(AudioCommand::PlayChime(
                Chime::ScreenShareStop,
            )));
        }
    }

    /// Back to no share.
    fn share_over(&mut self) {
        self.streams.outgoing = GoLive::Idle;
        self.streams.golive = GoLiveLink::default();
        self.streams.negotiation.end_share();
    }

    fn on_golive_timer(&mut self, id: TimerId, effects: &mut Effects<'_>) {
        // No answer to the listing: not asked any more, so the next refresh (the menu's
        // opening, "Refresh audio sources") asks again; what was listed before is gone, as
        // the backend may be (#357).
        if self.streams.audio_targets_timer == Some(id) {
            self.streams.audio_targets_timer = None;
            if self.streams.audio_targets == AudioTargets::Loading {
                tracing::debug!("screen share: the audio sources were not listed in time");
                self.streams.audio_targets = AudioTargets::NotAsked;
            }
            return;
        }
        if self.streams.golive.quick == Some(id) {
            tracing::debug!("quick share: the sources were not listed in time");
            self.cancel_quick_share();
            return;
        }
        match &self.streams.outgoing {
            GoLive::Starting { since, .. } if *since == id => {
                tracing::debug!("the screen capture did not start in time");
                effects.push(Effect::Capture(CaptureCommand::Stop));
                self.share_over();
            }
            GoLive::Stopping
                if self
                    .streams
                    .golive
                    .stopping
                    .as_ref()
                    .is_some_and(|(_, timer)| *timer == id) =>
            {
                tracing::debug!("the room did not confirm the end of the screen share");
                self.share_over();
            }
            _ => {}
        }
    }

    /// The gateway's word on this connection's `self_stream`: once it accepted the share, a
    /// `false` means that it took the share away (STREAM was lost).
    fn on_own_stream_state(
        &mut self,
        machine: &MachineVoice,
        state: &VoiceState,
        me: Snowflake,
        effects: &mut Effects<'_>,
    ) {
        if state.user_id != me
            || self.connection.connection_id() != Some(state.connection_id.as_str())
            || !self.running_share().is_some_and(GoLive::is_published)
        {
            return;
        }
        if state.self_stream {
            self.streams.golive.confirmed = true;
        } else if self.streams.golive.confirmed {
            tracing::debug!("the gateway ended the screen share");
            self.stop_share(machine, effects);
        }
    }

    /// Ends whatever share there is when the connection is no longer in the share's room, or
    /// STREAM is gone there.
    fn enforce_share(
        &mut self,
        machine: &MachineVoice,
        me: Snowflake,
        guilds: &Guilds,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        if self.streams.outgoing == GoLive::Idle {
            return;
        }
        let channel = self.streams.golive.channel;
        let in_room = match &self.connection {
            VoiceConnection::Connected { target, .. }
            | VoiceConnection::Reconnecting { target, .. } => Some(*target) == channel,
            _ => false,
        };
        if self.streams.outgoing == GoLive::Stopping {
            if !in_room {
                self.share_over();
            }
            return;
        }
        let allowed =
            in_room && channel.is_some_and(|target| may_stream(target, me, guilds, channels));
        if !allowed {
            tracing::debug!(in_room, "the screen share ends");
            self.stop_share(machine, effects);
            // Without the room there is nothing to wait for.
            if !in_room {
                self.share_over();
            }
        }
    }

    /// Takes the share down when the account logs out: the room and the gateway go with
    /// the session, the capture has to be told.
    pub(crate) fn drop_share(&mut self, effects: &mut Effects<'_>) {
        self.resume_share();
        match self.streams.outgoing {
            GoLive::Starting { .. } => effects.push(Effect::Capture(CaptureCommand::Stop)),
            GoLive::Live { .. } => {
                self.close_line_input(effects);
                effects.push(Effect::Voice(VoiceCommand::UnpublishScreenShare));
                effects.push(Effect::Capture(CaptureCommand::Stop));
            }
            GoLive::Idle | GoLive::Picking { .. } | GoLive::Stopping => {}
        }
        self.close_line_input(effects);
        self.release_device_preview(None, effects);
        self.share_over();
    }
}

impl Voice {
    /// The codec of the running share, or the one a share would start with.
    pub(crate) fn share_codec(&self, machine: &MachineVoice) -> VideoCodec {
        match self.running_share() {
            Some(GoLive::Live { codec, .. }) => *codec,
            _ => self.starting_codec(machine),
        }
    }

    /// The codec negotiation changed the running share's codec (it is being republished).
    pub(crate) fn set_share_codec(&mut self, new: VideoCodec) {
        if let Some(GoLive::Live { codec, .. }) = self.running_share_mut() {
            *codec = new;
        }
    }

    /// After a settings change or a new codec: tells the capture of a running share its new
    /// target or stream audio rule and the encoder its new parameters, each only when they
    /// changed.
    pub(crate) fn refresh_share(
        &mut self,
        machine: &MachineVoice,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        let Some(GoLive::Live { source, codec, .. }) = self.running_share() else {
            return;
        };
        let (source, codec) = (source.clone(), *codec);
        let target = self
            .share_params_context(machine, quality, Some(&source))
            .capture_target(codec);
        let share_audio = self.running_share_audio(machine, &source);
        self.update_capture(target, share_audio.as_ref(), effects);
        self.refresh_encoding(machine, quality, effects);
    }

    /// Gives the encoder of a running share the parameters for the frames the capture last
    /// reported, if they changed.
    fn refresh_encoding(
        &mut self,
        machine: &MachineVoice,
        quality: QualityEntitlement,
        effects: &mut Effects<'_>,
    ) {
        let Some((width, height)) = self.streams.golive.captured else {
            return;
        };
        let Some(GoLive::Live { codec, source, .. }) = self.running_share() else {
            return;
        };
        let wanted: EncodeParams = self
            .share_params_context(machine, quality, Some(source))
            .encode_params(width, height, *codec);
        if let Some(GoLive::Live { params, .. }) = self.running_share_mut()
            && *params != wanted
        {
            params.clone_from(&wanted);
            effects.push(Effect::Voice(VoiceCommand::UpdateScreenShareEncoding(
                wanted,
            )));
        }
    }
}

/// Whether `me` may share in `target`: STREAM there, which ADMINISTRATOR and owning the
/// guild give. A DM call allows it.
fn may_stream(target: VoiceTarget, me: Snowflake, guilds: &Guilds, channels: &Channels) -> bool {
    if target.guild_id.is_none() {
        return true;
    }
    channels
        .by_id
        .get(&target.channel_id)
        .is_some_and(|channel| {
            guilds
                .permissions_in(me, channel)
                .contains(Permissions::STREAM)
        })
}

/// The application shown by a share, as the stream audio sees it: what it sends and why,
/// at `info`, never naming an application (Game activity spec §9.4: no game in any log).
fn log_share_audio(audio: &ShareAudio, verb: &str) {
    let target = match audio.target {
        AudioTarget::None => "no sound",
        AudioTarget::EntireSystem => "the entire system",
        AudioTarget::ChosenApplications => "the applications chosen in the stream audio menu",
        AudioTarget::SharedApplication => "one application (the shared window's)",
    };
    let why = match audio.reason {
        AudioReason::ScreenShare => "a screen share (or the system's picker): the screen settings",
        AudioReason::SoundOff => "the share's sound switch is off",
        AudioReason::SharedWindow => "a window share whose process is known",
        AudioReason::QuickShareGame => "Stream <game>: the game's processes",
        AudioReason::ApplicationUnknown => "a window share whose process is not known",
        AudioReason::ApplicationSoundFailed => "the application's own sound could not be captured",
        AudioReason::WindowSetting => "the stream audio menu's choice for window shares",
        AudioReason::DeviceSetting => "the stream audio menu's choice for device shares",
    };
    tracing::info!("stream audio {verb} {target}: {why}");
}

/// How quick share found the game's window among the listed sources ([`game_window`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameWindow<'a> {
    /// This window is the game's.
    One(&'a CaptureSourceInfo),
    /// No window belongs to the game's processes.
    None,
    /// Several do, and no rule tells which is the game's.
    Ambiguous,
}

fn is_game_window(info: &CaptureSourceInfo, pids: &[u32]) -> bool {
    info.kind == SourceKind::Window && info.pid.is_some_and(|pid| pids.contains(&pid))
}

/// The game's window among `sources` (Game activity spec §10): the windows of the game's
/// processes; with one, that one. With several: the minimized ones only when all are; then
/// a single fullscreen one wins; else the largest by area when it is strictly larger than the
/// next (a launcher or a splash window of the same process tree is smaller than the game's
/// window); windows of unknown size, or a tie, leave it [`GameWindow::Ambiguous`] (the
/// picker opens rather than guessing).
#[must_use]
pub fn game_window<'a>(sources: &'a [CaptureSourceInfo], pids: &[u32]) -> GameWindow<'a> {
    let windows: Vec<&CaptureSourceInfo> = sources
        .iter()
        .filter(|info| is_game_window(info, pids))
        .collect();
    match windows.as_slice() {
        [] => return GameWindow::None,
        [one] => return GameWindow::One(one),
        _ => {}
    }
    let shown: Vec<&CaptureSourceInfo> = windows
        .iter()
        .copied()
        .filter(|info| !info.hints.minimized)
        .collect();
    let candidates = if shown.is_empty() { windows } else { shown };
    if let [one] = candidates.as_slice() {
        return GameWindow::One(one);
    }
    let mut fullscreen = candidates.iter().filter(|info| info.hints.fullscreen);
    if let (Some(one), None) = (fullscreen.next(), fullscreen.next()) {
        return GameWindow::One(one);
    }
    let area = |info: &CaptureSourceInfo| {
        info.hints
            .size
            .map(|(w, h)| u64::from(w) * u64::from(h))
            .filter(|area| *area > 0)
    };
    if candidates.iter().any(|info| area(info).is_none()) {
        return GameWindow::Ambiguous;
    }
    let mut by_area: Vec<&CaptureSourceInfo> = candidates;
    by_area.sort_by_key(|info| std::cmp::Reverse(area(info)));
    match by_area.as_slice() {
        [first, second, ..] if area(first) > area(second) => GameWindow::One(first),
        _ => GameWindow::Ambiguous,
    }
}

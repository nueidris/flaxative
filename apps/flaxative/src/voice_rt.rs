//! The voice runtime: the LiveKit session (`flaxative-voice`) and the audio engine
//! (`flaxative-audio`, through [`audio_rt`](crate::audio_rt)) wired to each other and to the
//! store.
//!
//! ```text
//! Effect::Voice ─▶ VoiceHandle::send          VoiceEvent ─▶ CoreEvent::Voice
//! Effect::Audio ─▶ AudioEngine                EngineEvent ─▶ CoreEvent::Audio (levels ≤ 20 Hz)
//! microphone ─▶ CaptureChain (engine) ─▶ VoiceHandle::push_microphone
//! VoiceHandle::remote_audio ─▶ AudioEngine::push_remote (the mixer, with each user's gain)
//!                            ─▶ AudioEngine::push_stream (screen-share sound, with each stream's gain)
//! VoiceHandle::remote_video ─▶ FrameBus[Remote { sid }] (watched streams, shown cameras)
//! ```
//!
//! Remote video reaches the bus only for the participants' tracks the store asked to
//! receive, by source: a screen share being watched, a camera being shown (Camera spec §9).
//! Asking to stop takes that source's frames off the bus at once (frames still on their way
//! are dropped), as do the track's end, the participant leaving and leaving the room. A
//! camera is told from a share by `RemoteVideo::source`: its frames never stand in for a
//! share's.
//!
//! The capture runs only while the store asks for it (connected, or the microphone test).
//! Nothing here logs a URL, a token or a key.
//!
//! The voice lifecycle log: [`log_transition`] and [`log_effect`] write one `info` line per
//! step the runtime sees (join requested, voice state sent, server update, room connect
//! requested, "Voice connected", failures, disconnects), each with `since_join_ms`, the time
//! since the click ([`flaxative_voice::trace`]); `flaxative-voice` and the audio engine's events
//! add the room's and the devices' steps on the same clock.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use flaxative_audio::{AudioHost, CpalHost, Frame, NullControl, NullHost};
use flaxative_platform::CustomNotificationSounds;
use flaxative_core::voice::{
    AudioCommand, MovingFrom, TrackSource, VoiceCommand, VoiceConnection, VoiceEvent,
};
use flaxative_core::{AccountKey, CoreEvent, Effect, UserAction};
use flaxative_video::{FrameBus, VideoKey};
use flaxative_voice::trace;
use flaxative_voice::{LiveKitRoom, RemoteAudio, RemoteVideo, Room, VoiceHandle, VoiceSession};
use fluxer_proto::{GatewayEvent, Opcode};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::audio_rt::{AudioRuntime, Media, Sink};

/// Voice events waiting for the store.
const VOICE_EVENTS: usize = 256;

type SpawnSession = Box<dyn FnOnce(mpsc::Sender<VoiceEvent>) -> VoiceHandle + Send>;

/// The media room and the sound system the runtime uses for voice.
///
/// By default ([`Runtime`](crate::Runtime) without
/// [`with_voice_backend`](crate::Runtime::with_voice_backend)): with `--devserver`, the
/// scripted `FakeRoom` and the virtual `NullHost`; otherwise the system's sound devices
/// (the virtual ones with `--audio-null`) and the LiveKit room.
pub struct VoiceBackend {
    spawn: SpawnSession,
    host: Arc<dyn AudioHost>,
    pace: Option<NullControl>,
}

impl std::fmt::Debug for VoiceBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceBackend")
            .field("paced", &self.pace.is_some())
            .finish_non_exhaustive()
    }
}

impl VoiceBackend {
    /// Joins rooms with `room` and plays and captures through `host`.
    pub fn new<R: Room>(room: R, host: Arc<dyn AudioHost>) -> Self {
        Self {
            spawn: Box::new(move |events| VoiceSession::spawn(room, events)),
            host,
            pace: None,
        }
    }

    /// Joins rooms with `room` and uses the virtual devices of `host`, whose clock the
    /// runtime advances in real time through `control` (keep a clone to feed the
    /// microphone and read what was played).
    pub fn paced_null<R: Room>(room: R, host: NullHost, control: NullControl) -> Self {
        Self {
            pace: Some(control),
            ..Self::new(room, Arc::new(host))
        }
    }

    /// The system's sound devices (or virtual ones, with `audio_null`) and the room this
    /// build has for real instances.
    pub(crate) fn system(audio_null: bool) -> Self {
        if audio_null {
            let (host, control) = NullHost::new();
            Self::paced_null(LiveKitRoom::warmed_up(), host, control)
        } else {
            // Never `CpalHost::new()` here: this binary links libwebrtc, whose `pw_*` stubs
            // jump to address 0 until `webrtc::InitializePipeWire()` filled them, and cpal's
            // PipeWire host calls those same symbols (#225.7). The capture crate's
            // initialiser runs libwebrtc's first, then `pipewire::init`.
            let host = CpalHost::with_pipewire_init(system_pipewire_init());
            tracing::debug!(backend = host.backend(), "voice: sound system");
            Self::new(LiveKitRoom::warmed_up(), Arc::new(host))
        }
    }
}

/// The PipeWire initialiser the system's sound host is built with: libwebrtc's, through
/// `flaxative_capture::initialize_pipewire`, on Linux. Other platforms have no PipeWire and
/// `CpalHost` ignores it.
pub(crate) fn system_pipewire_init() -> fn() -> bool {
    #[cfg(target_os = "linux")]
    {
        flaxative_capture::initialize_pipewire
    }
    #[cfg(not(target_os = "linux"))]
    {
        || false
    }
}

/// How long the shutdown waits for the session to leave its room: a little longer than the
/// room's own leave may take before it gives up (5 s, `flaxative-voice`'s `CLOSE_TIMEOUT`). A
/// leave given up on by either limit is dropped where it is, without the server told; its
/// peer connections are closed all the same, when the leave is given up on or at the latest
/// when the tokio runtime drops what is left of the room (#1572). The limit only keeps a
/// stuck leave from holding the quit.
const LEAVE_LIMIT: Duration = Duration::from_secs(6);

/// The running voice session and audio engine.
pub(crate) struct VoiceRuntime {
    voice: Arc<VoiceHandle>,
    audio: AudioRuntime,
    video: VideoRouting,
    tasks: Vec<JoinHandle<()>>,
    /// The remote audio's playback ([`supervise_playback`]), also in `tasks`: stopped first by
    /// the shutdown, which ends the session it reads from.
    playback: tokio::task::AbortHandle,
}

impl VoiceRuntime {
    /// Starts both; their events go to `sink`, the watched streams' frames to `bus`. Must be
    /// called inside a tokio runtime.
    pub(crate) fn start(
        backend: VoiceBackend,
        sink: Sink,
        bus: FrameBus,
        custom_sounds: Option<Arc<CustomNotificationSounds>>,
    ) -> Self {
        let VoiceBackend { spawn, host, pace } = backend;
        let (events_tx, mut events_rx) = mpsc::channel(VOICE_EVENTS);
        let voice = Arc::new(spawn(events_tx));
        let audio = AudioRuntime::start(host, pace, Arc::clone(&sink), custom_sounds);
        let video = VideoRouting::new(bus);

        let forward = {
            let video = video.clone();
            let engine = Arc::clone(audio.engine());
            tokio::spawn(async move {
                while let Some(event) = events_rx.recv().await {
                    match &event {
                        VoiceEvent::TrackPublished { sid, .. } => video.track_published(sid),
                        VoiceEvent::TrackUnpublished { sid, .. } => video.track_gone(sid),
                        // Their sound leaves the mix with them (#931).
                        VoiceEvent::ParticipantLeft { identity } => {
                            video.participant_gone(identity);
                            engine.remove_remote(identity);
                        }
                        VoiceEvent::Disconnected { .. } => {
                            video.clear();
                            engine.remove_all_remote();
                        }
                        _ => {}
                    }
                    sink(CoreEvent::Voice(event));
                }
            })
        };
        let frames = {
            let mut remote = voice.remote_video();
            let video = video.clone();
            tokio::spawn(async move {
                while let Some(frame) = remote.recv().await {
                    video.frame(frame);
                }
            })
        };
        let engine = Arc::clone(audio.engine());
        let session = Arc::clone(&voice);
        // The session passes on only the tracks it is subscribed to: a deafened listener
        // receives nothing, so nothing reaches the mixer.
        // A screen share's sound is its own mixer source, with the stream's volume.
        let playback = tokio::spawn(supervise_playback(
            move || session.remote_audio(),
            move |audio: RemoteAudio| {
                let frame = Frame {
                    samples: audio.samples,
                    channels: audio.channels,
                };
                if audio.source == TrackSource::ScreenShareAudio {
                    engine.push_stream(&audio.identity, frame);
                } else {
                    engine.push_remote(&audio.identity, frame);
                }
            },
        ));
        Self {
            voice,
            audio,
            video,
            playback: playback.abort_handle(),
            tasks: vec![forward, frames, playback],
        }
    }

    /// The session's handle, for the capture runtime's frames and stream audio.
    pub(crate) fn handle(&self) -> &Arc<VoiceHandle> {
        &self.voice
    }

    pub(crate) fn execute_voice(&self, command: VoiceCommand) {
        match &command {
            VoiceCommand::Disconnect => {
                self.audio.room_left();
                self.video.clear();
            }
            // A move to another room: who was in the previous one is not reported as gone.
            VoiceCommand::Connect { .. } => self.audio.engine().remove_all_remote(),
            VoiceCommand::SetSubscribed {
                identity,
                source: source @ (TrackSource::ScreenShare | TrackSource::Camera),
                subscribed,
            } => self.video.want(identity, *source, *subscribed),
            _ => {}
        }
        self.voice.send(command);
    }

    pub(crate) fn execute_audio(&self, command: AudioCommand, output_percent: u8) {
        self.audio.execute(command, output_percent, &self.voice);
    }

    /// Closes a device share's line input and ends its thread (the runtime's shutdown).
    pub(crate) fn shutdown_line_input(&self) {
        self.audio.shutdown_line_input();
    }

    /// Leaves the room, if any, and ends the session (the runtime's shutdown), waiting at
    /// most [`LEAVE_LIMIT`]. A session left to end on its own after the runtime would leave
    /// the room on a task the tokio runtime cancels halfway, with the room's peer
    /// connections dropped unclosed: libwebrtc then calls into their freed observers and the
    /// process crashes on its way out (SIGSEGV, `flaxative/voice_livekit` in CI run 628).
    pub(crate) async fn shutdown(&self) {
        // The session's end closes the remote audio: the playback would take it for a lost
        // channel and keep reading new ones for the rest of the shutdown (#931).
        self.playback.abort();
        if tokio::time::timeout(LEAVE_LIMIT, self.voice.close())
            .await
            .is_err()
        {
            tracing::warn!("voice: leaving the room at shutdown timed out");
        }
    }

    /// The downloaded sound files, for `ApiRequest::FetchMedia`.
    pub(crate) fn media(&self) -> &Media {
        self.audio.media()
    }

    /// The audio engine, for the sound of playing videos (`media_rt.rs`).
    pub(crate) fn audio_engine(&self) -> &Arc<flaxative_audio::AudioEngine> {
        self.audio.engine()
    }
}

impl Drop for VoiceRuntime {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

/// How long the remote audio playback waits before it reads again after its reading ended
/// (doubling, up to [`PLAYBACK_RESTART_MAX`], while it keeps ending within
/// [`PLAYBACK_HEALTHY`]).
const PLAYBACK_RESTART_DELAY: Duration = Duration::from_secs(1);
const PLAYBACK_RESTART_MAX: Duration = Duration::from_secs(60);
/// A reading that lasted this long was healthy: the next restart waits the shortest delay.
const PLAYBACK_HEALTHY: Duration = Duration::from_secs(10);

/// Plays the remote audio the session hands out with `play`, for as long as the runtime
/// runs (#931). The reading of one channel (`open`) runs in a task of its own; if it ends,
/// because the session closed the channel or `play` panicked, that is logged and a new
/// channel is read, rather than leaving every remote voice silent until the application is
/// restarted while every other sound still plays.
async fn supervise_playback<O, P>(open: O, play: P)
where
    O: Fn() -> mpsc::Receiver<RemoteAudio> + Send + 'static,
    P: Fn(RemoteAudio) + Send + Sync + 'static,
{
    let play = Arc::new(play);
    let mut delay = PLAYBACK_RESTART_DELAY;
    loop {
        let mut remote = open();
        let play = Arc::clone(&play);
        let started = tokio::time::Instant::now();
        let mut reader = AbortOnDrop(tokio::spawn(async move {
            let mut frames: u64 = 0;
            while let Some(audio) = remote.recv().await {
                play(audio);
                frames += 1;
            }
            frames
        }));
        let ended = (&mut reader.0).await;
        match ended {
            Ok(frames) => tracing::warn!(
                frames,
                "voice: the remote audio channel closed; reading a new one (#931)"
            ),
            Err(error) if error.is_panic() => tracing::error!(
                "voice: the remote audio playback panicked; starting it again (#931)"
            ),
            // Cancelled: the runtime is stopping.
            Err(_) => return,
        }
        if started.elapsed() >= PLAYBACK_HEALTHY {
            delay = PLAYBACK_RESTART_DELAY;
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(PLAYBACK_RESTART_MAX);
    }
}

/// A task that is aborted when its handle is dropped.
struct AbortOnDrop<T>(JoinHandle<T>);

impl<T> Drop for AbortOnDrop<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Which remote video goes onto the `FrameBus`: the screen shares and the cameras of the
/// participants the store asked to receive, by source. `Clone` shares the same state.
///
/// Frames and room events reach it on two channels, read by two tasks: a frame the session
/// passed on before a track was unpublished can be taken in after the track is gone. Such a
/// late frame must not put the track back on the bus, where nothing would ever take it off
/// again (#908).
#[derive(Clone)]
pub(crate) struct VideoRouting {
    bus: FrameBus,
    state: Arc<Mutex<Routing>>,
}

#[derive(Default)]
struct Routing {
    /// The (identity, source) pairs subscribed: a screen share, a camera.
    wanted: HashSet<(String, TrackSource)>,
    /// Track sids on the bus, with their owner and source.
    shown: HashMap<String, (String, TrackSource)>,
    /// Sids of tracks unpublished while this room lasts: their late frames stay off the
    /// bus.
    gone: HashSet<String>,
}

impl VideoRouting {
    pub(crate) fn new(bus: FrameBus) -> Self {
        Self {
            bus,
            state: Arc::default(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Routing> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The store asked to receive `identity`'s video of `source` (a screen share, a
    /// camera), or to stop.
    pub(crate) fn want(&self, identity: &str, source: TrackSource, wanted: bool) {
        let mut state = self.lock();
        let pair = (identity.to_owned(), source);
        if wanted {
            state.wanted.insert(pair);
        } else {
            state.wanted.remove(&pair);
            // A late frame is refused while not wanted; the track may be watched again.
            self.drop_shown(&mut state, |owner, of| owner == identity && *of == source);
        }
    }

    /// A frame of a subscribed track: onto the bus while its source is wanted.
    pub(crate) fn frame(&self, video: RemoteVideo) {
        let mut state = self.lock();
        let pair = (video.identity, video.source);
        if !state.wanted.contains(&pair) || state.gone.contains(&video.sid) {
            return;
        }
        state.shown.insert(video.sid.clone(), pair);
        self.bus
            .publish(VideoKey::Remote { sid: video.sid }, video.frame);
    }

    /// A track is published (again): its frames may reach the bus.
    pub(crate) fn track_published(&self, sid: &str) {
        self.lock().gone.remove(sid);
    }

    pub(crate) fn track_gone(&self, sid: &str) {
        let mut state = self.lock();
        state.gone.insert(sid.to_owned());
        if state.shown.remove(sid).is_some() {
            self.bus.remove(&VideoKey::Remote {
                sid: sid.to_owned(),
            });
        }
    }

    pub(crate) fn participant_gone(&self, identity: &str) {
        let mut state = self.lock();
        // Its late frames stay off the bus. If it comes back, the store asks for its
        // screen share and camera again.
        state.wanted.retain(|(owner, _)| owner != identity);
        self.drop_shown(&mut state, |owner, _| owner == identity);
    }

    /// The room is left: nothing is wanted or shown any more.
    pub(crate) fn clear(&self) {
        let mut state = self.lock();
        state.wanted.clear();
        state.gone.clear();
        for (sid, _) in state.shown.drain() {
            self.bus.remove(&VideoKey::Remote { sid });
        }
    }

    /// Takes off the bus the tracks whose (owner, source) `matches`.
    fn drop_shown(&self, state: &mut Routing, matches: impl Fn(&str, &TrackSource) -> bool) {
        state.shown.retain(|sid, (owner, source)| {
            let keep = !matches(owner, source);
            if !keep {
                self.bus.remove(&VideoKey::Remote { sid: sid.clone() });
            }
            keep
        });
    }
}

/// Logs what `event` did to this client's voice connection, going from `before` to
/// `after`. Starts the join clock when a join (or a move) was asked for.
pub(crate) fn log_transition(before: &VoiceConnection, after: &VoiceConnection, cause: &str) {
    use VoiceConnection as C;
    match (before, after) {
        (
            _,
            C::AwaitingServer {
                channel_id, moving, ..
            },
        ) if !matches!(before, C::AwaitingServer { channel_id: was, .. } if was == channel_id) => {
            trace::join_requested();
            tracing::info!(
                since_join_ms = trace::ms(),
                channel = %channel_id,
                moving = moving.is_some(),
                retry = matches!(before, C::Failed { .. }),
                "voice: join requested"
            );
        }
        (
            C::AwaitingServer {
                moving: Some(MovingFrom { left: false, .. }),
                ..
            },
            C::AwaitingServer {
                moving: Some(MovingFrom { left: true, .. }),
                ..
            },
        ) => {
            tracing::info!(
                since_join_ms = trace::ms(),
                "voice: move accepted; the previous channel was left"
            );
        }
        (
            C::AwaitingServer { .. },
            C::Connecting {
                endpoint,
                connection_id,
                ..
            },
        ) => {
            tracing::info!(
                since_join_ms = trace::ms(),
                host = %endpoint_host(endpoint),
                %connection_id,
                "voice: server update received"
            );
        }
        (C::Connected { .. } | C::Reconnecting { .. }, C::Connecting { endpoint, .. }) => {
            tracing::info!(
                since_join_ms = trace::ms(),
                host = %endpoint_host(endpoint),
                "voice: new server update; replacing the room"
            );
        }
        (C::Connecting { .. }, C::Connected { .. }) => {
            tracing::info!(since_join_ms = trace::ms(), "voice: UI state Connected");
        }
        (C::Connected { .. }, C::Reconnecting { .. }) => {
            tracing::info!(since_join_ms = trace::ms(), "voice: reconnecting");
        }
        (C::Reconnecting { .. }, C::Connected { .. }) => {
            tracing::info!(since_join_ms = trace::ms(), "voice: reconnected");
        }
        (
            C::AwaitingServer {
                moving: Some(_), ..
            },
            C::Connected { .. },
        ) => {
            tracing::info!(
                since_join_ms = trace::ms(),
                why = cause,
                "voice: move abandoned; still in the previous channel"
            );
        }
        (_, C::Failed { reason, .. }) if !matches!(before, C::Failed { .. }) => {
            tracing::warn!(
                since_join_ms = trace::ms(),
                ?reason,
                why = cause,
                "voice: connection failed"
            );
        }
        (C::Idle, C::Idle) | (C::Failed { .. }, C::Failed { .. } | C::Idle) => {}
        (_, C::Idle) => {
            tracing::info!(
                since_join_ms = trace::ms(),
                why = cause,
                "voice: disconnected"
            );
        }
        _ => {}
    }
}

/// Logs an effect of the voice lifecycle before it is carried out, with the account it is
/// for (`machine` for none): the op 4 of one account and the room of another must be told
/// apart (multi-instance spec §8).
pub(crate) fn log_effect(key: Option<AccountKey>, effect: &Effect) {
    let account = key.map_or_else(|| "machine".to_owned(), |key| key.to_string());
    match effect {
        Effect::SendGateway(frame) if frame.op == Opcode::VoiceStateUpdate => {
            let field = |name: &str| {
                frame
                    .d
                    .as_ref()
                    .and_then(|d| d.get(name))
                    .cloned()
                    .unwrap_or_default()
            };
            tracing::info!(
                since_join_ms = trace::ms(),
                account = %account,
                channel = %field("channel_id"),
                self_mute = %field("self_mute"),
                self_deaf = %field("self_deaf"),
                connection_id = %field("connection_id"),
                "voice: voice state sent (op 4)"
            );
        }
        Effect::Voice(VoiceCommand::Connect {
            url,
            e2ee_key,
            max_bitrate,
            stereo,
            ..
        }) => {
            tracing::info!(
                since_join_ms = trace::ms(),
                account = %account,
                host = %trace::host_of(url),
                encrypted = e2ee_key.is_some(),
                mic_kbps = max_bitrate / 1000,
                mic_stereo = stereo,
                "voice: room connect requested"
            );
        }
        Effect::Voice(VoiceCommand::Disconnect) => {
            tracing::info!(
                since_join_ms = trace::ms(),
                account = %account,
                "voice: room disconnect requested"
            );
        }
        Effect::Voice(VoiceCommand::SetSubscribed {
            identity,
            source,
            subscribed,
        }) => {
            tracing::debug!(%identity, ?source, subscribed, "voice: subscription");
        }
        Effect::Voice(VoiceCommand::SetMicrophoneMuted(muted)) => {
            tracing::debug!(
                since_join_ms = trace::ms(),
                muted,
                "voice: microphone muted"
            );
        }
        Effect::Audio(AudioCommand::StartCapture(_)) => {
            tracing::info!(since_join_ms = trace::ms(), "voice: capture started");
        }
        Effect::Audio(AudioCommand::StopCapture) => {
            tracing::info!(since_join_ms = trace::ms(), "voice: capture stopped");
        }
        _ => {}
    }
}

/// The host of a `VOICE_SERVER_UPDATE` endpoint, never more of it.
fn endpoint_host(endpoint: &str) -> String {
    url::Url::parse(endpoint).map_or_else(|_| "<not a URL>".to_owned(), |url| trace::host_of(&url))
}

/// What made the connection change, in a few words (no payload), for [`log_transition`].
pub(crate) fn cause(event: &CoreEvent) -> Cow<'static, str> {
    Cow::Borrowed(match event {
        CoreEvent::User(UserAction::LeaveVoice) => "the user left",
        CoreEvent::User(UserAction::JoinVoice { .. }) => "the user joined elsewhere",
        CoreEvent::User(UserAction::Logout) => "logout",
        CoreEvent::User(_) => "a user action",
        CoreEvent::Voice(VoiceEvent::Disconnected { reason }) => {
            return Cow::Owned(format!("room: {reason}"));
        }
        CoreEvent::Voice(VoiceEvent::ConnectFailed { error }) => {
            return Cow::Owned(format!("room: {error}"));
        }
        CoreEvent::Voice(_) => "a room event",
        CoreEvent::Gateway(GatewayEvent::VoiceStateUpdate(_)) => {
            "the server removed or moved the connection"
        }
        CoreEvent::Gateway(GatewayEvent::GuildDelete { .. }) => "the guild is gone",
        CoreEvent::Gateway(_) => "a gateway event",
        CoreEvent::GatewayError(error) => {
            return Cow::Owned(format!("gateway error {}", error.code));
        }
        CoreEvent::Timer(_) => "no answer from the server in time",
        _ => "the session ended",
    })
}

#[cfg(test)]
mod tests {
    use flaxative_video::pattern::TestPattern;
    use secrecy::SecretString;
    use tokio::sync::mpsc;
    use url::Url;

    use super::*;

    /// The backend for real instances joins with the LiveKit room: a media server that
    /// does not answer fails the join with a reason, and the reason never has the token.
    #[tokio::test]
    async fn the_system_backend_joins_with_livekit_and_reports_why_a_join_failed() {
        let backend = VoiceBackend::system(true);
        let (events, mut receiver) = mpsc::channel(8);
        let handle = (backend.spawn)(events);
        handle.send(VoiceCommand::Connect {
            url: Url::parse("ws://127.0.0.1:9/livekit").expect("a URL"),
            token: SecretString::from("secret-token-value"),
            e2ee_key: None,
            max_bitrate: 64_000,
            stereo: false,
        });
        let event = tokio::time::timeout(std::time::Duration::from_secs(30), receiver.recv())
            .await
            .expect("an answer in time")
            .expect("an answer");
        let VoiceEvent::ConnectFailed { error } = event else {
            panic!("{event:?}");
        };
        assert!(!error.contains("cannot join voice rooms yet"), "{error}");
        assert!(!error.contains("secret-token-value"));
    }

    fn remote(identity: &str, sid: &str) -> RemoteVideo {
        RemoteVideo {
            identity: identity.to_owned(),
            sid: sid.to_owned(),
            source: TrackSource::ScreenShare,
            frame: TestPattern::new(16, 16).frame(0),
        }
    }

    #[test]
    fn only_wanted_screen_shares_reach_the_bus_and_leave_it_with_their_track() {
        let bus = FrameBus::new();
        let routing = VideoRouting::new(bus.clone());
        let key = |sid: &str| VideoKey::Remote {
            sid: sid.to_owned(),
        };
        routing.frame(remote("ada", "TR_a"));
        assert!(bus.get(&key("TR_a")).is_none(), "not subscribed");
        routing.want("ada", TrackSource::ScreenShare, true);
        routing.frame(remote("ada", "TR_a"));
        assert!(bus.get(&key("TR_a")).is_some());
        routing.want("ada", TrackSource::ScreenShare, false);
        assert!(bus.get(&key("TR_a")).is_none(), "taken off at once");
        routing.frame(remote("ada", "TR_a"));
        assert!(bus.get(&key("TR_a")).is_none(), "a late frame stays off");

        routing.want("ada", TrackSource::ScreenShare, true);
        routing.want("bob", TrackSource::ScreenShare, true);
        routing.frame(remote("ada", "TR_a"));
        routing.frame(remote("bob", "TR_b"));
        routing.track_gone("TR_a");
        assert!(bus.get(&key("TR_a")).is_none());
        routing.participant_gone("bob");
        assert!(bus.get(&key("TR_b")).is_none());
        routing.frame(remote("bob", "TR_b2"));
        routing.clear();
        assert!(bus.keys().is_empty());
        routing.frame(remote("bob", "TR_b2"));
        assert!(bus.keys().is_empty(), "nothing is wanted after leaving");
    }

    /// #908: frames and room events come on two channels, so a frame sent before its track
    /// was unpublished (or its participant left) can be taken in after. It must not put
    /// the track back on the bus, where nothing would take it off again.
    #[test]
    fn a_late_frame_of_a_gone_track_stays_off_the_bus() {
        let bus = FrameBus::new();
        let routing = VideoRouting::new(bus.clone());
        let key = |sid: &str| VideoKey::Remote {
            sid: sid.to_owned(),
        };
        routing.want("ada", TrackSource::ScreenShare, true);
        routing.frame(remote("ada", "TR_a"));
        routing.track_gone("TR_a");
        routing.frame(remote("ada", "TR_a"));
        assert!(
            bus.get(&key("TR_a")).is_none(),
            "a late frame of an unpublished track"
        );

        // The streamer publishes again; the new track's frames are shown.
        routing.track_published("TR_a2");
        routing.frame(remote("ada", "TR_a2"));
        assert!(bus.get(&key("TR_a2")).is_some());

        routing.want("bob", TrackSource::ScreenShare, true);
        routing.frame(remote("bob", "TR_b"));
        routing.participant_gone("bob");
        routing.frame(remote("bob", "TR_b"));
        assert!(
            bus.get(&key("TR_b")).is_none(),
            "a late frame of a participant that left"
        );
        // bob comes back and is watched again.
        routing.track_published("TR_b2");
        routing.want("bob", TrackSource::ScreenShare, true);
        routing.frame(remote("bob", "TR_b2"));
        assert!(bus.get(&key("TR_b2")).is_some());
    }

    fn camera(identity: &str, sid: &str) -> RemoteVideo {
        RemoteVideo {
            source: TrackSource::Camera,
            frame: TestPattern::camera(16, 16).frame(0),
            ..remote(identity, sid)
        }
    }

    /// Camera plan Task 12: a camera reaches the bus only while it is shown, a share only
    /// while it is watched, each on its own sid; stopping one leaves the other.
    #[test]
    fn cameras_and_shares_are_routed_by_their_source() {
        let bus = FrameBus::new();
        let routing = VideoRouting::new(bus.clone());
        let key = |sid: &str| VideoKey::Remote {
            sid: sid.to_owned(),
        };
        routing.want("ada", TrackSource::ScreenShare, true);
        routing.frame(camera("ada", "TR_cam"));
        assert!(
            bus.get(&key("TR_cam")).is_none(),
            "watching a share does not show the camera"
        );
        routing.frame(remote("ada", "TR_screen"));
        assert!(bus.get(&key("TR_screen")).is_some());

        routing.want("ada", TrackSource::Camera, true);
        routing.frame(camera("ada", "TR_cam"));
        assert!(bus.get(&key("TR_cam")).is_some());

        routing.want("ada", TrackSource::ScreenShare, false);
        assert!(
            bus.get(&key("TR_screen")).is_none(),
            "the share is off the bus"
        );
        assert!(bus.get(&key("TR_cam")).is_some(), "the camera stays");
        routing.want("ada", TrackSource::Camera, false);
        assert!(bus.get(&key("TR_cam")).is_none());

        routing.want("ada", TrackSource::Camera, true);
        routing.frame(camera("ada", "TR_cam"));
        routing.participant_gone("ada");
        assert!(bus.keys().is_empty());
        routing.frame(camera("ada", "TR_cam"));
        assert!(bus.keys().is_empty(), "nothing is wanted after leaving");
    }

    fn voice(identity: &str) -> RemoteAudio {
        RemoteAudio {
            identity: identity.to_owned(),
            samples: vec![0; 480],
            channels: 1,
            source: TrackSource::Microphone,
        }
    }

    /// Hands out the receivers of `channels` in order, one per `open`.
    fn opener(
        channels: Vec<mpsc::Receiver<RemoteAudio>>,
    ) -> (
        impl Fn() -> mpsc::Receiver<RemoteAudio> + Send + 'static,
        Arc<Mutex<usize>>,
    ) {
        let opened = Arc::new(Mutex::new(0));
        let queue = Mutex::new(std::collections::VecDeque::from(channels));
        let count = Arc::clone(&opened);
        let open = move || {
            *count.lock().expect("count") += 1;
            queue
                .lock()
                .expect("queue")
                .pop_front()
                // Nothing more to hand out: a channel nobody writes to.
                .unwrap_or_else(|| {
                    let (sender, receiver) = mpsc::channel(1);
                    std::mem::forget(sender);
                    receiver
                })
        };
        (open, opened)
    }

    /// #931: when the channel the playback reads closes, every remote voice would stay
    /// silent for the rest of the run. The playback reads a new one instead.
    #[tokio::test(start_paused = true)]
    async fn the_remote_audio_playback_reads_again_after_its_channel_closed() {
        let (first_tx, first) = mpsc::channel(8);
        let (second_tx, second) = mpsc::channel(8);
        let (open, opened) = opener(vec![first, second]);
        let played = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&played);
        let task = tokio::spawn(supervise_playback(open, move |audio: RemoteAudio| {
            sink.lock().expect("played").push(audio.identity);
        }));

        first_tx.send(voice("ada")).await.expect("read");
        drop(first_tx);
        tokio::time::sleep(PLAYBACK_RESTART_DELAY * 3).await;
        assert_eq!(*opened.lock().expect("count"), 2, "a new channel is read");
        second_tx.send(voice("grace")).await.expect("read again");
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(*played.lock().expect("played"), ["ada", "grace"]);
        task.abort();
    }

    /// #931: a panic while playing a frame ends the reading task; the playback starts again
    /// on a new channel rather than staying silent.
    #[tokio::test(start_paused = true)]
    async fn the_remote_audio_playback_starts_again_after_a_panic() {
        let (first_tx, first) = mpsc::channel(8);
        let (second_tx, second) = mpsc::channel(8);
        let (open, opened) = opener(vec![first, second]);
        let played = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&played);
        let task = tokio::spawn(supervise_playback(open, move |audio: RemoteAudio| {
            assert_ne!(audio.identity, "boom", "a frame that cannot be played");
            sink.lock().expect("played").push(audio.identity);
        }));

        first_tx.send(voice("boom")).await.expect("read");
        tokio::time::sleep(PLAYBACK_RESTART_DELAY * 3).await;
        assert_eq!(*opened.lock().expect("count"), 2, "started again");
        second_tx.send(voice("ada")).await.expect("read again");
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert_eq!(*played.lock().expect("played"), ["ada"]);
        task.abort();
    }

    /// A session that keeps closing the channel at once is asked again ever more slowly,
    /// so a dead session does not fill the log.
    #[tokio::test(start_paused = true)]
    async fn the_remote_audio_playback_backs_off_while_its_channel_keeps_closing() {
        let closed = || {
            let (_, receiver) = mpsc::channel::<RemoteAudio>(1);
            receiver
        };
        let opened = Arc::new(Mutex::new(0usize));
        let count = Arc::clone(&opened);
        let task = tokio::spawn(supervise_playback(
            move || {
                *count.lock().expect("count") += 1;
                closed()
            },
            |_| {},
        ));
        tokio::time::sleep(Duration::from_secs(600)).await;
        let opens = *opened.lock().expect("count");
        // 1 + 2 + 4 + … + 60 s: a dozen or so in ten minutes, not six hundred.
        assert!((5..=20).contains(&opens), "{opens} opens in ten minutes");
        task.abort();
    }

    /// libwebrtc is linked into this binary, so on Linux the sound host must fill its
    /// PipeWire stubs through libwebrtc's initialiser, never `pipewire::init` alone.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_voice_backend_uses_the_webrtc_pipewire_initialiser() {
        let init: fn() -> bool = flaxative_capture::initialize_pipewire;
        assert!(std::ptr::fn_addr_eq(system_pipewire_init(), init));
    }
}

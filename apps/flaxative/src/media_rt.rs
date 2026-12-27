//! The video playback runtime (Text chat 68, spec §19.2): executes the store's
//! [`MediaCommand`]s with `flaxative-media-playback` players. Audio attachments play here too
//! (Daily use 25): the store opens them as a `Video` with no picture, so their sound goes to
//! the mixer like a video's and nothing reaches the bus.
//!
//! ```text
//! MediaCommand::Open ─▶ HttpRangeSource (flaxative-platform, HTTP ranges on the media host)
//!                       └▶ Player::open ─▶ frames  → FrameBus[VideoKey::Media { id }]
//!                                       ├▶ sound   → MediaOut → AudioEngine::open_media(id)
//!                                       └▶ events  → CoreEvent::Media (positions at most 4/s)
//! ```
//!
//! Opening (the first request, which may wait for the network) and closing (a player's
//! threads are joined) run on the blocking pool; commands that arrive while a player is still
//! opening are applied once it is open. The sound of a `Video` gets its mixer source on the
//! first samples the decoder pushes, so a silent file never opens one; a GIFV never has sound.
//! An attachment URL that answers 403 or 404 at open (an expired signature) is refreshed once
//! through `POST /attachments/refresh-urls` and opened again before the player is reported
//! `Failed { Network }`. No URL is logged: an attachment's is signed.

use std::collections::HashMap;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use flaxative_audio::{AudioEngine, MediaAudio};
use flaxative_core::CoreEvent;
use flaxative_core::chat::{MediaCommand, MediaEvent, PlayerId, VideoError, VideoKind};
use flaxative_media_playback::{
    AudioOut, ByteSource, OpenOptions, PlaybackError, Player, PlayerEvent, VideoOut,
};
use flaxative_platform::media_source::{HttpRangeSource, MediaHttp, MediaSourceError};
use flaxative_video::{FrameBus, VideoKey};
use url::Url;

use crate::audio_rt::Sink;

/// Most positions forwarded per player and second.
const POSITION_INTERVAL: Duration = Duration::from_millis(250);

/// Gives a new signed URL for an expired one (`POST /attachments/refresh-urls`), or `None`.
/// Called from the blocking pool.
pub(crate) type Refresher = Arc<RefreshFn<'static>>;

/// What a [`Refresher`] calls.
pub(crate) type RefreshFn<'a> = dyn Fn(&Url) -> Option<Url> + Send + Sync + 'a;

/// The players and what they need.
pub(crate) struct MediaRuntime {
    http: MediaHttp,
    bus: FrameBus,
    engine: Arc<AudioEngine>,
    sink: Sink,
    players: HashMap<PlayerId, Arc<Slot>>,
}

impl std::fmt::Debug for MediaRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaRuntime")
            .field("players", &self.players.len())
            .finish_non_exhaustive()
    }
}

/// One player, from `Open` to `Close`.
struct Slot {
    id: PlayerId,
    /// The sound of a `Video` (a GIFV has none).
    audio: Option<Arc<MediaOut>>,
    state: Mutex<SlotState>,
}

#[derive(Default)]
struct SlotState {
    player: Option<Player>,
    /// Commands that came while the player was opening.
    pending: Vec<Control>,
    closed: bool,
}

#[derive(Clone, Copy, Debug)]
enum Control {
    Play,
    Pause,
    Seek(Duration),
    Rate(f32),
}

impl Slot {
    fn state(&self) -> MutexGuard<'_, SlotState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn control(&self, control: Control) {
        let mut state = self.state();
        match &state.player {
            Some(player) => apply(player, control),
            None => state.pending.push(control),
        }
    }
}

fn apply(player: &Player, control: Control) {
    match control {
        Control::Play => player.play(),
        Control::Pause => player.pause(),
        Control::Seek(to) => player.seek(to),
        Control::Rate(rate) => player.set_rate(rate),
    }
}

impl MediaRuntime {
    pub(crate) fn new(
        http: MediaHttp,
        bus: FrameBus,
        engine: Arc<AudioEngine>,
        sink: Sink,
    ) -> Self {
        Self {
            http,
            bus,
            engine,
            sink,
            players: HashMap::new(),
        }
    }

    /// The hosts media may be fetched from: the instance's media and static endpoints.
    pub(crate) fn set_media_hosts(&self, endpoints: &[Url]) {
        self.http.set_media_hosts(endpoints);
    }

    /// Carries out `command`. `refresh` re-signs an expired attachment URL at open.
    pub(crate) fn execute(&mut self, command: MediaCommand, refresh: Option<Refresher>) {
        match command {
            MediaCommand::Open {
                id,
                url,
                kind,
                autoplay,
                looping,
                start,
                gain,
            } => {
                self.close(id);
                let audio = (kind == VideoKind::Video)
                    .then(|| Arc::new(MediaOut::new(Arc::clone(&self.engine), id.0, gain)));
                let slot = Arc::new(Slot {
                    id,
                    audio,
                    state: Mutex::default(),
                });
                self.players.insert(id, Arc::clone(&slot));
                let opening = Opening {
                    slot,
                    url,
                    options: OpenOptions {
                        autoplay,
                        looping,
                        start,
                        ..OpenOptions::default()
                    },
                    http: self.http.clone(),
                    bus: self.bus.clone(),
                    sink: Arc::clone(&self.sink),
                    refresh,
                    handle: tokio::runtime::Handle::current(),
                };
                tokio::task::spawn_blocking(move || opening.run());
            }
            MediaCommand::Play(id) => self.control(id, Control::Play),
            MediaCommand::Pause(id) => self.control(id, Control::Pause),
            MediaCommand::Seek { id, to } => self.control(id, Control::Seek(to)),
            MediaCommand::SetRate { id, rate } => self.control(id, Control::Rate(rate)),
            MediaCommand::SetGain { id, gain } => {
                if let Some(audio) = self.players.get(&id).and_then(|slot| slot.audio.as_ref()) {
                    audio.set_gain(gain);
                }
            }
            MediaCommand::Close(id) => self.close(id),
        }
    }

    fn control(&self, id: PlayerId, control: Control) {
        match self.players.get(&id) {
            Some(slot) => slot.control(control),
            None => tracing::debug!(?id, ?control, "no such video player"),
        }
    }

    /// Stops a player: its threads are joined on the blocking pool, then its picture leaves
    /// the bus and its sound the mixer.
    fn close(&mut self, id: PlayerId) {
        let Some(slot) = self.players.remove(&id) else {
            return;
        };
        let player = {
            let mut state = slot.state();
            state.closed = true;
            state.pending.clear();
            state.player.take()
        };
        let bus = self.bus.clone();
        tokio::task::spawn_blocking(move || {
            drop(player);
            if let Some(audio) = &slot.audio {
                audio.close();
            }
            bus.remove(&VideoKey::Media { id: id.0 });
        });
    }

    /// How many players are open (or opening).
    #[cfg(test)]
    fn len(&self) -> usize {
        self.players.len()
    }

    /// Closes every player: the client quits. The players still open are dropped on a thread
    /// of their own. A player's drop waits for its threads, up to `PLAYER_STOP_WAIT` while one
    /// closes its hardware decoder (#1389); this runs on the runtime task's worker, which must
    /// not stall for that. `main` waits for the players' threads before the process exits
    /// (`runtime::wait_for_gpu_threads`).
    pub(crate) fn shutdown(&mut self) {
        let players: Vec<Player> = self
            .players
            .drain()
            .filter_map(|(_, slot)| {
                let mut state = slot.state();
                state.closed = true;
                state.pending.clear();
                state.player.take()
            })
            .collect();
        if players.is_empty() {
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("fluxer-media-close".to_owned())
            .spawn(move || drop(players));
        if let Err(error) = spawned {
            // The players go with the closure, here.
            tracing::warn!(%error, "cannot start a thread to close the video players");
        }
    }
}

impl Drop for MediaRuntime {
    /// For a runtime task that ends without the shutdown, and players opened after it.
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// What opening one player needs, moved to the blocking pool.
struct Opening {
    slot: Arc<Slot>,
    url: String,
    options: OpenOptions,
    http: MediaHttp,
    bus: FrameBus,
    sink: Sink,
    refresh: Option<Refresher>,
    handle: tokio::runtime::Handle,
}

impl Opening {
    fn run(self) {
        let id = self.slot.id;
        let fail = |error: VideoError| {
            (self.sink)(CoreEvent::Media(MediaEvent::Failed { id, error }));
        };
        let Ok(url) = Url::parse(&self.url) else {
            tracing::debug!(?id, "the video's URL does not parse");
            return fail(VideoError::Unsupported);
        };
        let source = open_source(&url, self.refresh.as_deref(), |url| {
            HttpRangeSource::open(&self.http, url.clone(), self.handle.clone())
        });
        let source = match source {
            Ok(source) => source,
            Err(error) => {
                tracing::debug!(?id, %error, "the video cannot be fetched");
                return fail(source_error(&error));
            }
        };
        if self.slot.state().closed {
            return;
        }

        let (events_tx, events_rx) = mpsc::channel();
        let video: VideoOut = {
            let bus = self.bus.clone();
            Box::new(move |frame| bus.publish(VideoKey::Media { id: id.0 }, frame))
        };
        let audio = self
            .slot
            .audio
            .as_ref()
            .map(|audio| Arc::clone(audio) as Arc<dyn AudioOut>);
        let player = Player::open(
            Arc::new(RangeBytes(source)),
            self.options,
            video,
            audio,
            events_tx,
        );
        let sink = Arc::clone(&self.sink);
        let forward = std::thread::Builder::new()
            .name(format!("flaxative-video-{}", id.0))
            .spawn(move || forward_events(id, &events_rx, &sink));
        if let Err(error) = forward {
            tracing::warn!(%error, "cannot start a video event thread");
        }

        let mut state = self.slot.state();
        if state.closed {
            drop(state);
            drop(player);
            self.bus.remove(&VideoKey::Media { id: id.0 });
            return;
        }
        for control in state.pending.drain(..) {
            apply(&player, control);
        }
        state.player = Some(player);
    }
}

/// Opens `url`, and once more with a refreshed URL when the first answer says the signature
/// expired.
fn open_source<S>(
    url: &Url,
    refresh: Option<&RefreshFn<'_>>,
    open: impl Fn(&Url) -> Result<S, MediaSourceError>,
) -> Result<S, MediaSourceError> {
    match open(url) {
        Err(error) if error.is_expired_url() => {
            let Some(refreshed) = refresh.and_then(|refresh| refresh(url)) else {
                return Err(error);
            };
            tracing::debug!("the video's URL expired; trying once with a refreshed one");
            open(&refreshed)
        }
        result => result,
    }
}

fn source_error(error: &MediaSourceError) -> VideoError {
    match error {
        MediaSourceError::UnsupportedScheme | MediaSourceError::ForeignHost => {
            VideoError::Unsupported
        }
        _ => VideoError::Network,
    }
}

fn playback_error(error: &PlaybackError) -> VideoError {
    match error {
        PlaybackError::Unsupported(_) => VideoError::Unsupported,
        PlaybackError::Io(_) => VideoError::Network,
        PlaybackError::Open(_) | PlaybackError::Decode(_) => VideoError::Decode,
    }
}

/// The player's events as the store's, positions at most every [`POSITION_INTERVAL`] (and
/// always after a jump: a seek). Ends when the player is gone.
fn forward_events(id: PlayerId, events: &mpsc::Receiver<PlayerEvent>, sink: &Sink) {
    let mut last: Option<(Instant, Duration)> = None;
    while let Ok(event) = events.recv() {
        let event = match event {
            PlayerEvent::Opened(info) => MediaEvent::Opened {
                id,
                duration: info.duration,
                width: info.width,
                height: info.height,
                has_audio: info.has_audio,
            },
            PlayerEvent::Position(position) => {
                if !position_due(last, position, Instant::now()) {
                    continue;
                }
                last = Some((Instant::now(), position));
                MediaEvent::Position { id, position }
            }
            PlayerEvent::Buffering(buffering) => MediaEvent::Buffering { id, buffering },
            PlayerEvent::Ended => MediaEvent::Ended(id),
            PlayerEvent::Hardware(kind) => {
                // Diagnostics only: the store does not show which decoder runs.
                tracing::debug!(?id, ?kind, "a video's decoder changed");
                continue;
            }
            PlayerEvent::Error(error) => {
                tracing::debug!(?id, %error, "a video stopped");
                MediaEvent::Failed {
                    id,
                    error: playback_error(&error),
                }
            }
        };
        sink(CoreEvent::Media(event));
    }
}

/// Whether a position is forwarded: [`POSITION_INTERVAL`] after the last one, or at once when
/// it is not where playing on would have brought it (a seek, a loop).
fn position_due(last: Option<(Instant, Duration)>, position: Duration, now: Instant) -> bool {
    let Some((at, previous)) = last else {
        return true;
    };
    let elapsed = now.saturating_duration_since(at);
    if elapsed >= POSITION_INTERVAL {
        return true;
    }
    // Faster than 2× (the top rate) plus slack, or backwards: a jump.
    position < previous || position > previous + elapsed * 2 + POSITION_INTERVAL
}

/// [`HttpRangeSource`] as the player's [`ByteSource`].
struct RangeBytes(HttpRangeSource);

impl ByteSource for RangeBytes {
    fn len(&self) -> Option<u64> {
        self.0.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read_at(offset, buf)
    }
}

/// A video's sound: the mixer source [`MediaAudio`], opened on the first samples, with the
/// device's latency taken off its clock.
struct MediaOut {
    engine: Arc<AudioEngine>,
    id: u64,
    state: Mutex<OutState>,
}

struct OutState {
    audio: Option<MediaAudio>,
    gain: f32,
    paused: bool,
    closed: bool,
}

impl MediaOut {
    fn new(engine: Arc<AudioEngine>, id: u64, gain: f32) -> Self {
        Self {
            engine,
            id,
            state: Mutex::new(OutState {
                audio: None,
                gain,
                paused: false,
                closed: false,
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, OutState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_gain(&self, gain: f32) {
        let mut state = self.state();
        state.gain = gain;
        if let Some(audio) = &state.audio {
            audio.set_gain(gain);
        }
    }

    /// Takes the source out of the mixer; later pushes are refused.
    fn close(&self) {
        let audio = {
            let mut state = self.state();
            state.closed = true;
            state.audio.take()
        };
        if let Some(audio) = audio {
            audio.close();
        }
    }

    fn with_audio<T>(&self, default: T, f: impl FnOnce(&MediaAudio) -> T) -> T {
        self.state().audio.as_ref().map_or(default, f)
    }
}

impl AudioOut for MediaOut {
    fn push(&self, interleaved_stereo_48k: &[i16]) -> bool {
        let mut state = self.state();
        if state.closed {
            // Taken as played: the player is about to go.
            return true;
        }
        if state.audio.is_none() {
            let audio = self.engine.open_media(self.id);
            audio.set_gain(state.gain);
            audio.pause(state.paused);
            state.audio = Some(audio);
        }
        state
            .audio
            .as_ref()
            .is_some_and(|audio| audio.push(interleaved_stereo_48k))
    }

    fn played(&self) -> Duration {
        let played = self.with_audio(Duration::ZERO, MediaAudio::played);
        played.saturating_sub(self.engine.output_latency())
    }

    fn queued(&self) -> Duration {
        self.with_audio(Duration::ZERO, MediaAudio::queued)
    }

    fn pause(&self, paused: bool) {
        let mut state = self.state();
        state.paused = paused;
        if let Some(audio) = &state.audio {
            audio.pause(paused);
        }
    }

    fn flush(&self) {
        self.with_audio((), MediaAudio::flush);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn expired_url_is_refreshed_once() {
        let opened = AtomicUsize::new(0);
        let refreshed = AtomicUsize::new(0);
        let refresh = |old: &Url| {
            refreshed.fetch_add(1, Ordering::SeqCst);
            let mut new = old.clone();
            new.set_query(Some("ex=fresh"));
            Some(new)
        };
        // Expired, then fine with the new URL.
        let result = open_source(
            &url("https://m.example/a.mp4?ex=old"),
            Some(&refresh),
            |url| {
                opened.fetch_add(1, Ordering::SeqCst);
                if url.query() == Some("ex=fresh") {
                    Ok(url.clone())
                } else {
                    Err(MediaSourceError::Status(404))
                }
            },
        );
        assert_eq!(result.unwrap().query(), Some("ex=fresh"));
        assert_eq!(
            (
                opened.load(Ordering::SeqCst),
                refreshed.load(Ordering::SeqCst)
            ),
            (2, 1)
        );

        // Still expired after the refresh: no second refresh.
        opened.store(0, Ordering::SeqCst);
        refreshed.store(0, Ordering::SeqCst);
        let result = open_source(&url("https://m.example/a.mp4"), Some(&refresh), |_| {
            opened.fetch_add(1, Ordering::SeqCst);
            Err::<Url, _>(MediaSourceError::Status(403))
        });
        assert!(matches!(result, Err(MediaSourceError::Status(403))));
        assert_eq!(
            (
                opened.load(Ordering::SeqCst),
                refreshed.load(Ordering::SeqCst)
            ),
            (2, 1)
        );

        // Other errors are not refreshed.
        refreshed.store(0, Ordering::SeqCst);
        let result = open_source(&url("https://m.example/a.mp4"), Some(&refresh), |_| {
            Err::<Url, _>(MediaSourceError::Status(500))
        });
        assert!(result.is_err());
        assert_eq!(refreshed.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn positions_are_throttled_but_jumps_pass() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        assert!(position_due(None, ms(0), start));
        let last = Some((start, ms(1000)));
        assert!(!position_due(last, ms(1100), start + ms(100)));
        assert!(position_due(last, ms(1250), start + ms(250)));
        // A seek backwards or far ahead is forwarded at once.
        assert!(position_due(last, ms(0), start + ms(10)));
        assert!(position_due(last, ms(30_000), start + ms(10)));
    }

    #[test]
    fn errors_map_to_the_store_s() {
        assert_eq!(
            source_error(&MediaSourceError::ForeignHost),
            VideoError::Unsupported
        );
        assert_eq!(
            source_error(&MediaSourceError::Status(404)),
            VideoError::Network
        );
        assert_eq!(
            source_error(&MediaSourceError::TooLarge),
            VideoError::Network
        );
        assert_eq!(
            playback_error(&PlaybackError::Unsupported("x".into())),
            VideoError::Unsupported
        );
        assert_eq!(
            playback_error(&PlaybackError::Io("x".into())),
            VideoError::Network
        );
        assert_eq!(
            playback_error(&PlaybackError::Decode("x".into())),
            VideoError::Decode
        );
        assert_eq!(
            playback_error(&PlaybackError::Open("x".into())),
            VideoError::Decode
        );
    }

    /// Stands in for a hardware decoder that takes a while to close: owned by the player's
    /// video thread (through its `VideoOut`), it sleeps when dropped.
    struct SlowTeardown(Arc<std::sync::atomic::AtomicBool>);

    impl Drop for SlowTeardown {
        fn drop(&mut self) {
            std::thread::sleep(TEARDOWN);
            self.0.store(true, Ordering::SeqCst);
        }
    }

    const TEARDOWN: Duration = Duration::from_millis(1500);

    /// A media runtime with one open player whose video thread takes [`TEARDOWN`] to close;
    /// the flag says when it has.
    fn runtime_with_a_slow_player() -> (MediaRuntime, Arc<std::sync::atomic::AtomicBool>) {
        let (host, _control) = flaxative_audio::NullHost::new();
        let (events, _) = std::sync::mpsc::channel();
        let engine = Arc::new(AudioEngine::start(Arc::new(host), events));
        let mut media =
            MediaRuntime::new(MediaHttp::new(), FrameBus::new(), engine, Arc::new(|_| {}));
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let teardown = SlowTeardown(Arc::clone(&closed));
        let (frame_tx, frame) = mpsc::channel::<()>();
        let video: VideoOut = Box::new(move |_| {
            let _keep = &teardown;
            let _ = frame_tx.send(());
        });
        let (events_tx, _events) = mpsc::channel();
        let bytes: &[u8] = include_bytes!(
            "../../../crates/flaxative-media-playback/tests/fixtures/h264_aac_64x64.mp4"
        );
        let player = Player::open(
            Arc::new(flaxative_media_playback::MemorySource(bytes.into())),
            OpenOptions {
                hardware: flaxative_media_playback::HwPreference::Off,
                ..OpenOptions::default()
            },
            video,
            None,
            events_tx,
        );
        // Its first frame (shown while paused): the video thread holds the slow teardown.
        frame
            .recv_timeout(Duration::from_secs(30))
            .expect("a first frame");
        let id = PlayerId(1);
        let slot = Arc::new(Slot {
            id,
            audio: None,
            state: Mutex::new(SlotState {
                player: Some(player),
                ..SlotState::default()
            }),
        });
        media.players.insert(id, slot);
        (media, closed)
    }

    /// A player's drop may wait seconds for a hardware decoder to close (#1389): closing one
    /// (a channel switch, the viewer or popout closed) and the end of the runtime (quit) never
    /// wait for that on the caller, the runtime task's async worker.
    #[test]
    fn closing_players_never_waits_on_the_runtime_task() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let quick = Duration::from_millis(500);

        let (mut media, closed) = runtime_with_a_slow_player();
        let started = Instant::now();
        media.execute(MediaCommand::Close(PlayerId(1)), None);
        assert!(
            started.elapsed() < quick,
            "Close waited {:?}",
            started.elapsed()
        );
        assert!(flaxative_media_playback::wait_for_players(
            Duration::from_secs(30)
        ));
        assert!(closed.load(Ordering::SeqCst), "the player was closed");

        let (media, closed) = runtime_with_a_slow_player();
        let started = Instant::now();
        drop(media);
        assert!(
            started.elapsed() < quick,
            "the drop waited {:?}",
            started.elapsed()
        );
        assert!(flaxative_media_playback::wait_for_players(
            Duration::from_secs(30)
        ));
        assert!(closed.load(Ordering::SeqCst), "the player was closed");

        // Quitting closes the players while the rest of the runtime still shuts down.
        let (mut media, closed) = runtime_with_a_slow_player();
        let started = Instant::now();
        media.shutdown();
        assert!(
            started.elapsed() < quick,
            "the shutdown waited {:?}",
            started.elapsed()
        );
        assert_eq!(media.len(), 0);
        assert!(flaxative_media_playback::wait_for_players(
            Duration::from_secs(30)
        ));
        assert!(closed.load(Ordering::SeqCst), "the player was closed");
    }

    /// Opens `bytes` in software and waits for its first picture; else the player's error.
    fn first_frame(bytes: &'static [u8]) -> Result<(), String> {
        let (frame_tx, frame) = mpsc::channel::<()>();
        let video: VideoOut = Box::new(move |_| {
            let _ = frame_tx.send(());
        });
        let (events_tx, events) = mpsc::channel();
        let player = Player::open(
            Arc::new(flaxative_media_playback::MemorySource(bytes.into())),
            OpenOptions {
                hardware: flaxative_media_playback::HwPreference::Off,
                ..OpenOptions::default()
            },
            video,
            None,
            events_tx,
        );
        let started = Instant::now();
        let result = loop {
            if frame.recv_timeout(Duration::from_millis(50)).is_ok() {
                break Ok(());
            }
            if let Some(error) = events.try_iter().find_map(|event| match event {
                PlayerEvent::Error(error) => Some(error.to_string()),
                _ => None,
            }) {
                break Err(error);
            }
            if started.elapsed() > Duration::from_secs(30) {
                break Err("no picture within 30 s".to_owned());
            }
        };
        drop(player);
        result
    }

    /// #1577: this binary links libwebrtc, whose Windows `webrtc.lib` carries Chromium's own
    /// FFmpeg (H.264 and a few audio decoders only). Playback must reach the bundled FFmpeg:
    /// VP9 and AV1 (dav1d) decode, and the start-up check passes.
    #[test]
    fn playback_reaches_the_bundled_ffmpeg_beside_libwebrtc() {
        assert_eq!(flaxative_media_playback::ffmpeg_check(), Ok(()));
        let vp9: &[u8] = include_bytes!(
            "../../../crates/flaxative-media-playback/tests/fixtures/vp9_opus_64x64.webm"
        );
        let av1: &[u8] = include_bytes!(
            "../../../crates/flaxative-media-playback/tests/fixtures/av1_64x64.webm"
        );
        assert_eq!(first_frame(vp9), Ok(()), "VP9");
        assert_eq!(first_frame(av1), Ok(()), "AV1");
        assert!(flaxative_media_playback::wait_for_players(
            Duration::from_secs(30)
        ));
    }

    #[test]
    fn commands_for_unknown_players_are_ignored() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let (host, _control) = flaxative_audio::NullHost::new();
        let (events, _) = std::sync::mpsc::channel();
        let engine = Arc::new(AudioEngine::start(Arc::new(host), events));
        let mut media =
            MediaRuntime::new(MediaHttp::new(), FrameBus::new(), engine, Arc::new(|_| {}));
        media.execute(MediaCommand::Play(PlayerId(9)), None);
        media.execute(MediaCommand::Close(PlayerId(9)), None);
        media.execute(
            MediaCommand::SetGain {
                id: PlayerId(9),
                gain: 0.5,
            },
            None,
        );
        assert_eq!(media.len(), 0);
    }
}

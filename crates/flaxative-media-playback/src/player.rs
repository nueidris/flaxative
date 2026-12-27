//! The player: its API, and the demux thread that reads the container, decodes and queues the
//! audio, feeds the video thread, seeks, loops and ends.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use flaxative_video::VideoFrame;

use crate::audio::{AudioPipeline, duration_of};
use crate::avio::IoState;
use crate::clock::{PlaybackClock, SystemTime, TimeSource};
use crate::demux::{Demuxer, MAX_MEDIA_TIME, ReadError, codec_name};
use crate::error::PlaybackError;
use crate::hw::{HwKind, HwPreference};
use crate::video::{self, VideoDecoder, VideoMsg, emit};

/// Players open at once, process-wide: the store opens at most eight, and two are for the video
/// behind the client while another takes its place. The next one is refused with
/// `Error(Unsupported("too many players"))`.
pub const MAX_PLAYERS: usize = 10;
/// The demuxer stops reading at this much queued audio…
const MAX_QUEUED_AUDIO: Duration = Duration::from_secs(2);
/// …or this many queued video packets (while the audio has some margin).
const MAX_QUEUED_PACKETS: usize = 32;
const MIN_AUDIO_MARGIN: Duration = Duration::from_millis(200);
/// …and at this many queued video packets whatever the audio has (#469): a file whose sound
/// ends before its pictures would otherwise queue the rest of its video in memory. About 8 s
/// of 30 fps video.
const MAX_VIDEO_PACKETS: usize = 256;
/// `Position` events while playing, at most this often.
const POSITION_EVERY: Duration = Duration::from_millis(250);
/// Audio is handed to the output in pieces of 10 ms.
const PUSH_VALUES: usize = 960;
/// How long `Drop` waits for the demux thread while it is blocked in its byte source (the
/// network): it is in no native library there, and it ends once its read returns.
const JOIN_WITHIN: Duration = Duration::from_millis(180);
/// How long `Drop` waits for a thread that is anywhere else, and how long the app's `main`
/// should wait in [`wait_for_players`]: a thread may be closing a hardware decoder, and
/// `vaTerminate` in NVIDIA's VA-API driver takes hundreds of milliseconds, seconds on a loaded
/// machine (#1389). A driver that never returns is not waited for forever.
pub const PLAYER_STOP_WAIT: Duration = Duration::from_secs(10);
/// How often `Drop` looks again whether the demux thread is still blocked in its source.
const RECHECK: Duration = Duration::from_millis(20);
/// Allowed playback rates.
const RATES: std::ops::RangeInclusive<f32> = 0.5..=4.0;

static OPEN_PLAYERS: AtomicUsize = AtomicUsize::new(0);

/// The player threads still running, process-wide, a player dropped or not: see
/// [`wait_for_players`].
static THREADS_RUNNING: Mutex<usize> = Mutex::new(0);
static THREAD_ENDED: Condvar = Condvar::new();

/// Counts a player thread in [`THREADS_RUNNING`] for as long as it is held, also through a
/// panic. The thread holds it until everything it owned (the decoder and its hardware device)
/// is dropped.
struct ThreadRunning;

impl ThreadRunning {
    fn start() -> Self {
        *THREADS_RUNNING
            .lock()
            .unwrap_or_else(PoisonError::into_inner) += 1;
        Self
    }
}

impl Drop for ThreadRunning {
    fn drop(&mut self) {
        let mut running = THREADS_RUNNING
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *running = running.saturating_sub(1);
        THREAD_ENDED.notify_all();
    }
}

/// Waits, at most `limit`, until no player thread runs in the process; returns whether none
/// does.
///
/// The process must not exit while one runs (#1389): a player's threads create and close
/// hardware decoders (VA-API, NVDEC), and `exit` running those drivers' destructors on the
/// main thread while a player thread is still in them crashes the process (a SIGSEGV in
/// `vaTerminate` of NVIDIA's VA-API driver). Dropping a [`Player`] waits for its threads
/// except one blocked in its byte source; this is for `main`, after its runtime is gone, which
/// covers that thread and a player its runtime never dropped.
pub fn wait_for_players(limit: Duration) -> bool {
    let running = THREADS_RUNNING
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let (running, _) = THREAD_ENDED
        .wait_timeout_while(running, limit, |running| *running > 0)
        .unwrap_or_else(PoisonError::into_inner);
    *running == 0
}

/// Where the player's sound goes: 48 kHz stereo `i16`, interleaved. `flaxative-audio`'s
/// `MediaAudio` fits it (the app adapts it and adds the output latency to `played`).
pub trait AudioOut: Send + Sync {
    /// Queues samples; `false` when the queue is full (the player retries later).
    fn push(&self, interleaved_stereo_48k: &[i16]) -> bool;
    /// How much of what was pushed has been heard since the start or the last `flush`.
    fn played(&self) -> Duration;
    /// How much is queued and not yet heard.
    fn queued(&self) -> Duration;
    /// A paused output is silent and does not consume its queue.
    fn pause(&self, paused: bool);
    /// Drops the queue and restarts `played` at zero.
    fn flush(&self);
}

/// Where the player's pictures go (the app publishes them on the `FrameBus` under
/// `VideoKey::Media { id }`). Called from the player's video thread.
pub type VideoOut = Box<dyn Fn(VideoFrame) + Send>;

/// How a player starts.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenOptions {
    /// Start playing once open (the lightbox); otherwise wait for `play`.
    pub autoplay: bool,
    /// Restart at the end instead of ending (GIFV).
    pub looping: bool,
    /// Where to start (the lightbox continues from the inline position).
    pub start: Duration,
    /// Playback rate: 0.75, 1, 1.5 or 2 in the UI.
    pub rate: f32,
    pub hardware: HwPreference,
    /// Frames are scaled down to fit, keeping the aspect ratio.
    pub max_size: (u32, u32),
}

impl Default for OpenOptions {
    fn default() -> Self {
        OpenOptions {
            autoplay: false,
            looping: false,
            start: Duration::ZERO,
            rate: 1.0,
            hardware: HwPreference::Auto,
            max_size: (1920, 1080),
        }
    }
}

/// What a file holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaInfo {
    pub duration: Option<Duration>,
    /// The video's size as stored (frames may be scaled down to `max_size`).
    pub width: u32,
    pub height: u32,
    pub has_video: bool,
    pub has_audio: bool,
    /// FFmpeg's codec name (`"h264"`, `"vp9"`, `"av1"`, …), empty without video.
    pub video_codec: String,
    /// The hardware decoder opened, `None` for software. Decoding may still run in software
    /// (FFmpeg does not offer the hardware format for this stream, or the hardware fails
    /// later): [`PlayerEvent::Hardware`] then says so.
    pub hardware: Option<HwKind>,
}

/// What a player tells its owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayerEvent {
    Opened(MediaInfo),
    /// The playback position: at most four times a second while playing, and after every
    /// seek (with the seek target).
    Position(Duration),
    /// `true` once a read has blocked for 250 ms, `false` when data flows again.
    Buffering(bool),
    /// The end, without looping. The player is paused; `play` starts again from the start.
    Ended,
    /// Playback failed; the player does nothing more.
    Error(PlaybackError),
    /// The decoder actually in use is not the one last reported (by [`MediaInfo::hardware`]
    /// or an earlier `Hardware`): `None` when decoding went on in software (#464).
    Hardware(Option<HwKind>),
}

/// What the player's threads share.
pub(crate) struct Shared {
    pub(crate) io: Arc<IoState>,
    pub(crate) paused: AtomicBool,
    pub(crate) clock: PlaybackClock,
    pub(crate) events: Sender<PlayerEvent>,
    /// Bumped by every seek; packets and frames of older epochs are dropped.
    pub(crate) epoch: AtomicU64,
    /// The epoch whose video has been fully shown.
    pub(crate) video_done: AtomicU64,
    pub(crate) video_queued: AtomicUsize,
    reseek: Mutex<Option<Duration>>,
    failed: AtomicBool,
}

impl Shared {
    /// Asks the demux thread to seek to `at` again (after the decoder fell back to software).
    pub(crate) fn request_reseek(&self, at: Duration) {
        *self.reseek.lock().unwrap_or_else(PoisonError::into_inner) = Some(at);
    }

    fn take_reseek(&self) -> Option<Duration> {
        self.reseek
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Reports a failure once; both threads stop.
    pub(crate) fn fail(&self, error: PlaybackError) {
        if !self.failed.swap(true, Ordering::SeqCst) {
            emit(self, PlayerEvent::Error(error));
        }
        self.io.stop.store(true, Ordering::SeqCst);
    }
}

enum Command {
    Play,
    Pause,
    Seek(Duration),
    Looping(bool),
    Rate(f32),
}

/// A player's two threads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Video,
    Demux,
}

/// Sends the thread's role when it ends, however it ends.
struct DoneGuard(Sender<Role>, Role);

impl Drop for DoneGuard {
    fn drop(&mut self) {
        let _ = self.0.send(self.1);
    }
}

/// One playing (or paused) media file. Commands return at once; what happens is reported as
/// [`PlayerEvent`]s. Dropping it stops its threads and joins them: at once when they are idle,
/// within [`PLAYER_STOP_WAIT`] when one is closing its decoder; a demux thread blocked in its
/// byte source is left behind after 180 ms (it ends when its read returns, and
/// [`wait_for_players`] still counts it).
pub struct Player {
    commands: Sender<Command>,
    shared: Option<Arc<Shared>>,
    threads: Vec<(Role, JoinHandle<()>)>,
    done: Receiver<Role>,
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Player")
            .field("running", &self.shared.is_some())
            .finish()
    }
}

impl Player {
    /// Opens `source` and returns at once; a demux thread and a video thread do the work and
    /// report on `events` (`Opened` or `Error` first).
    pub fn open(
        source: Arc<dyn crate::ByteSource>,
        options: OpenOptions,
        video: VideoOut,
        audio: Option<Arc<dyn AudioOut>>,
        events: Sender<PlayerEvent>,
    ) -> Player {
        Self::start(
            source,
            options,
            video,
            audio,
            events,
            Arc::new(SystemTime::new()),
        )
    }

    /// [`Player::open`] with an injected wall clock (used when the file has no audio).
    #[cfg(feature = "testing")]
    pub fn open_with_time(
        source: Arc<dyn crate::ByteSource>,
        options: OpenOptions,
        video: VideoOut,
        audio: Option<Arc<dyn AudioOut>>,
        events: Sender<PlayerEvent>,
        time: Arc<dyn TimeSource>,
    ) -> Player {
        Self::start(source, options, video, audio, events, time)
    }

    fn start(
        source: Arc<dyn crate::ByteSource>,
        options: OpenOptions,
        video: VideoOut,
        audio: Option<Arc<dyn AudioOut>>,
        events: Sender<PlayerEvent>,
        time: Arc<dyn TimeSource>,
    ) -> Player {
        let ready = crate::ffmpeg_ready();
        let (commands, command_rx) = mpsc::channel();
        let (done_tx, done) = mpsc::channel();
        if let Err(missing) = ready {
            let _ = events.send(PlayerEvent::Error(PlaybackError::Unsupported(format!(
                "FFmpeg: bad or missing {missing}"
            ))));
            return Player {
                commands,
                shared: None,
                threads: Vec::new(),
                done,
            };
        }
        let admitted = OPEN_PLAYERS
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                (n < MAX_PLAYERS).then_some(n + 1)
            })
            .is_ok();
        if !admitted {
            let _ = events.send(PlayerEvent::Error(PlaybackError::Unsupported(
                "too many players".into(),
            )));
            return Player {
                commands,
                shared: None,
                threads: Vec::new(),
                done,
            };
        }
        let rate = sanitize_rate(options.rate);
        let shared = Arc::new(Shared {
            io: Arc::new(IoState::new(events.clone())),
            paused: AtomicBool::new(true),
            clock: PlaybackClock::new(time, audio.clone(), rate),
            events,
            epoch: AtomicU64::new(0),
            video_done: AtomicU64::new(u64::MAX),
            video_queued: AtomicUsize::new(0),
            reseek: Mutex::new(None),
            failed: AtomicBool::new(false),
        });
        let (video_tx, video_rx) = mpsc::channel();
        let mut threads = Vec::with_capacity(2);
        let spawn = |role: Role, name: &str, body: Box<dyn FnOnce() + Send>| {
            let running = ThreadRunning::start();
            let guard = DoneGuard(done_tx.clone(), role);
            thread::Builder::new().name(name.into()).spawn(move || {
                // Dropped in reverse: the count goes last, once all the thread owned is gone.
                let _running = running;
                let _guard = guard;
                body();
            })
        };
        let video_shared = shared.clone();
        let max = options.max_size;
        match spawn(
            Role::Video,
            "media-video",
            Box::new(move || video::run(video_shared, video, max, video_rx)),
        ) {
            Ok(handle) => threads.push((Role::Video, handle)),
            Err(e) => shared.fail(PlaybackError::Open(format!("cannot start a thread: {e}"))),
        }
        let demux_shared = shared.clone();
        match spawn(
            Role::Demux,
            "media-demux",
            Box::new(move || {
                demux_main(
                    source,
                    options,
                    rate,
                    audio,
                    demux_shared,
                    command_rx,
                    video_tx,
                )
            }),
        ) {
            Ok(handle) => threads.push((Role::Demux, handle)),
            Err(e) => shared.fail(PlaybackError::Open(format!("cannot start a thread: {e}"))),
        }
        Player {
            commands,
            shared: Some(shared),
            threads,
            done,
        }
    }

    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    pub fn play(&self) {
        self.send(Command::Play);
    }

    pub fn pause(&self) {
        self.send(Command::Pause);
    }

    /// Seeks to exactly `to` (the keyframe before it, then decoding up to it); past the end
    /// ends.
    pub fn seek(&self, to: Duration) {
        self.send(Command::Seek(to));
    }

    pub fn set_looping(&self, looping: bool) {
        self.send(Command::Looping(looping));
    }

    /// 0.75, 1, 1.5 or 2 in the UI; the sound keeps its pitch.
    pub fn set_rate(&self, rate: f32) {
        self.send(Command::Rate(rate));
    }
}

impl Drop for Player {
    /// Stops the threads and waits for them (#1389): a thread may be closing a hardware
    /// decoder, and the process exiting under it crashes in the driver. Only the demux thread
    /// blocked in its byte source is left behind, after [`JOIN_WITHIN`].
    fn drop(&mut self) {
        let Some(shared) = self.shared.take() else {
            return;
        };
        shared.io.stop.store(true, Ordering::SeqCst);
        let started = Instant::now();
        let mut running: Vec<Role> = self.threads.iter().map(|(role, _)| *role).collect();
        while !running.is_empty() {
            let only_reading = running == [Role::Demux] && shared.io.reading();
            let limit = if only_reading {
                JOIN_WITHIN
            } else {
                PLAYER_STOP_WAIT
            };
            let left = limit.saturating_sub(started.elapsed());
            if left.is_zero() {
                break;
            }
            match self.done.recv_timeout(left.min(RECHECK)) {
                Ok(role) => running.retain(|r| *r != role),
                Err(RecvTimeoutError::Timeout) => {}
                // Every thread's guard is gone.
                Err(RecvTimeoutError::Disconnected) => running.clear(),
            }
        }
        for (role, handle) in self.threads.drain(..) {
            if running.contains(&role) {
                tracing::warn!(
                    ?role,
                    waited_ms = started.elapsed().as_millis(),
                    "a media player thread did not stop in time; detaching it"
                );
            } else {
                let _ = handle.join();
            }
        }
        OPEN_PLAYERS.fetch_sub(1, Ordering::SeqCst);
    }
}

fn sanitize_rate(rate: f32) -> f32 {
    if rate.is_finite() {
        rate.clamp(*RATES.start(), *RATES.end())
    } else {
        1.0
    }
}

/// The demux thread's state.
struct Demux {
    demuxer: Demuxer,
    shared: Arc<Shared>,
    output: Option<Arc<dyn AudioOut>>,
    audio: Option<AudioPipeline>,
    video: Option<Sender<VideoMsg>>,
    pending: VecDeque<i16>,
    trim: Option<Duration>,
    epoch: u64,
    eof: bool,
    ended: bool,
    looping: bool,
    audio_ran_out: bool,
    /// The sound has run dry while the video queue is full (#469): the clock is the wall
    /// clock until sound comes again.
    audio_starved: bool,
    last_position: Instant,
}

impl Demux {
    fn paused(&self) -> bool {
        self.shared.paused.load(Ordering::SeqCst)
    }

    fn set_paused(&mut self, paused: bool) {
        self.shared.paused.store(paused, Ordering::SeqCst);
        self.shared.clock.set_paused(paused);
        if let Some(output) = &self.output {
            output.pause(paused);
        }
    }

    fn position(&self) -> Duration {
        let at = self.shared.clock.position();
        self.demuxer.duration.map_or(at, |d| at.min(d))
    }

    fn send_video(&self, msg: VideoMsg) {
        if let Some(tx) = &self.video {
            let _ = tx.send(msg);
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Play => {
                if self.ended {
                    self.seek(Duration::ZERO);
                }
                self.set_paused(false);
                self.last_position = Instant::now();
            }
            Command::Pause => {
                if !self.paused() {
                    self.set_paused(true);
                    emit(&self.shared, PlayerEvent::Position(self.position()));
                }
            }
            Command::Seek(to) => self.seek(to),
            Command::Looping(looping) => self.looping = looping,
            Command::Rate(rate) => {
                let rate = sanitize_rate(rate);
                let at = self.position();
                self.shared.clock.set_rate(rate);
                if let Some(audio) = self.audio.as_mut() {
                    // The queued sound was made at the old rate: start again from here.
                    audio.set_rate(rate);
                    self.seek(at);
                }
            }
        }
    }

    /// Exact seek: the keyframe before `to`, then the decoders discard up to it.
    fn seek(&mut self, to: Duration) {
        self.epoch += 1;
        self.shared.epoch.store(self.epoch, Ordering::SeqCst);
        self.ended = false;
        let to = to.min(MAX_MEDIA_TIME);
        let past_end = self.demuxer.duration.is_some_and(|d| to >= d);
        let to = self.demuxer.duration.map_or(to, |d| to.min(d));
        if let Some(audio) = self.audio.as_mut() {
            audio.reset();
        }
        self.pending.clear();
        if let Some(output) = &self.output {
            output.flush();
        }
        self.shared.clock.rebase(to);
        if self.audio.is_some() {
            self.shared.clock.use_audio();
            self.audio_ran_out = false;
            self.audio_starved = false;
        }
        self.send_video(VideoMsg::Flush {
            epoch: self.epoch,
            target: to,
        });
        if past_end {
            self.eof = true;
            self.trim = None;
            self.send_video(VideoMsg::Eof { epoch: self.epoch });
        } else {
            if let Err(e) = self.demuxer.seek(to) {
                tracing::warn!(error = %e, "seek failed; reading on from here");
            }
            self.eof = false;
            self.trim = self.audio.is_some().then_some(to);
        }
        emit(&self.shared, PlayerEvent::Position(to));
        self.last_position = Instant::now();
    }

    fn audio_buffered(&self) -> Duration {
        let queued = self.output.as_ref().map_or(Duration::ZERO, |o| o.queued());
        duration_of(self.pending.len()) + queued
    }

    fn should_read(&self) -> bool {
        if self.eof {
            return false;
        }
        let buffered = self.audio_buffered();
        if self.audio.is_some() && buffered >= MAX_QUEUED_AUDIO {
            return false;
        }
        let packets = self.shared.video_queued.load(Ordering::SeqCst);
        !(self.video.is_some()
            && (packets >= MAX_VIDEO_PACKETS
                || (packets >= MAX_QUEUED_PACKETS
                    && (self.audio.is_none() || buffered >= MIN_AUDIO_MARGIN))))
    }

    /// The sound ran dry before the end of the file while the video queue is full
    /// ([`MAX_VIDEO_PACKETS`]): no more sound can come until the video takes packets, and the
    /// video waits for a clock that the sound no longer moves. The wall clock takes over from
    /// here, and gives way to the sound again once some is decoded (#469). At the end of the
    /// file [`Demux::check_end`] does the same for good.
    fn check_starved(&mut self) {
        if self.audio.is_none() || self.eof || self.paused() {
            return;
        }
        if self.audio_starved {
            if !self.pending.is_empty() {
                self.shared.clock.resume_audio();
                self.audio_starved = false;
            }
            return;
        }
        let full = self.video.is_some()
            && self.shared.video_queued.load(Ordering::SeqCst) >= MAX_VIDEO_PACKETS;
        if full && self.audio_buffered().is_zero() {
            tracing::debug!(
                "the sound ran dry with the video queue full; following the wall clock"
            );
            self.shared.clock.use_wall_time();
            self.audio_starved = true;
        }
    }

    fn push_pending(&mut self) {
        let Some(output) = &self.output else {
            self.pending.clear();
            return;
        };
        while !self.pending.is_empty() {
            let n = self.pending.len().min(PUSH_VALUES);
            let chunk = &self.pending.make_contiguous()[..n];
            if !output.push(chunk) {
                return;
            }
            self.pending.drain(..n);
        }
    }

    /// Reads and dispatches one packet. False when the thread must stop.
    fn read_one(&mut self) -> bool {
        match self.demuxer.read(&self.shared.io) {
            Ok(Some(packet)) => {
                let index = packet.stream_index;
                if self.video.is_some()
                    && self
                        .demuxer
                        .video
                        .as_ref()
                        .is_some_and(|v| v.index == index)
                {
                    self.shared.video_queued.fetch_add(1, Ordering::SeqCst);
                    self.send_video(VideoMsg::Packet {
                        epoch: self.epoch,
                        packet,
                    });
                } else if self
                    .demuxer
                    .audio
                    .as_ref()
                    .is_some_and(|a| a.index == index)
                {
                    return self.decode_audio(Some(&packet));
                }
                true
            }
            Ok(None) => {
                self.eof = true;
                self.send_video(VideoMsg::Eof { epoch: self.epoch });
                self.decode_audio(None)
            }
            Err(ReadError::Stopped) => false,
            Err(ReadError::Io(kind)) => {
                self.shared.fail(PlaybackError::Io(kind));
                false
            }
            Err(ReadError::Corrupt(message)) => {
                self.shared.fail(PlaybackError::Decode(message));
                false
            }
        }
    }

    fn decode_audio(&mut self, packet: Option<&rsmpeg::avcodec::AVPacket>) -> bool {
        let (Some(audio), Some(stream)) = (self.audio.as_mut(), self.demuxer.audio.as_ref()) else {
            return true;
        };
        let time_base = stream.time_base;
        let demuxer = &self.demuxer;
        let media_time = |ts: i64| demuxer.media_time(ts, time_base);
        let mut out = Vec::new();
        match audio.decode(packet, &media_time, &mut self.trim, &mut out) {
            Ok(()) => {
                self.pending.extend(out);
                true
            }
            Err(e) => {
                self.shared.fail(e);
                false
            }
        }
    }

    fn check_end(&mut self) {
        if !self.eof || self.ended {
            return;
        }
        let audio_done = self.audio.is_none()
            || (self.pending.is_empty()
                && self.output.as_ref().is_none_or(|o| o.queued().is_zero()));
        if self.audio.is_some() && audio_done && !self.audio_ran_out {
            // The sound is over; any video left follows the wall clock.
            self.shared.clock.use_wall_time();
            self.audio_ran_out = true;
        }
        let video_done =
            self.video.is_none() || self.shared.video_done.load(Ordering::SeqCst) == self.epoch;
        if !(audio_done && video_done) {
            return;
        }
        if self.looping {
            self.seek(Duration::ZERO);
        } else {
            self.ended = true;
            self.set_paused(true);
            emit(&self.shared, PlayerEvent::Position(self.position()));
            emit(&self.shared, PlayerEvent::Ended);
        }
    }

    fn tick_position(&mut self) {
        if self.paused() || self.ended || self.last_position.elapsed() < POSITION_EVERY {
            return;
        }
        self.last_position = Instant::now();
        emit(&self.shared, PlayerEvent::Position(self.position()));
    }

    fn run(mut self, commands: Receiver<Command>, options: &OpenOptions) {
        if !options.start.is_zero() {
            self.seek(options.start);
        }
        if options.autoplay {
            self.set_paused(false);
        } else if let Some(output) = &self.output {
            output.pause(true);
        }
        let stop = self.shared.io.clone();
        while !stop.stop.load(Ordering::SeqCst) {
            let idle = self.ended || !self.should_read();
            let first = if idle {
                match commands.recv_timeout(Duration::from_millis(4)) {
                    Ok(command) => Some(command),
                    Err(RecvTimeoutError::Timeout) => None,
                    // The player is gone without dropping (it always drops); stop.
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                commands.try_recv().ok()
            };
            if let Some(command) = first {
                self.handle(command);
                while let Ok(command) = commands.try_recv() {
                    self.handle(command);
                }
            }
            if let Some(at) = self.shared.take_reseek() {
                self.seek(at);
            }
            self.push_pending();
            if !self.ended {
                for _ in 0..8 {
                    if !self.should_read() {
                        break;
                    }
                    if !self.read_one() {
                        return;
                    }
                }
                self.check_starved();
                self.push_pending();
                self.check_end();
            }
            self.tick_position();
        }
    }
}

impl Drop for Demux {
    fn drop(&mut self) {
        if let Some(output) = &self.output {
            output.pause(true);
            output.flush();
        }
    }
}

fn demux_main(
    source: Arc<dyn crate::ByteSource>,
    options: OpenOptions,
    rate: f32,
    output: Option<Arc<dyn AudioOut>>,
    shared: Arc<Shared>,
    commands: Receiver<Command>,
    video_tx: Sender<VideoMsg>,
) {
    let demuxer = match Demuxer::open(source, shared.io.clone()) {
        Ok(demuxer) => demuxer,
        Err(e) => {
            if !shared.io.stop.load(Ordering::SeqCst) {
                shared.fail(e);
            }
            return;
        }
    };
    if demuxer.video.is_none() && demuxer.audio.is_none() {
        shared.fail(PlaybackError::Unsupported(
            "no audio or video stream".into(),
        ));
        return;
    }

    let mut info = MediaInfo {
        duration: demuxer.duration,
        width: 0,
        height: 0,
        has_video: demuxer.video.is_some(),
        has_audio: demuxer.audio.is_some(),
        video_codec: String::new(),
        hardware: None,
    };
    let mut video = None;
    if shared.io.stop.load(Ordering::SeqCst) {
        // The player is gone: no hardware device is made for nobody.
        return;
    }
    if let Some(stream) = &demuxer.video {
        info.width = stream.params.width.max(0) as u32;
        info.height = stream.params.height.max(0) as u32;
        info.video_codec = codec_name(stream.params.codec_id);
        match VideoDecoder::open(&stream.params, options.hardware) {
            Ok(decoder) => {
                info.hardware = decoder.hardware();
                // Media time is relative to the container's start.
                let _ = video_tx.send(VideoMsg::Start {
                    decoder: Box::new(decoder),
                    time_base: stream.time_base,
                    start: demuxer.start(),
                });
                video = Some(video_tx);
            }
            Err(e) => {
                shared.fail(e);
                return;
            }
        }
    }
    let audio = match (&demuxer.audio, &output) {
        (Some(stream), Some(_)) => match AudioPipeline::open(&stream.params, rate) {
            Ok(pipeline) => Some(pipeline),
            Err(e) if video.is_some() => {
                tracing::warn!(error = %e, "playing the video without its sound");
                None
            }
            Err(e) => {
                shared.fail(e);
                return;
            }
        },
        _ => None,
    };
    if video.is_none() && audio.is_none() {
        // Audio only, with nowhere to play it: nothing would ever be shown or heard.
        shared.fail(PlaybackError::Unsupported(
            "audio-only media needs an audio output".into(),
        ));
        return;
    }
    if audio.is_none() {
        shared.clock.use_wall_time();
    }
    emit(&shared, PlayerEvent::Opened(info));

    Demux {
        demuxer,
        shared,
        output: if audio.is_some() { output } else { None },
        audio,
        video,
        pending: VecDeque::new(),
        trim: None,
        epoch: 0,
        eof: false,
        ended: false,
        looping: options.looping,
        audio_ran_out: false,
        audio_starved: false,
        last_position: Instant::now(),
    }
    .run(commands, &options);
}

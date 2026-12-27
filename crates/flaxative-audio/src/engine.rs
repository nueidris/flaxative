//! The audio engine: one worker thread that owns the device streams, the capture chain and
//! the playback mixer (Voice spec §6).
//!
//! ```text
//! microphone ─callback─▶ ring ─▶ worker: channels → 48 kHz → 10 ms frames → CaptureChain ─▶ Receiver<Frame>
//! push_remote ─────────────────▶ worker: Mixer → device rate → channels ─▶ ring ─callback─▶ loudspeaker
//! play_clip / play_chime ──────▶ worker: 10 ms at a time ─▲
//! MediaAudio::push ────────────▶ shared queue ─▶ worker: one frame per mix ─▲
//! push_stream ─────────────────▶ worker: the mixer above, or with a sounds output device
//!                                 (#933, #1000) a second Mixer → its rate → ring ─callback─▶ second loudspeaker
//! line input ─callback─▶ ring ─▶ worker: channels → 48 kHz stereo → 10 ms frames (no chain) ─▶ Receiver<Frame>
//!                                 └─▶ when monitored, the mixer of the sounds (SourceId::LineMonitor)
//! ```
//!
//! With a sounds output device every source that is not a voice (the streams' sound, the
//! clips and chimes, the media) plays on the second loudspeaker; the voices stay on the
//! first. [`output_route`] says which is which.
//!
//! The device callbacks only copy samples between the device buffer and a lock-free ring:
//! they never lock, allocate or log. Everything else happens on the worker, which wakes
//! every 5 ms while a stream is open and sleeps on its command queue otherwise.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bytes::Bytes;
use ringbuf::traits::{Consumer as _, Observer as _, Producer as _, Split as _};
use ringbuf::{HeapCons, HeapProd, HeapRb};

use crate::capture::Capture;
use crate::chain::{CaptureChain, CaptureProcessor, ChainConfig, ChainOutput};
use crate::chime::{Chime, ChimePack};
use crate::clip::{self, CLIP_CACHE_BYTES, CLIP_CACHE_CAPACITY, Clip, ClipCache, ClipError};
use crate::denoise::DenoiseStatus;
use crate::frame::{FRAME_LEN, FRAME_MS, Frame, SAMPLE_RATE};
use crate::gate::GateLevel;
use crate::host::{
    AudioHost, AudioStream, DeviceInfo, Direction, ErrorCallback, HostError, InputCallbackFactory,
    OutputCallbackFactory, StreamError, StreamFormat,
};
use crate::line_input::{DelayLine, LINE_DELAY_MS, LineInputEvent};
use crate::media::{self, MediaAudio, MediaState, SharedMedia};
use crate::mixer::{MAX_QUEUE_MS, Mixer, SourceId};
use crate::resample::Resampler;

/// How often the worker looks at the rings while a stream is open.
const TICK: Duration = Duration::from_millis(5);

/// Level events cover this many 10 ms frames: 50 ms, so at most 20 events a second.
const LEVEL_WINDOW_FRAMES: u32 = 50 / FRAME_MS;

/// The playback ring is kept filled to at least this much audio…
const MIN_PLAYOUT_MS: usize = 30;
/// …and to this many device periods if that is more, so one callback never empties it.
const PLAYOUT_PERIODS: usize = 2;

/// How long the loudspeaker stays open after the last source went away, so that sounds in
/// quick succession do not each reopen the device.
const OUTPUT_LINGER: Duration = Duration::from_secs(2);

/// A device that is lost this many times in a row without ever delivering audio is left
/// alone until the devices change, instead of being reopened in a loop.
const MAX_STRIKES: u8 = 3;

/// Each ring holds this much device audio; a worker stalled for longer loses audio.
const RING_MS: usize = 1_000;

/// A participant's source (microphone or screen-share sound) that had nothing to play for
/// this many 10 ms mixes leaves the mix: 5 s. Their tracks deliver silence too while they
/// are received, so such a source is gone: unsubscribed, left, or a frame that came late
/// after the room was left (#931).
const REMOTE_IDLE_MIXES: u32 = 500;

/// What [`AudioEngine::output_latency`] says of a device whose host reports no latency.
const DEFAULT_DEVICE_LATENCY: Duration = Duration::from_millis(20);

/// The device lists, as the voice settings show them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Devices {
    /// Microphones.
    pub inputs: Vec<DeviceInfo>,
    /// Loudspeakers and headphones.
    pub outputs: Vec<DeviceInfo>,
}

/// Where the sounds play (#933, #1000): every source [`output_route`] calls
/// [`OutputRoute::Sound`] (the screen-share sound, clips, chimes, media), as opposed to the
/// voices.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum StreamOutput {
    /// With the voices, on the output device: one loudspeaker, one mixer.
    #[default]
    SameAsOutput,
    /// On a second loudspeaker of their own: the device with this id, or the system default
    /// for `None`. The sounds have a mixer of their own there; the gains are the same.
    Device(Option<String>),
}

/// Which loudspeaker a mixer source belongs on when the sounds have one of their own
/// ([`StreamOutput::Device`], #1000).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputRoute {
    /// A person's voice: always on the output device.
    Voice,
    /// Every other sound the app plays: on the sounds output device when there is one.
    Sound,
}

/// Where a source plays (#1000): the voices on the output device, everything else on the
/// sounds output device when one is set. Exhaustive on purpose: a new kind of source has to
/// be given a side here.
pub fn output_route(source: &SourceId) -> OutputRoute {
    match source {
        // The participants' microphones, and the own one looped back by the microphone test
        // (it is heard as the others will hear it, among their voices).
        SourceId::Remote(_) | SourceId::MicTest => OutputRoute::Voice,
        // A watched stream's sound; soundboard, entrance and preview clips (the soundboard
        // counts as a sound, not a voice); the chimes (call sounds, notification sounds and
        // their previews); the sound of videos and other media played in chat; the own line
        // input heard locally (a capture card's game sound, capture card spec §5.4).
        SourceId::Stream(_)
        | SourceId::Clip(_)
        | SourceId::Chime(_)
        | SourceId::Media(_)
        | SourceId::LineMonitor
        // Read aloud: with a stream output device set, a streamer's capture hears `/tts`.
        | SourceId::Speech => OutputRoute::Sound,
    }
}

/// Whether a source is one of the sounds, which may play on a loudspeaker of their own.
fn is_sound(source: &SourceId) -> bool {
    output_route(source) == OutputRoute::Sound
}

/// What happened to the second loudspeaker that plays the sounds (#933, #1000), for the log
/// ([`EngineEvent::StreamOutput`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamOutputChange {
    /// It was opened (the sounds play there now).
    Opened,
    /// It was closed: nothing to play for a while, or the setting changed.
    Closed,
    /// The device disappeared; the sounds play on the output device until the devices
    /// change.
    Lost,
    /// It could not be opened; the sounds play on the output device until the devices
    /// change.
    OpenFailed,
}

/// What the engine reports. Level events arrive at most 20 times a second each.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    /// The device lists: once at start, then whenever they change.
    Devices(Devices),
    /// The device in use disappeared (unplugged). The engine has already switched to the
    /// default device and carries on; a [`Devices`](Self::Devices) event follows.
    DeviceLost {
        /// `true` for the microphone, `false` for the loudspeaker.
        input: bool,
    },
    /// The microphone's level after the capture chain, while capturing or testing.
    LocalLevel {
        /// Highest 10 ms RMS (0.0–1.0) of the last 50 ms.
        rms: f32,
        /// Whether the gate let audio through in the last 50 ms.
        gate_open: bool,
        /// What the voice-activity gate compared in the last 50 ms (its input's highest
        /// 2.5 ms level, before the gate and the input volume) and the threshold it opens at
        /// now, on the same scale: for the mic test's meter and its threshold mark. `None`
        /// without a gate.
        gate: Option<GateLevel>,
    },
    /// The level of every remote participant in the mixer, by identity: the highest 10 ms
    /// RMS (0.0–1.0, before their gain) of the last 50 ms played. One empty list follows
    /// the removal of the last participant.
    RemoteLevels(Vec<(String, f32)>),
    /// A clip started with [`AudioEngine::play_clip`] is over: it played to its end, was
    /// stopped by [`AudioEngine::stop_clip`] or [`AudioEngine::stop_clips`], or could not be played because no output
    /// device can be opened. Exactly one per `play_clip` that returned `Ok`, except that
    /// playing a tag again while it plays replaces the clip and reports once, at the end. A
    /// clip reserved with [`AudioEngine::reserve_clip`] reports once too: at a stop that
    /// cancels it on its way, or when [`AudioEngine::play_reserved`] could not play it.
    ClipFinished {
        /// The tag given to `play_clip`.
        tag: u64,
    },
    /// A device was opened (the microphone for capture or the test, the loudspeaker for
    /// anything to play). For the log; nothing depends on it.
    DeviceOpened {
        /// `true` for the microphone, `false` for the loudspeaker.
        input: bool,
        /// What the system calls the device; empty if it cannot say.
        name: String,
        /// The device's own rate and channel count.
        sample_rate: u32,
        channels: u16,
        /// How long opening it took.
        took: Duration,
    },
    /// A device could not be opened, or a stream failed. The engine keeps running and tries
    /// again when the devices change or the request is repeated.
    Error(String),
    /// What the microphone's noise suppression does: when capture starts with a backend,
    /// and whenever that changes (DeepFilterNet loaded, could not start, or stopped, and
    /// which backend stands in).
    Denoise(DenoiseStatus),
    /// The second loudspeaker, for the sounds, opened, closed or fell back to the output
    /// device (#933, #1000). For the log; nothing depends on it.
    StreamOutput {
        change: StreamOutputChange,
        /// What the system calls the device (its id when it could not be opened).
        name: String,
    },
    /// The line input ([`AudioEngine::open_line_input`]) started, was lost or could not be
    /// opened (capture card spec §5.2).
    LineInput(LineInputEvent),
}

/// A clip announced with [`AudioEngine::reserve_clip`], to be played with
/// [`AudioEngine::play_reserved`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipTicket {
    id: u64,
    tag: u64,
}

impl ClipTicket {
    /// The tag the clip plays under.
    #[must_use]
    pub fn tag(&self) -> u64 {
        self.tag
    }
}

pub(crate) enum Command {
    SetDevice(Direction, Option<String>),
    SetStreamOutput(StreamOutput),
    StartCapture(ChainConfig, mpsc::Sender<Frame>),
    StopCapture,
    /// The voice message tap: a second consumer of the microphone (sub-project 15).
    StartRecording(
        ChainConfig,
        Option<Box<dyn CaptureProcessor>>,
        mpsc::Sender<Frame>,
    ),
    StopRecording,
    SetChainConfig(ChainConfig),
    SetCaptureProcessor(Option<Box<dyn CaptureProcessor>>),
    PushRemote(String, Frame),
    PushStream(String, Frame),
    RemoveRemote(String),
    RemoveAllRemote,
    SetGain(SourceId, f32),
    MicTest(bool),
    /// A clip or chime joins the mix; a chime carries which one it is, for `StopChime`; a
    /// clip played with [`AudioEngine::play_reserved`] its ticket.
    PlayClip(SourceId, Clip, f32, Option<Chime>, Option<u64>),
    /// A clip is on its way under this ticket and tag ([`AudioEngine::reserve_clip`]).
    ReserveClip(u64, u64),
    /// The clip of this ticket will not come: it could not be decoded.
    DropReservation(u64),
    StopClip(u64),
    StopChime(Chime),
    StopClips,
    /// A media source joins the mix (replacing one with the same id).
    OpenMedia(SourceId, SharedMedia),
    /// A media source leaves the mix, if it is still the one opened with this state.
    CloseMedia(SourceId, SharedMedia),
    /// Open the line input on a device (the default for `None`), heard locally or not; the
    /// frames go to the sender, the outcome to the reply.
    OpenLineInput {
        device: Option<String>,
        monitor: bool,
        frames: mpsc::Sender<Frame>,
        reply: mpsc::Sender<Result<(), HostError>>,
    },
    CloseLineInput,
    SetLineMonitor(bool),
    /// The host's listener fired: devices appeared, disappeared or changed default.
    HostChanged,
    /// Reply once everything sent before this has been applied and processed.
    Sync(mpsc::Sender<()>),
    Shutdown,
}

/// Local sound: devices, microphone capture through the DSP chain, and playback of the
/// mixed remote audio. Cheap to call from any thread; the work happens on its worker.
///
/// Dropping the engine closes the streams and ends the capture receiver.
pub struct AudioEngine {
    host: Arc<dyn AudioHost>,
    commands: mpsc::Sender<Command>,
    worker: Option<JoinHandle<()>>,
    /// Decoded clips by the caller's key. Locked only by `play_clip` and `has_clip`, on
    /// their callers' threads; never by the worker or a device callback.
    clips: Mutex<ClipCache>,
    /// Numbers the chimes, which have no caller tag.
    chimes: AtomicU64,
    /// Numbers the reservations of [`reserve_clip`](Self::reserve_clip).
    tickets: AtomicU64,
    /// [`output_latency`](Self::output_latency) in microseconds, kept by the worker.
    latency_us: Arc<AtomicU64>,
}

impl AudioEngine {
    /// Start the engine on `host`. No device is opened until capture, playback or the
    /// microphone test needs one. The current device lists are the first event.
    pub fn start(host: Arc<dyn AudioHost>, events: mpsc::Sender<EngineEvent>) -> AudioEngine {
        let (commands, receiver) = mpsc::channel();

        let listener_commands = commands.clone();
        host.set_listener(Some(Box::new(move |_event| {
            let _ = listener_commands.send(Command::HostChanged);
        })));

        let latency_us = Arc::new(AtomicU64::new(micros(DEFAULT_DEVICE_LATENCY)));
        // The worker is built on its own thread: the streams it will own are not `Send`.
        let (worker_host, worker_events) = (Arc::clone(&host), events.clone());
        let worker_latency = Arc::clone(&latency_us);
        let spawned = std::thread::Builder::new()
            .name("flaxative-audio".to_owned())
            .spawn(move || Worker::new(worker_host, worker_events, receiver, worker_latency).run());
        let worker = match spawned {
            Ok(handle) => Some(handle),
            Err(error) => {
                let _ = events.send(EngineEvent::Error(format!(
                    "the audio thread could not be started: {error}"
                )));
                None
            }
        };
        AudioEngine {
            host,
            commands,
            worker,
            clips: Mutex::new(ClipCache::with_budget(
                CLIP_CACHE_CAPACITY,
                CLIP_CACHE_BYTES,
            )),
            chimes: AtomicU64::new(0),
            tickets: AtomicU64::new(0),
            latency_us,
        }
    }

    fn send(&self, command: Command) {
        // The worker only goes away with the engine.
        let _ = self.commands.send(command);
    }

    /// Capture from the microphone with this id, or from the default one for `None`. Takes
    /// effect at once if capture is running.
    pub fn set_input_device(&self, id: Option<&str>) {
        self.send(Command::SetDevice(Direction::Input, id.map(str::to_owned)));
    }

    /// Play on the device with this id, or on the default one for `None`.
    pub fn set_output_device(&self, id: Option<&str>) {
        self.send(Command::SetDevice(Direction::Output, id.map(str::to_owned)));
    }

    /// Where the sounds play (every source but the voices, see [`output_route`]: the
    /// screen-share sound, clips, chimes, media): with the voices, or on a loudspeaker of
    /// their own (#933, #1000). Takes effect at once, also in a call or during a sound: what
    /// is queued moves along. The gains, set once with [`set_gain`](Self::set_gain), apply
    /// wherever they play. If that loudspeaker disappears or cannot be opened, the sounds
    /// play with the voices until the devices change, then it is tried again. Like the
    /// output device, it is opened when there is something to play on it and closed
    /// [`OUTPUT_LINGER`] after the last sound.
    pub fn set_stream_output(&self, output: StreamOutput) {
        self.send(Command::SetStreamOutput(output));
    }

    /// Open the microphone and deliver its audio as processed 10 ms, 48 kHz frames (mono, or
    /// stereo when `config.stereo`). Frames keep coming, through device changes, until
    /// [`stop_capture`](Self::stop_capture) or until the receiver is dropped. Calling it
    /// again replaces the previous receiver.
    pub fn start_capture(&self, config: ChainConfig) -> mpsc::Receiver<Frame> {
        let (frames, receiver) = mpsc::channel();
        self.send(Command::StartCapture(config, frames));
        receiver
    }

    /// Stop capturing; the microphone is released unless the microphone test uses it.
    pub fn stop_capture(&self) {
        self.send(Command::StopCapture);
    }

    /// A second consumer of the opened microphone, for recording a voice message (voice
    /// messages spec §6): the same audio as the capture, through a [`CaptureChain`] of its own
    /// (`config.gate` is forced to `None`; noise suppression, volume and stereo follow
    /// `config`), with `processor` in front of it: a processor of its own (the application's
    /// gain control, #1570), apart from the capture's, which stays with the capture. No
    /// push-to-talk and no mute apply to it, and the microphone test does not pause it.
    /// The microphone is open while the capture, the tap or the test wants it. Frames keep
    /// coming until [`stop_recording`](Self::stop_recording), until the receiver is dropped
    /// (which stops only the tap), or until the engine gives up on the microphone (no input
    /// device can be opened): then the receiver is disconnected. Calling it again replaces
    /// the previous receiver.
    ///
    /// The channel is unbounded: a receiver that is not drained never holds up the capture.
    pub fn start_recording(
        &self,
        config: ChainConfig,
        processor: Option<Box<dyn CaptureProcessor>>,
    ) -> mpsc::Receiver<Frame> {
        let (frames, receiver) = mpsc::channel();
        self.send(Command::StartRecording(config, processor, frames));
        receiver
    }

    /// Stop the voice message tap; the microphone is released unless the capture or the
    /// microphone test uses it.
    pub fn stop_recording(&self) {
        self.send(Command::StopRecording);
    }

    /// Change the capture chain's settings; applies from the next frame and keeps the
    /// chain's state (see [`CaptureChain::set_config`]). Also sets what the microphone test
    /// and a later capture start from.
    pub fn set_chain_config(&self, config: ChainConfig) {
        self.send(Command::SetChainConfig(config));
    }

    /// Put a [`CaptureProcessor`] (the application's gain control) in front of the capture
    /// chain, or with `None` take it away; applies from the next frame, for the capture and
    /// the microphone test, and is kept across settings changes and capture restarts.
    pub fn set_capture_processor(&self, processor: Option<Box<dyn CaptureProcessor>>) {
        self.send(Command::SetCaptureProcessor(processor));
    }

    /// Queue 10 ms of a remote participant's audio for playback. The participant joins the
    /// mix with their first frame.
    pub fn push_remote(&self, identity: &str, frame: Frame) {
        self.send(Command::PushRemote(identity.to_owned(), frame));
    }

    /// Queue 10 ms of a remote participant's screen-share sound for playback, as the mixer
    /// source [`SourceId::Stream`] (its gain is the stream's volume, not the participant's).
    pub fn push_stream(&self, identity: &str, frame: Frame) {
        self.send(Command::PushStream(identity.to_owned(), frame));
    }

    /// Take a remote participant out of the mix, their microphone and their screen share's
    /// sound (they left, or their track ended). Their gains are remembered.
    pub fn remove_remote(&self, identity: &str) {
        self.send(Command::RemoveRemote(identity.to_owned()));
    }

    /// Take every remote participant out of the mix (the room is left), microphones and
    /// screen-share sound; their gains are remembered. Until then a participant's source
    /// stays in the mixer, and with it the loudspeaker stays open.
    pub fn remove_all_remote(&self) {
        self.send(Command::RemoveAllRemote);
    }

    /// Set a source's linear playback gain; see [`Mixer::set_gain`].
    pub fn set_gain(&self, source: SourceId, gain: f32) {
        self.send(Command::SetGain(source, gain));
    }

    /// The current device lists, asked of the host on the calling thread.
    pub fn devices(&self) -> Result<Devices, HostError> {
        list_devices(self.host.as_ref())
    }

    /// Start the microphone test: the processed microphone signal is played back on the
    /// output device, and [`EngineEvent::LocalLevel`] is reported. While it runs the
    /// capture's receiver ([`AudioEngine::start_capture`]) gets no frames: the test is not
    /// sent to a call (#1353).
    pub fn start_mic_test(&self) {
        self.send(Command::MicTest(true));
    }

    /// Stop the microphone test; a capture that runs gets the frames again.
    pub fn stop_mic_test(&self) {
        self.send(Command::MicTest(false));
    }

    /// Play a sound (soundboard, entrance sound) over whatever else is playing, at linear
    /// `gain`, and return how long it lasts. [`EngineEvent::ClipFinished`] with `tag` follows
    /// when it is over.
    ///
    /// `key` names the sound in the engine's cache of the 32 most recently played clips, at
    /// most 64 MiB of audio (callers use the sound's id). With `bytes` (the downloaded file:
    /// mp3, ogg, m4a or wav) a sound that is not cached is decoded, on the calling thread,
    /// and cached; for a cached sound the bytes are ignored, so a sound whose audio changes
    /// needs a new key or a [`forget_clip`](Self::forget_clip) first.
    /// Without `bytes` the sound must be cached:
    /// otherwise [`ClipError::NotCached`], and the caller fetches it and calls again.
    ///
    /// Clips with different tags play together. A tag that is still playing is replaced by
    /// the new clip.
    pub fn play_clip(
        &self,
        key: &str,
        bytes: Option<Bytes>,
        gain: f32,
        tag: u64,
    ) -> Result<Duration, ClipError> {
        let clip = self.decoded(key, bytes)?;
        let duration = clip.duration();
        self.send(Command::PlayClip(
            SourceId::Clip(tag),
            clip,
            gain,
            None,
            None,
        ));
        Ok(duration)
    }

    /// Play `clip` (samples already in memory: a voice message's preview, sub-project 15)
    /// under `tag`, as [`play_clip`](Self::play_clip) plays a decoded file, without the
    /// cache and without its 30 s limit; returns how long it lasts.
    pub fn play_samples(&self, clip: Clip, gain: f32, tag: u64) -> Duration {
        let duration = clip.duration();
        self.send(Command::PlayClip(
            SourceId::Clip(tag),
            clip,
            gain,
            None,
            None,
        ));
        duration
    }

    /// Announce a clip that [`play_reserved`](Self::play_reserved) will play under `tag` once
    /// it is decoded, typically on another thread. Called on the thread that also stops the
    /// clips, it puts the clip in order with them: a [`stop_clip`](Self::stop_clip) of `tag`
    /// or a [`stop_clips`](Self::stop_clips) after the reservation cancels the clip even if
    /// it has not started yet (#1161), and reports its [`EngineEvent::ClipFinished`] then;
    /// the clip that comes later is not played.
    pub fn reserve_clip(&self, tag: u64) -> ClipTicket {
        let id = self.tickets.fetch_add(1, Ordering::Relaxed);
        self.send(Command::ReserveClip(id, tag));
        ClipTicket { id, tag }
    }

    /// [`play_clip`](Self::play_clip) for a clip reserved with
    /// [`reserve_clip`](Self::reserve_clip): played under the ticket's tag unless it was
    /// stopped meanwhile. A clip that cannot be played (an error here) reports its
    /// [`EngineEvent::ClipFinished`] from the engine, once, as a stopped one does.
    pub fn play_reserved(
        &self,
        ticket: ClipTicket,
        key: &str,
        bytes: Option<Bytes>,
        gain: f32,
    ) -> Result<Duration, ClipError> {
        let clip = match self.decoded(key, bytes) {
            Ok(clip) => clip,
            Err(error) => {
                self.send(Command::DropReservation(ticket.id));
                return Err(error);
            }
        };
        let duration = clip.duration();
        self.send(Command::PlayClip(
            SourceId::Clip(ticket.tag),
            clip,
            gain,
            None,
            Some(ticket.id),
        ));
        Ok(duration)
    }

    /// The decoded clip of `key`: cached, or decoded from `bytes` and cached.
    fn decoded(&self, key: &str, bytes: Option<Bytes>) -> Result<Clip, ClipError> {
        let cached = self.clip_cache().get(key);
        match (cached, bytes) {
            (Some(clip), _) => Ok(clip),
            (None, Some(bytes)) => {
                // Decoded without holding the lock: this can take a while.
                let clip = clip::decode(&bytes, None)?;
                self.clip_cache().insert(key, clip.clone());
                Ok(clip)
            }
            (None, None) => Err(ClipError::NotCached(key.to_owned())),
        }
    }

    /// Drop the cached clip of `key` (a sound whose audio changed, or one played once and
    /// never again): the next [`play_clip`](Self::play_clip) of `key` needs its bytes. A clip
    /// that is playing plays on. Whether one was cached.
    pub fn forget_clip(&self, key: &str) -> bool {
        self.clip_cache().remove(key)
    }

    /// Whether [`play_clip`](Self::play_clip) would play `key` without bytes.
    pub fn has_clip(&self, key: &str) -> bool {
        self.clip_cache().contains(key)
    }

    /// Play a bundled chime at linear `gain` and return how long it lasts. Chimes overlap
    /// each other and everything else, report no [`EngineEvent::ClipFinished`] and are not
    /// stopped by [`stop_clips`](Self::stop_clips).
    pub fn play_chime(&self, chime: Chime, gain: f32) -> Result<Duration, ClipError> {
        self.play_chime_clip(chime, chime.clip()?, gain)
    }

    /// Play a bundled cue in a notification pack, retaining the same chime identity so
    /// `stop_chime` and the existing event registry continue to apply.
    pub fn play_chime_in_pack(
        &self,
        chime: Chime,
        pack: ChimePack,
        gain: f32,
    ) -> Result<Duration, ClipError> {
        self.play_chime_clip(chime, chime.clip_in(pack)?, gain)
    }

    /// Plays an already-decoded local sound under the same chime identity as the bundled
    /// cue. Used for device-local custom notification sounds so `stop_chime` and the
    /// existing registry continue to apply, without retaining the decoded clip in the cache.
    pub fn play_chime_clip(
        &self,
        chime: Chime,
        clip: Clip,
        gain: f32,
    ) -> Result<Duration, ClipError> {
        let duration = clip.duration();
        let number = self.chimes.fetch_add(1, Ordering::Relaxed);
        self.send(Command::PlayClip(
            SourceId::Chime(number),
            clip,
            gain,
            Some(chime),
            None,
        ));
        Ok(duration)
    }

    /// Stop every playback of `chime` at once (a join sound an entrance sound replaces).
    /// Other chimes and the clips play on; a chime that is not playing is ignored. Like any
    /// chime, it reports nothing.
    pub fn stop_chime(&self, chime: Chime) {
        self.send(Command::StopChime(chime));
    }

    /// Stop every clip started with [`play_clip`](Self::play_clip) at once; each reports
    /// [`EngineEvent::ClipFinished`]. Chimes play on.
    pub fn stop_clips(&self) {
        self.send(Command::StopClips);
    }

    /// Stop the clip started with [`play_clip`](Self::play_clip) under `tag`; it reports
    /// [`EngineEvent::ClipFinished`]. Other clips and the chimes play on. A tag that is not
    /// playing (never was, or already finished) is ignored and reports nothing.
    pub fn stop_clip(&self, tag: u64) {
        self.send(Command::StopClip(tag));
    }

    /// Open the sound of a playing video as the mixer source [`SourceId::Media`]`(id)`, `id`
    /// being the player's. The decoder pushes into the returned [`MediaAudio`] and clocks
    /// its pictures by [`MediaAudio::played`] (minus [`output_latency`](Self::output_latency)).
    /// Opening an id that is open replaces that source.
    pub fn open_media(&self, id: u64) -> MediaAudio {
        self.open_media_source(SourceId::Media(id))
    }

    /// Open read aloud's speech as the mixer source [`SourceId::Speech`] (read aloud spec
    /// §7.3): the same kind of queue as [`open_media`](Self::open_media), on the sounds route.
    /// Opening it while it is open replaces the source; the old handle's pushes are ignored.
    pub fn open_speech(&self) -> MediaAudio {
        self.open_media_source(SourceId::Speech)
    }

    fn open_media_source(&self, source: SourceId) -> MediaAudio {
        let shared: SharedMedia = Arc::new(Mutex::new(MediaState::default()));
        self.send(Command::OpenMedia(source.clone(), Arc::clone(&shared)));
        MediaAudio::new(source, shared, self.commands.clone())
    }

    /// How long audio the mixer has consumed takes to be heard on the loudspeaker the media
    /// play on (the sounds output device while it plays them, else the output device): what
    /// the engine's playout ring holds plus the device's latency as the host reports it
    /// (`cpal`'s callback to playback time), else 20 ms. 20 ms while it is not open.
    pub fn output_latency(&self) -> Duration {
        Duration::from_micros(self.latency_us.load(Ordering::Relaxed))
    }

    /// Open the line input (capture card spec §5.2): a second capture stream, beside the
    /// microphone, on the input device with this id (the system default for `None`),
    /// delivered raw as 48 kHz stereo 10 ms frames (a mono device on both channels, other
    /// rates converted). It never passes the capture chain: no noise suppression, gate,
    /// gain, input volume or level meter, and nothing of the microphone (its device, stream,
    /// chain or levels) changes. The frames are held back by [`LINE_DELAY_MS`] (none).
    ///
    /// With `monitor` the frames are also played as the mixer source
    /// [`SourceId::LineMonitor`], a sound: on the sounds output device when one is set (see
    /// [`set_stream_output`](Self::set_stream_output)), else with everything else.
    ///
    /// Waits for the worker to open the device. [`EngineEvent::LineInput`] reports the
    /// outcome too (`Started` or `Failed`), for an event loop that forwards the engine's
    /// events; the returned error is the same failure, so a caller acts on one of them.
    /// Opening again replaces the line input (the previous receiver ends). Frames keep
    /// coming until [`close_line_input`](Self::close_line_input), until the receiver is
    /// dropped, or until the device is lost ([`LineInputEvent::Lost`]): then the receiver
    /// ends and nothing is reopened; whether to open it again is the caller's business.
    pub fn open_line_input(
        &self,
        device: Option<&str>,
        monitor: bool,
    ) -> Result<mpsc::Receiver<Frame>, HostError> {
        let not_running = || HostError::Backend("the audio thread is not running".to_owned());
        let (frames, receiver) = mpsc::channel();
        let (reply, outcome) = mpsc::channel();
        self.commands
            .send(Command::OpenLineInput {
                device: device.map(str::to_owned),
                monitor,
                frames,
                reply,
            })
            .map_err(|_| not_running())?;
        outcome.recv().map_err(|_| not_running())??;
        Ok(receiver)
    }

    /// Close the line input, if open: the device is released, the receiver ends and the
    /// monitor leaves the mix. Reports nothing.
    pub fn close_line_input(&self) {
        self.send(Command::CloseLineInput);
    }

    /// Hear the open line input locally, or stop (capture card spec §5.4, "Listen to this
    /// device"). Ignored while no line input is open: the next
    /// [`open_line_input`](Self::open_line_input) says it again.
    pub fn set_line_monitor(&self, monitor: bool) {
        self.send(Command::SetLineMonitor(monitor));
    }

    fn clip_cache(&self) -> std::sync::MutexGuard<'_, ClipCache> {
        // The cache is consistent after every call, also one that panicked.
        self.clips.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Block until the worker has applied every call made so far and processed the audio
    /// the devices have exchanged so far. Tests on the [`NullHost`](crate::NullHost) call
    /// this after each `advance`; the application has no need for it.
    pub fn sync(&self) {
        let (reply, done) = mpsc::channel();
        if self.commands.send(Command::Sync(reply)).is_ok() {
            // An error means the worker is gone: nothing left to wait for.
            let _ = done.recv();
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.host.set_listener(None);
        let _ = self.commands.send(Command::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl std::fmt::Debug for AudioEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioEngine").finish_non_exhaustive()
    }
}

fn list_devices(host: &dyn AudioHost) -> Result<Devices, HostError> {
    Ok(Devices {
        inputs: host.devices(Direction::Input)?,
        outputs: host.devices(Direction::Output)?,
    })
}

fn default_id(devices: &[DeviceInfo]) -> Option<&str> {
    devices
        .iter()
        .find(|device| device.is_default)
        .map(|device| device.id.as_str())
}

/// Whether a stream opened on the default device `opened` should move: the system has a
/// default now and it is another device.
fn default_moved(opened: Option<&str>, devices: &[DeviceInfo]) -> bool {
    match (opened, default_id(devices)) {
        (Some(opened), Some(now)) => opened != now,
        _ => false,
    }
}

/// What a stream's callbacks tell the worker. Only atomics: the callbacks are real-time.
#[derive(Default)]
struct StreamFlags {
    /// The device is gone.
    lost: AtomicBool,
    /// The stream reported some other failure.
    failed: AtomicBool,
    /// Largest number of samples one output callback asked for.
    max_request: AtomicUsize,
}

impl StreamFlags {
    fn error_callback(self: &Arc<Self>) -> ErrorCallback {
        let flags = Arc::clone(self);
        Box::new(move |error| match error {
            StreamError::DeviceLost => flags.lost.store(true, Ordering::Relaxed),
            StreamError::Other => flags.failed.store(true, Ordering::Relaxed),
            StreamError::Glitch => {}
        })
    }
}

fn ring_capacity(format: StreamFormat) -> usize {
    (format.sample_rate as usize * RING_MS / 1000).max(1) * usize::from(format.channels.max(1))
}

/// An open microphone: the stream, the ring its callback fills, and the conversion to
/// 48 kHz frames.
struct InputSide {
    _stream: Box<dyn AudioStream>,
    /// The device's name and format, for [`EngineEvent::DeviceOpened`].
    name: String,
    capture_format: StreamFormat,
    flags: Arc<StreamFlags>,
    /// The system default's id when the stream was opened on the default device.
    opened_default: Option<String>,
    consumer: HeapCons<i16>,
    capture: Capture,
    /// Whether `capture` makes stereo frames.
    stereo: bool,
    /// Whether the stream has delivered any audio.
    flowed: bool,
}

/// The open line input: the stream, the ring its callback fills, the conversion to 48 kHz
/// stereo frames and the fixed delay before they are handed out. No chain.
struct LineSide {
    /// Kept open while the side lives.
    stream: Box<dyn AudioStream>,
    /// The id it was opened with (`None`: the default device).
    device: Option<String>,
    flags: Arc<StreamFlags>,
    consumer: HeapCons<i16>,
    capture: Capture,
    delay: DelayLine,
    frames: mpsc::Sender<Frame>,
    /// Whether the frames are also played ([`SourceId::LineMonitor`]).
    monitor: bool,
}

/// An open loudspeaker: the stream, the ring its callback drains, and the conversion from
/// 48 kHz stereo.
struct OutputSide {
    /// Kept open while the side lives; asked for its latency.
    stream: Box<dyn AudioStream>,
    name: String,
    flags: Arc<StreamFlags>,
    opened_default: Option<String>,
    producer: HeapProd<i16>,
    format: StreamFormat,
    resampler: Resampler,
    /// 48 kHz stereo converted to the device rate, then to the device's channels.
    resampled: Vec<i16>,
    device: Vec<i16>,
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}

/// A media source as the worker sees it.
struct MediaFeed {
    shared: SharedMedia,
    /// The flush epoch of the frame handed to the mixer for the current mix, if any.
    fed: Option<u64>,
}

/// A clip or chime on its way through the mixer.
struct PlayingClip {
    /// Its mixer source: [`SourceId::Clip`] or [`SourceId::Chime`].
    source: SourceId,
    /// Which chime it is, for a [`SourceId::Chime`].
    chime: Option<Chime>,
    clip: Clip,
    /// The next sample of `clip` to queue.
    position: usize,
    /// What the mixer still held after the previous mix, once the whole clip was queued: a
    /// queue that stops shrinking is waiting for its prefill.
    tail_ms: Option<u32>,
}

struct Worker {
    host: Arc<dyn AudioHost>,
    events: mpsc::Sender<EngineEvent>,
    commands: mpsc::Receiver<Command>,

    input_device: Option<String>,
    output_device: Option<String>,
    input: Option<InputSide>,
    output: Option<OutputSide>,
    /// Opening failed; do not try again until something changes.
    input_blocked: bool,
    output_blocked: bool,
    /// Streams in a row that were lost before any audio went through them.
    input_strikes: u8,
    output_strikes: u8,
    /// When the mixer last had something to play, for [`OUTPUT_LINGER`].
    output_idle_since: Option<Instant>,

    frames: Option<mpsc::Sender<Frame>>,
    mic_test: bool,
    /// The voice message tap ([`AudioEngine::start_recording`]): its own chain, never gated.
    recording: Option<(CaptureChain, mpsc::Sender<Frame>)>,
    /// The line input, while open (capture card spec §5.2).
    line: Option<LineSide>,
    chain: CaptureChain,
    /// Scratch for reading the capture ring.
    raw: Vec<i16>,

    mixer: Mixer,
    mixed: Frame,
    mixed_frames: u32,
    /// Whether the last [`EngineEvent::RemoteLevels`] listed anyone.
    remote_reported: bool,
    /// The clips and chimes being played, fed to the mixer as it plays them.
    clips: Vec<PlayingClip>,
    /// The clips reserved and not arrived yet: tag by ticket.
    reserved: std::collections::HashMap<u64, u64>,
    /// The reserved clips stopped before they arrived, by ticket: dropped when they come.
    cancelled: std::collections::HashSet<u64>,
    /// The media sources, by player id, fed to the mixer one frame per mix.
    media: std::collections::BTreeMap<SourceId, MediaFeed>,
    /// Shared with [`AudioEngine::output_latency`].
    latency_us: Arc<AtomicU64>,

    /// Where the sounds play (#933, #1000).
    stream_route: StreamOutput,
    /// The second loudspeaker, while the sounds play on one.
    stream_output: Option<OutputSide>,
    /// Whether the sounds are in `stream_mixer` (else they are in `mixer`, with the
    /// voices). Changed only by [`Worker::route_sounds`], which moves them, so every sound
    /// is in exactly one mixer and every push goes where its queue is
    /// ([`Worker::sound_on_second`]).
    sounds_on_second: bool,
    stream_mixer: Mixer,
    stream_mixed: Frame,
    /// The second loudspeaker was lost or could not be opened: the sounds play with the
    /// voices until the devices change or the setting is given again.
    stream_blocked: bool,
    /// When the stream mixer last had something to play, for [`OUTPUT_LINGER`].
    stream_idle_since: Option<Instant>,

    local_frames: u32,
    local_peak: f32,
    local_gate_open: bool,
    /// What the gate compared in the frames of the window: their highest level and the
    /// latest threshold.
    local_gate: Option<GateLevel>,
}

impl Worker {
    fn new(
        host: Arc<dyn AudioHost>,
        events: mpsc::Sender<EngineEvent>,
        commands: mpsc::Receiver<Command>,
        latency_us: Arc<AtomicU64>,
    ) -> Self {
        Self {
            host,
            events,
            commands,
            input_device: None,
            output_device: None,
            input: None,
            output: None,
            input_blocked: false,
            output_blocked: false,
            input_strikes: 0,
            output_strikes: 0,
            output_idle_since: None,
            frames: None,
            mic_test: false,
            recording: None,
            line: None,
            chain: CaptureChain::new(ChainConfig::default()),
            raw: vec![0; 8_192],
            mixer: Mixer::new(),
            mixed: Frame::silence(2),
            mixed_frames: 0,
            remote_reported: false,
            clips: Vec::new(),
            reserved: std::collections::HashMap::new(),
            cancelled: std::collections::HashSet::new(),
            media: std::collections::BTreeMap::new(),
            latency_us,
            stream_route: StreamOutput::SameAsOutput,
            stream_output: None,
            sounds_on_second: false,
            stream_mixer: Mixer::new(),
            stream_mixed: Frame::silence(2),
            stream_blocked: false,
            stream_idle_since: None,
            local_frames: 0,
            local_peak: 0.0,
            local_gate_open: false,
            local_gate: None,
        }
    }

    /// Something changed that makes opening the microphone worth another try.
    fn unblock_input(&mut self) {
        self.input_blocked = false;
        self.input_strikes = 0;
    }

    /// Something changed that makes opening the loudspeaker worth another try.
    fn unblock_output(&mut self) {
        self.output_blocked = false;
        self.output_strikes = 0;
    }

    fn emit(&self, event: EngineEvent) {
        // Nobody listening is not the engine's problem.
        let _ = self.events.send(event);
    }

    fn run(mut self) {
        self.report_devices();
        let mut waiting = Vec::new();
        loop {
            let first = if self.input.is_some()
                || self.output.is_some()
                || self.stream_output.is_some()
                || self.line.is_some()
            {
                match self.commands.recv_timeout(TICK) {
                    Ok(command) => Some(command),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match self.commands.recv() {
                    Ok(command) => Some(command),
                    Err(_) => return,
                }
            };
            let mut next = first;
            while let Some(command) = next {
                match command {
                    Command::Shutdown => return,
                    Command::Sync(reply) => waiting.push(reply),
                    command => self.handle(command),
                }
                next = self.commands.try_recv().ok();
            }
            self.tick();
            for reply in waiting.drain(..) {
                let _ = reply.send(());
            }
        }
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::SetDevice(Direction::Input, id) => {
                if id != self.input_device || self.input_blocked {
                    self.input_device = id;
                    self.input = None;
                    self.unblock_input();
                }
            }
            Command::SetDevice(Direction::Output, id) => {
                if id != self.output_device || self.output_blocked {
                    self.output_device = id;
                    self.output = None;
                    self.unblock_output();
                }
            }
            Command::SetStreamOutput(route) => {
                if route != self.stream_route || self.stream_blocked {
                    if route != self.stream_route {
                        self.close_stream_output();
                    }
                    self.stream_route = route;
                    self.stream_blocked = false;
                }
            }
            Command::StartCapture(config, frames) => {
                self.set_chain_config(config);
                self.frames = Some(frames);
                self.unblock_input();
            }
            Command::StopCapture => self.frames = None,
            Command::StartRecording(config, processor, frames) => {
                let config = ChainConfig {
                    gate: None,
                    ..config
                };
                let mut chain = CaptureChain::new(config);
                chain.set_processor(processor);
                self.recording = Some((chain, frames));
                self.unblock_input();
            }
            Command::StopRecording => self.recording = None,
            Command::SetChainConfig(config) => self.set_chain_config(config),
            Command::SetCaptureProcessor(processor) => self.chain.set_processor(processor),
            Command::PushRemote(identity, frame) => {
                let source = SourceId::Remote(identity);
                if !self.mixer.contains(&source) {
                    // Someone new to play: worth trying the loudspeaker again.
                    self.unblock_output();
                }
                self.mixer.push(source, frame);
            }
            Command::PushStream(identity, frame) => {
                let source = SourceId::Stream(identity);
                if self.sound_on_second(&source) {
                    // On the second loudspeaker (#933).
                    self.stream_mixer.push(source, frame);
                } else {
                    if !self.mixer.contains(&source) {
                        self.unblock_output();
                    }
                    self.mixer.push(source, frame);
                }
            }
            Command::RemoveRemote(identity) => {
                self.stream_mixer
                    .remove(&SourceId::Stream(identity.clone()));
                self.mixer.remove(&SourceId::Stream(identity.clone()));
                self.mixer.remove(&SourceId::Remote(identity));
                self.remote_removed();
            }
            Command::RemoveAllRemote => {
                for mixer in [&mut self.mixer, &mut self.stream_mixer] {
                    let remote: Vec<SourceId> = mixer
                        .sources()
                        .filter(|s| is_participant(s))
                        .cloned()
                        .collect();
                    for source in &remote {
                        mixer.remove(source);
                    }
                }
                self.remote_removed();
            }
            Command::SetGain(source, gain) => {
                // A sound's gain is kept in both mixers: it moves between them (#933, #1000).
                if is_sound(&source) {
                    self.stream_mixer.set_gain(source.clone(), gain);
                }
                self.mixer.set_gain(source, gain);
            }
            Command::MicTest(on) => {
                self.mic_test = on;
                if on {
                    self.unblock_input();
                    self.unblock_output();
                } else {
                    self.mixer.remove(&SourceId::MicTest);
                }
            }
            Command::PlayClip(source, clip, gain, chime, ticket) => {
                if let Some(ticket) = ticket {
                    // Stopped on its way: its end was reported then.
                    if self.cancelled.remove(&ticket) {
                        return;
                    }
                    self.reserved.remove(&ticket);
                }
                // The same tag again replaces what it was playing.
                self.clips.retain(|playing| playing.source != source);
                self.forget(&source);
                self.set_sound_gain(&source, gain);
                self.clips.push(PlayingClip {
                    source,
                    chime,
                    clip,
                    position: 0,
                    tail_ms: None,
                });
                // Something new to play: worth trying the loudspeaker again.
                self.unblock_output();
            }
            Command::ReserveClip(ticket, tag) => {
                self.reserved.insert(ticket, tag);
            }
            Command::DropReservation(ticket) => {
                if !self.cancelled.remove(&ticket)
                    && let Some(tag) = self.reserved.remove(&ticket)
                {
                    self.emit(EngineEvent::ClipFinished { tag });
                }
            }
            Command::StopClip(tag) => {
                let source = SourceId::Clip(tag);
                let stopped = if let Some(index) = self
                    .clips
                    .iter()
                    .position(|playing| playing.source == source)
                {
                    let playing = self.clips.swap_remove(index);
                    self.finish_clip(playing);
                    true
                } else {
                    false
                };
                let pending = self.cancel_reserved(|reserved| reserved == tag);
                if !stopped && !pending.is_empty() {
                    self.emit(EngineEvent::ClipFinished { tag });
                }
            }
            Command::StopChime(chime) => {
                let (stopped, kept) = std::mem::take(&mut self.clips)
                    .into_iter()
                    .partition(|playing| playing.chime == Some(chime));
                self.clips = kept;
                for playing in stopped {
                    self.finish_clip(playing);
                }
            }
            Command::StopClips => {
                let (stopped, kept): (Vec<PlayingClip>, Vec<PlayingClip>) =
                    std::mem::take(&mut self.clips)
                        .into_iter()
                        .partition(|playing| matches!(playing.source, SourceId::Clip(_)));
                self.clips = kept;
                let mut reported = std::collections::BTreeSet::new();
                for playing in stopped {
                    if let SourceId::Clip(tag) = playing.source {
                        reported.insert(tag);
                    }
                    self.finish_clip(playing);
                }
                for tag in self.cancel_reserved(|_| true) {
                    if reported.insert(tag) {
                        self.emit(EngineEvent::ClipFinished { tag });
                    }
                }
            }
            Command::OpenMedia(source, shared) => {
                self.forget(&source);
                if let Some(old) = self.media.insert(source, MediaFeed { shared, fed: None }) {
                    // A replaced handle's pushes go nowhere (read aloud: `open_speech` again).
                    media::lock(&old.shared).closed = true;
                }
                self.unblock_output();
            }
            Command::CloseMedia(source, shared) => {
                if self
                    .media
                    .get(&source)
                    .is_some_and(|feed| Arc::ptr_eq(&feed.shared, &shared))
                {
                    self.media.remove(&source);
                    self.forget(&source);
                }
            }
            Command::OpenLineInput {
                device,
                monitor,
                frames,
                reply,
            } => {
                // Opening again replaces it.
                self.close_line();
                let outcome = self.open_line(device, monitor, frames);
                let _ = reply.send(outcome);
            }
            Command::CloseLineInput => self.close_line(),
            Command::SetLineMonitor(on) => {
                if let Some(line) = &mut self.line {
                    line.monitor = on;
                }
                if !on {
                    self.remove_line_monitor();
                }
            }
            Command::HostChanged => self.devices_changed(),
            // Handled by `run`.
            Command::Sync(_) | Command::Shutdown => {}
        }
    }

    /// Open the line input and say how that went, as an event and as the result.
    fn open_line(
        &mut self,
        device: Option<String>,
        monitor: bool,
        frames: mpsc::Sender<Frame>,
    ) -> Result<(), HostError> {
        let opened =
            self.open_capture_stream(device.as_deref())
                .and_then(|(stream, consumer, flags)| {
                    let capture = Capture::new(stream.format(), true)
                        .map_err(|error| HostError::Unsupported(error.to_string()))?;
                    Ok(LineSide {
                        stream,
                        device,
                        flags,
                        consumer,
                        capture,
                        delay: DelayLine::new(LINE_DELAY_MS),
                        frames,
                        monitor,
                    })
                });
        match opened {
            Ok(line) => {
                let name = line.stream.device_name();
                self.line = Some(line);
                self.emit(EngineEvent::LineInput(LineInputEvent::Started { name }));
                Ok(())
            }
            Err(error) => {
                self.emit(EngineEvent::LineInput(LineInputEvent::Failed(
                    error.to_string(),
                )));
                Err(error)
            }
        }
    }

    /// Close the line input, if open, and take its monitor out of the mix.
    fn close_line(&mut self) {
        self.line = None;
        self.remove_line_monitor();
    }

    /// The line input was lost: close it and say so. Nothing is reopened.
    fn line_lost(&mut self) {
        self.close_line();
        self.emit(EngineEvent::LineInput(LineInputEvent::Lost));
    }

    fn remove_line_monitor(&mut self) {
        self.mixer.remove(&SourceId::LineMonitor);
        self.stream_mixer.remove(&SourceId::LineMonitor);
    }

    /// Whether `source` is in (and is pushed to) the second loudspeaker's mixer.
    fn sound_on_second(&self, source: &SourceId) -> bool {
        self.sounds_on_second && is_sound(source)
    }

    /// Whether the media sources are in the second loudspeaker's mixer (they are sounds).
    fn media_on_second(&self) -> bool {
        self.sound_on_second(&SourceId::Media(0))
    }

    /// The mixer `source` is in, or is pushed to.
    fn mixer_of(&mut self, source: &SourceId) -> &mut Mixer {
        if self.sound_on_second(source) {
            &mut self.stream_mixer
        } else {
            &mut self.mixer
        }
    }

    /// Forget a source that does not come back (a clip, a media player), wherever it is.
    fn forget(&mut self, source: &SourceId) {
        self.mixer.forget(source);
        self.stream_mixer.forget(source);
    }

    /// Set a gain in both mixers: the sounds move between them.
    fn set_sound_gain(&mut self, source: &SourceId, gain: f32) {
        self.mixer.set_gain(source.clone(), gain);
        self.stream_mixer.set_gain(source.clone(), gain);
    }

    /// Put the sounds in the second loudspeaker's mixer (`true`) or with the voices, with
    /// what they hold: nothing queued is dropped or played twice. Their gains are in both.
    fn route_sounds(&mut self, second: bool) {
        if second == self.sounds_on_second {
            return;
        }
        self.sounds_on_second = second;
        let moved = if second {
            self.mixer.move_sources(&mut self.stream_mixer, is_sound)
        } else {
            self.stream_mixer.move_sources(&mut self.mixer, is_sound)
        };
        if moved {
            // Their queues are measured anew in the other mixer.
            for playing in &mut self.clips {
                playing.tail_ms = None;
            }
        }
    }

    /// After a remote source left the mix: once the last participant is gone, nobody is
    /// speaking any more.
    fn remote_removed(&mut self) {
        let any_remote = self
            .mixer
            .sources()
            .any(|source| matches!(source, SourceId::Remote(_)));
        if !any_remote && self.remote_reported {
            self.remote_reported = false;
            self.emit(EngineEvent::RemoteLevels(Vec::new()));
        }
    }

    fn set_chain_config(&mut self, config: ChainConfig) {
        let layout_changed = config.stereo != self.chain.config().stereo;
        self.chain.set_config(config);
        if layout_changed {
            // The conversion in front of the chain has the old channel count: reopen.
            self.input = None;
        }
    }

    fn report_devices(&self) {
        match list_devices(self.host.as_ref()) {
            Ok(devices) => self.emit(EngineEvent::Devices(devices)),
            Err(error) => self.emit(EngineEvent::Error(error.to_string())),
        }
    }

    /// The host says the devices changed: report the lists, move a stream that follows the
    /// default device to the new default, and retry what could not be opened.
    fn devices_changed(&mut self) {
        // A device that was unplugged is a loss first: say so before reopening anything.
        self.check_streams(false);
        let devices = match list_devices(self.host.as_ref()) {
            Ok(devices) => devices,
            Err(error) => {
                self.emit(EngineEvent::Error(error.to_string()));
                return;
            }
        };
        let line_gone = self
            .line
            .as_ref()
            .and_then(|line| line.device.as_deref())
            .is_some_and(|id| !devices.inputs.iter().any(|device| device.id == id));
        if line_gone {
            // Unplugged without its stream saying so: lost all the same.
            self.line_lost();
        }
        let input_default = self
            .input
            .as_ref()
            .and_then(|s| s.opened_default.as_deref());
        if default_moved(input_default, &devices.inputs) {
            self.input = None;
        }
        let output_default = self
            .output
            .as_ref()
            .and_then(|s| s.opened_default.as_deref());
        if default_moved(output_default, &devices.outputs) {
            self.output = None;
        }
        let stream_default = self
            .stream_output
            .as_ref()
            .and_then(|s| s.opened_default.as_deref());
        if default_moved(stream_default, &devices.outputs) {
            // Reopened on the new default at once: the sounds stay in the stream mixer.
            self.close_stream_output();
        }
        self.unblock_input();
        self.unblock_output();
        // A second loudspeaker that was lost may be back.
        self.stream_blocked = false;
        self.emit(EngineEvent::Devices(devices));
    }

    fn tick(&mut self) {
        self.check_streams(true);
        self.reconcile_input();
        // Before the outputs are looked at: a clip in a mixer is what opens a loudspeaker,
        // and the sounds on a loudspeaker of their own do not open the other one.
        self.feed_clips();
        self.reconcile_stream_output();
        self.reconcile_output();
        // A clip whose loudspeaker cannot be opened is over, unheard, rather than waiting
        // (and its caller with it) for a device that may never come.
        let mut index = 0;
        while index < self.clips.len() {
            let heard = if self.sound_on_second(&self.clips[index].source) {
                self.stream_output.is_some()
            } else {
                self.output.is_some()
            };
            if heard {
                index += 1;
            } else {
                let playing = self.clips.swap_remove(index);
                self.finish_clip(playing);
            }
        }
        self.pump_capture();
        self.pump_line();
        self.pump_playback();
        self.pump_stream_playback();
        let media_output = if self.sounds_on_second {
            &self.stream_output
        } else {
            &self.output
        };
        if media_output.is_none() {
            self.latency_us
                .store(micros(DEFAULT_DEVICE_LATENCY), Ordering::Relaxed);
        }
    }

    /// Queue the next part of every clip: the mixer holds at most [`MAX_QUEUE_MS`] per
    /// source, so a clip goes in 10 ms at a time, as fast as the mixer plays it.
    ///
    /// The end of a clip is filled up with silence to a whole 10 ms: a clip's queue then
    /// always holds whole frames, and [`finish_played_clips`](Self::finish_played_clips)
    /// can pad it up to the mixer's prefill without overshooting [`MAX_QUEUE_MS`], beyond
    /// which the mixer would drop the clip's beginning.
    ///
    /// Each clip goes to the mixer it is in ([`sound_on_second`](Self::sound_on_second)).
    fn feed_clips(&mut self) {
        let on_second = self.sounds_on_second;
        for playing in &mut self.clips {
            let mixer = if on_second && is_sound(&playing.source) {
                &mut self.stream_mixer
            } else {
                &mut self.mixer
            };
            let samples = playing.clip.samples();
            let mono = playing.clip.is_mono();
            let step = if mono { FRAME_LEN } else { FRAME_LEN * 2 };
            while playing.position < samples.len()
                && mixer.queued_ms(&playing.source) + FRAME_MS <= MAX_QUEUE_MS
            {
                let end = (playing.position + step).min(samples.len());
                let part = &samples[playing.position..end];
                let mut frame = if mono {
                    part.iter().flat_map(|&s| [s, s]).collect()
                } else {
                    part.to_vec()
                };
                frame.resize(FRAME_LEN * 2, 0);
                mixer.push(playing.source.clone(), Frame::stereo(frame));
                playing.position = end;
            }
        }
    }

    /// After a mix of the second loudspeaker's mixer (`second`) or of the other: end the
    /// clips in that mixer that it has played out.
    fn finish_played_clips(&mut self, second: bool) {
        let mut index = 0;
        while index < self.clips.len() {
            let source = self.clips[index].source.clone();
            if self.sound_on_second(&source) != second {
                index += 1;
                continue;
            }
            let queued = self.mixer_of(&source).queued_ms(&source);
            let playing = &mut self.clips[index];
            if playing.position < playing.clip.samples().len() {
                index += 1;
                continue;
            }
            if queued == 0 {
                let playing = self.clips.swap_remove(index);
                self.finish_clip(playing);
                continue;
            }
            if playing.tail_ms == Some(queued) && queued + FRAME_MS <= MAX_QUEUE_MS {
                // Nothing was played: what is left of the clip is less than the mixer's
                // prefill, which only a short clip (or the end of one that started while the
                // prefill grew) can be. Silence behind it gets it played; never so much that
                // the mixer would drop the clip's beginning to make room.
                playing.tail_ms = Some(queued + FRAME_MS);
                self.mixer_of(&source).push(source, Frame::silence(2));
            } else {
                playing.tail_ms = Some(queued);
            }
            index += 1;
        }
    }

    /// Hand every playing media source's next frame to the mixer, right before the mix that
    /// plays it: the mixer never holds more than that one frame, so a pause or a flush takes
    /// effect at the next mix. A paused source leaves the mixer (its gain stays).
    ///
    /// Only for the mix of the mixer the media are in: the second loudspeaker's (`second`)
    /// or the other.
    fn feed_media(&mut self, second: bool) {
        if self.media_on_second() != second {
            return;
        }
        let mixer = if second {
            &mut self.stream_mixer
        } else {
            &mut self.mixer
        };
        for (source, feed) in &mut self.media {
            let source = source.clone();
            let mut state = media::lock(&feed.shared);
            if state.paused || state.closed {
                mixer.remove(&source);
                continue;
            }
            if state.in_mixer > 0 || state.queue.is_empty() {
                continue;
            }
            let take = state.queue.len().min(FRAME_LEN * 2);
            let mut frame: Vec<i16> = state.queue.drain(..take).collect();
            // A short tail is padded to a whole frame, which the mixer plays at once.
            frame.resize(FRAME_LEN * 2, 0);
            state.in_mixer = take;
            feed.fed = Some(state.epoch);
            drop(state);
            mixer.push(source, Frame::stereo(frame));
        }
    }

    /// After a mix of the mixer the media are in (`second` as for
    /// [`feed_media`](Self::feed_media)): count what it consumed of each media source as
    /// played, unless a flush came in between.
    fn credit_media(&mut self, second: bool) {
        if self.media_on_second() != second {
            return;
        }
        let mixer = if second {
            &self.stream_mixer
        } else {
            &self.mixer
        };
        for (source, feed) in &mut self.media {
            let Some(epoch) = feed.fed else {
                continue;
            };
            if mixer.queued_ms(source) > 0 {
                continue;
            }
            feed.fed = None;
            let mut state = media::lock(&feed.shared);
            if state.epoch == epoch {
                state.played += state.in_mixer as u64;
                state.in_mixer = 0;
            }
        }
    }

    /// Whether a media source wants the loudspeaker: one that is not paused.
    fn media_playing(&self) -> bool {
        self.media.values().any(|feed| {
            let state = media::lock(&feed.shared);
            !state.paused && !state.closed
        })
    }

    /// Take a clip that is over (or stopped) out of the mixer and say so.
    /// Cancels the reserved clips whose tag `matches`: they are dropped when they arrive.
    /// Returns their tags, each once, in order.
    fn cancel_reserved(&mut self, matches: impl Fn(u64) -> bool) -> Vec<u64> {
        let mut tags = std::collections::BTreeSet::new();
        let cancelled = &mut self.cancelled;
        self.reserved.retain(|ticket, tag| {
            if matches(*tag) {
                cancelled.insert(*ticket);
                tags.insert(*tag);
                false
            } else {
                true
            }
        });
        tags.into_iter().collect()
    }

    fn finish_clip(&mut self, playing: PlayingClip) {
        self.forget(&playing.source);
        if let SourceId::Clip(tag) = playing.source {
            self.emit(EngineEvent::ClipFinished { tag });
        }
    }

    /// React to what the stream callbacks flagged. `report` sends the new device lists after
    /// a loss.
    fn check_streams(&mut self, report: bool) {
        let take = |flags: &StreamFlags| {
            (
                flags.lost.swap(false, Ordering::Relaxed),
                flags.failed.swap(false, Ordering::Relaxed),
            )
        };
        let (input_lost, input_failed) = self
            .input
            .as_ref()
            .map_or((false, false), |s| take(&s.flags));
        let (output_lost, output_failed) = self
            .output
            .as_ref()
            .map_or((false, false), |s| take(&s.flags));

        if input_lost {
            // Fall back to the default microphone and keep the call (Review Focus 6).
            let worked = self.input.as_ref().is_some_and(|input| input.flowed);
            self.input = None;
            self.input_device = None;
            self.input_strikes = if worked { 0 } else { self.input_strikes + 1 };
            self.input_blocked = self.input_strikes >= MAX_STRIKES;
            self.emit(EngineEvent::DeviceLost { input: true });
            if self.input_blocked {
                self.end_recording();
                self.emit(EngineEvent::Error(
                    "the microphone keeps failing as soon as it is opened".to_owned(),
                ));
            }
        } else if input_failed {
            self.emit(EngineEvent::Error(
                "the microphone stream reported an error".to_owned(),
            ));
        }
        if output_lost {
            let worked = self
                .output
                .as_ref()
                .is_some_and(|output| output.flags.max_request.load(Ordering::Relaxed) > 0);
            self.output = None;
            self.output_device = None;
            self.output_strikes = if worked { 0 } else { self.output_strikes + 1 };
            self.output_blocked = self.output_strikes >= MAX_STRIKES;
            self.emit(EngineEvent::DeviceLost { input: false });
            if self.output_blocked {
                self.emit(EngineEvent::Error(
                    "the loudspeaker keeps failing as soon as it is opened".to_owned(),
                ));
            }
        } else if output_failed {
            self.emit(EngineEvent::Error(
                "the playback stream reported an error".to_owned(),
            ));
        }
        if report && (input_lost || output_lost) {
            self.report_devices();
        }

        let (line_lost, line_failed) = self
            .line
            .as_ref()
            .map_or((false, false), |s| take(&s.flags));
        if line_lost {
            // Unlike the microphone, no fallback: never another input for a stream's sound
            // (capture card spec §5.1). The share goes on without sound.
            self.line_lost();
        } else if line_failed {
            self.emit(EngineEvent::Error(
                "the line input stream reported an error".to_owned(),
            ));
        }

        let (stream_lost, stream_failed) = self
            .stream_output
            .as_ref()
            .map_or((false, false), |s| take(&s.flags));
        if stream_lost {
            // Back to the output device until the devices change (#933, #1000): the sounds
            // are not lost with their loudspeaker.
            if let Some(output) = self.stream_output.take() {
                self.emit(EngineEvent::StreamOutput {
                    change: StreamOutputChange::Lost,
                    name: output.name,
                });
            }
            self.stream_blocked = true;
            self.route_sounds(false);
            // Someone to play them: worth trying the output device again.
            self.unblock_output();
        } else if stream_failed {
            self.emit(EngineEvent::Error(
                "the sounds' playback stream reported an error".to_owned(),
            ));
        }
    }

    /// Close the second loudspeaker, if open, and say so. The sounds stay in the stream
    /// mixer; [`reconcile_stream_output`](Self::reconcile_stream_output) reopens it or
    /// moves them to the output device.
    fn close_stream_output(&mut self) {
        if let Some(output) = self.stream_output.take() {
            self.emit(EngineEvent::StreamOutput {
                change: StreamOutputChange::Closed,
                name: output.name,
            });
        }
    }

    /// Open or close the second loudspeaker, and put the sounds where they play: on it
    /// while it is open, with the voices otherwise (#933, #1000). Like the output device it
    /// opens for anything to play (a chime is enough, in a call or not) and closes
    /// [`OUTPUT_LINGER`] after the last sound.
    fn reconcile_stream_output(&mut self) {
        let device = match (&self.stream_route, self.stream_blocked) {
            (StreamOutput::Device(device), false) => device.clone(),
            _ => {
                self.close_stream_output();
                self.route_sounds(false);
                return;
            }
        };
        let wanted = self.stream_mixer.has_sources()
            || self.mixer.sources().any(is_sound)
            || self.media_playing();
        if wanted {
            self.stream_idle_since = None;
        } else {
            let since = *self.stream_idle_since.get_or_insert_with(Instant::now);
            if self.stream_output.is_none() || since.elapsed() >= OUTPUT_LINGER {
                self.close_stream_output();
                // Nothing in it: the next sound starts with the voices and moves over as
                // the loudspeaker opens, in the same tick.
                self.route_sounds(false);
            }
            return;
        }
        if self.stream_output.is_none() {
            match self.open_output(device.as_deref()) {
                Ok(output) => {
                    self.emit(EngineEvent::StreamOutput {
                        change: StreamOutputChange::Opened,
                        name: output.name.clone(),
                    });
                    self.stream_output = Some(output);
                }
                Err(error) => {
                    self.stream_blocked = true;
                    self.emit(EngineEvent::StreamOutput {
                        change: StreamOutputChange::OpenFailed,
                        name: device.unwrap_or_else(|| "default".to_owned()),
                    });
                    self.emit(EngineEvent::Error(error.to_string()));
                    self.route_sounds(false);
                    self.unblock_output();
                    return;
                }
            }
        }
        self.route_sounds(true);
    }

    /// Open or close the microphone to match what is wanted.
    fn reconcile_input(&mut self) {
        let wanted = self.frames.is_some() || self.mic_test || self.recording.is_some();
        if !wanted {
            self.input = None;
            return;
        }
        if self
            .input
            .as_ref()
            .is_some_and(|input| input.stereo != self.input_stereo())
        {
            // The layout in front of the chains changed hands (the tap alone, then the
            // capture, or the other way round): reopen with the one now wanted.
            self.input = None;
        }
        if self.input.is_some() || self.input_blocked {
            return;
        }
        let opening = Instant::now();
        match self.open_input() {
            Ok(input) => {
                let format = input.capture_format;
                self.emit(EngineEvent::DeviceOpened {
                    input: true,
                    name: input.name.clone(),
                    sample_rate: format.sample_rate,
                    channels: format.channels,
                    took: opening.elapsed(),
                });
                self.input = Some(input);
            }
            Err(HostError::DeviceNotAvailable(_)) if self.input_device.is_some() => {
                // The chosen microphone is gone: same fallback as losing it mid-stream.
                self.input_device = None;
                self.emit(EngineEvent::DeviceLost { input: true });
                self.report_devices();
                self.reconcile_input();
            }
            Err(error) => {
                self.input_blocked = true;
                self.end_recording();
                self.emit(EngineEvent::Error(error.to_string()));
            }
        }
    }

    /// The channel layout the microphone is opened with: the capture's (and the test's),
    /// or the tap's when it is the only consumer.
    fn input_stereo(&self) -> bool {
        match &self.recording {
            Some((chain, _)) if self.frames.is_none() && !self.mic_test => chain.config().stereo,
            _ => self.chain.config().stereo,
        }
    }

    /// The engine gave up on the microphone: the voice message tap ends (its receiver is
    /// disconnected), so the recording stops with what it has. The capture keeps its
    /// receiver and resumes when a device comes back.
    fn end_recording(&mut self) {
        self.recording = None;
    }

    /// Open or close the loudspeaker to match what is wanted.
    fn reconcile_output(&mut self) {
        // Media not on the second loudspeaker want this one.
        let media = !self.media_on_second() && self.media_playing();
        let wanted = self.mixer.has_sources() || self.mic_test || media;
        if wanted {
            self.output_idle_since = None;
        } else {
            let since = *self.output_idle_since.get_or_insert_with(Instant::now);
            if self.output.is_none() || since.elapsed() >= OUTPUT_LINGER {
                self.output = None;
            }
            return;
        }
        if self.output.is_some() || self.output_blocked {
            return;
        }
        let opening = Instant::now();
        let device = self.output_device.clone();
        match self.open_output(device.as_deref()) {
            Ok(output) => {
                self.emit(EngineEvent::DeviceOpened {
                    input: false,
                    name: output.name.clone(),
                    sample_rate: output.format.sample_rate,
                    channels: output.format.channels,
                    took: opening.elapsed(),
                });
                self.output = Some(output);
            }
            Err(HostError::DeviceNotAvailable(_)) if self.output_device.is_some() => {
                self.output_device = None;
                self.emit(EngineEvent::DeviceLost { input: false });
                self.report_devices();
                self.reconcile_output();
            }
            Err(error) => {
                self.output_blocked = true;
                self.emit(EngineEvent::Error(error.to_string()));
            }
        }
    }

    /// The system default's id, when the stream about to be opened follows the default.
    fn following_default(&self, direction: Direction, chosen: &Option<String>) -> Option<String> {
        if chosen.is_some() {
            return None;
        }
        let devices = self.host.devices(direction).ok()?;
        default_id(&devices).map(str::to_owned)
    }

    fn open_input(&mut self) -> Result<InputSide, HostError> {
        let opened_default = self.following_default(Direction::Input, &self.input_device);
        let (stream, consumer, flags) = self.open_capture_stream(self.input_device.as_deref())?;
        let stereo = self.input_stereo();
        let capture = Capture::new(stream.format(), stereo)
            .map_err(|error| HostError::Unsupported(error.to_string()))?;
        Ok(InputSide {
            stereo,
            name: stream.device_name(),
            capture_format: stream.format(),
            _stream: stream,
            flags,
            opened_default,
            consumer,
            capture,
            flowed: false,
        })
    }

    /// Open a capture stream on `device` (the default for `None`) whose callback fills a
    /// ring: the microphone's or the line input's.
    #[allow(clippy::type_complexity)]
    fn open_capture_stream(
        &self,
        device: Option<&str>,
    ) -> Result<(Box<dyn AudioStream>, HeapCons<i16>, Arc<StreamFlags>), HostError> {
        let flags = Arc::new(StreamFlags::default());
        let (handover, ring) = mpsc::channel();
        let callback: InputCallbackFactory = Box::new(move |format| {
            let channels = usize::from(format.channels.max(1));
            let (mut producer, consumer) = HeapRb::<i16>::new(ring_capacity(format)).split();
            let _ = handover.send(consumer);
            Box::new(move |samples: &[i16]| {
                // Whole sample frames only, so a full ring never shifts the channels.
                let room = producer.vacant_len() / channels * channels;
                producer.push_slice(&samples[..samples.len().min(room)]);
            })
        });
        let stream = self
            .host
            .open_input(device, callback, flags.error_callback())?;
        let consumer = ring.try_recv().map_err(|_| {
            HostError::Backend("the host opened a stream without asking for its callback".into())
        })?;
        Ok((stream, consumer, flags))
    }

    /// Open the loudspeaker `device` (the system default for `None`): the output device's,
    /// or the sounds' second one.
    fn open_output(&mut self, device: Option<&str>) -> Result<OutputSide, HostError> {
        let opened_default = self.following_default(Direction::Output, &device.map(str::to_owned));
        let flags = Arc::new(StreamFlags::default());
        let callback_flags = Arc::clone(&flags);
        let (handover, ring) = mpsc::channel();
        let callback: OutputCallbackFactory = Box::new(move |format| {
            let (producer, mut consumer) = HeapRb::<i16>::new(ring_capacity(format)).split();
            let _ = handover.send(producer);
            Box::new(move |out: &mut [i16]| {
                callback_flags
                    .max_request
                    .fetch_max(out.len(), Ordering::Relaxed);
                let filled = consumer.pop_slice(out);
                // Nothing ready is silence, not stale audio.
                out[filled..].fill(0);
            })
        });
        let stream = self
            .host
            .open_output(device, callback, flags.error_callback())?;
        let producer = ring.try_recv().map_err(|_| {
            HostError::Backend("the host opened a stream without asking for its callback".into())
        })?;
        let format = stream.format();
        let resampler = Resampler::new(SAMPLE_RATE, format.sample_rate, 2)
            .map_err(|error| HostError::Unsupported(error.to_string()))?;
        Ok(OutputSide {
            name: stream.device_name(),
            stream,
            flags,
            opened_default,
            producer,
            format,
            resampler,
            resampled: Vec::new(),
            device: Vec::new(),
        })
    }

    /// Turn what the microphone delivered into frames: through the chain, then to the
    /// receiver, or during the microphone test to the mixer instead. The test keeps the
    /// microphone from the call (#1353): the receiver gets nothing while it runs, as from a
    /// muted microphone, and the level meter goes on.
    fn pump_capture(&mut self) {
        let Some(mut input) = self.input.take() else {
            return;
        };
        loop {
            let read = input.consumer.pop_slice(&mut self.raw);
            if read == 0 {
                break;
            }
            input.flowed = true;
            input.capture.feed(&self.raw[..read]);
        }
        while let Some(mut frame) = input.capture.next_frame() {
            // The voice message tap takes the frame as the capture receives it, before the
            // capture's chain, in its own layout; a dropped receiver ends only the tap.
            if let Some((chain, frames)) = &mut self.recording {
                let mut copy = with_layout(&frame, chain.config().stereo);
                chain.process(&mut copy);
                if frames.send(copy).is_err() {
                    self.recording = None;
                }
            }
            // Only the tap uses the microphone (no call, no test): the call's chain (its
            // denoiser, its level) is not run for nothing (review finding 7).
            if self.frames.is_none() && !self.mic_test {
                continue;
            }
            let output = self.chain.process(&mut frame);
            if let Some(status) = self.chain.take_denoise_status() {
                self.emit(EngineEvent::Denoise(status));
            }
            self.note_local_level(output);
            if self.mic_test {
                self.mixer.push(SourceId::MicTest, frame);
            } else if let Some(frames) = &self.frames
                && frames.send(frame).is_err()
            {
                // The receiver was dropped: the same as `stop_capture`.
                self.frames = None;
            }
        }
        self.input = Some(input);
    }

    /// Hand out what the line input delivered: cut into 48 kHz stereo frames, through the
    /// fixed delay, to the receiver and, when monitored, to the mixer. Never the chain.
    fn pump_line(&mut self) {
        let Some(mut line) = self.line.take() else {
            return;
        };
        loop {
            let read = line.consumer.pop_slice(&mut self.raw);
            if read == 0 {
                break;
            }
            line.capture.feed(&self.raw[..read]);
        }
        while let Some(frame) = line.capture.next_frame() {
            let Some(frame) = line.delay.push(frame) else {
                continue;
            };
            if line.monitor {
                self.push_line_monitor(frame.clone());
            }
            if line.frames.send(frame).is_err() {
                // The receiver was dropped: the same as `close_line_input`.
                self.close_line();
                return;
            }
        }
        self.line = Some(line);
    }

    /// Play a frame of the line input locally, in the mixer the sounds are in.
    fn push_line_monitor(&mut self, frame: Frame) {
        let source = SourceId::LineMonitor;
        if self.sound_on_second(&source) {
            self.stream_mixer.push(source, frame);
        } else {
            if !self.mixer.contains(&source) {
                // Something new to play: worth trying the loudspeaker again.
                self.unblock_output();
            }
            self.mixer.push(source, frame);
        }
    }

    fn note_local_level(&mut self, output: ChainOutput) {
        self.local_peak = self.local_peak.max(output.rms);
        self.local_gate_open |= output.gate_open;
        self.local_gate = output.gate.map(|gate| GateLevel {
            level_rms: self.local_gate.map_or(gate.level_rms, |window| {
                window.level_rms.max(gate.level_rms)
            }),
            threshold_rms: gate.threshold_rms,
        });
        self.local_frames += 1;
        if self.local_frames >= LEVEL_WINDOW_FRAMES {
            self.emit(EngineEvent::LocalLevel {
                rms: self.local_peak,
                gate_open: self.local_gate_open,
                gate: self.local_gate,
            });
            self.local_frames = 0;
            self.local_peak = 0.0;
            self.local_gate_open = false;
            self.local_gate = None;
        }
    }

    /// Keep the playback ring filled: mix, convert to the device's format, queue.
    fn pump_playback(&mut self) {
        let Some(mut output) = self.output.take() else {
            return;
        };
        let channels = usize::from(output.format.channels.max(1));
        let rate = output.format.sample_rate as usize;
        let period = output.flags.max_request.load(Ordering::Relaxed) / channels;
        let target = (rate * MIN_PLAYOUT_MS / 1000).max(period * PLAYOUT_PERIODS);

        // The device takes a whole period at once while sources deliver 10 ms at a time: a
        // source must have a period (and a frame to spare) queued before it starts.
        let period_ms = (period * 1000).div_ceil(rate.max(1)) as u32;
        self.mixer
            .set_prefill_ms(period_ms.next_multiple_of(FRAME_MS) + FRAME_MS);

        // Bounded: a resampler that produced nothing must not spin here.
        for _ in 0..RING_MS / FRAME_MS as usize {
            if output.producer.occupied_len() / channels >= target {
                break;
            }
            self.feed_clips();
            self.feed_media(false);
            self.mixer.mix(&mut self.mixed);
            if self.mixer.remove_idle(REMOTE_IDLE_MIXES, is_participant) {
                self.remote_removed();
            }
            self.finish_played_clips(false);
            self.credit_media(false);
            self.mixed_frames += 1;
            if self.mixed_frames >= LEVEL_WINDOW_FRAMES {
                self.mixed_frames = 0;
                self.report_remote_levels();
            }

            output.resampled.clear();
            output
                .resampler
                .process(&self.mixed.samples, &mut output.resampled);
            output.device.clear();
            stereo_to_device(&output.resampled, channels, &mut output.device);
            if output.producer.vacant_len() >= output.device.len() {
                output.producer.push_slice(&output.device);
            }
        }
        if !self.sounds_on_second {
            self.latency_us
                .store(micros(playout_latency(&output)), Ordering::Relaxed);
        }
        self.output = Some(output);
    }

    /// Keep the second loudspeaker's ring filled with the sounds (#933, #1000): the same as
    /// [`pump_playback`](Self::pump_playback) for the stream mixer, which holds no voices
    /// and reports no levels.
    fn pump_stream_playback(&mut self) {
        let Some(mut output) = self.stream_output.take() else {
            return;
        };
        let channels = usize::from(output.format.channels.max(1));
        let rate = output.format.sample_rate as usize;
        let period = output.flags.max_request.load(Ordering::Relaxed) / channels;
        let target = (rate * MIN_PLAYOUT_MS / 1000).max(period * PLAYOUT_PERIODS);
        let period_ms = (period * 1000).div_ceil(rate.max(1)) as u32;
        self.stream_mixer
            .set_prefill_ms(period_ms.next_multiple_of(FRAME_MS) + FRAME_MS);

        for _ in 0..RING_MS / FRAME_MS as usize {
            if output.producer.occupied_len() / channels >= target {
                break;
            }
            self.feed_clips();
            self.feed_media(true);
            self.stream_mixer.mix(&mut self.stream_mixed);
            self.stream_mixer
                .remove_idle(REMOTE_IDLE_MIXES, is_participant);
            self.finish_played_clips(true);
            self.credit_media(true);
            output.resampled.clear();
            output
                .resampler
                .process(&self.stream_mixed.samples, &mut output.resampled);
            output.device.clear();
            stereo_to_device(&output.resampled, channels, &mut output.device);
            if output.producer.vacant_len() >= output.device.len() {
                output.producer.push_slice(&output.device);
            }
        }
        if self.sounds_on_second {
            self.latency_us
                .store(micros(playout_latency(&output)), Ordering::Relaxed);
        }
        self.stream_output = Some(output);
    }

    /// Report the remote participants' levels; an empty list only once after a non-empty one.
    fn report_remote_levels(&mut self) {
        let levels: Vec<(String, f32)> = self
            .mixer
            .take_levels()
            .into_iter()
            .filter_map(|(source, rms)| match source {
                SourceId::Remote(identity) => Some((identity, rms)),
                SourceId::Stream(_)
                | SourceId::Clip(_)
                | SourceId::Chime(_)
                | SourceId::MicTest
                | SourceId::Media(_)
                | SourceId::LineMonitor
                | SourceId::Speech => None,
            })
            .collect();
        if levels.is_empty() && !self.remote_reported {
            return;
        }
        self.remote_reported = !levels.is_empty();
        self.emit(EngineEvent::RemoteLevels(levels));
    }
}

/// Whether a source is a participant's track (microphone or screen-share sound): it leaves
/// the mix with them, or after [`REMOTE_IDLE_MIXES`] without audio.
fn is_participant(source: &SourceId) -> bool {
    matches!(source, SourceId::Remote(_) | SourceId::Stream(_))
}

/// How long audio queued on `output` now takes to be heard: its ring plus the device.
fn playout_latency(output: &OutputSide) -> Duration {
    let channels = usize::from(output.format.channels.max(1));
    let rate = output.format.sample_rate as usize;
    let ring = Duration::from_micros(
        (output.producer.occupied_len() / channels) as u64 * 1_000_000 / rate.max(1) as u64,
    );
    ring + output.stream.latency().unwrap_or(DEFAULT_DEVICE_LATENCY)
}

/// `frame` with one channel, or two when `stereo`: stereo is averaged to mono, mono is
/// copied to both channels; a frame already in that layout is cloned.
fn with_layout(frame: &Frame, stereo: bool) -> Frame {
    match (frame.channels, stereo) {
        (2, false) => Frame::mono(
            frame
                .samples
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[l, r]| ((i32::from(l) + i32::from(r)) / 2) as i16)
                .collect(),
        ),
        (1, true) => Frame::stereo(frame.samples.iter().flat_map(|&s| [s, s]).collect()),
        _ => frame.clone(),
    }
}

/// Lay interleaved stereo out for a device with `channels` channels: mono devices get the
/// average, wider ones get left and right on their first two channels and silence elsewhere.
fn stereo_to_device(stereo: &[i16], channels: usize, out: &mut Vec<i16>) {
    let (pairs, _) = stereo.as_chunks::<2>();
    match channels {
        0 => {}
        1 => out.extend(
            pairs
                .iter()
                .map(|&[left, right]| ((i32::from(left) + i32::from(right)) / 2) as i16),
        ),
        2 => out.extend_from_slice(stereo),
        wide => {
            for pair in pairs {
                out.extend_from_slice(pair);
                out.extend(std::iter::repeat_n(0, wide - 2));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #1000: every kind of source has its side. The voices (the participants' microphones
    /// and the microphone test's own) stay on the output device; everything else the app
    /// plays is a sound: watched streams, soundboard and other clips, every chime, media.
    #[test]
    fn every_source_has_its_output() {
        let cases = [
            (SourceId::Remote("ada".into()), OutputRoute::Voice),
            (SourceId::MicTest, OutputRoute::Voice),
            (SourceId::Stream("ada".into()), OutputRoute::Sound),
            (SourceId::Clip(7), OutputRoute::Sound),
            (SourceId::Chime(3), OutputRoute::Sound),
            (SourceId::Media(1), OutputRoute::Sound),
            (SourceId::LineMonitor, OutputRoute::Sound),
        ];
        for (source, route) in cases {
            assert_eq!(output_route(&source), route, "{source:?}");
            assert_eq!(is_sound(&source), route == OutputRoute::Sound, "{source:?}");
        }
        // Only the participants' tracks leave the mix when idle; clips and media do not.
        assert!(is_participant(&SourceId::Remote("ada".into())));
        assert!(is_participant(&SourceId::Stream("ada".into())));
        for source in [
            SourceId::Clip(1),
            SourceId::Chime(1),
            SourceId::Media(1),
            SourceId::MicTest,
            SourceId::LineMonitor,
        ] {
            assert!(!is_participant(&source), "{source:?}");
        }
    }
}

//! Read aloud's speech runtime (read aloud spec §7, §9.3, plan Task 13): carries out the
//! core's [`SpeechCommand`]s and answers with [`SpeechEvent`]s.
//!
//! - **Threads.** `fluxer-tts` synthesises, one chunk at a time; `fluxer-tts-pump` pushes the
//!   audio into the audio engine's speech source (`AudioEngine::open_speech`, on the sounds
//!   route) through a rendezvous channel, so synthesis is never more than one chunk ahead of
//!   what plays (spec §7.3) and playback is gapless; `fluxer-tts-fetch` downloads and loads the
//!   natural voice, so the system voice keeps speaking meanwhile. A `WaitForNatural` is a
//!   timer thread.
//! - **Stop.** A generation counter and an abort flag are set at once, on the caller's
//!   thread: the chunk in synthesis is dropped, the pump flushes, nothing of the old item is
//!   pushed again.
//! - **Pre-render** (Charles, 2026-12-04): the next item's first chunk is synthesised while
//!   one plays and used by that item's `Speak`.
//! - **Privacy** (spec §9.3): logs carry ids, counts, lengths and timings, never text.
//! - `FLUXER_TTS_FORBID=1` (set by `cargo xtask ci` on every test): nothing is fetched,
//!   loaded or synthesised; every request fails.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use flaxative_audio::{AudioEngine, MediaAudio, Resampler};
use flaxative_core::CoreEvent;
use flaxative_core::read_aloud::machine::{
    NaturalFailure, SpeechCommand, SpeechEngine, SpeechEvent,
};
use flaxative_core::read_aloud::voices::{Accent, NarratorVoice};
use flaxative_platform::update::{CancelToken, Downloader, HostPolicy, UpdateHttp};
use flaxative_speech::assets::{AssetSpec, Catalogue, hex_string};
use fluxer_proto::update::{Asset, AssetKind};

/// Set to `1`: nothing is fetched, loaded or synthesised (tests, CI).
pub const FORBID_ENV: &str = "FLUXER_TTS_FORBID";
/// The least free space for the natural voice's download (spec §7.4, Decision 7).
pub(crate) const MIN_FREE_BYTES: u64 = 200 * 1024 * 1024;
/// Download progress reaches the core at most this often.
pub(crate) const PROGRESS_EVERY: Duration = Duration::from_millis(250);
/// The mixer's rate.
const OUT_RATE: u32 = 48_000;
/// What one push hands the speech source (stereo samples): 100 ms.
const PUSH_SAMPLES: usize = 48 * 100 * 2;

/// Where the events go.
pub(crate) type Sink = Arc<dyn Fn(CoreEvent) + Send + Sync>;

/// Mono 16-bit speech.
#[derive(Clone, PartialEq, Eq)]
pub struct Pcm {
    pub rate: u32,
    pub samples: Vec<i16>,
}

impl std::fmt::Debug for Pcm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pcm({} Hz, {} samples)", self.rate, self.samples.len())
    }
}

/// Why a chunk was not synthesised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SynthError {
    Failed,
    Aborted,
}

/// What speaks. The real one is [`RealBackend`]; tests use fakes. Called from the runtime's
/// threads (`prepare` from the fetch thread, the rest from `fluxer-tts`).
pub trait Backend: Send + Sync {
    /// Fetches (if needed) and loads the natural voice with `voice`'s table.
    fn prepare(
        &self,
        voice: NarratorVoice,
        progress: &(dyn Fn(u64, u64) + Sync),
        cancel: &CancelToken,
    ) -> Result<(), NaturalFailure>;
    /// Drops the natural voice's session.
    fn unload(&self);
    /// One chunk in the natural voice.
    fn natural(
        &self,
        chunk: &str,
        voice: NarratorVoice,
        rate: f64,
        abort: &AtomicBool,
    ) -> Result<Pcm, SynthError>;
    /// One chunk in the system voice of `locale`.
    fn system(
        &self,
        chunk: &str,
        locale: &str,
        rate: f64,
        abort: &AtomicBool,
    ) -> Result<Pcm, SynthError>;
}

/// Refuses everything (`FLUXER_TTS_FORBID=1`).
pub(crate) struct ForbiddenBackend;

impl Backend for ForbiddenBackend {
    fn prepare(
        &self,
        _voice: NarratorVoice,
        _progress: &(dyn Fn(u64, u64) + Sync),
        _cancel: &CancelToken,
    ) -> Result<(), NaturalFailure> {
        Err(NaturalFailure::Runtime)
    }
    fn unload(&self) {}
    fn natural(
        &self,
        _: &str,
        _: NarratorVoice,
        _: f64,
        _: &AtomicBool,
    ) -> Result<Pcm, SynthError> {
        Err(SynthError::Failed)
    }
    fn system(&self, _: &str, _: &str, _: f64, _: &AtomicBool) -> Result<Pcm, SynthError> {
        Err(SynthError::Failed)
    }
}

/// Audio for the pump: 48 kHz stereo samples of one chunk of item `id`.
struct Piece {
    id: u64,
    generation: u64,
    samples: Vec<i16>,
    last: bool,
    first: bool,
}

enum Job {
    Command(SpeechCommand, f32),
    Shutdown,
}

/// The shared parts of the runtime's threads.
struct Shared {
    backend: Arc<dyn Backend>,
    sink: Sink,
    engine: Arc<AudioEngine>,
    speech: Mutex<Option<MediaAudio>>,
    /// Bumped by every stop: work of an older generation is dropped.
    generation: AtomicU64,
    /// Set by a stop; the synthesis in progress returns at its next block.
    abort: Arc<AtomicBool>,
    /// The item the runtime speaks (0: none).
    current: AtomicU64,
    /// Cancels the natural voice's download (switched off).
    cancel: Mutex<CancelToken>,
    /// Bumped by every prepare and unload: only the latest prepare reports.
    prepares: AtomicU64,
}

impl Shared {
    fn emit(&self, event: SpeechEvent) {
        (self.sink)(CoreEvent::Speech(event));
    }

    /// Item `id` is over (finished or failed): it no longer speaks.
    fn end(&self, id: u64, event: SpeechEvent) {
        let _ = self
            .current
            .compare_exchange(id, 0, Ordering::SeqCst, Ordering::SeqCst);
        self.emit(event);
    }

    /// The source closed under item `id` (a device change, an engine restart): the rest of it
    /// is dropped (a new generation, so synthesis stops) and it is reported failed. The next
    /// item opens a new source.
    fn source_lost(&self, id: u64) {
        tracing::warn!(id, "speech source closed");
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.abort.store(true, Ordering::SeqCst);
        self.end(
            id,
            SpeechEvent::Failed {
                id,
                first_chunk: false,
            },
        );
    }

    /// The speech source, opened again when the engine closed or replaced it.
    fn source(&self) -> MediaAudio {
        let mut speech = self.speech.lock().unwrap_or_else(PoisonError::into_inner);
        match speech.as_ref() {
            Some(source) if !source.is_closed() => source.clone(),
            _ => {
                let source = self.engine.open_speech();
                *speech = Some(source.clone());
                source
            }
        }
    }
}

/// The speech runtime: the threads and their channel.
pub(crate) struct SpeechRt {
    shared: Arc<Shared>,
    jobs: Sender<Job>,
    threads: Vec<thread::JoinHandle<()>>,
}

impl SpeechRt {
    /// The runtime with the real backend, or the forbidden one under [`FORBID_ENV`].
    pub(crate) fn new(engine: &Arc<AudioEngine>, data_dir: &Path, sink: Sink) -> Self {
        let backend: Arc<dyn Backend> = if forbidden() {
            Arc::new(ForbiddenBackend)
        } else {
            Arc::new(RealBackend::new(
                data_dir.join("natural-voice"),
                Catalogue::kokoro(),
                flaxative_platform::update::NATURAL_VOICE_HOSTS,
                flaxative_platform::disk::free_bytes,
            ))
        };
        Self::with_backend(engine, backend, sink)
    }

    /// The runtime on `backend` (tests).
    pub(crate) fn with_backend(
        engine: &Arc<AudioEngine>,
        backend: Arc<dyn Backend>,
        sink: Sink,
    ) -> Self {
        let shared = Arc::new(Shared {
            backend,
            sink,
            engine: Arc::clone(engine),
            speech: Mutex::new(None),
            generation: AtomicU64::new(0),
            abort: Arc::new(AtomicBool::new(false)),
            current: AtomicU64::new(0),
            cancel: Mutex::new(CancelToken::new()),
            prepares: AtomicU64::new(0),
        });
        let (jobs, job_rx) = mpsc::channel();
        // Rendezvous: synthesis waits until the pump takes the chunk before it.
        let (pieces, piece_rx) = mpsc::sync_channel::<Piece>(0);
        let mut threads = Vec::new();
        let tts = Arc::clone(&shared);
        if let Ok(handle) = thread::Builder::new()
            .name("fluxer-tts".to_owned())
            .spawn(move || tts_loop(&tts, &job_rx, &pieces))
        {
            threads.push(handle);
        }
        let pump = Arc::clone(&shared);
        if let Ok(handle) = thread::Builder::new()
            .name("fluxer-tts-pump".to_owned())
            .spawn(move || pump_loop(&pump, &piece_rx))
        {
            threads.push(handle);
        }
        Self {
            shared,
            jobs,
            threads,
        }
    }

    /// Carries out `command`; `output_percent` is the output volume (0–200), the speech's
    /// gain as for the chimes.
    pub(crate) fn execute(&self, command: SpeechCommand, output_percent: u8) {
        let gain = f32::from(output_percent) / 100.0;
        match &command {
            SpeechCommand::Stop { id } => {
                if self.shared.current.load(Ordering::SeqCst) == *id {
                    self.stop_now();
                }
                return;
            }
            SpeechCommand::WaitForNatural { id, after } => {
                let (id, after, shared) = (*id, *after, Arc::clone(&self.shared));
                let _ = thread::Builder::new()
                    .name("fluxer-tts-wait".to_owned())
                    .spawn(move || {
                        thread::sleep(after);
                        shared.emit(SpeechEvent::WaitElapsed { id });
                    });
                return;
            }
            SpeechCommand::PrepareNatural { voice } => {
                self.prepare(*voice);
                return;
            }
            SpeechCommand::UnloadNatural => {
                self.shared.prepares.fetch_add(1, Ordering::SeqCst);
                self.shared
                    .cancel
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .cancel();
                self.shared.backend.unload();
                return;
            }
            SpeechCommand::Speak { id, .. } => {
                // A new item: whatever spoke before is over. Stop first: the stop clears
                // `current`, which must then name this item for its `Finished`.
                let previous = self.shared.current.load(Ordering::SeqCst);
                if previous != 0 && previous != *id {
                    self.stop_now();
                }
                self.shared.current.store(*id, Ordering::SeqCst);
                self.shared.abort.store(false, Ordering::SeqCst);
            }
            SpeechCommand::Prerender { .. } | SpeechCommand::DropPrerender { .. } => {}
        }
        let _ = self.jobs.send(Job::Command(command, gain));
    }

    /// Stops what plays now: a new generation, the abort flag, the source flushed.
    fn stop_now(&self) {
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
        self.shared.abort.store(true, Ordering::SeqCst);
        self.shared.current.store(0, Ordering::SeqCst);
        if let Some(source) = self
            .shared
            .speech
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            source.flush();
        }
        tracing::debug!("speech stopped");
    }

    /// Fetches and loads the natural voice on its own thread.
    fn prepare(&self, voice: NarratorVoice) {
        let seq = self.shared.prepares.fetch_add(1, Ordering::SeqCst) + 1;
        let cancel = CancelToken::new();
        *self
            .shared
            .cancel
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = cancel.clone();
        let shared = Arc::clone(&self.shared);
        let _ = thread::Builder::new()
            .name("fluxer-tts-fetch".to_owned())
            .spawn(move || {
                let started = Instant::now();
                let last = Mutex::new(None::<Instant>);
                let progress = |done: u64, total: u64| {
                    let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
                    let due = last.is_none_or(|at| at.elapsed() >= PROGRESS_EVERY);
                    if due || done == total {
                        *last = Some(Instant::now());
                        shared.emit(SpeechEvent::Progress { done, total });
                    }
                };
                let result = shared.backend.prepare(voice, &progress, &cancel);
                if shared.prepares.load(Ordering::SeqCst) != seq {
                    // Switched off, or another prepare started: that one reports.
                    tracing::debug!(voice = voice.id(), "an older natural voice load ended");
                    return;
                }
                match result {
                    Ok(()) => {
                        tracing::info!(
                            voice = voice.id(),
                            ms = started.elapsed().as_millis(),
                            "natural voice ready"
                        );
                        shared.emit(SpeechEvent::NaturalReady);
                    }
                    Err(why) => {
                        tracing::warn!(?why, "natural voice failed");
                        shared.emit(SpeechEvent::NaturalFailed(why));
                    }
                }
            });
    }
}

impl Drop for SpeechRt {
    fn drop(&mut self) {
        self.stop_now();
        let _ = self.jobs.send(Job::Shutdown);
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
    }
}

/// `FLUXER_TTS_FORBID=1`.
pub(crate) fn forbidden() -> bool {
    std::env::var(FORBID_ENV).is_ok_and(|value| value == "1")
}

/// Synthesises one chunk with `engine`.
fn synthesise(
    shared: &Shared,
    engine: &SpeechEngine,
    rate: f64,
    chunk: &str,
) -> Result<Pcm, SynthError> {
    let abort = &shared.abort;
    match engine {
        SpeechEngine::Natural(voice) => shared.backend.natural(chunk, *voice, rate, abort),
        SpeechEngine::System { locale } => shared.backend.system(chunk, locale, rate, abort),
    }
}

/// `pcm` at 48 kHz, each sample on both channels, at `gain`.
fn to_output(pcm: &Pcm, gain: f32) -> Vec<i16> {
    let mut mono = Vec::with_capacity(pcm.samples.len() * 3);
    match Resampler::new(pcm.rate.max(1), OUT_RATE, 1) {
        Ok(mut resampler) if pcm.rate != OUT_RATE => {
            resampler.process(&pcm.samples, &mut mono);
            resampler.flush(&mut mono);
        }
        _ => mono.extend_from_slice(&pcm.samples),
    }
    let gain = gain.clamp(0.0, 2.0);
    let mut out = Vec::with_capacity(mono.len() * 2);
    for sample in mono {
        // Clamped into i16's range before the cast.
        let scaled = (f32::from(sample) * gain).clamp(-32_768.0, 32_767.0) as i16;
        out.push(scaled);
        out.push(scaled);
    }
    out
}

/// A first chunk rendered ahead, with what it was rendered as: it is used only by a `Speak` of
/// the same item, engine, rate and first chunk (the voice or speed may change meanwhile).
struct Prerendered {
    id: u64,
    engine: SpeechEngine,
    rate: f64,
    chunk: String,
    pcm: Result<Pcm, SynthError>,
}

impl Prerendered {
    /// Renders it; `None` when a stop aborted the render (never kept: it would end the item
    /// it is for without a word).
    fn render(
        shared: &Shared,
        id: u64,
        engine: SpeechEngine,
        rate: f64,
        chunk: String,
    ) -> Option<Self> {
        let pcm = synthesise(shared, &engine, rate, &chunk);
        tracing::debug!(id, ok = pcm.is_ok(), "first chunk rendered ahead");
        (pcm != Err(SynthError::Aborted)).then_some(Self {
            id,
            engine,
            rate,
            chunk,
            pcm,
        })
    }

    fn fits(&self, id: u64, engine: &SpeechEngine, rate: f64, chunks: &[String]) -> bool {
        self.id == id
            && self.engine == *engine
            && self.rate.to_bits() == rate.to_bits()
            && chunks.first() == Some(&self.chunk)
    }
}

/// The `fluxer-tts` thread.
fn tts_loop(shared: &Shared, jobs: &Receiver<Job>, pieces: &SyncSender<Piece>) {
    let mut deferred: VecDeque<Job> = VecDeque::new();
    let mut prerendered: Option<Prerendered> = None;
    loop {
        let job = match deferred.pop_front() {
            Some(job) => job,
            None => match jobs.recv() {
                Ok(job) => job,
                Err(_) => return,
            },
        };
        match job {
            Job::Shutdown => return,
            Job::Command(
                SpeechCommand::Prerender {
                    id,
                    engine,
                    rate,
                    chunk,
                },
                _,
            ) => {
                prerendered = Prerendered::render(shared, id, engine, rate, chunk);
            }
            Job::Command(SpeechCommand::DropPrerender { id }, _) => {
                if prerendered.as_ref().is_some_and(|held| held.id == id) {
                    prerendered = None;
                }
            }
            Job::Command(
                SpeechCommand::Speak {
                    id,
                    engine,
                    rate,
                    chunks,
                },
                gain,
            ) => {
                // Another item's render stays for that item (a fallback `Speak` of this one).
                let first = if prerendered
                    .as_ref()
                    .is_some_and(|held| held.fits(id, &engine, rate, &chunks))
                {
                    prerendered.take().map(|held| held.pcm)
                } else {
                    if prerendered.as_ref().is_some_and(|held| held.id == id) {
                        // Rendered for another voice or speed: not this speech.
                        prerendered = None;
                    }
                    None
                };
                speak(
                    shared,
                    jobs,
                    pieces,
                    &mut deferred,
                    &mut prerendered,
                    Speech {
                        id,
                        engine,
                        rate,
                        chunks,
                        gain,
                        first,
                    },
                );
            }
            Job::Command(_, _) => {}
        }
    }
}

struct Speech {
    id: u64,
    engine: SpeechEngine,
    rate: f64,
    chunks: Vec<String>,
    gain: f32,
    first: Option<Result<Pcm, SynthError>>,
}

/// One item: each chunk synthesised and handed to the pump, which takes it only once the one
/// before is pushed (one chunk ahead). Commands that arrive meanwhile are handled (a
/// pre-render) or kept for later.
fn speak(
    shared: &Shared,
    jobs: &Receiver<Job>,
    pieces: &SyncSender<Piece>,
    deferred: &mut VecDeque<Job>,
    prerendered: &mut Option<Prerendered>,
    speech: Speech,
) {
    let Speech {
        id,
        engine,
        rate,
        chunks,
        gain,
        mut first,
    } = speech;
    let generation = shared.generation.load(Ordering::SeqCst);
    let count = chunks.len();
    tracing::debug!(id, chunks = count, engine = ?engine, "speak");
    if count == 0 {
        shared.end(id, SpeechEvent::Finished { id });
        return;
    }
    for (index, chunk) in chunks.iter().enumerate() {
        if shared.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        let started = Instant::now();
        let pcm = match first.take() {
            Some(pcm) if index == 0 && pcm != Err(SynthError::Aborted) => pcm,
            _ => synthesise(shared, &engine, rate, chunk),
        };
        if shared.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        let pcm = match pcm {
            Ok(pcm) => pcm,
            Err(SynthError::Aborted) => return,
            Err(SynthError::Failed) => {
                tracing::warn!(id, chunk = index, "speech chunk failed");
                shared.end(
                    id,
                    SpeechEvent::Failed {
                        id,
                        first_chunk: index == 0,
                    },
                );
                return;
            }
        };
        tracing::debug!(
            id,
            chunk = index,
            chars = chunk.chars().count(),
            ms = started.elapsed().as_millis(),
            "chunk synthesised"
        );
        let mut piece = Piece {
            id,
            generation,
            samples: to_output(&pcm, gain),
            last: index + 1 == count,
            first: index == 0,
        };
        // Wait for the pump, handling what arrives meanwhile.
        loop {
            match pieces.try_send(piece) {
                Ok(()) => break,
                Err(mpsc::TrySendError::Disconnected(_)) => return,
                Err(mpsc::TrySendError::Full(back)) => piece = back,
            }
            if shared.generation.load(Ordering::SeqCst) != generation {
                return;
            }
            match jobs.try_recv() {
                Ok(Job::Command(
                    SpeechCommand::Prerender {
                        id: next,
                        engine,
                        rate,
                        chunk,
                    },
                    _,
                )) => {
                    *prerendered = Prerendered::render(shared, next, engine, rate, chunk);
                }
                Ok(Job::Command(SpeechCommand::DropPrerender { id: next }, _)) => {
                    if prerendered.as_ref().is_some_and(|held| held.id == next) {
                        *prerendered = None;
                    }
                }
                Ok(job) => deferred.push_back(job),
                Err(TryRecvError::Empty) => thread::sleep(Duration::from_millis(5)),
                Err(TryRecvError::Disconnected) => return,
            }
        }
    }
}

/// The `fluxer-tts-pump` thread: pushes each chunk into the speech source and reports an item
/// finished once the mixer played all of it.
fn pump_loop(shared: &Shared, pieces: &Receiver<Piece>) {
    // What the source holds of the current item: (id, generation, samples pushed).
    let mut pushed: Option<(u64, u64, u64)> = None;
    while let Ok(piece) = pieces.recv() {
        if shared.generation.load(Ordering::SeqCst) != piece.generation {
            continue;
        }
        let source = shared.source();
        if piece.first {
            source.flush();
            pushed = Some((piece.id, piece.generation, 0));
        }
        let mut stale = false;
        for slice in piece.samples.chunks(PUSH_SAMPLES) {
            loop {
                if shared.generation.load(Ordering::SeqCst) != piece.generation {
                    stale = true;
                    break;
                }
                if source.is_closed() {
                    // The engine went away mid-utterance (Review Focus 2).
                    shared.source_lost(piece.id);
                    stale = true;
                    break;
                }
                if source.push(slice) {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            if stale {
                break;
            }
            if let Some((_, _, count)) = pushed.as_mut() {
                *count += slice.len() as u64;
            }
        }
        if stale || !piece.last {
            continue;
        }
        // The last chunk: wait until the mixer played it all.
        let total = pushed.map_or(0, |(_, _, count)| count);
        let total = duration_of(total);
        loop {
            if shared.generation.load(Ordering::SeqCst) != piece.generation {
                break;
            }
            if source.is_closed() {
                // Closed while its end played: the item is over, not finished.
                shared.source_lost(piece.id);
                break;
            }
            if source.played() >= total {
                if shared
                    .current
                    .compare_exchange(piece.id, 0, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
                {
                    shared.emit(SpeechEvent::Finished { id: piece.id });
                }
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// How long `samples` interleaved stereo 48 kHz samples play.
fn duration_of(samples: u64) -> Duration {
    Duration::from_nanos(samples / 2 * 1_000_000_000 / u64::from(OUT_RATE))
}

// --- The real backend ---------------------------------------------------------------------

/// Free space on a volume (`flaxative_platform::disk::free_bytes`, injected for tests).
pub(crate) type FreeBytes = fn(&Path) -> std::io::Result<u64>;

#[derive(Default)]
struct Natural {
    session: Option<flaxative_speech::kokoro::session::Session>,
    voices: Vec<(NarratorVoice, flaxative_speech::kokoro::session::VoiceTable)>,
}

/// eSpeak NG, the Kokoro session and its files, WinRT on Windows.
pub(crate) struct RealBackend {
    dir: PathBuf,
    catalogue: Catalogue,
    policy: HostPolicy,
    free_bytes: FreeBytes,
    natural: Arc<Mutex<Natural>>,
    /// Bumped by every unload: a load that started before it installs nothing.
    generation: Arc<AtomicU64>,
    /// Held while a file is fetched: two fetches never race on one `.part`.
    fetching: Mutex<()>,
}

impl RealBackend {
    pub(crate) fn new(
        dir: PathBuf,
        catalogue: Catalogue,
        policy: HostPolicy,
        free_bytes: FreeBytes,
    ) -> Self {
        Self {
            dir,
            catalogue,
            policy,
            free_bytes,
            natural: Arc::new(Mutex::new(Natural::default())),
            generation: Arc::new(AtomicU64::new(0)),
            fetching: Mutex::new(()),
        }
    }

    /// `voice`'s table, fetched (when missing) and read.
    fn load_table(
        &self,
        voice: NarratorVoice,
        progress: &(dyn Fn(u64, u64) + Sync),
        cancel: &CancelToken,
    ) -> Result<flaxative_speech::kokoro::session::VoiceTable, NaturalFailure> {
        let spec = *self
            .catalogue
            .voice(voice.id())
            .ok_or(NaturalFailure::Download)?;
        let path = self.ensure(&spec, false, progress, cancel)?;
        flaxative_speech::kokoro::session::VoiceTable::load(&path)
            .map_err(|_| NaturalFailure::Download)
    }

    /// Makes sure `voice`'s table is loaded next to the session (another voice than the one
    /// prepared: a narrator voice changed during the download, another account's accent, a
    /// changed locale).
    fn ensure_table(&self, voice: NarratorVoice) -> Result<(), SynthError> {
        if self
            .natural_state()
            .voices
            .iter()
            .any(|(held, _)| *held == voice)
        {
            return Ok(());
        }
        let generation = self.generation.load(Ordering::SeqCst);
        let table = self
            .load_table(voice, &|_, _| {}, &CancelToken::new())
            .map_err(|why| {
                tracing::warn!(
                    ?why,
                    voice = voice.id(),
                    "a natural voice table did not load"
                );
                SynthError::Failed
            })?;
        let mut natural = self.natural_state();
        if self.generation.load(Ordering::SeqCst) != generation || natural.session.is_none() {
            return Err(SynthError::Failed);
        }
        if !natural.voices.iter().any(|(held, _)| *held == voice) {
            natural.voices.push((voice, table));
        }
        Ok(())
    }

    fn natural_state(&self) -> std::sync::MutexGuard<'_, Natural> {
        self.natural.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Downloads `spec` into the directory unless it is there with its size; re-hashes the
    /// model once (`rehash`) and fetches it again when the bytes are wrong.
    fn ensure(
        &self,
        spec: &AssetSpec,
        rehash: bool,
        progress: &(dyn Fn(u64, u64) + Sync),
        cancel: &CancelToken,
    ) -> Result<PathBuf, NaturalFailure> {
        let _fetching = self.fetching.lock().unwrap_or_else(PoisonError::into_inner);
        let path = self.dir.join(spec.file_name());
        if std::fs::metadata(&path).is_ok_and(|meta| meta.len() == spec.size) {
            if !rehash || sha256_matches(&path, &spec.sha256) {
                return Ok(path);
            }
            tracing::warn!("a cached natural voice file is damaged; fetching it again");
            let _ = std::fs::remove_file(&path);
        }
        if (self.free_bytes)(&self.dir).is_ok_and(|free| free < MIN_FREE_BYTES) {
            return Err(NaturalFailure::DiskSpace);
        }
        let asset = Asset {
            name: spec.file_name(),
            url: spec.url_on(&self.catalogue.base),
            sha256: spec.sha256,
            size: spec.size,
            kind: AssetKind::AppImage,
            velopack: None,
        };
        let mut downloader =
            Downloader::new(UpdateHttp::with_hosts(fluxer_api::USER_AGENT, self.policy));
        downloader.cancel = cancel.clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| NaturalFailure::Download)?;
        let staged = runtime
            .block_on(downloader.download(&asset, &self.dir, progress))
            .map_err(|error| {
                tracing::warn!(%error, "natural voice download failed");
                NaturalFailure::Download
            })?;
        Ok(staged.path)
    }
}

/// Whether the file at `path` hashes to `sha256`.
fn sha256_matches(path: &Path, sha256: &[u8; 32]) -> bool {
    use sha2::{Digest, Sha256};
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        match std::io::Read::read(&mut file, &mut buffer) {
            Ok(0) => break,
            Ok(read) => hasher.update(&buffer[..read]),
            Err(_) => return false,
        }
    }
    let digest: [u8; 32] = hasher.finalize().into();
    hex_string(&digest) == hex_string(sha256)
}

/// Where eSpeak NG's data is: `FLUXER_ESPEAK_NG_DIR` in development, else next to the binary
/// (`../share/flaxative` in the AppImage, the exe's folder on Windows).
fn espeak_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("FLUXER_ESPEAK_NG_DIR") {
        return PathBuf::from(dir);
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    if cfg!(windows) {
        exe_dir
    } else {
        exe_dir.join("..").join("share").join("flaxative")
    }
}

/// Where ONNX Runtime's library is: `FLUXER_ORT_DYLIB` in development, else next to the
/// binary.
fn ort_library() -> PathBuf {
    if let Some(path) = std::env::var_os("FLUXER_ORT_DYLIB") {
        return PathBuf::from(path);
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    if cfg!(windows) {
        exe_dir.join("onnxruntime.dll")
    } else {
        exe_dir
            .join("..")
            .join("lib")
            .join("flaxative")
            .join("libonnxruntime.so.1")
    }
}

fn espeak() -> Result<&'static flaxative_speech::espeak::Espeak, SynthError> {
    flaxative_speech::espeak::Espeak::init(&espeak_data_dir()).map_err(|error| {
        tracing::warn!(%error, "eSpeak NG is not available");
        SynthError::Failed
    })
}

impl Backend for RealBackend {
    fn prepare(
        &self,
        voice: NarratorVoice,
        progress: &(dyn Fn(u64, u64) + Sync),
        cancel: &CancelToken,
    ) -> Result<(), NaturalFailure> {
        let generation = self.generation.load(Ordering::SeqCst);
        let table_spec = *self
            .catalogue
            .voice(voice.id())
            .ok_or(NaturalFailure::Download)?;
        // The model and the voice count as one download for the progress.
        let model_size = self.catalogue.model.size;
        let total = model_size + table_spec.size;
        let model = self.ensure(
            &self.catalogue.model,
            self.natural_state().session.is_none(),
            &|done, _| progress(done, total),
            cancel,
        )?;
        let table_path = self.ensure(
            &table_spec,
            false,
            &|done, _| progress(model_size + done, total),
            cancel,
        )?;
        progress(total, total);
        let table = flaxative_speech::kokoro::session::VoiceTable::load(&table_path)
            .map_err(|_| NaturalFailure::Download)?;
        let mut natural = self.natural_state();
        if self.generation.load(Ordering::SeqCst) != generation {
            // Switched off while it loaded: nothing is installed.
            return Err(NaturalFailure::Runtime);
        }
        if natural.session.is_none() {
            flaxative_speech::kokoro::session::init_runtime(Some(&ort_library())).map_err(
                |error| {
                    tracing::warn!(%error, "ONNX Runtime did not load");
                    NaturalFailure::Runtime
                },
            )?;
            let session =
                flaxative_speech::kokoro::session::Session::load(&model).map_err(|error| {
                    tracing::warn!(%error, "the Kokoro session did not load");
                    NaturalFailure::Runtime
                })?;
            natural.session = Some(session);
        }
        natural.voices.retain(|(held, _)| *held != voice);
        natural.voices.push((voice, table));
        Ok(())
    }

    fn unload(&self) {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        // Never waits on a synthesis in progress (it holds the session): the machine runtime
        // thread calls this. A busy session is dropped once that synthesis is done.
        if let Ok(mut natural) = self.natural.try_lock() {
            *natural = Natural::default();
            return;
        }
        let (natural, current) = (Arc::clone(&self.natural), Arc::clone(&self.generation));
        let _ = thread::Builder::new()
            .name("fluxer-tts-unload".to_owned())
            .spawn(move || {
                let mut natural = natural.lock().unwrap_or_else(PoisonError::into_inner);
                if current.load(Ordering::SeqCst) == generation {
                    *natural = Natural::default();
                }
            });
    }

    fn natural(
        &self,
        chunk: &str,
        voice: NarratorVoice,
        rate: f64,
        abort: &AtomicBool,
    ) -> Result<Pcm, SynthError> {
        use flaxative_speech::kokoro::text::{Accent as KokoroAccent, phonemize, tokens};
        let accent = match voice.accent() {
            Accent::Us => KokoroAccent::Us,
            Accent::Uk => KokoroAccent::Uk,
        };
        let pieces = phonemize(espeak()?, chunk, accent).map_err(|_| SynthError::Failed)?;
        self.ensure_table(voice)?;
        let mut natural = self.natural_state();
        let Natural { session, voices } = &mut *natural;
        let session = session.as_mut().ok_or(SynthError::Failed)?;
        let table = voices
            .iter()
            .find(|(held, _)| *held == voice)
            .map(|(_, table)| table)
            .ok_or(SynthError::Failed)?;
        let mut samples = Vec::new();
        for piece in pieces {
            if abort.load(Ordering::SeqCst) {
                return Err(SynthError::Aborted);
            }
            let ids = tokens(&piece);
            #[expect(
                clippy::cast_possible_truncation,
                reason = "rate is clamped to 0.1–2.0"
            )]
            let speed = rate as f32;
            let wave = session
                .synth(&ids, table.style(ids.len().saturating_sub(2)), speed)
                .map_err(|_| SynthError::Failed)?;
            samples.extend(wave.into_iter().map(|s| {
                // Clamped into i16's range before the cast.
                (s.clamp(-1.0, 1.0) * 32_767.0) as i16
            }));
        }
        Ok(Pcm {
            rate: flaxative_speech::kokoro::session::SAMPLE_RATE,
            samples,
        })
    }

    fn system(
        &self,
        chunk: &str,
        locale: &str,
        rate: f64,
        abort: &AtomicBool,
    ) -> Result<Pcm, SynthError> {
        #[cfg(windows)]
        if flaxative_speech::system::winrt::has_voice(locale)
            && let Ok(pcm) = flaxative_speech::system::winrt::speak(locale, rate, chunk)
        {
            return Ok(downmix(pcm));
        }
        let pcm = flaxative_speech::system::espeak_speak(espeak()?, locale, rate, chunk, abort)
            .map_err(|_| SynthError::Failed)?;
        if abort.load(Ordering::SeqCst) {
            return Err(SynthError::Aborted);
        }
        Ok(downmix(pcm))
    }
}

/// `pcm` as mono.
fn downmix(pcm: flaxative_speech::system::Pcm) -> Pcm {
    let samples = if pcm.channels == 2 {
        let (pairs, _) = pcm.samples.as_chunks::<2>();
        pairs
            .iter()
            .map(|[left, right]| ((i32::from(*left) + i32::from(*right)) / 2) as i16)
            .collect()
    } else {
        pcm.samples
    };
    Pcm {
        rate: pcm.rate,
        samples,
    }
}

#[cfg(test)]
mod tests {
    //! The speech runtime on the audio engine's `NullHost` with a fake backend (read aloud plan
    //! Task 13): no device, no network beyond loopback, no real model.

    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc::Receiver;

    use flaxative_audio::{NullControl, NullHost};
    use flaxative_core::read_aloud::voices::NarratorVoice;
    use sha2::{Digest, Sha256};
    use url::Url;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;

    const TEN_MS: Duration = Duration::from_millis(10);

    /// Each chunk is a 24 kHz sine of `seconds`; fails as told; records what it made.
    struct Fake {
        seconds: f32,
        fail_on: Option<usize>,
        /// The call that a stop "aborts".
        abort_on: Option<usize>,
        /// How long `prepare` takes.
        prepare_ms: u64,
        calls: AtomicUsize,
        texts: Mutex<Vec<String>>,
    }

    impl Fake {
        fn new(seconds: f32) -> Arc<Self> {
            Arc::new(Self {
                seconds,
                fail_on: None,
                abort_on: None,
                prepare_ms: 0,
                calls: AtomicUsize::new(0),
                texts: Mutex::new(Vec::new()),
            })
        }

        fn sine(&self, chunk: &str) -> Result<Pcm, SynthError> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            self.texts.lock().unwrap().push(chunk.to_owned());
            if self.fail_on == Some(call) {
                return Err(SynthError::Failed);
            }
            if self.abort_on == Some(call) {
                return Err(SynthError::Aborted);
            }
            let count = (24_000.0 * self.seconds) as usize;
            let samples = (0..count)
                .map(|i| ((i as f32 * 0.06).sin() * 12_000.0) as i16)
                .collect();
            Ok(Pcm {
                rate: 24_000,
                samples,
            })
        }
    }

    impl Backend for Fake {
        fn prepare(
            &self,
            _: NarratorVoice,
            progress: &(dyn Fn(u64, u64) + Sync),
            _: &CancelToken,
        ) -> Result<(), NaturalFailure> {
            thread::sleep(Duration::from_millis(self.prepare_ms));
            progress(10, 10);
            Ok(())
        }
        fn unload(&self) {}
        fn natural(
            &self,
            chunk: &str,
            _: NarratorVoice,
            _: f64,
            _: &AtomicBool,
        ) -> Result<Pcm, SynthError> {
            self.sine(chunk)
        }
        fn system(&self, chunk: &str, _: &str, _: f64, _: &AtomicBool) -> Result<Pcm, SynthError> {
            self.sine(chunk)
        }
    }

    struct Rig {
        engine: Arc<AudioEngine>,
        control: NullControl,
        rt: SpeechRt,
        events: Receiver<CoreEvent>,
    }

    fn rig(backend: Arc<dyn Backend>) -> Rig {
        let (host, control) = NullHost::new();
        let (engine_tx, _engine_rx) = mpsc::channel();
        let engine = Arc::new(AudioEngine::start(Arc::new(host), engine_tx));
        let (tx, events) = mpsc::channel();
        let tx = Mutex::new(tx);
        let sink: Sink = Arc::new(move |event| {
            let _ = tx.lock().unwrap().send(event);
        });
        let rt = SpeechRt::with_backend(&engine, backend, sink);
        Rig {
            engine,
            control,
            rt,
            events,
        }
    }

    impl Rig {
        /// Runs the devices for `ms` of device time, letting the threads work in between.
        fn run(&self, ms: u64) {
            for _ in 0..ms / 10 {
                thread::sleep(Duration::from_millis(2));
                self.control.advance(TEN_MS);
                self.engine.sync();
            }
        }

        fn speech_events(&self) -> Vec<SpeechEvent> {
            self.events
                .try_iter()
                .filter_map(|event| match event {
                    CoreEvent::Speech(event) => Some(event),
                    _ => None,
                })
                .collect()
        }

        /// Runs until `wanted` arrives (at most `ms`), returning every event seen.
        fn run_until(&self, ms: u64, wanted: impl Fn(&SpeechEvent) -> bool) -> Vec<SpeechEvent> {
            let mut seen = Vec::new();
            for _ in 0..ms / 10 {
                self.run(10);
                seen.extend(self.speech_events());
                if seen.iter().any(&wanted) {
                    break;
                }
            }
            seen
        }
    }

    fn speak(id: u64, chunks: &[&str]) -> SpeechCommand {
        SpeechCommand::Speak {
            id,
            engine: SpeechEngine::Natural(NarratorVoice::AfHeart),
            rate: 1.0,
            chunks: chunks.iter().map(|c| (*c).to_owned()).collect(),
        }
    }

    fn nonzero(samples: &[i16]) -> usize {
        samples.iter().filter(|&&s| s != 0).count()
    }

    #[test]
    fn natural_pcm_is_resampled_to_48k_stereo() {
        let rig = rig(Fake::new(0.5));
        rig.rt.execute(speak(1, &["a"]), 100);
        let events = rig.run_until(1500, |e| matches!(e, SpeechEvent::Finished { id: 1 }));
        assert!(
            events.contains(&SpeechEvent::Finished { id: 1 }),
            "{events:?}"
        );
        let out = rig.control.take_output();
        // 0.5 s at 48 kHz, two channels (a wrong rate or channel count is off by a factor
        // of two or more); the sine's zero crossings and the resampler's edges are a few
        // percent.
        let played = nonzero(&out) as i64;
        assert!((played - 48_000).abs() < 4_800, "{played}");
    }

    #[test]
    fn finished_only_after_the_last_sample_played() {
        let rig = rig(Fake::new(0.5));
        rig.rt.execute(speak(1, &["a", "b"]), 100);
        let early = rig.run_until(600, |e| matches!(e, SpeechEvent::Finished { .. }));
        assert!(
            !early
                .iter()
                .any(|e| matches!(e, SpeechEvent::Finished { .. })),
            "{early:?}"
        );
        let later = rig.run_until(1500, |e| matches!(e, SpeechEvent::Finished { id: 1 }));
        assert!(
            later.contains(&SpeechEvent::Finished { id: 1 }),
            "{later:?}"
        );
    }

    #[test]
    fn stop_flushes_and_old_audio_never_returns() {
        let rig = rig(Fake::new(1.0));
        rig.rt.execute(speak(1, &["a", "b", "c"]), 100);
        rig.run(300);
        rig.rt.execute(SpeechCommand::Stop { id: 1 }, 100);
        rig.run(100);
        rig.control.take_output();
        rig.run(1000);
        assert_eq!(
            nonzero(&rig.control.take_output()),
            0,
            "silent after the stop"
        );
        assert!(
            !rig.speech_events()
                .iter()
                .any(|e| matches!(e, SpeechEvent::Finished { id: 1 }))
        );
        // The next item plays.
        rig.rt.execute(speak(2, &["d"]), 100);
        let events = rig.run_until(2000, |e| matches!(e, SpeechEvent::Finished { id: 2 }));
        assert!(
            events.contains(&SpeechEvent::Finished { id: 2 }),
            "{events:?}"
        );
    }

    #[test]
    fn synthesis_stays_one_chunk_ahead() {
        let fake = Fake::new(0.5);
        let rig = rig(Arc::clone(&fake) as Arc<dyn Backend>);
        let chunks: Vec<String> = (0..10).map(|i| format!("chunk {i}")).collect();
        let refs: Vec<&str> = chunks.iter().map(String::as_str).collect();
        rig.rt.execute(speak(1, &refs), 100);
        for step in 0..60 {
            rig.run(100);
            // Played so far, in whole chunks of 0.5 s.
            let played = (step + 1) / 5;
            let made = fake.calls.load(Ordering::SeqCst);
            // The playing chunk, the one in the source's 500 ms buffer, and one ahead.
            assert!(
                made <= played + 3,
                "{made} synthesised after {played} played"
            );
        }
        let events = rig.run_until(3000, |e| matches!(e, SpeechEvent::Finished { id: 1 }));
        assert!(
            events.contains(&SpeechEvent::Finished { id: 1 }),
            "{events:?}"
        );
        assert_eq!(fake.calls.load(Ordering::SeqCst), 10, "each chunk once");
    }

    #[test]
    fn first_chunk_failure_reports_first_chunk_true_later_false() {
        let first = Arc::new(Fake {
            fail_on: Some(0),
            ..Arc::into_inner(Fake::new(0.2)).unwrap()
        });
        let first = rig(first);
        first.rt.execute(speak(1, &["a", "b"]), 100);
        let events = first.run_until(500, |e| matches!(e, SpeechEvent::Failed { .. }));
        assert!(
            events.contains(&SpeechEvent::Failed {
                id: 1,
                first_chunk: true
            }),
            "{events:?}"
        );

        let later = Arc::new(Fake {
            fail_on: Some(1),
            ..Arc::into_inner(Fake::new(0.2)).unwrap()
        });
        let later = rig(later);
        later.rt.execute(speak(1, &["a", "b"]), 100);
        let events = later.run_until(1500, |e| matches!(e, SpeechEvent::Failed { .. }));
        assert!(
            events.contains(&SpeechEvent::Failed {
                id: 1,
                first_chunk: false
            }),
            "{events:?}"
        );
    }

    #[test]
    fn engine_restart_reports_failed() {
        let rig = rig(Fake::new(2.0));
        rig.rt.execute(speak(1, &["a", "b"]), 100);
        // Until the speech is heard: the runtime holds the source then.
        for _ in 0..200 {
            rig.run(10);
            if nonzero(&rig.control.take_output()) > 0 {
                break;
            }
        }
        // The engine's speech source is replaced under the runtime (an engine restart closes
        // it the same way).
        let _other = rig.engine.open_speech();
        rig.engine.sync();
        let events = rig.run_until(3000, |e| matches!(e, SpeechEvent::Failed { .. }));
        assert!(
            events.contains(&SpeechEvent::Failed {
                id: 1,
                first_chunk: false
            }),
            "{events:?}"
        );
    }

    #[test]
    fn prerendered_first_chunk_is_used_and_dropped() {
        let fake = Fake::new(0.2);
        let rig = rig(Arc::clone(&fake) as Arc<dyn Backend>);
        rig.rt.execute(
            SpeechCommand::Prerender {
                id: 2,
                engine: SpeechEngine::Natural(NarratorVoice::AfHeart),
                rate: 1.0,
                chunk: "first".to_owned(),
            },
            100,
        );
        rig.run(100);
        rig.rt.execute(speak(2, &["first", "second"]), 100);
        let events = rig.run_until(2000, |e| matches!(e, SpeechEvent::Finished { id: 2 }));
        assert!(
            events.contains(&SpeechEvent::Finished { id: 2 }),
            "{events:?}"
        );
        let texts = fake.texts.lock().unwrap().clone();
        assert_eq!(
            texts,
            vec!["first", "second"],
            "the first chunk rendered once"
        );

        // A dropped render is not used.
        rig.rt.execute(
            SpeechCommand::Prerender {
                id: 3,
                engine: SpeechEngine::Natural(NarratorVoice::AfHeart),
                rate: 1.0,
                chunk: "third".to_owned(),
            },
            100,
        );
        rig.rt.execute(SpeechCommand::DropPrerender { id: 3 }, 100);
        rig.run(100);
        rig.rt.execute(speak(3, &["third"]), 100);
        rig.run_until(2000, |e| matches!(e, SpeechEvent::Finished { id: 3 }));
        let texts = fake.texts.lock().unwrap().clone();
        assert_eq!(texts.iter().filter(|t| *t == "third").count(), 2);
    }

    #[test]
    fn forbidden_backend_refuses_everything() {
        let rig = rig(Arc::new(ForbiddenBackend));
        rig.rt.execute(
            SpeechCommand::PrepareNatural {
                voice: NarratorVoice::AfHeart,
            },
            100,
        );
        rig.rt.execute(speak(1, &["a"]), 100);
        // The two refusals come from different threads (the speech worker and the voice fetch),
        // in either order: wait for both (#1571).
        let natural_failed = SpeechEvent::NaturalFailed(NaturalFailure::Runtime);
        let mut events = rig.run_until(1000, |e| matches!(e, SpeechEvent::Failed { .. }));
        if !events.contains(&natural_failed) {
            events.extend(rig.run_until(1000, |e| *e == natural_failed));
        }
        assert!(events.contains(&natural_failed), "{events:?}");
        assert!(events.contains(&SpeechEvent::Failed {
            id: 1,
            first_chunk: true
        }));
    }

    #[test]
    fn catalogues_agree() {
        let core: Vec<&str> = NarratorVoice::ALL.iter().map(|v| v.id()).collect();
        let assets: Vec<&str> = flaxative_speech::assets::VOICES
            .iter()
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(core, assets);
    }

    #[test]
    fn bonjour_through_the_mixer() {
        if std::env::var_os("FLUXER_ESPEAK_NG_DIR").is_none() {
            panic!("FLUXER_ESPEAK_NG_DIR: run under `cargo xtask ci`");
        }
        let backend = RealBackend::new(
            std::env::temp_dir().join("flaxative-test-unused"),
            Catalogue::kokoro(),
            flaxative_platform::update::NATURAL_VOICE_HOSTS,
            |_| Ok(u64::MAX),
        );
        let rig = rig(Arc::new(backend));
        rig.rt.execute(
            SpeechCommand::Speak {
                id: 1,
                engine: SpeechEngine::System {
                    locale: "fr".to_owned(),
                },
                rate: 1.0,
                chunks: vec!["bonjour".to_owned()],
            },
            100,
        );
        let events = rig.run_until(3000, |e| matches!(e, SpeechEvent::Finished { id: 1 }));
        assert!(
            events.contains(&SpeechEvent::Finished { id: 1 }),
            "{events:?}"
        );
        assert!(
            nonzero(&rig.control.take_output()) > 48 * 2 * 100,
            "at least 100 ms heard"
        );
    }

    // --- The download (Review Focus 5) -----------------------------------------------------

    fn spec(path: &'static str, bytes: &[u8]) -> AssetSpec {
        AssetSpec {
            path,
            size: bytes.len() as u64,
            sha256: Sha256::digest(bytes).into(),
        }
    }

    /// A catalogue on `server` with a 1 MiB fake model and a voice table of the real size.
    async fn served(server: &MockServer) -> (Catalogue, Vec<u8>, Vec<u8>) {
        let model: Vec<u8> = (0..1_048_576u32).map(|i| (i % 253) as u8).collect();
        let voice: Vec<u8> = vec![0u8; 522_240];
        for (file, bytes) in [
            ("/onnx/model_quantized.onnx", &model),
            ("/voices/af_heart.bin", &voice),
        ] {
            Mock::given(method("GET"))
                .and(path(file))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
                .mount(server)
                .await;
        }
        let model_spec = spec("onnx/model_quantized.onnx", &model);
        let voice_spec = spec("voices/af_heart.bin", &voice);
        // Leaked: `AssetSpec` holds `&'static str` paths, the ids are the catalogue's.
        let catalogue = Catalogue {
            base: Url::parse(&server.uri()).unwrap(),
            model: model_spec,
            voices: vec![("af_heart", voice_spec)],
        };
        (catalogue, model, voice)
    }

    const LOCAL: HostPolicy = HostPolicy {
        hosts: &["127.0.0.1"],
        https_only: false,
    };

    fn prepare(backend: &RealBackend) -> (Result<(), NaturalFailure>, Vec<(u64, u64)>) {
        let seen = Mutex::new(Vec::new());
        let result = backend.prepare(
            NarratorVoice::AfHeart,
            &|done, total| seen.lock().unwrap().push((done, total)),
            &CancelToken::new(),
        );
        (result, seen.into_inner().unwrap())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn download_progress_then_files_in_place() {
        let server = MockServer::start().await;
        let (catalogue, model, voice) = served(&server).await;
        let dir = tempfile::tempdir().unwrap();
        let natural = dir.path().join("natural-voice");
        let backend = RealBackend::new(natural.clone(), catalogue.clone(), LOCAL, |_| Ok(u64::MAX));
        let (result, progress) = tokio::task::spawn_blocking(move || prepare(&backend))
            .await
            .unwrap();
        // The fake model downloads, then fails to load: a runtime failure, not a download one.
        assert_eq!(result, Err(NaturalFailure::Runtime));
        let total = (model.len() + voice.len()) as u64;
        assert_eq!(progress.last(), Some(&(total, total)));
        assert!(natural.join(catalogue.model.file_name()).is_file());
        assert!(natural.join(catalogue.voices[0].1.file_name()).is_file());
        // Only the test server was asked; nothing else.
        assert_eq!(server.received_requests().await.unwrap().len(), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn corrupt_cache_is_refetched() {
        let server = MockServer::start().await;
        let (catalogue, model, _) = served(&server).await;
        let dir = tempfile::tempdir().unwrap();
        let natural = dir.path().join("natural-voice");
        std::fs::create_dir_all(&natural).unwrap();
        // The right size, the wrong bytes.
        let cached = natural.join(catalogue.model.file_name());
        std::fs::write(&cached, vec![7u8; model.len()]).unwrap();
        let backend = RealBackend::new(natural.clone(), catalogue, LOCAL, |_| Ok(u64::MAX));
        let _ = tokio::task::spawn_blocking(move || prepare(&backend))
            .await
            .unwrap();
        assert_eq!(std::fs::read(&cached).unwrap(), model, "fetched again");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn low_disk_reports_disk_space() {
        let server = MockServer::start().await;
        let (catalogue, _, _) = served(&server).await;
        let dir = tempfile::tempdir().unwrap();
        let backend = RealBackend::new(dir.path().join("natural-voice"), catalogue, LOCAL, |_| {
            Ok(100 * 1024 * 1024)
        });
        let (result, _) = tokio::task::spawn_blocking(move || prepare(&backend))
            .await
            .unwrap();
        assert_eq!(result, Err(NaturalFailure::DiskSpace));
        assert!(
            server.received_requests().await.unwrap().is_empty(),
            "no request"
        );
    }

    #[test]
    fn speech_logs_carry_no_text() {
        use std::io::Write;
        #[derive(Clone, Default)]
        struct Buffer(Arc<Mutex<Vec<u8>>>);
        impl Write for Buffer {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let buffer = Buffer::default();
        let writer = buffer.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish();
        // Global: the runtime logs on its own threads.
        let installed = tracing::subscriber::set_global_default(subscriber).is_ok();
        let failing = Arc::new(Fake {
            fail_on: Some(1),
            ..Arc::into_inner(Fake::new(0.2)).unwrap()
        });
        let rig = rig(failing);
        rig.rt
            .execute(speak(1, &["secret words here", "more secret words"]), 100);
        rig.run_until(1500, |e| matches!(e, SpeechEvent::Failed { .. }));
        // No other test of this binary installs a subscriber; if one ever does, this test must
        // not pass on an empty log (Review M6).
        assert!(installed, "the test's log subscriber is installed");
        let log = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
        assert!(
            log.contains("speak") && log.contains("speech chunk failed"),
            "the test saw the runtime's log: {log}"
        );
        assert!(!log.contains("secret") && !log.contains("words"), "{log}");
    }

    /// Review C1: after an item failed (synthesis), the next one still finishes.
    #[test]
    fn next_item_finishes_after_a_failure() {
        let failing = Arc::new(Fake {
            fail_on: Some(0),
            ..Arc::into_inner(Fake::new(0.2)).unwrap()
        });
        let rig = rig(failing);
        rig.rt.execute(speak(1, &["a", "b"]), 100);
        let events = rig.run_until(1000, |e| matches!(e, SpeechEvent::Failed { .. }));
        assert!(events.contains(&SpeechEvent::Failed {
            id: 1,
            first_chunk: true
        }));
        rig.rt.execute(speak(2, &["c"]), 100);
        let events = rig.run_until(2000, |e| matches!(e, SpeechEvent::Finished { id: 2 }));
        assert!(
            events.contains(&SpeechEvent::Finished { id: 2 }),
            "{events:?}"
        );
        // And a Stop of it would reach it: the runtime knows it speaks item 3.
        rig.rt.execute(speak(3, &["d", "e", "f"]), 100);
        rig.run(100);
        assert_eq!(rig.rt.shared.current.load(Ordering::SeqCst), 3);
    }

    /// Review C1: a new item that interrupts one still finishes, and so does the next after a
    /// closed source (a device change).
    #[test]
    fn next_item_finishes_after_an_interruption_or_a_closed_source() {
        let rig = rig(Fake::new(1.0));
        rig.rt.execute(speak(1, &["a", "b"]), 100);
        rig.run(200);
        rig.rt.execute(speak(2, &["c"]), 100);
        let events = rig.run_until(3000, |e| matches!(e, SpeechEvent::Finished { id: 2 }));
        assert!(
            events.contains(&SpeechEvent::Finished { id: 2 }),
            "{events:?}"
        );

        // Item 2's tail drained: the output heard next is item 3's.
        rig.run(500);
        let _ = rig.control.take_output();
        rig.rt.execute(speak(3, &["d", "e", "f", "g", "h"]), 100);
        for _ in 0..200 {
            rig.run(10);
            if nonzero(&rig.control.take_output()) > 0 {
                break;
            }
        }
        let _other = rig.engine.open_speech();
        rig.engine.sync();
        let events = rig.run_until(3000, |e| matches!(e, SpeechEvent::Failed { .. }));
        assert!(
            events.contains(&SpeechEvent::Failed {
                id: 3,
                first_chunk: false
            }),
            "{events:?}"
        );
        rig.rt.execute(speak(4, &["g"]), 100);
        let events = rig.run_until(3000, |e| matches!(e, SpeechEvent::Finished { id: 4 }));
        assert!(
            events.contains(&SpeechEvent::Finished { id: 4 }),
            "{events:?}"
        );
    }

    /// Review I4: a pre-render a stop aborted is not kept: the item is synthesised afresh and
    /// finishes.
    #[test]
    fn aborted_prerender_is_rendered_again() {
        let fake = Arc::new(Fake {
            abort_on: Some(0),
            ..Arc::into_inner(Fake::new(0.2)).unwrap()
        });
        let rig = rig(Arc::clone(&fake) as Arc<dyn Backend>);
        rig.rt.execute(
            SpeechCommand::Prerender {
                id: 2,
                engine: SpeechEngine::Natural(NarratorVoice::AfHeart),
                rate: 1.0,
                chunk: "first".to_owned(),
            },
            100,
        );
        rig.run(100);
        rig.rt.execute(speak(2, &["first", "second"]), 100);
        let events = rig.run_until(2000, |e| matches!(e, SpeechEvent::Finished { id: 2 }));
        assert!(
            events.contains(&SpeechEvent::Finished { id: 2 }),
            "{events:?}"
        );
        assert_eq!(
            fake.texts.lock().unwrap().clone(),
            vec!["first", "first", "second"]
        );
    }

    /// Review I2: a first chunk rendered for another engine (the natural voice switched off
    /// meanwhile) or speed is not used; another item's render survives a `Speak` (M5).
    #[test]
    fn prerender_is_used_only_as_rendered() {
        let fake = Fake::new(0.2);
        let rig = rig(Arc::clone(&fake) as Arc<dyn Backend>);
        let prerender = |id: u64, chunk: &str| SpeechCommand::Prerender {
            id,
            engine: SpeechEngine::Natural(NarratorVoice::AfHeart),
            rate: 1.0,
            chunk: chunk.to_owned(),
        };
        rig.rt.execute(prerender(2, "two"), 100);
        rig.run(100);
        rig.rt.execute(
            SpeechCommand::Speak {
                id: 2,
                engine: SpeechEngine::System {
                    locale: "en-US".to_owned(),
                },
                rate: 1.0,
                chunks: vec!["two".to_owned()],
            },
            100,
        );
        rig.run_until(2000, |e| matches!(e, SpeechEvent::Finished { id: 2 }));
        assert_eq!(fake.texts.lock().unwrap().clone(), vec!["two", "two"]);

        // Item 4's render, then item 3 (the fallback of the playing one, say): 4 keeps it.
        rig.rt.execute(prerender(4, "four"), 100);
        rig.run(100);
        rig.rt.execute(speak(3, &["three"]), 100);
        rig.run_until(2000, |e| matches!(e, SpeechEvent::Finished { id: 3 }));
        rig.rt.execute(speak(4, &["four"]), 100);
        rig.run_until(2000, |e| matches!(e, SpeechEvent::Finished { id: 4 }));
        let texts = fake.texts.lock().unwrap().clone();
        assert_eq!(
            texts.iter().filter(|t| *t == "four").count(),
            1,
            "{texts:?}"
        );

        // A speed change: rendered again.
        rig.rt.execute(prerender(5, "five"), 100);
        rig.run(100);
        rig.rt.execute(
            SpeechCommand::Speak {
                id: 5,
                engine: SpeechEngine::Natural(NarratorVoice::AfHeart),
                rate: 1.5,
                chunks: vec!["five".to_owned()],
            },
            100,
        );
        rig.run_until(2000, |e| matches!(e, SpeechEvent::Finished { id: 5 }));
        let texts = fake.texts.lock().unwrap().clone();
        assert_eq!(
            texts.iter().filter(|t| *t == "five").count(),
            2,
            "{texts:?}"
        );
    }

    /// Review M1: a load the user switched off meanwhile reports nothing (the machine is off;
    /// a later load would otherwise be marked failed).
    #[test]
    fn a_load_switched_off_meanwhile_reports_nothing() {
        let slow = Arc::new(Fake {
            prepare_ms: 300,
            ..Arc::into_inner(Fake::new(0.2)).unwrap()
        });
        let rig = rig(slow);
        rig.rt.execute(
            SpeechCommand::PrepareNatural {
                voice: NarratorVoice::AfHeart,
            },
            100,
        );
        rig.rt.execute(SpeechCommand::UnloadNatural, 100);
        thread::sleep(Duration::from_millis(600));
        let events = rig.speech_events();
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, SpeechEvent::NaturalReady | SpeechEvent::NaturalFailed(_))),
            "{events:?}"
        );
    }

    /// Review I1: a voice other than the prepared one gets its table on demand (fetched when
    /// it is not on disk), once.
    #[tokio::test(flavor = "multi_thread")]
    async fn another_voice_table_is_fetched_on_demand() {
        let server = MockServer::start().await;
        let (mut catalogue, _, _) = served(&server).await;
        let emma_bytes: Vec<u8> = vec![1u8; 522_240];
        Mock::given(method("GET"))
            .and(path("/voices/bf_emma.bin"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(emma_bytes.clone()))
            .expect(1)
            .mount(&server)
            .await;
        catalogue
            .voices
            .push(("bf_emma", spec("voices/bf_emma.bin", &emma_bytes)));
        let dir = tempfile::tempdir().unwrap();
        let backend =
            RealBackend::new(dir.path().to_path_buf(), catalogue, LOCAL, |_| Ok(u64::MAX));
        let emma = NarratorVoice::BfEmma;
        let table = tokio::task::spawn_blocking(move || {
            let table = backend.load_table(emma, &|_, _| {}, &CancelToken::new());
            (table.is_ok(), backend)
        })
        .await
        .unwrap();
        assert!(table.0, "Emma's table was fetched and read");
        let spec = table.1.catalogue.voice(emma.id()).unwrap();
        assert!(dir.path().join(spec.file_name()).is_file());
        // Without a session nothing is spoken (the machine's fallback takes over).
        let backend = table.1;
        let result = tokio::task::spawn_blocking(move || backend.ensure_table(emma))
            .await
            .unwrap();
        assert_eq!(result, Err(SynthError::Failed));
    }
}

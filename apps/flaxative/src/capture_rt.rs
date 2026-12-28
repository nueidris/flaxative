//! The screen-share capture runtime: `Effect::Capture` carried out on the capture backend
//! (`flaxative-capture`), its reports turned into `CoreEvent::Capture`, its frames and sound
//! handed to the voice session and the `FrameBus` (Screen share spec §4, §12), and a video
//! capture device as the share's source (Capture card spec §3, §4.2, §6).
//!
//! ```text
//! Effect::Capture ─▶ worker thread ─▶ ScreenCapturer / StreamAudioCapturer / CameraCapturer (the device)
//! CaptureOutput::Frame ─▶ (at most the encode rate) ─▶ VoiceHandle::push_video + FrameBus[LocalCapture]
//! CameraOutput::Frame (device, live) ─▶ the same FrameGate ─▶ VoiceHandle::push_video + FrameBus[LocalCapture]
//! CameraOutput::Frame (device, preview) ─▶ FrameBus[DevicePreview] only
//! StreamAudioFrame ─▶ VoiceHandle::push_screen_audio
//! ListAudioTargets ─▶ StreamAudioCapturer::list_targets ─▶ CaptureEvent::AudioTargets
//! list_sources thumbnails ─▶ FrameBus[Source { id }]
//! camera list + audio input list ─▶ camera::pair::paired_input ─▶ CaptureEvent::DevicePairs
//! Started / Stalled / Resumed / Ended, start failures ─▶ CoreEvent::Capture
//! ```
//!
//! The backends are driven from one worker thread of their own: listing sources (with
//! thumbnails), starting a session and opening a capture device can take a while (the
//! ScreenCast portal, WGC's first frame, a card asked for its modes), and must not hold up
//! the runtime's task. Their sinks run on the backends' own threads and never block: a
//! frame is a reference-counted buffer handed on, an event goes into the runtime's
//! unbounded queue.
//!
//! An error the backend reports while a session runs (a source that could not be switched
//! to) is logged, not passed on: the store ends the share on `CaptureEvent::Error`, and the
//! backend sends `Ended` when the session is over.
//!
//! **A capture device** (a capture card, or a camera streamed as a share) is a second
//! [`CameraCapturer`] of its own (the camera runtime owns the first): opened only by
//! [`CaptureCommand::PreviewDevice`] (the picker's "Select") and by a share of it, closed by
//! `PreviewDevice(None)`, the share's stop, a start of anything else, the device's loss and
//! the shutdown. Its mode is the stream's rule ([`camera::format::choose_for_stream`] over
//! the device's modes and the share's box), reported as `CaptureEvent::DeviceMode`; a share
//! of the previewed device keeps the preview's capture when the mode is the same. An audio
//! input as its sound is not here: the store opens the audio engine's line input
//! (`audio_rt`). The stream audio capturer runs for a live device share only while the
//! store's `Update` gives a rule (picked applications or the system mix, Linux). Listing and
//! pairing open nothing; logs carry device names, the chosen mode and counts, ids only as
//! `camera::id_hash`.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use flaxative_capture as capture;
use flaxative_capture::camera::format::{Mode, StreamMode, choose_for_stream};
use flaxative_capture::camera::{
    CameraCapturer, CameraChoice, CameraDevice, CameraError, CameraOutput, CameraSink, id_hash,
};
use flaxative_capture::{
    AudioSink, CaptureError, CaptureOutput, CaptureSink, ScreenCapturer, StreamAudioCapturer,
    StreamAudioFrame,
};
use flaxative_core::CoreEvent;
use flaxative_core::voice::camera::own::preview_error_text;
use flaxative_core::voice::stream::device::NO_READABLE_FORMAT;
use flaxative_core::voice::{
    AppMatch, AudioMode, AudioNode, AudioRule, CaptureCapabilities, CaptureCommand, CaptureEvent,
    CaptureSourceInfo, CaptureSources, CaptureTarget, DeviceId, EndReason, SourceChoice,
    SourceKind,
};
use flaxative_video::{FrameBus, VideoFrame, VideoKey};
use flaxative_voice::VoiceHandle;

use crate::audio_rt::Sink;

/// The screen, stream audio and capture device capture the runtime uses for screen share.
///
/// By default ([`Runtime`](crate::Runtime) without
/// [`with_capture_backend`](crate::Runtime::with_capture_backend)): with `--devserver` or
/// `--capture-fake`, the fake backends (a test pattern and a tone, and the fake cameras of
/// the camera's control as the devices); otherwise this OS's ([`CaptureBackend::system`]).
pub struct CaptureBackend {
    screen: Box<dyn ScreenCapturer>,
    audio: Box<dyn StreamAudioCapturer>,
    /// A second camera capturer, for a capture device streamed as the share (Capture card
    /// spec §3); the camera runtime has its own.
    device: Box<dyn CameraCapturer>,
    info: CaptureInfo,
}

impl std::fmt::Debug for CaptureBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CaptureBackend")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

/// What a [`CaptureBackend`] is, for `--debug-info`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureInfo {
    /// The screen capture backend, or why there is none (`unavailable: …`).
    pub screen: String,
    /// The stream audio backend, or why there is none.
    pub audio: String,
    /// Sources are listed for the in-app picker (otherwise the system's picker is used).
    pub in_app_picker: bool,
    /// One application's sound can be captured.
    pub window_audio: bool,
    /// The capture device back end of a device share (Capture card spec §3), or why there
    /// is none.
    pub device: String,
}

impl CaptureBackend {
    /// Captures with `screen` and `audio`, named `screen_name` and `audio_name` in the debug
    /// information. No capture device can be streamed until
    /// [`with_device`](Self::with_device) gives one.
    pub fn new(
        screen: Box<dyn ScreenCapturer>,
        audio: Box<dyn StreamAudioCapturer>,
        screen_name: impl Into<String>,
        audio_name: impl Into<String>,
    ) -> Self {
        let capabilities = screen.capabilities();
        Self {
            info: CaptureInfo {
                screen: screen_name.into(),
                audio: audio_name.into(),
                in_app_picker: capabilities.in_app_picker,
                window_audio: capabilities.window_audio,
                device: format!("unavailable: {NO_DEVICE_BACKEND}"),
            },
            screen,
            audio,
            device: Box::new(capture::Unsupported::new(NO_DEVICE_BACKEND)),
        }
    }

    /// Streams capture devices with `device`, named `name` in the debug information. Making
    /// a capturer opens nothing; it is opened by a preview or a share of a device.
    #[must_use]
    pub fn with_device(mut self, device: Box<dyn CameraCapturer>, name: impl Into<String>) -> Self {
        self.device = device;
        self.info.device = name.into();
        self
    }

    /// This OS's backends: libwebrtc's desktop capturer (the ScreenCast portal on Wayland,
    /// X11, WGC/DXGI on Windows) and PipeWire or WASAPI process loopback for the sound, and
    /// a second camera back end for capture devices (V4L2, Media Foundation). A backend that
    /// cannot work here fails every start with the reason, which the debug information
    /// shows. Real capture devices refuse to open under `FLUXER_CAMERA_FORBID`.
    #[must_use]
    pub fn system() -> Self {
        let (screen, screen_name) = system_screen();
        let (audio, audio_name) = system_audio();
        Self::new(screen, audio, screen_name, audio_name)
            .with_device(capture::camera::default_camera(), SYSTEM_DEVICE_NAME)
    }

    /// The fake backends (feature `capture-fake`): a moving test pattern and a 440 Hz tone,
    /// scripted through `control`, and fake cameras of their own as the capture devices.
    #[cfg(feature = "capture-fake")]
    #[must_use]
    pub fn fake(control: capture::fake::FakeCaptureControl) -> Self {
        Self::fake_with_devices(control, capture::camera::fake::FakeCameraControl::new())
    }

    /// [`fake`](Self::fake) whose capture devices are the fake cameras of `devices`: give it
    /// the camera's control, and a device open as the camera is `Busy` to the share (and
    /// the other way round), as a real device is.
    #[cfg(feature = "capture-fake")]
    #[must_use]
    pub fn fake_with_devices(
        control: capture::fake::FakeCaptureControl,
        devices: capture::camera::fake::FakeCameraControl,
    ) -> Self {
        Self::new(
            Box::new(capture::fake::FakeScreenCapturer::new(control.clone())),
            Box::new(capture::fake::FakeAudioCapturer::new(control)),
            "fake (test pattern)",
            "fake (440 Hz tone)",
        )
        .with_device(
            Box::new(capture::camera::fake::FakeCamera::new(devices)),
            "fake (camera test pattern)",
        )
    }

    /// A backend that cannot capture, saying why.
    #[must_use]
    pub fn unsupported(reason: &str) -> Self {
        Self::new(
            Box::new(capture::Unsupported::new(reason)),
            Box::new(capture::Unsupported::new(reason)),
            format!("unavailable: {reason}"),
            format!("unavailable: {reason}"),
        )
        .with_device(
            Box::new(capture::Unsupported::new(reason)),
            format!("unavailable: {reason}"),
        )
    }

    /// What this backend is.
    #[must_use]
    pub fn info(&self) -> CaptureInfo {
        self.info.clone()
    }
}

/// Why [`CaptureBackend::new`] streams no capture device.
const NO_DEVICE_BACKEND: &str = "no capture device back end";

/// The name of this OS's capture device back end (the camera's).
const SYSTEM_DEVICE_NAME: &str = if cfg!(target_os = "linux") {
    "V4L2"
} else if cfg!(windows) {
    "Media Foundation"
} else {
    "none"
};

fn unavailable(error: &CaptureError) -> String {
    match error {
        CaptureError::Unsupported(reason) => format!("unavailable: {reason}"),
        other => format!("unavailable: {other}"),
    }
}

#[cfg(target_os = "linux")]
fn system_screen() -> (Box<dyn ScreenCapturer>, String) {
    match capture::DesktopScreenCapturer::new() {
        Ok(capturer) => {
            let name = match capturer.session() {
                Some(capture::DisplaySession::Wayland) => "desktop (libwebrtc, ScreenCast portal)",
                Some(capture::DisplaySession::X11) => "desktop (libwebrtc, X11)",
                None => "desktop (libwebrtc)",
            };
            (Box::new(capturer), name.to_owned())
        }
        Err(error) => (
            Box::new(capture::Unsupported::new(error.to_string())),
            unavailable(&error),
        ),
    }
}

#[cfg(windows)]
fn system_screen() -> (Box<dyn ScreenCapturer>, String) {
    match capture::DesktopScreenCapturer::new() {
        Ok(capturer) => (
            Box::new(capturer),
            "desktop (libwebrtc, WGC/DXGI)".to_owned(),
        ),
        Err(error) => (
            Box::new(capture::Unsupported::new(error.to_string())),
            unavailable(&error),
        ),
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn system_screen() -> (Box<dyn ScreenCapturer>, String) {
    let reason = "no screen capture backend in this build";
    (
        Box::new(capture::Unsupported::new(reason)),
        format!("unavailable: {reason}"),
    )
}

#[cfg(target_os = "linux")]
fn system_audio() -> (Box<dyn StreamAudioCapturer>, String) {
    match capture::pipewire_audio::PipeWireAudioCapturer::new() {
        Ok(capturer) => (Box::new(capturer), "PipeWire".to_owned()),
        Err(error) => (
            Box::new(capture::Unsupported::new(error.to_string())),
            unavailable(&error),
        ),
    }
}

#[cfg(windows)]
fn system_audio() -> (Box<dyn StreamAudioCapturer>, String) {
    match capture::wasapi::unsupported_reason() {
        None => (
            Box::new(capture::wasapi::WasapiAudioCapturer::new()),
            "WASAPI process loopback".to_owned(),
        ),
        Some(reason) => (
            Box::new(capture::Unsupported::new(reason.clone())),
            format!("unavailable: {reason}"),
        ),
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn system_audio() -> (Box<dyn StreamAudioCapturer>, String) {
    let reason = "no stream audio backend in this build";
    (
        Box::new(capture::Unsupported::new(reason)),
        format!("unavailable: {reason}"),
    )
}

/// What the worker is asked.
enum Message {
    /// The store's command, with the box and rate a device preview captures at (the stream
    /// quality of a device share; read by `PreviewDevice(Some(_))` only).
    Command(CaptureCommand, CaptureTarget),
    /// The camera list or the audio input list changed: pair them again.
    Pair {
        videos: Vec<CameraDevice>,
        inputs: Vec<(String, String)>,
    },
    /// An account logged in: say whether there is an in-app picker.
    Capabilities,
    /// The stream audio session started as the `n`th ended by itself (its backend's
    /// `on_lost`, #225.4).
    AudioLost(u64, String),
    /// Close everything and end. The worker answers on the sender once it has.
    Shutdown(mpsc::Sender<()>),
}

/// The running capture worker.
pub(crate) struct CaptureRuntime {
    messages: Option<mpsc::Sender<Message>>,
    thread: Option<JoinHandle<()>>,
}

impl CaptureRuntime {
    /// Starts the worker over `backend`, or over [`CaptureBackend::system`], made on the
    /// worker's thread (asking PipeWire and the display server takes a moment). Frames go to
    /// `voice` and `bus`, reports to `sink`.
    pub(crate) fn start(
        backend: Option<CaptureBackend>,
        voice: Arc<VoiceHandle>,
        bus: FrameBus,
        sink: Sink,
    ) -> Self {
        let (messages, receiver) = mpsc::channel();
        let own = messages.clone();
        let thread = std::thread::Builder::new()
            .name("flaxative-capture-worker".to_owned())
            .spawn(move || {
                let backend = backend.unwrap_or_else(CaptureBackend::system);
                tracing::debug!(
                    screen = %backend.info.screen,
                    audio = %backend.info.audio,
                    device = %backend.info.device,
                    "screen share: capture backends"
                );
                let worker = Worker {
                    screen: backend.screen,
                    audio: backend.audio,
                    device: backend.device,
                    voice,
                    bus,
                    sink,
                    fps: Arc::new(AtomicU32::new(1)),
                    capturing: false,
                    audio_running: false,
                    audio_session: 0,
                    own,
                    open_device: None,
                    target: None,
                    source_ids: Vec::new(),
                    listing_failure_logged: false,
                };
                worker.run(&receiver);
            })
            .map_err(|error| tracing::error!(%error, "cannot start the capture worker"))
            .ok();
        Self {
            messages: Some(messages),
            thread,
        }
    }

    /// Hands a command of the store to the worker; commands are carried out in order.
    /// `device_target` is the box and rate of a device share as the settings are now: what
    /// a device preview (`PreviewDevice(Some(_))`) captures at, so that going live keeps
    /// its capture.
    pub(crate) fn execute(&self, command: CaptureCommand, device_target: CaptureTarget) {
        log_command(&command);
        self.send(Message::Command(command, device_target));
    }

    /// Pairs every video device with the audio input of the same physical device (Capture
    /// card spec §5.1) on the worker, which reports `CaptureEvent::DevicePairs`. Opens
    /// nothing. `inputs` are the audio engine's `(id, name)`.
    pub(crate) fn pair(&self, videos: Vec<CameraDevice>, inputs: Vec<(String, String)>) {
        self.send(Message::Pair { videos, inputs });
    }

    /// Tells the store, if the backend has no in-app picker (Wayland: the portal's picker),
    /// that it has none, so that the share menus offer "Share a capture device…" before the
    /// session's first share attempt. Called when an account logs in (the store keeps the
    /// capture's report only while one is, and forgets it at a log-out). Lists nothing, asks
    /// no portal, opens no device.
    pub(crate) fn report_capabilities(&self) {
        self.send(Message::Capabilities);
    }

    fn send(&self, message: Message) {
        if let Some(messages) = &self.messages
            && messages.send(message).is_err()
        {
            tracing::warn!("the capture worker has stopped; a capture command was lost");
        }
    }

    /// Stops every capture and closes the capture device, then ends the worker; returns once
    /// the device is closed. Called by the runtime's shutdown and by `Drop`. Idempotent.
    pub(crate) fn shutdown(&mut self) {
        if let Some(messages) = self.messages.take() {
            let (done, closed) = mpsc::channel();
            if messages.send(Message::Shutdown(done)).is_ok() {
                // The worker answers once everything is closed; it is gone if it cannot.
                let _ = closed.recv();
            }
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for CaptureRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn log_command(command: &CaptureCommand) {
    match command {
        CaptureCommand::Start {
            source,
            target,
            audio,
        } => tracing::info!(
            source = ?source,
            max_width = target.max_width,
            max_height = target.max_height,
            fps = target.fps,
            audio = audio.is_some(),
            "screen share: capture start requested"
        ),
        CaptureCommand::Stop => tracing::info!("screen share: capture stop requested"),
        // `CaptureCommand`'s `Debug` prints device ids as short hashes.
        other => tracing::debug!(command = ?other, "screen share: capture command"),
    }
}

/// The capture device that is open: for the picker's preview, or as the share's source.
struct OpenDevice {
    device: DeviceId,
    /// What the device offered when it was opened.
    modes: Vec<Mode>,
    /// The mode chosen for the target it was opened at.
    stream: StreamMode,
    session: Arc<DeviceSession>,
}

/// What a device session's sink and the worker share.
#[derive(Default)]
struct DeviceSession {
    /// Frames go to the share (the room and `LocalCapture`), not to the preview's key. Read
    /// for every frame; written under `state`.
    live: AtomicBool,
    state: Mutex<SessionState>,
}

#[derive(Default)]
struct SessionState {
    live: bool,
    /// What the device delivers, once it said so: width, height, rate.
    started: Option<(u32, u32, u32)>,
    /// The device went away; the session is over.
    ended: bool,
}

impl DeviceSession {
    fn new(live: bool) -> Arc<Self> {
        let session = Self::default();
        session.live.store(live, Ordering::SeqCst);
        session.lock().live = live;
        Arc::new(session)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SessionState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Frames go to the share from now on; what the device delivers, if it said so already
    /// (else its sink reports it as a share's start when it does).
    fn go_live(&self) -> Option<(u32, u32, u32)> {
        let mut state = self.lock();
        state.live = true;
        self.live.store(true, Ordering::SeqCst);
        state.started
    }

    fn is_live(&self) -> bool {
        self.live.load(Ordering::SeqCst)
    }

    fn has_ended(&self) -> bool {
        self.lock().ended
    }
}

/// Owns the backends on the worker thread.
struct Worker {
    screen: Box<dyn ScreenCapturer>,
    audio: Box<dyn StreamAudioCapturer>,
    /// The capture device back end (a camera capturer of the share's own).
    device: Box<dyn CameraCapturer>,
    voice: Arc<VoiceHandle>,
    bus: FrameBus,
    sink: Sink,
    /// The frame rate frames are handed on at; read by the frame sinks.
    fps: Arc<AtomicU32>,
    /// A screen or window session runs.
    capturing: bool,
    audio_running: bool,
    /// Counts the stream audio sessions started, so a loss of an earlier one is ignored.
    audio_session: u64,
    /// The worker's own queue, for what the backends report from their threads.
    own: mpsc::Sender<Message>,
    /// The capture device that is open, for the preview or the share.
    open_device: Option<OpenDevice>,
    /// The share's target, as the last start or update said: what a switch captures at.
    target: Option<CaptureTarget>,
    /// The sources whose thumbnails are on the bus.
    source_ids: Vec<String>,
    /// A failed audio target listing was logged at `info` already.
    listing_failure_logged: bool,
}

impl Worker {
    fn run(mut self, messages: &mpsc::Receiver<Message>) {
        let mut done = None;
        while let Ok(message) = messages.recv() {
            match message {
                Message::Command(command, device_target) => self.execute(command, device_target),
                Message::Pair { videos, inputs } => self.pair(&videos, &inputs),
                Message::Capabilities => self.report_no_in_app_picker(),
                Message::AudioLost(session, error) => self.audio_lost(session, &error),
                Message::Shutdown(answer) => {
                    done = Some(answer);
                    break;
                }
            }
        }
        self.stop();
        self.close_device();
        for id in std::mem::take(&mut self.source_ids) {
            self.bus.remove(&VideoKey::Source { id });
        }
        if let Some(done) = done {
            let _ = done.send(());
        }
    }

    fn report(&self, event: CaptureEvent) {
        (self.sink)(CoreEvent::Capture(event));
    }

    /// A backend without an in-app picker (Wayland: the portal's picker) says so, with no
    /// sources, so that the share menus offer "Share a capture device…" before the session's
    /// first share attempt (the Devices tab of the in-app picker is out of reach there). The
    /// capability is the backend's own: nothing is listed, no portal is asked and no device
    /// is opened. A backend with an in-app picker reports nothing, as before: its sources
    /// are listed when the picker opens.
    fn report_no_in_app_picker(&self) {
        let capabilities = core_capabilities(self.screen.capabilities());
        if capabilities.in_app_picker {
            return;
        }
        tracing::debug!("screen share: no in-app picker; the system's picker chooses");
        self.report(CaptureEvent::Sources(CaptureSources {
            sources: Vec::new(),
            capabilities,
        }));
    }

    fn execute(&mut self, command: CaptureCommand, device_target: CaptureTarget) {
        match command {
            CaptureCommand::ListSources { thumbnails } => self.list(thumbnails),
            CaptureCommand::Start {
                source: SourceChoice::Device(device),
                target,
                // A device starts without stream audio: the store opens its line input, or
                // gives a rule with an `Update`, once the share is live.
                audio: _,
            } => {
                self.stop();
                self.start_device(&device, target, true);
            }
            CaptureCommand::Start {
                source,
                target,
                audio,
            } => {
                self.close_device();
                self.start(&source, target, audio.as_ref());
            }
            CaptureCommand::Switch {
                source: SourceChoice::Device(device),
            } => {
                if !self.capturing && !self.device_is_live() {
                    return;
                }
                let Some(target) = self.target else {
                    return;
                };
                self.stop();
                self.start_device(&device, target, true);
            }
            CaptureCommand::Switch { source } => {
                if self.capturing {
                    // The next share's encoder order starts on this monitor's GPU (#229).
                    flaxative_voice::gpu::set_captured_display(capture::display_of(
                        &source_choice(&source),
                    ));
                    self.screen.switch(&source_choice(&source));
                } else if self.device_is_live()
                    && let Some(target) = self.target
                {
                    // From a device back to a screen or window: its sound follows with the
                    // store's `Update`.
                    self.stop_audio();
                    self.close_device();
                    self.start(&source, target, None);
                }
            }
            CaptureCommand::Update { target, audio } => {
                if self.device_is_live() {
                    self.update_audio(audio.as_ref());
                    self.update_device(target);
                    return;
                }
                if !self.capturing {
                    return;
                }
                self.target = Some(target);
                self.fps.store(target.fps.max(1), Ordering::Relaxed);
                self.screen.update(capture_target(target));
                self.update_audio(audio.as_ref());
            }
            CaptureCommand::Stop => {
                self.stop();
                if self.device_is_live() {
                    self.close_device();
                }
            }
            CaptureCommand::ListAudioTargets => {
                let answer = audio_targets(self.audio.as_mut(), &mut self.listing_failure_logged);
                self.report(answer);
            }
            CaptureCommand::PreviewDevice(Some(device)) => {
                if self.device_is_live() {
                    // One capture device at a time: the share's holds the capturer.
                    tracing::info!(
                        device = %id_hash(&device.0),
                        "screen share: a device is streamed; no preview of another"
                    );
                    return;
                }
                self.start_device(&device, device_target, false);
            }
            CaptureCommand::PreviewDevice(None) => {
                if !self.device_is_live() {
                    self.close_device();
                }
            }
        }
    }

    fn list(&mut self, thumbnails: bool) {
        let capabilities = core_capabilities(self.screen.capabilities());
        let sources = match self.screen.list_sources(thumbnails) {
            Ok(sources) => sources,
            Err(error) => {
                tracing::info!(%error, "screen share: no sources to list");
                Vec::new()
            }
        };
        let mut ids = Vec::with_capacity(sources.len());
        let mut infos = Vec::with_capacity(sources.len());
        for source in sources {
            if let Some(thumbnail) = source.thumbnail {
                self.bus.publish(
                    VideoKey::Source {
                        id: source.id.clone(),
                    },
                    thumbnail,
                );
                ids.push(source.id.clone());
            }
            infos.push(CaptureSourceInfo {
                id: source.id,
                kind: match source.kind {
                    capture::SourceKind::Screen => SourceKind::Screen,
                    capture::SourceKind::Window => SourceKind::Window,
                    capture::SourceKind::SystemPicker => SourceKind::SystemPicker,
                },
                title: source.title,
                app_name: source.app_name,
                pid: source.pid,
                hints: flaxative_core::voice::WindowHints {
                    size: source.hints.size,
                    fullscreen: source.hints.fullscreen,
                    minimized: source.hints.minimized,
                    active: source.hints.active,
                },
            });
        }
        for gone in self.source_ids.iter().filter(|id| !ids.contains(id)) {
            self.bus.remove(&VideoKey::Source { id: gone.clone() });
        }
        self.source_ids = ids;
        self.report(CaptureEvent::Sources(CaptureSources {
            sources: infos,
            capabilities,
        }));
    }

    fn start(&mut self, source: &SourceChoice, target: CaptureTarget, audio: Option<&AudioRule>) {
        if self.capturing {
            // The store never starts twice; a session left over must not block this one.
            self.stop();
        }
        self.target = Some(target);
        self.fps.store(target.fps.max(1), Ordering::Relaxed);
        // The share's encoder order starts on the GPU that drives this monitor (#229).
        flaxative_voice::gpu::set_captured_display(capture::display_of(&source_choice(source)));
        let sink = frame_sink(
            Arc::clone(&self.voice),
            self.bus.clone(),
            Arc::clone(&self.sink),
            Arc::clone(&self.fps),
        );
        match self
            .screen
            .start(&source_choice(source), capture_target(target), sink)
        {
            Ok(()) => {
                self.capturing = true;
                if let Some(rule) = audio {
                    self.start_audio(rule);
                }
            }
            Err(CaptureError::Cancelled) => self.report(CaptureEvent::Ended {
                reason: EndReason::Cancelled,
            }),
            Err(error) => {
                tracing::warn!(%error, "screen share: the capture did not start");
                self.report(CaptureEvent::Error(error.to_string()));
            }
        }
    }

    /// Brings the stream audio of the running share in line with the store's rule.
    fn update_audio(&mut self, rule: Option<&AudioRule>) {
        match rule {
            None => self.stop_audio(),
            Some(rule) if self.audio_running => {
                if let Err(error) = self.audio.set_rule(&audio_rule(rule)) {
                    // Never leave a previous device route (possibly the whole system)
                    // running after the user narrowed the selection.
                    if self.device_is_live() {
                        self.audio_lost(self.audio_session, &error.to_string());
                    } else {
                        tracing::warn!(%error, "screen share: the stream audio rule failed");
                    }
                }
            }
            Some(rule) => self.start_audio(rule),
        }
    }

    fn start_audio(&mut self, rule: &AudioRule) {
        self.audio_session += 1;
        let session = self.audio_session;
        let own = self.own.clone();
        self.audio.on_lost(Arc::new(move |error| {
            // The worker is gone: nothing listens any more.
            let _ = own.send(Message::AudioLost(session, error.to_string()));
        }));
        let voice = Arc::clone(&self.voice);
        let sink: AudioSink = Box::new(move |frame: StreamAudioFrame| {
            voice.push_screen_audio(&frame.samples);
        });
        // The client's own sound (chimes, other people) never goes into the stream.
        match self
            .audio
            .start(&audio_rule(rule), std::process::id(), sink)
        {
            Ok(()) => {
                tracing::info!("screen share: stream audio capture started");
                self.audio_running = true;
            }
            // The store tells the sharer, and ends the share unless it is a device's.
            Err(error) => {
                tracing::warn!(%error, "screen share: the stream audio did not start");
                self.report(CaptureEvent::AudioFailed(error.to_string()));
            }
        }
    }

    /// The running stream audio session ended by itself (#225.4: its sink or the audio
    /// server went away): it is let go of and the store is told as if it had not started,
    /// so an application share falls back to the system's sound, a device share goes on
    /// without sound and any other share ends and says so. A loss of an earlier session is
    /// ignored.
    fn audio_lost(&mut self, session: u64, error: &str) {
        if session != self.audio_session || !self.audio_running {
            return;
        }
        tracing::warn!(%error, "screen share: the stream audio was lost");
        self.stop_audio();
        self.report(CaptureEvent::AudioFailed(error.to_owned()));
    }

    fn stop_audio(&mut self) {
        if self.audio_running {
            self.audio.stop();
            self.audio_running = false;
        }
    }

    /// Stops the screen or window session and its sound, if any.
    fn stop(&mut self) {
        self.stop_audio();
        // Stopped even when it ended by itself: the backend may hold its thread.
        self.screen.stop();
        let was_capturing = std::mem::replace(&mut self.capturing, false);
        if was_capturing || !self.device_is_live() {
            self.bus.remove(&VideoKey::LocalCapture);
        }
    }

    /// The open capture device is the share's source.
    fn device_is_live(&self) -> bool {
        self.open_device
            .as_ref()
            .is_some_and(|open| open.session.is_live())
    }

    /// Opens `device` at the stream mode for `target`: for the share (`live`) or for the
    /// picker's preview. A share of the device the preview has open at the same mode keeps
    /// that capture (Capture card spec §3). Failures are reported as a capture's.
    fn start_device(&mut self, device: &DeviceId, target: CaptureTarget, live: bool) {
        if live {
            self.target = Some(target);
            self.fps.store(target.fps.max(1), Ordering::Relaxed);
        }
        if let Some(open) = &self.open_device
            && open.device == *device
            && !open.session.has_ended()
            && choose_for_stream(&open.modes, target.max_width, target.max_height, target.fps)
                == Some(open.stream)
        {
            if open.session.is_live() == live {
                return;
            }
            if live {
                tracing::info!(
                    device = %id_hash(&device.0),
                    "screen share: the previewed device goes live"
                );
                self.bus.remove(&VideoKey::DevicePreview);
                if let Some((width, height, fps)) = open.session.go_live() {
                    self.report(CaptureEvent::DeviceMode { width, height, fps });
                    self.report(CaptureEvent::Started { width, height });
                }
                return;
            }
        }
        self.close_device();
        let choice = CameraChoice::Device(device.0.clone());
        let hash = id_hash(&device.0);
        // Opens the device to ask it, without streaming (the person selected it).
        let modes = match self.device.modes(&choice) {
            Ok(modes) => modes,
            Err(error) => {
                tracing::warn!(device = %hash, %error, "screen share: the device's modes could not be read");
                self.device_failed(live, &error);
                return;
            }
        };
        let Some(stream) =
            choose_for_stream(&modes, target.max_width, target.max_height, target.fps)
        else {
            tracing::warn!(
                device = %hash,
                modes = modes.len(),
                "screen share: the device has no mode the capture can read"
            );
            if live {
                self.report(CaptureEvent::Error(NO_READABLE_FORMAT.to_owned()));
            }
            return;
        };
        let wanted = capture::camera::CameraTarget {
            width: stream.target.width,
            height: stream.target.height,
            fps: stream.target.fps,
        };
        tracing::info!(
            device = %hash,
            layout = ?stream.mode.layout,
            width = stream.mode.width,
            height = stream.mode.height,
            fps = stream.mode.interval.rounded_fps(),
            target_width = wanted.width,
            target_height = wanted.height,
            target_fps = wanted.fps,
            live,
            "screen share: capture device mode chosen"
        );
        let session = DeviceSession::new(live);
        let sink = device_sink(
            Arc::clone(&session),
            Arc::clone(&self.voice),
            self.bus.clone(),
            Arc::clone(&self.sink),
            Arc::clone(&self.fps),
        );
        match self.device.start(&choice, wanted, sink) {
            Ok(()) => {
                tracing::info!(device = %hash, live, "screen share: capture device opened");
                self.open_device = Some(OpenDevice {
                    device: device.clone(),
                    modes,
                    stream,
                    session,
                });
            }
            Err(error) => {
                tracing::warn!(device = %hash, %error, "screen share: the capture device did not start");
                self.device_failed(live, &error);
            }
        }
    }

    /// A device that could not be opened: a share of it does not start, with the camera's
    /// sentence for the failure, "device" for "camera" (Capture card spec §6); a preview
    /// shows no picture.
    fn device_failed(&self, live: bool, error: &CameraError) {
        if live {
            self.report(CaptureEvent::Error(device_failure_text(error)));
        } else {
            self.report(CaptureEvent::Stalled);
        }
    }

    /// A live device share's new target: another mode reopens the device (the store hears
    /// its start again), the same one only changes the rate frames are handed on at.
    fn update_device(&mut self, target: CaptureTarget) {
        self.target = Some(target);
        self.fps.store(target.fps.max(1), Ordering::Relaxed);
        let Some(open) = &self.open_device else {
            return;
        };
        let wanted =
            choose_for_stream(&open.modes, target.max_width, target.max_height, target.fps);
        if wanted != Some(open.stream) {
            let device = open.device.clone();
            self.close_device();
            self.start_device(&device, target, true);
        }
    }

    /// Closes the capture device, if open, and takes its frames off the bus.
    fn close_device(&mut self) {
        let Some(open) = self.open_device.take() else {
            return;
        };
        let live = open.session.is_live();
        // Closes the device and drops the sink before it returns: no frame comes after.
        self.device.stop();
        tracing::info!(device = %id_hash(&open.device.0), live, "screen share: capture device closed");
        self.bus.remove(if live {
            &VideoKey::LocalCapture
        } else {
            &VideoKey::DevicePreview
        });
    }

    /// Reports which audio input belongs to which video device. Opens nothing.
    fn pair(&self, videos: &[CameraDevice], inputs: &[(String, String)]) {
        let pairs: Vec<(DeviceId, String)> = videos
            .iter()
            .filter_map(|video| {
                capture::camera::pair::paired_input(video, inputs)
                    .map(|input| (DeviceId(video.id.clone()), input))
            })
            .collect();
        tracing::debug!(
            videos = videos.len(),
            inputs = inputs.len(),
            pairs = pairs.len(),
            "screen share: capture devices paired with audio inputs"
        );
        self.report(CaptureEvent::DevicePairs(pairs));
    }
}

/// The camera's sentence for a device that could not be opened, "device" for "camera".
fn device_failure_text(error: &CameraError) -> String {
    preview_error_text(&crate::camera_rt::failure(error)).replace("camera", "device")
}

/// The sink of a capture device's session: while live, frames to the room and the own tile
/// (at most at the share's rate) and the share's reports; for the preview, frames to the
/// preview's key only. Runs on the back end's thread.
fn device_sink(
    session: Arc<DeviceSession>,
    voice: Arc<VoiceHandle>,
    bus: FrameBus,
    sink: Sink,
    fps: Arc<AtomicU32>,
) -> CameraSink {
    let mut gate = FrameGate::default();
    Box::new(move |output| match output {
        CameraOutput::Frame(frame) => {
            if session.is_live() {
                if gate.admit(Instant::now(), fps.load(Ordering::Relaxed)) {
                    hand_on(&voice, &bus, frame);
                }
            } else {
                bus.publish(VideoKey::DevicePreview, frame);
            }
        }
        CameraOutput::Started { width, height, fps } => {
            let live = {
                let mut state = session.lock();
                state.started = Some((width, height, fps));
                state.live
            };
            tracing::info!(
                width,
                height,
                fps,
                live,
                "screen share: capture device started"
            );
            sink(CoreEvent::Capture(CaptureEvent::DeviceMode {
                width,
                height,
                fps,
            }));
            if live {
                sink(CoreEvent::Capture(CaptureEvent::Started { width, height }));
            }
        }
        CameraOutput::Stalled => {
            tracing::info!("screen share: no picture from the capture device");
            sink(CoreEvent::Capture(CaptureEvent::Stalled));
        }
        CameraOutput::Resumed => {
            tracing::info!("screen share: the capture device delivers again");
            sink(CoreEvent::Capture(CaptureEvent::Resumed));
        }
        CameraOutput::Ended(end) => {
            let live = {
                let mut state = session.lock();
                state.ended = true;
                state.live
            };
            tracing::info!(?end, live, "screen share: the capture device ended");
            if live {
                bus.remove(&VideoKey::LocalCapture);
                // As any share whose source closed (Capture card spec §6).
                sink(CoreEvent::Capture(CaptureEvent::Ended {
                    reason: EndReason::SourceClosed,
                }));
            } else {
                bus.remove(&VideoKey::DevicePreview);
                sink(CoreEvent::Capture(CaptureEvent::Stalled));
            }
        }
        // A frame that did not decode, …: the session goes on (no frame data, no device name,
        // no path). At `warn`, as the camera's (#1262).
        CameraOutput::Error(error) => {
            tracing::warn!(%error, "screen share: capture device error");
        }
    })
}

/// The answer to `CaptureCommand::ListAudioTargets`: the backend's routable audio nodes
/// (PipeWire on Linux; the fake's under `--devserver`), or `None` when it has no such
/// listing (Windows, no PipeWire) or the listing failed, which hides the "Audio sources"
/// submenu. A failure is logged at `info` once (`failure_logged`), then at `debug`; the
/// nodes' properties (application names, process ids) are never logged.
fn audio_targets(audio: &mut dyn StreamAudioCapturer, failure_logged: &mut bool) -> CaptureEvent {
    match audio.list_targets() {
        Ok(targets) => {
            tracing::debug!(count = targets.len(), "screen share: audio targets listed");
            CaptureEvent::AudioTargets(Some(
                targets
                    .into_iter()
                    .map(|target| AudioNode(target.props))
                    .collect(),
            ))
        }
        Err(error) => {
            if *failure_logged {
                tracing::debug!(%error, "screen share: no audio targets");
            } else {
                *failure_logged = true;
                tracing::info!(%error, "screen share: no audio targets to list");
            }
            CaptureEvent::AudioTargets(None)
        }
    }
}

/// The sink of a capture session: frames to the room and the own tile, reports to the
/// store. Runs on the backend's thread.
fn frame_sink(
    voice: Arc<VoiceHandle>,
    bus: FrameBus,
    sink: Sink,
    fps: Arc<AtomicU32>,
) -> CaptureSink {
    let mut gate = FrameGate::default();
    Box::new(move |output| match output {
        CaptureOutput::Frame(frame) => {
            if gate.admit(Instant::now(), fps.load(Ordering::Relaxed)) {
                hand_on(&voice, &bus, frame);
            }
        }
        CaptureOutput::Started { width, height } => {
            tracing::info!(width, height, "screen share: capture started");
            sink(CoreEvent::Capture(CaptureEvent::Started { width, height }));
        }
        CaptureOutput::Stalled => sink(CoreEvent::Capture(CaptureEvent::Stalled)),
        CaptureOutput::Resumed => sink(CoreEvent::Capture(CaptureEvent::Resumed)),
        CaptureOutput::Ended(reason) => {
            tracing::info!(?reason, "screen share: the capture ended");
            bus.remove(&VideoKey::LocalCapture);
            sink(CoreEvent::Capture(CaptureEvent::Ended {
                reason: end_reason(reason),
            }));
        }
        CaptureOutput::Error(error) => {
            tracing::warn!(%error, "screen share: the capture reported an error");
        }
    })
}

fn hand_on(voice: &VoiceHandle, bus: &FrameBus, frame: VideoFrame) {
    // Both are reference counts of the same planes.
    bus.publish(VideoKey::LocalCapture, frame.clone());
    voice.push_video(frame);
}

/// Lets frames through at most at a frame rate: one per interval, with a little slack for
/// a capture clock that ticks slightly early.
#[derive(Debug, Default)]
pub(crate) struct FrameGate {
    last: Option<Instant>,
}

impl FrameGate {
    /// How early a frame may come and still count for its interval.
    const SLACK: Duration = Duration::from_millis(2);

    /// Whether a frame arriving at `now` is handed on at `fps`.
    pub(crate) fn admit(&mut self, now: Instant, fps: u32) -> bool {
        let interval = Duration::from_secs(1) / fps.max(1);
        let due = self
            .last
            .is_none_or(|last| now.saturating_duration_since(last) + Self::SLACK >= interval);
        if due {
            self.last = Some(now);
        }
        due
    }
}

fn source_choice(source: &SourceChoice) -> capture::SourceChoice {
    match source {
        SourceChoice::Source(id) => capture::SourceChoice::Source(id.clone()),
        // Never reached: a device is not a screen capture (see `execute`); the system
        // picker is the harmless stand-in.
        SourceChoice::SystemPicker | SourceChoice::Device(_) => capture::SourceChoice::SystemPicker,
    }
}

fn capture_target(target: CaptureTarget) -> capture::CaptureTarget {
    capture::CaptureTarget {
        max_width: target.max_width,
        max_height: target.max_height,
        fps: target.fps,
    }
}

/// Whether this platform's capture backend routes property patterns (`AppMatch::Props`):
/// PipeWire does, WASAPI ignores them (audio spec §3.3).
const PROPS_ROUTED: bool = !cfg!(windows);

/// The store's rule in the capture crate's terms, field by field. Property patterns
/// (`AppMatch::Props`) and the exclude list go through unchanged where PipeWire routes them;
/// on Windows see [`convert_audio_rule`].
pub(crate) fn audio_rule(rule: &AudioRule) -> capture::AudioRule {
    convert_audio_rule(rule, PROPS_ROUTED)
}

/// [`audio_rule`] for a backend that does (`props_routed`) or does not route property
/// patterns. Without routing they are dropped, and a rule made only of them falls back to the
/// whole system: WASAPI refuses an application list without a process id, which would leave
/// the stream without sound.
fn convert_audio_rule(rule: &AudioRule, props_routed: bool) -> capture::AudioRule {
    let mode = match &rule.mode {
        AudioMode::System => capture::AudioMode::System,
        AudioMode::Applications(apps) => {
            let apps: Vec<_> = apps
                .iter()
                .filter_map(|app| match app {
                    AppMatch::Pid(pid) => Some(capture::AppMatch::Pid(*pid)),
                    AppMatch::Name(name) => Some(capture::AppMatch::Name(name.clone())),
                    AppMatch::Binary(binary) => Some(capture::AppMatch::Binary(binary.clone())),
                    AppMatch::Props(props) => {
                        props_routed.then(|| capture::AppMatch::Props(props.clone()))
                    }
                })
                .collect();
            if apps.is_empty() && !props_routed {
                capture::AudioMode::System
            } else {
                capture::AudioMode::Applications(apps)
            }
        }
    };
    capture::AudioRule {
        mode,
        only_speakers: rule.only_speakers,
        only_default_speakers: rule.only_default_speakers,
        ignore_devices: rule.ignore_devices,
        ignore_input_media: rule.ignore_input_media,
        ignore_virtual: rule.ignore_virtual,
        exclude: rule.exclude.clone(),
    }
}

fn core_capabilities(capabilities: capture::CaptureCapabilities) -> CaptureCapabilities {
    CaptureCapabilities {
        in_app_picker: capabilities.in_app_picker,
        window_audio: capabilities.window_audio,
    }
}

fn end_reason(reason: capture::EndReason) -> EndReason {
    match reason {
        capture::EndReason::SourceClosed => EndReason::SourceClosed,
        capture::EndReason::SessionEnded => EndReason::SessionEnded,
        capture::EndReason::Cancelled => EndReason::Cancelled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gate_passes_one_frame_per_interval() {
        let mut gate = FrameGate::default();
        let t0 = Instant::now();
        assert!(gate.admit(t0, 10));
        assert!(!gate.admit(t0 + Duration::from_millis(50), 10));
        assert!(
            gate.admit(t0 + Duration::from_millis(99), 10),
            "within the slack"
        );
        assert!(!gate.admit(t0 + Duration::from_millis(150), 10));
        assert!(gate.admit(t0 + Duration::from_millis(400), 10));
        // A capture at 30 fps handed on at 15.
        let mut gate = FrameGate::default();
        let passed = (0..30)
            .filter(|n| gate.admit(t0 + Duration::from_millis(n * 1000 / 30), 15))
            .count();
        assert_eq!(passed, 15);
    }

    #[test]
    fn rules_convert_field_by_field() {
        let rule = AudioRule {
            mode: AudioMode::Applications(vec![
                AppMatch::Pid(7),
                AppMatch::Name("Music".to_owned()),
                AppMatch::Binary("mpv".to_owned()),
            ]),
            only_speakers: false,
            only_default_speakers: true,
            ignore_devices: false,
            ignore_input_media: true,
            ignore_virtual: true,
            exclude: Vec::new(),
        };
        let converted = audio_rule(&rule);
        assert_eq!(
            converted.mode,
            capture::AudioMode::Applications(vec![
                capture::AppMatch::Pid(7),
                capture::AppMatch::Name("Music".to_owned()),
                capture::AppMatch::Binary("mpv".to_owned()),
            ])
        );
        assert!(!converted.only_speakers);
        assert!(converted.only_default_speakers);
        assert!(!converted.ignore_devices);
        assert!(converted.ignore_input_media);
        assert!(converted.ignore_virtual);
        assert_eq!(
            audio_rule(&AudioRule::default()),
            capture::AudioRule::default()
        );
    }

    fn props(pairs: &[(&str, &str)]) -> std::collections::BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn rules_convert_props_and_exclude() {
        let music = props(&[("application.name", "Music")]);
        let sink = props(&[("fluxer.target.objects", "alsa_output.usb")]);
        let browser = props(&[("application.process.binary", "firefox")]);
        let rule = AudioRule {
            mode: AudioMode::Applications(vec![
                AppMatch::Props(music.clone()),
                AppMatch::Pid(7),
                AppMatch::Props(sink.clone()),
            ]),
            exclude: vec![browser.clone()],
            ..AudioRule::default()
        };
        let converted = convert_audio_rule(&rule, true);
        assert_eq!(
            converted.mode,
            capture::AudioMode::Applications(vec![
                capture::AppMatch::Props(music.clone()),
                capture::AppMatch::Pid(7),
                capture::AppMatch::Props(sink),
            ])
        );
        assert_eq!(converted.exclude, vec![browser.clone()]);
        // A rule of property patterns alone stays one: PipeWire routes them.
        let only_props = AudioRule {
            mode: AudioMode::Applications(vec![AppMatch::Props(music.clone())]),
            ..AudioRule::default()
        };
        assert_eq!(
            convert_audio_rule(&only_props, true).mode,
            capture::AudioMode::Applications(vec![capture::AppMatch::Props(music)])
        );
        // The exclude list also travels with the whole system.
        let system = AudioRule {
            exclude: vec![browser.clone()],
            ..AudioRule::default()
        };
        let converted = audio_rule(&system);
        assert_eq!(converted.mode, capture::AudioMode::System);
        assert_eq!(converted.exclude, vec![browser]);
    }

    #[test]
    fn without_property_routing_props_alone_fall_back_to_system() {
        // WASAPI ignores property patterns (audio spec §3.3) and refuses an application list
        // without a process id, so on Windows a rule made only of them captures the system.
        let music = props(&[("application.name", "Music")]);
        let only_props = AudioRule {
            mode: AudioMode::Applications(vec![AppMatch::Props(music.clone())]),
            ..AudioRule::default()
        };
        assert_eq!(
            convert_audio_rule(&only_props, false).mode,
            capture::AudioMode::System
        );
        let mixed = AudioRule {
            mode: AudioMode::Applications(vec![AppMatch::Props(music.clone()), AppMatch::Pid(7)]),
            ..AudioRule::default()
        };
        assert_eq!(
            convert_audio_rule(&mixed, false).mode,
            capture::AudioMode::Applications(vec![capture::AppMatch::Pid(7)])
        );
        // With routing (PipeWire) the patterns go through unchanged.
        assert_eq!(
            convert_audio_rule(&only_props, true).mode,
            capture::AudioMode::Applications(vec![capture::AppMatch::Props(music)])
        );
        assert_eq!(
            audio_rule(&only_props),
            convert_audio_rule(&only_props, PROPS_ROUTED)
        );
    }

    #[test]
    fn list_audio_targets_answers_with_nodes() {
        let control = capture::fake::FakeCaptureControl::new();
        let firefox = props(&[
            ("media.class", "Stream/Output/Audio"),
            ("application.name", "Firefox"),
            ("application.process.id", "4242"),
        ]);
        let speakers = props(&[("media.class", "Audio/Sink"), ("node.name", "speakers")]);
        control.set_audio_targets(vec![
            capture::AudioTarget {
                props: firefox.clone(),
            },
            capture::AudioTarget {
                props: speakers.clone(),
            },
        ]);
        let mut audio = capture::fake::FakeAudioCapturer::new(control);
        let mut logged = false;
        assert_eq!(
            audio_targets(&mut audio, &mut logged),
            CaptureEvent::AudioTargets(Some(vec![AudioNode(firefox), AudioNode(speakers)]))
        );
        assert!(!logged, "a listing is not a failure");
    }

    #[test]
    fn unsupported_listing_answers_none() {
        let mut audio = capture::Unsupported::new("no PipeWire");
        let mut logged = false;
        assert_eq!(
            audio_targets(&mut audio, &mut logged),
            CaptureEvent::AudioTargets(None)
        );
        assert!(logged, "the first failure is logged");
        // Asked again: the same answer, and still logged only once.
        assert_eq!(
            audio_targets(&mut audio, &mut logged),
            CaptureEvent::AudioTargets(None)
        );
        assert!(logged);
    }

    #[test]
    fn an_unsupported_backend_says_why() {
        let backend = CaptureBackend::unsupported("no display");
        let info = backend.info();
        assert_eq!(info.screen, "unavailable: no display");
        assert!(!info.in_app_picker);
    }
}

//! The in-game overlay's runtime (Overlay spec §5.4, §8.4; Overlay plan Task 10): one thread
//! between the store and the overlay's window.
//!
//! [`OverlayRuntime::follow`] is called once per batch of the store's loop, next to the
//! snapshots' publish (#1083: a burst of events reduced in one batch is one change). It hands the thread what the presenter takes ([`flaxative_core::overlay::input`]:
//! the voice status snapshot, the overlay's settings and the visibility verdict), and only
//! when that changed. The thread is started lazily: the first time the overlay is switched on
//! during a call, or a preview is asked for ([`OverlayRuntime::execute`]); never at launch,
//! and never while the overlay is off.
//!
//! The thread holds the [`Presenter`], the clock, the decoded avatars, the renderer and the
//! surface, and is blocked on its channel between changes. It wakes for a new input, a
//! preview, an avatar that arrived, the surface's wake (its back end queued an event: a scale
//! or output change, a loss, the lock; #1062), or the presenter's next deadline (a join note
//! ending, a speaker's linger, the preview's end) — never on a timer of its own. What is queued when it
//! wakes is taken in at once, so a burst of snapshots is one change. On each wake it reads
//! what the surface reported, asks the presenter for the frame, and:
//!
//! - draws and presents it only when it differs from the frame on screen, or the scale, the
//!   transparency, an avatar of it or the chosen display changed; at most one present per 100 ms
//!   ([`COALESCE_MS`]): a change within 100 ms of the last present is shown 100 ms after it,
//!   with whatever is the latest frame then;
//! - hides the window (unmaps it) when the frame is `None`, and lets go of the window when
//!   the overlay is not wanted for good (the call left, the overlay switched off, the preview
//!   over); a new one is made when it is wanted again;
//! - reports what the store keeps as `CoreEvent::Overlay`: the availability (a back end and
//!   whether it keeps the window out of captures, or why none can) once per change, and the
//!   outputs; and the session's lock (logind on X11) as `SessionEvent::Locked` / `Unlocked`,
//!   hiding the window at once meanwhile;
//! - asks the surface to keep the window out of screen captures unless "Show in screen
//!   captures" is on.
//!
//! A fault never reaches the client or the call: each wake runs under `catch_unwind`; a panic
//! or a surface error drops the surface (its window goes with it), reports
//! `OverlayAvailability::Failed`, and the overlay stays off until the setting is switched off
//! and on. A surface reported lost is replaced at the next frame.
//!
//! The back end comes from [`SurfaceSource`]: the system's (`flaxative_platform::overlay::
//! system_overlay`; with `--no-overlay`, or on a desktop where none can work, the reason is
//! reported at once and nothing starts) or one the caller makes (the fake surface of
//! `--devserver` and the tests). Nothing here logs a name, an avatar or a pixel: the log has
//! the back end, sizes, counts and reasons.

use std::collections::HashSet;
use std::panic::{self, AssertUnwindSafe};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use flaxative_core::overlay::{
    HiddenBecause, OverlayAvailability, OverlayBackend, OverlayCommand, OverlayEvent, OverlayFrame,
    OverlaySettings, PREVIEW_MS, Presenter, PresenterInput, Unavailable, Verdict,
};
use flaxative_core::shell::{SessionEvent, ShellEvent};
use flaxative_core::{App, CoreEvent};
use flaxative_platform::overlay::{
    Choice, DEFAULT_MARGIN, DesktopFacts, OverlayBitmap, OverlayError, OverlayOptions,
    OverlaySurface, Placement, SurfaceEvent, choose, forbidden, system_overlay,
};
use flaxative_ui::images::{ImageLoader, LoadedImage};
use flaxative_ui::overlay::{self as content, Avatars};
use url::Url;

/// The shortest time between two presents, in milliseconds (spec §8.4: at most 10 a second).
pub const COALESCE_MS: u64 = 100;
/// How long [`OverlayRuntime::shutdown`] waits for the thread to hide the window and end.
pub const SHUTDOWN_LIMIT: Duration = Duration::from_secs(1);
/// How long [`OverlayRuntime::sync`] waits for the thread.
const SYNC_LIMIT: Duration = Duration::from_secs(10);
/// Avatar URLs being loaded or that failed, kept so that none is asked for twice; past this
/// many the list starts again.
const MAX_REQUESTED: usize = 256;
/// The reason reported after a panic. Fixed: a panic's own message could carry a name.
const FAULT: &str = "The overlay stopped after an internal error.";

/// Makes the overlay's surface, or says why none can be made.
pub type SurfaceFactory = Box<dyn FnMut() -> Result<Box<dyn OverlaySurface>, Unavailable> + Send>;

/// Where the overlay's surfaces come from.
pub enum SurfaceSource {
    /// The system's back end (`system_overlay`), with the command line's options.
    System(OverlayOptions),
    /// Made by the caller: the fake surface of `--devserver` and the tests.
    Custom(SurfaceFactory),
}

impl SurfaceSource {
    /// The system's back end; `no_overlay` is `--no-overlay`.
    #[must_use]
    pub const fn system(no_overlay: bool) -> Self {
        Self::System(OverlayOptions { no_overlay })
    }

    /// The fake surface (`--devserver`): it shows nothing and records what it is asked; the
    /// control sees it.
    #[cfg(feature = "devserver")]
    #[must_use]
    pub fn fake() -> (Self, flaxative_platform::overlay::fake::FakeOverlayControl) {
        let (first, control) = flaxative_platform::overlay::fake::FakeOverlay::new();
        let mut first = Some(first);
        let factory: SurfaceFactory = {
            let control = control.clone();
            Box::new(move || {
                let surface = first.take().unwrap_or_else(|| control.surface());
                Ok(Box::new(surface) as Box<dyn OverlaySurface>)
            })
        };
        (Self::Custom(factory), control)
    }

    /// Why no back end can work here, known from the environment alone (spec §6.4): the
    /// forbid switch, `--no-overlay`, a gamescope session, GNOME, no display. Connects to
    /// nothing. `None` for a caller's surfaces.
    #[must_use]
    pub fn precheck(&self) -> Option<Unavailable> {
        match self {
            Self::System(options) => match choose(&facts(options)) {
                Choice::Unavailable(reason) => Some(reason),
                Choice::Backend { .. } => None,
            },
            Self::Custom(_) => None,
        }
    }

    /// The back end, for the log: the one the environment points to (nothing is asked of
    /// the compositor), or "custom" for a caller's surfaces.
    fn describe(&self) -> String {
        match self {
            Self::System(options) => debug_backend(options),
            Self::Custom(_) => "custom".to_owned(),
        }
    }

    fn make(&mut self) -> Result<Box<dyn OverlaySurface>, Unavailable> {
        match self {
            Self::System(options) => system_overlay(options),
            Self::Custom(factory) => factory(),
        }
    }
}

/// The desktop's facts with the command line's options.
fn facts(options: &OverlayOptions) -> DesktopFacts {
    let mut facts = DesktopFacts::from_env();
    facts.forbidden |= forbidden();
    facts.no_overlay = options.no_overlay;
    facts
}

/// The `--debug-info` line: the back end the environment points to (the compositor is not
/// asked), or why there is none; then the stored overlay settings when there are some
/// (`settings`), and on Wayland what "Display: Automatic" means.
#[must_use]
pub fn debug_line(options: &OverlayOptions, settings: Option<&OverlaySettings>) -> String {
    let backend = debug_backend(options);
    let Some(settings) = settings else {
        return backend;
    };
    let mut line = format!(
        "{backend}; {}, show when {}, display {}, corner {}",
        if settings.enabled { "on" } else { "off" },
        settings.show_when.as_str(),
        display_name(settings.output.as_deref()),
        settings.corner.as_str(),
    );
    if backend == "layer-shell" && settings.output.as_deref().is_none_or(str::is_empty) {
        line.push_str(
            " (automatic: the output active when the panel is shown, the one with the active \
             window or the pointer)",
        );
    }
    line
}

/// "automatic", or the chosen output's name.
fn display_name(output: Option<&str>) -> &str {
    output
        .filter(|name| !name.is_empty())
        .unwrap_or("automatic")
}

/// The back end the environment points to, or why there is none.
fn debug_backend(options: &OverlayOptions) -> String {
    match choose(&facts(options)) {
        Choice::Backend {
            backend,
            experimental,
        } => {
            let name = match backend {
                OverlayBackend::LayerShell => "layer-shell",
                OverlayBackend::X11 => "x11",
                OverlayBackend::Windows => "windows",
                OverlayBackend::Fake => "fake",
            };
            if experimental {
                format!("{name} (experimental)")
            } else {
                name.to_owned()
            }
        }
        Choice::Unavailable(reason) => format!("none: {}", reason.sentence()),
    }
}

/// Draws a frame into a bitmap: `flaxative_ui::overlay::Renderer` in the client, a fake in the
/// tests. Made on the overlay's thread and kept there.
pub trait FrameRenderer {
    /// `frame` with `avatars`, at the output's `scale`, opaque when the surface cannot blend.
    fn render(
        &mut self,
        frame: &OverlayFrame,
        avatars: &Avatars,
        scale: f32,
        opaque: bool,
    ) -> content::OverlayBitmap;
}

/// Makes the renderer, on the overlay's thread.
pub type RendererFactory = Arc<dyn Fn() -> Box<dyn FrameRenderer> + Send + Sync>;

/// The overlay's time, in milliseconds from any start.
pub trait OverlayClock: Send + Sync {
    fn now_ms(&self) -> u64;

    /// Whether the thread waits for the presenter's deadlines by itself. A fake clock says no:
    /// the test moves it and wakes the thread ([`OverlayRuntime::tick`]).
    fn waits(&self) -> bool {
        true
    }
}

/// The clock of the client: milliseconds since it was made.
#[derive(Clone, Copy, Debug)]
pub struct SystemClock(Instant);

impl SystemClock {
    #[must_use]
    pub fn new() -> Self {
        Self(Instant::now())
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl OverlayClock for SystemClock {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.0.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}

/// Where the runtime's events go: the store's queue.
pub type OverlaySink = Arc<dyn Fn(CoreEvent) + Send + Sync>;

/// Reaches the overlay's thread from outside the store: a test that drives the whole client
/// with a fake clock (`Runtime::with_overlay_clock`) tells the thread the clock moved and waits
/// for it, as [`OverlayRuntime::tick`] and [`OverlayRuntime::sync`] do. Clones share it; it
/// does nothing while the thread does not run.
#[derive(Clone, Default)]
pub struct OverlayWaker(Arc<Mutex<Option<Sender<Msg>>>>);

impl std::fmt::Debug for OverlayWaker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OverlayWaker")
            .field("started", &self.is_started())
            .finish()
    }
}

impl OverlayWaker {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the overlay's thread runs.
    #[must_use]
    pub fn is_started(&self) -> bool {
        self.sender().is_some()
    }

    /// Tells the thread the clock moved (see [`OverlayRuntime::tick`]).
    pub fn tick(&self) {
        if let Some(tx) = self.sender() {
            let _ = tx.send(Msg::Tick);
        }
    }

    /// Waits (at most 10 s) until the thread has handled everything sent before (see
    /// [`OverlayRuntime::sync`]).
    pub fn sync(&self) {
        if let Some(tx) = self.sender() {
            sync_with(&tx);
        }
    }

    fn sender(&self) -> Option<Sender<Msg>> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, tx: Option<Sender<Msg>>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = tx;
    }
}

/// Sends a [`Msg::Sync`] and waits (at most [`SYNC_LIMIT`]) for its answer.
fn sync_with(tx: &Sender<Msg>) {
    let (reply, answer) = mpsc::channel();
    if tx.send(Msg::Sync(reply)).is_ok() {
        let _ = answer.recv_timeout(SYNC_LIMIT);
    }
}

/// What the overlay runtime works with.
pub struct OverlayServices {
    pub surfaces: SurfaceSource,
    pub renderer: RendererFactory,
    /// The window's image cache, for the avatars; `None` draws the default avatars only.
    pub images: Option<Arc<dyn ImageLoader>>,
    /// Where avatar loads run; `None` loads none.
    pub spawner: Option<tokio::runtime::Handle>,
    pub clock: Arc<dyn OverlayClock>,
    pub sink: OverlaySink,
}

/// What the thread is sent.
enum Msg {
    Input(Box<PresenterInput>),
    Preview,
    /// An avatar load ended: the picture, or `None` when it failed.
    Avatar(Url, Option<Arc<LoadedImage>>),
    /// The clock moved (a fake clock); look again.
    Tick,
    /// The surface queued events (its wake, #1062): read them.
    Surface,
    /// Answer once everything sent before is handled.
    Sync(Sender<()>),
    Shutdown,
}

/// The thread, once started.
struct Running {
    tx: Sender<Msg>,
    handle: JoinHandle<()>,
    /// Closed when the thread ends.
    done: Receiver<()>,
}

/// The overlay runtime: the store's side of the overlay's thread.
pub struct OverlayRuntime {
    /// Until the thread starts.
    services: Option<OverlayServices>,
    sink: Option<OverlaySink>,
    /// Never starts: no back end can work here, no renderer, or shut down.
    off: bool,
    running: Option<Running>,
    /// The last input followed.
    last: Option<PresenterInput>,
    /// Holds the thread's sender while it runs.
    waker: OverlayWaker,
}

impl OverlayRuntime {
    /// Ready to start its thread when the overlay is first wanted. With the system's back end
    /// on a desktop where none can work (or `--no-overlay`, or the forbid switch), reports the
    /// reason now and never starts.
    #[must_use]
    pub fn start(services: OverlayServices) -> Self {
        let sink = Arc::clone(&services.sink);
        if let Some(reason) = services.surfaces.precheck() {
            tracing::info!(?reason, "overlay: not available on this desktop");
            sink(CoreEvent::Overlay(OverlayEvent::Availability(
                OverlayAvailability::Unavailable(reason),
            )));
            return Self {
                services: None,
                sink: Some(sink),
                off: true,
                running: None,
                last: None,
                waker: OverlayWaker::new(),
            };
        }
        Self {
            services: Some(services),
            sink: Some(sink),
            off: false,
            running: None,
            last: None,
            waker: OverlayWaker::new(),
        }
    }

    /// A runtime that never shows anything and reports nothing (a client run without a
    /// renderer: the runtime's own tests).
    #[must_use]
    pub fn off() -> Self {
        Self {
            services: None,
            sink: None,
            off: true,
            running: None,
            last: None,
            waker: OverlayWaker::new(),
        }
    }

    /// Reaches the thread through `waker` from now on (tests with a fake clock).
    pub fn attach(&mut self, waker: OverlayWaker) {
        waker.set(self.running.as_ref().map(|running| running.tx.clone()));
        self.waker = waker;
    }

    /// Follows the store at the end of a batch of the store's loop (#1083).
    pub fn follow(&mut self, app: &App) {
        // Nothing to make while the overlay is off and the thread does not run: the
        // snapshot is not even looked at.
        let enabled = app
            .machine
            .settings
            .as_ref()
            .is_some_and(|settings| settings.overlay.enabled);
        if self.off || (self.running.is_none() && !enabled) {
            return;
        }
        self.follow_input(flaxative_core::overlay::input(app));
    }

    /// Follows the presenter's input; sends it to the thread only when it changed. Starts the
    /// thread when the overlay is on during a call.
    pub fn follow_input(&mut self, input: PresenterInput) {
        if self.off || self.last.as_ref() == Some(&input) {
            return;
        }
        let wanted = in_call(&input);
        self.last = Some(input.clone());
        if self.running.is_some() {
            self.send(Msg::Input(Box::new(input)));
        } else if wanted {
            self.ensure_started();
        }
    }

    /// Executes the store's command.
    pub fn execute(&mut self, command: OverlayCommand) {
        if self.off {
            tracing::debug!(?command, "overlay: off; nothing to do");
            return;
        }
        match command {
            OverlayCommand::Preview => {
                tracing::debug!("overlay: preview asked");
                self.ensure_started();
                self.send(Msg::Preview);
            }
        }
    }

    /// Hides the window and ends the thread, waiting at most [`SHUTDOWN_LIMIT`]. Nothing
    /// starts afterwards.
    pub fn shutdown(&mut self) {
        self.off = true;
        self.services = None;
        self.waker.set(None);
        let Some(running) = self.running.take() else {
            return;
        };
        let _ = running.tx.send(Msg::Shutdown);
        match running.done.recv_timeout(SHUTDOWN_LIMIT) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                let _ = running.handle.join();
                tracing::debug!("overlay: stopped");
            }
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!("overlay: the thread did not end in time; not waiting for it");
            }
        }
    }

    /// Whether the thread runs.
    #[must_use]
    pub const fn is_started(&self) -> bool {
        self.running.is_some()
    }

    /// Waits (at most 10 s) until the thread has handled everything sent before. For tests.
    pub fn sync(&self) {
        if let Some(running) = &self.running {
            sync_with(&running.tx);
        }
    }

    /// Tells the thread the clock moved: with a fake clock (one that does not wait), it then
    /// looks at its deadlines. For tests; the client's clock waits by itself.
    pub fn tick(&self) {
        if let Some(running) = &self.running {
            let _ = running.tx.send(Msg::Tick);
        }
    }

    fn send(&self, msg: Msg) {
        if let Some(running) = &self.running {
            let _ = running.tx.send(msg);
        }
    }

    fn ensure_started(&mut self) {
        if self.running.is_some() {
            return;
        }
        let Some(services) = self.services.take() else {
            return;
        };
        let backend = services.surfaces.describe();
        let (tx, rx) = mpsc::channel();
        let (done_tx, done) = mpsc::channel::<()>();
        let worker_tx = tx.clone();
        let spawned = thread::Builder::new()
            .name("fluxer-overlay".to_owned())
            .spawn(move || {
                Worker::new(services, worker_tx).run(&rx);
                drop(done_tx);
            });
        match spawned {
            Ok(handle) => {
                let settings = self.last.as_ref().map(|last| &last.settings);
                tracing::info!(
                    backend = %backend,
                    show_when = settings.map_or("unknown", |settings| settings.show_when.as_str()),
                    display = display_name(settings.and_then(|settings| settings.output.as_deref())),
                    "overlay: thread started"
                );
                if let Some(last) = &self.last {
                    let _ = tx.send(Msg::Input(Box::new(last.clone())));
                }
                self.waker.set(Some(tx.clone()));
                self.running = Some(Running { tx, handle, done });
            }
            Err(error) => {
                tracing::warn!(%error, "overlay: the thread could not start");
                self.off = true;
                if let Some(sink) = &self.sink {
                    sink(CoreEvent::Overlay(OverlayEvent::Availability(
                        OverlayAvailability::Failed("The overlay could not start.".to_owned()),
                    )));
                }
            }
        }
    }
}

impl Drop for OverlayRuntime {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// The overlay is on and the snapshot names a call.
fn in_call(input: &PresenterInput) -> bool {
    input.settings.enabled
        && input
            .status
            .as_ref()
            .is_some_and(|status| status.channel.is_some())
}

/// What the thread starts from: nothing to show.
fn nothing() -> PresenterInput {
    PresenterInput {
        status: None,
        settings: OverlaySettings::default(),
        verdict: Verdict::Hidden(HiddenBecause::Disabled),
        opaque: false,
    }
}

/// The overlay's thread.
struct Worker {
    surfaces: SurfaceSource,
    renderer_factory: RendererFactory,
    images: Option<(Arc<dyn ImageLoader>, tokio::runtime::Handle)>,
    clock: Arc<dyn OverlayClock>,
    sink: OverlaySink,
    /// For the avatar loads' answers.
    tx: Sender<Msg>,
    presenter: Presenter,
    input: PresenterInput,
    preview_until: Option<u64>,
    surface: Option<Box<dyn OverlaySurface>>,
    renderer: Option<Box<dyn FrameRenderer>>,
    avatars: Avatars,
    /// Avatar URLs being loaded, or whose load failed.
    requested: HashSet<Url>,
    scale: f32,
    transparency: bool,
    /// The session is locked (the surface said so).
    locked: bool,
    /// What `set_capturable` was last given, on this surface.
    capturable: Option<bool>,
    /// The frame on screen; `None` while unmapped.
    shown: Option<OverlayFrame>,
    /// The output it was placed on ("Display"; `None`: automatic). The frame does not carry
    /// it, so a change of it alone moves the window with one present.
    shown_output: Option<String>,
    /// The offset it was placed at ("Horizontal offset", "Vertical offset", #1059), for
    /// the same reason.
    shown_offset: (u32, u32),
    /// The process of the window in front, as last reported to the store (#1553).
    front_pid: Option<u32>,
    /// Draw again even if the frame is the same (scale, transparency, an avatar).
    redraw: bool,
    last_present_ms: Option<u64>,
    /// A present held back by the 100 ms rule, due then.
    pending_ms: Option<u64>,
    /// The presenter's next deadline.
    deadline_ms: Option<u64>,
    /// No back end, or a fault: no surface until the overlay is switched off and on.
    blocked: bool,
    /// The availability last reported.
    reported: Option<OverlayAvailability>,
    /// Shown or hidden, and why, as last logged.
    visibility: Option<(bool, &'static str)>,
}

impl Worker {
    fn new(services: OverlayServices, tx: Sender<Msg>) -> Self {
        let OverlayServices {
            surfaces,
            renderer,
            images,
            spawner,
            clock,
            sink,
        } = services;
        Self {
            surfaces,
            renderer_factory: renderer,
            images: images.zip(spawner),
            clock,
            sink,
            tx,
            presenter: Presenter::new(),
            input: nothing(),
            preview_until: None,
            surface: None,
            renderer: None,
            avatars: Avatars::new(),
            requested: HashSet::new(),
            scale: 1.0,
            transparency: true,
            locked: false,
            capturable: None,
            shown: None,
            shown_output: None,
            shown_offset: (0, 0),
            front_pid: None,
            redraw: false,
            last_present_ms: None,
            pending_ms: None,
            deadline_ms: None,
            blocked: false,
            reported: None,
            visibility: None,
        }
    }

    fn run(mut self, rx: &Receiver<Msg>) {
        loop {
            let mut batch = match self.next(rx) {
                Next::Msg(msg) => vec![msg],
                Next::Deadline => Vec::new(),
                Next::Closed => break,
            };
            // Whatever else is already queued is taken in the same wake: a burst of snapshots
            // (members leaving one event after the other while the thread was drawing) is one
            // change for the presenter, so its join and leave rule sees them together.
            batch.extend(rx.try_iter());
            let mut msgs = Vec::with_capacity(batch.len());
            let mut replies = Vec::new();
            let mut stop = false;
            for msg in batch {
                match msg {
                    Msg::Shutdown => {
                        stop = true;
                        break;
                    }
                    Msg::Sync(reply) => replies.push(reply),
                    msg => msgs.push(msg),
                }
            }
            let handled = panic::catch_unwind(AssertUnwindSafe(|| self.handle(msgs)));
            if handled.is_err() {
                self.presenter = Presenter::new();
                self.fail(FAULT);
            }
            for reply in replies {
                let _ = reply.send(());
            }
            if stop {
                break;
            }
        }
        self.close();
    }

    /// Waits for a message or the next deadline.
    fn next(&self, rx: &Receiver<Msg>) -> Next {
        let deadline = [self.deadline_ms, self.pending_ms]
            .into_iter()
            .flatten()
            .min();
        match deadline {
            Some(at) if self.clock.waits() => {
                let wait = Duration::from_millis(at.saturating_sub(self.clock.now_ms()));
                match rx.recv_timeout(wait) {
                    Ok(msg) => Next::Msg(msg),
                    Err(RecvTimeoutError::Timeout) => Next::Deadline,
                    Err(RecvTimeoutError::Disconnected) => Next::Closed,
                }
            }
            _ => rx.recv().map_or(Next::Closed, Next::Msg),
        }
    }

    /// Takes in what a wake brought (nothing for a deadline), then brings the window in line
    /// once.
    fn handle(&mut self, msgs: Vec<Msg>) {
        for msg in msgs {
            match msg {
                Msg::Input(input) => {
                    // Switched off: a fault or a missing back end may be tried again.
                    if !input.settings.enabled {
                        self.blocked = false;
                    }
                    self.input = *input;
                }
                Msg::Preview => {
                    let now = self.clock.now_ms();
                    self.presenter.preview(now);
                    self.preview_until = Some(now.saturating_add(PREVIEW_MS));
                }
                Msg::Avatar(url, image) => self.avatar_arrived(url, image),
                Msg::Tick | Msg::Surface | Msg::Sync(_) | Msg::Shutdown => {}
            }
        }
        self.step();
    }

    fn avatar_arrived(&mut self, url: Url, image: Option<Arc<LoadedImage>>) {
        let Some(image) = image else {
            tracing::debug!("overlay: an avatar could not be loaded; the default stays");
            return;
        };
        self.requested.remove(&url);
        if self.avatars.insert(&url, &image)
            && self
                .shown
                .as_ref()
                .is_some_and(|frame| content::urls(frame).contains(&url))
        {
            self.redraw = true;
        }
    }

    /// Brings the window in line with the input at the current time.
    fn step(&mut self) {
        let now = self.clock.now_ms();
        if self.preview_until.is_some_and(|until| until <= now) {
            self.preview_until = None;
        }
        let needs_surface = !self.blocked && (in_call(&self.input) || self.preview_until.is_some());
        self.read_events();
        if needs_surface && self.surface.is_none() && self.create_surface() {
            self.read_events();
        }
        self.follow_capturable();

        let mut input = self.input.clone();
        input.opaque = !self.transparency;
        let presented = self.presenter.update(input, now);
        self.deadline_ms = presented.next_deadline_ms;
        let frame = presented
            .frame
            .filter(|_| !self.locked && self.surface.is_some());
        self.log_visibility(visibility(
            self.input.verdict,
            self.preview_until.is_some(),
            self.locked,
            self.surface.is_some(),
            frame.is_some(),
        ));
        match frame {
            None => {
                self.pending_ms = None;
                self.hide();
                if !needs_surface {
                    self.drop_surface();
                }
            }
            Some(frame) => {
                self.request_avatars(&frame);
                if self.shown.as_ref() == Some(&frame)
                    && self.shown_output == self.input.settings.output
                    && self.shown_offset == self.offset()
                    && !self.redraw
                {
                    self.pending_ms = None;
                    return;
                }
                let earliest = self
                    .last_present_ms
                    .map_or(0, |last| last.saturating_add(COALESCE_MS));
                if now < earliest {
                    self.pending_ms = Some(earliest);
                } else {
                    self.present(frame, now);
                }
            }
        }
    }

    /// Logs a change between shown and hidden, or of the reason, once.
    fn log_visibility(&mut self, now: (bool, &'static str)) {
        if self.visibility == Some(now) {
            return;
        }
        self.visibility = Some(now);
        let (shown, reason) = now;
        if shown {
            tracing::info!(reason, "overlay: shown");
        } else {
            tracing::info!(reason, "overlay: hidden");
        }
    }

    /// Handles what the surface reported.
    fn read_events(&mut self) {
        let Some(surface) = &mut self.surface else {
            return;
        };
        let mut lost = false;
        for event in surface.events() {
            match event {
                SurfaceEvent::Scale(scale) => {
                    if scale.is_finite() && scale > 0.0 && (scale - self.scale).abs() > f32::EPSILON
                    {
                        tracing::debug!(scale, "overlay: the output's scale changed");
                        self.scale = scale;
                        self.redraw = true;
                    }
                }
                SurfaceEvent::Transparency(transparency) => {
                    if transparency != self.transparency {
                        tracing::info!(transparency, "overlay: transparency changed");
                        self.transparency = transparency;
                        self.redraw = true;
                    }
                }
                SurfaceEvent::Outputs(outputs) => {
                    tracing::debug!(outputs = outputs.len(), "overlay: outputs changed");
                    (self.sink)(CoreEvent::Overlay(OverlayEvent::Outputs(outputs)));
                }
                SurfaceEvent::Locked(locked) => {
                    tracing::debug!(locked, "overlay: the session's lock changed");
                    self.locked = locked;
                    let event = if locked {
                        SessionEvent::Locked
                    } else {
                        SessionEvent::Unlocked
                    };
                    (self.sink)(CoreEvent::Shell(ShellEvent::Session(event)));
                }
                SurfaceEvent::FrontWindow(pid) => {
                    if pid.is_some() && self.front_pid.is_none() {
                        tracing::info!("overlay: following the front window");
                    }
                    self.report_front(pid);
                }
                SurfaceEvent::Lost => lost = true,
            }
        }
        if lost {
            tracing::info!("overlay: the surface was lost; a new one comes with the next frame");
            self.drop_surface();
        }
    }

    /// Makes the surface; reports the availability either way. `false` when none can be
    /// made: then nothing is tried again until the overlay is switched off and on.
    fn create_surface(&mut self) -> bool {
        match self.surfaces.make() {
            Ok(mut surface) => {
                // The back end's threads wake this one when they queue an event (a scale or
                // output change, a loss, the lock), so nothing waits for another reason to
                // come (#1062).
                let tx = self.tx.clone();
                surface.set_wake(Arc::new(move || {
                    // The thread is gone: nobody reads the events any more.
                    let _ = tx.send(Msg::Surface);
                }));
                let capabilities = surface.capabilities();
                let capturable = self.input.settings.in_captures;
                let exclusion = surface.set_capturable(capturable);
                tracing::info!(
                    backend = ?capabilities.backend,
                    experimental = capabilities.experimental,
                    transparency = capabilities.transparency,
                    ?exclusion,
                    "overlay: surface ready"
                );
                self.transparency = capabilities.transparency;
                self.capturable = Some(capturable);
                self.surface = Some(surface);
                self.shown = None;
                self.report(OverlayAvailability::Ready {
                    backend: capabilities.backend,
                    experimental: capabilities.experimental,
                    exclusion,
                });
                true
            }
            Err(reason) => {
                tracing::info!(?reason, "overlay: no surface");
                self.blocked = true;
                self.report(OverlayAvailability::Unavailable(reason));
                false
            }
        }
    }

    /// "Show in screen captures" as the settings say, on the current surface.
    fn follow_capturable(&mut self) {
        let wanted = self.input.settings.in_captures;
        let Some(surface) = &mut self.surface else {
            return;
        };
        if self.capturable == Some(wanted) {
            return;
        }
        let exclusion = surface.set_capturable(wanted);
        let capabilities = surface.capabilities();
        self.capturable = Some(wanted);
        tracing::debug!(capturable = wanted, ?exclusion, "overlay: capture setting");
        self.report(OverlayAvailability::Ready {
            backend: capabilities.backend,
            experimental: capabilities.experimental,
            exclusion,
        });
    }

    /// Asks for the avatars of `frame` not here yet, each once.
    fn request_avatars(&mut self, frame: &OverlayFrame) {
        let Some((loader, spawner)) = &self.images else {
            return;
        };
        for url in content::urls(frame) {
            if self.avatars.contains(&url) || self.requested.contains(&url) {
                continue;
            }
            if self.requested.len() >= MAX_REQUESTED {
                self.requested.clear();
            }
            self.requested.insert(url.clone());
            let loader = Arc::clone(loader);
            let tx = self.tx.clone();
            spawner.spawn(async move {
                let image = loader.load_shared(url.clone()).await.ok();
                let _ = tx.send(Msg::Avatar(url, image));
            });
            tracing::debug!("overlay: loading an avatar");
        }
    }

    /// "Horizontal offset" and "Vertical offset", in logical pixels.
    fn offset(&self) -> (u32, u32) {
        (
            u32::from(self.input.settings.offset_x),
            u32::from(self.input.settings.offset_y),
        )
    }

    /// Draws `frame` and shows it. A surface found lost is replaced and tried once more.
    fn present(&mut self, frame: OverlayFrame, now: u64) {
        self.redraw = false;
        self.pending_ms = None;
        let renderer = self
            .renderer
            .get_or_insert_with(|| (self.renderer_factory)());
        let drawn = renderer.render(&frame, &self.avatars, self.scale, !self.transparency);
        let bitmap = match OverlayBitmap::new(drawn.width, drawn.height, drawn.scale, drawn.pixels)
        {
            Ok(bitmap) => bitmap,
            Err(error) => return self.fail(&error.to_string()),
        };
        let placement = Placement {
            corner: frame.corner,
            margin: DEFAULT_MARGIN,
            output: self.input.settings.output.clone(),
            offset: self.offset(),
        };
        let mut result = self
            .surface
            .as_mut()
            .map_or(Err(OverlayError::Lost), |surface| {
                surface.present(&bitmap, &placement)
            });
        if matches!(result, Err(OverlayError::Lost)) {
            tracing::info!("overlay: the surface was lost; making a new one");
            self.drop_surface();
            if !self.create_surface() {
                return;
            }
            self.read_events();
            result = self
                .surface
                .as_mut()
                .map_or(Err(OverlayError::Lost), |surface| {
                    surface.present(&bitmap, &placement)
                });
        }
        match result {
            Ok(()) => {
                if self.shown.is_none() {
                    tracing::info!(
                        width = bitmap.width,
                        height = bitmap.height,
                        scale = bitmap.scale,
                        rows = frame.rows.len(),
                        corner = ?frame.corner,
                        display = display_name(placement.output.as_deref()),
                        "overlay: first frame presented after a show"
                    );
                }
                tracing::debug!(
                    width = bitmap.width,
                    height = bitmap.height,
                    rows = frame.rows.len(),
                    notes = frame.notes.len(),
                    "overlay: frame shown"
                );
                self.shown = Some(frame);
                self.shown_output = placement.output;
                self.shown_offset = placement.offset;
                self.last_present_ms = Some(now);
                // The new surface reported something that changes the picture.
                if self.redraw {
                    self.pending_ms = Some(now.saturating_add(COALESCE_MS));
                }
            }
            Err(error) => self.fail(&error.to_string()),
        }
    }

    /// Unmaps the window if it is mapped.
    fn hide(&mut self) {
        if self.shown.take().is_none() {
            return;
        }
        let Some(surface) = &mut self.surface else {
            return;
        };
        match surface.hide() {
            Ok(()) => tracing::debug!("overlay: hidden"),
            Err(error) => self.fail(&error.to_string()),
        }
    }

    /// Lets go of the surface; its window goes with it.
    fn drop_surface(&mut self) {
        self.shown = None;
        self.capturable = None;
        // No surface, no word on the front window: the next one says again.
        self.report_front(None);
        if let Some(surface) = self.surface.take() {
            tracing::debug!("overlay: surface released");
            // A surface that panicked may panic again on its way out.
            let _ = panic::catch_unwind(AssertUnwindSafe(move || drop(surface)));
        }
    }

    /// Tells the store which process owns the window in front, when it changed (#1553).
    fn report_front(&mut self, pid: Option<u32>) {
        if pid != self.front_pid {
            self.front_pid = pid;
            (self.sink)(CoreEvent::Overlay(OverlayEvent::FrontWindow(pid)));
        }
    }

    /// Stops the overlay after a fault: no window, the reason reported, nothing tried again
    /// until the overlay is switched off and on. `reason` names no user.
    fn fail(&mut self, reason: &str) {
        tracing::warn!(reason, "overlay: stopped after a fault");
        self.drop_surface();
        self.renderer = None;
        self.pending_ms = None;
        self.redraw = false;
        self.blocked = true;
        self.report(OverlayAvailability::Failed(reason.to_owned()));
    }

    /// Reports the availability when it changed.
    fn report(&mut self, availability: OverlayAvailability) {
        if self.reported.as_ref() == Some(&availability) {
            return;
        }
        self.reported = Some(availability.clone());
        (self.sink)(CoreEvent::Overlay(OverlayEvent::Availability(availability)));
    }

    /// The end: hidden, the window let go of.
    fn close(&mut self) {
        let _ = panic::catch_unwind(AssertUnwindSafe(|| self.hide()));
        self.drop_surface();
    }
}

/// Whether the panel is on screen and why, from the verdict and what the thread knows:
/// `preview` (the settings' preview is drawn), the session `locked`, a `surface` there, and a
/// `frame` to show.
#[must_use]
pub fn visibility(
    verdict: Verdict,
    preview: bool,
    locked: bool,
    surface: bool,
    frame: bool,
) -> (bool, &'static str) {
    if locked {
        return (false, "locked");
    }
    if !surface {
        return match verdict {
            Verdict::Hidden(because) => (false, because.reason()),
            Verdict::Shown => (false, "no surface"),
        };
    }
    if preview && frame {
        return (true, "preview");
    }
    match verdict {
        Verdict::Hidden(because) => (false, because.reason()),
        Verdict::Shown if frame => (true, "in call"),
        Verdict::Shown => (false, "no rows"),
    }
}

/// What woke the thread.
enum Next {
    Msg(Msg),
    Deadline,
    Closed,
}

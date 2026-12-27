//! Desktop shell acceptance (Desktop shell plan, Task 44): one session of the whole client, end
//! to end, on the in-process `DevServer` playing `fixtures/scenarios/shell.toml`, with every
//! OS integration a fake: the tray (`FakeTray`), the global shortcut back end
//! (`FakeBackend`), the task bar badge (`FakeBadge`), the autostart entry (`FakeAutostart`), a
//! single-instance channel in a temporary directory, and a headless window driven by the
//! UI's own window rules (`flaxative_ui::shell::Lifecycle`, as the daemon runs them, without a
//! display). The local status API is read and driven over a real loopback socket, as a
//! companion app does.
//!
//! Launched at login (`--autostart`) with "Start minimized": no window, the tray is there →
//! the tray's "Show" opens the window at the restored placement → join voice (the tray's
//! voice rows, the status payload's participants) → push-to-talk held through the back end
//! while unfocused → mute and deafen by shortcut and from the tray (payload and menu labels
//! follow) → the scripted mention (badge, tray dot, tooltip, attention) → read (all cleared;
//! the unread message with the badge setting off shows no dot) → a second launch with an
//! invite link (the modal opens, the second launch is handed over) → a link that names an
//! instance (refused, logged by kind) → a companion's `set_mute` with control off (ignored)
//! and on (muted) → close (hidden, voice continues) → the tray's "Quit" (clean shutdown,
//! placement and settings written). The same start with no tray: start-minimised opens the
//! window and close quits. The log and the `--record`ed session of the run hold no key, no
//! link and no token.
//!
//! The scenario plays its events at fixed offsets after READY (mention 1.5 s, unread 2.5 s,
//! friend request 3.5 s, call 4.5 s), so the steps that depend on them wait for them and
//! read the histories the fakes keep; the steps of the user come in the order above.
//!
//! What this cannot cover (a real tray host, portal, hook, task bar, installer) is
//! `docs/acceptance/shell.md`, Charles's checklist per desktop.

#![cfg(feature = "devserver")]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::desktop_rt::{Desktop, WindowControl};
use flaxative::shell_rt::{InstanceStart, ShellPlatform, TrayFactory, start_instance};
use flaxative::shortcuts_rt::{BackendFactory, ShortcutsPlatform};
use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::shell::window::{Launch, WindowPlacement, opens_at_start, start_placement};
use flaxative_core::shell::{
    AutostartState, BackendKind, BadgeState, Desktop as ShellDesktop, Env, KeyCombo, KeybindAction,
    Modifiers, Rect, SessionType, ShellAction, ShellSettingChange, ShortcutAction, ShortcutInput,
    TrayAction, TrayAvailability, TrayItem, TrayModel, WindowRequest,
};
use flaxative_core::voice::{TransmitMode, VoiceConnection, VoiceSettingChange};
use flaxative_core::{App, Auth, CoreEvent, UserAction, WindowCommand};
use flaxative_platform::Paths;
use flaxative_platform::autostart::FakeAutostart;
use flaxative_platform::badge::FakeBadge;
use flaxative_platform::shortcuts::{BackendOutput, FakeBackend, FakeControl, ShortcutBackend};
use flaxative_platform::single_instance::{self, Instance};
use flaxative_platform::tray::{FakeTray, TrayEvent};
use flaxative_ui::shell::{Lifecycle, LifecycleEvent, WindowOp, WindowSystem};
use flaxative_voice::FakeRoom;
use fluxer_proto::models::RelationshipType;
use fluxer_proto::status::{VoiceStatusConnectionState, VoiceStatusPayload};
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::{Point, Size, window};
use secrecy::ExposeSecret;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

/// "Forked" and its voice channel Hangout (`gateway/voice_ready.json`): ada, grace and hedy
/// are in it.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// #general of Forked, where grace mentions the user (`gateway/shell_mention.json`).
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// #lounge of Second Guild, where ada posts without a mention (`gateway/shell_unread.json`).
const LOUNGE: Snowflake = Snowflake(1_554_247_000_000_000_001);
/// hedy, whose friend request comes 3.5 s after READY (`gateway/shell_friend_request.json`).
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_006);
const STEP: Duration = Duration::from_secs(30);
/// The push-to-talk release delay the run sets.
const RELEASE_DELAY: Duration = Duration::from_millis(400);

/// The window as it was stored by an earlier run, and the display it is on.
const SAVED_WINDOW: (i32, i32, u32, u32) = (140, 90, 1100, 720);
const DISPLAY: Rect = Rect {
    x: 0,
    y: 0,
    width: 1920,
    height: 1040,
};

/// The links of the run: none may reach the log or the recording.
const INVITE_LINK: &str = "fluxer://invite/lounge";
const INSTANCE_LINK: &str = "fluxer://invite/forked?instance=elsewhere.example";

// ---------------------------------------------------------------------------------------
// The headless window: the UI's window rules without a display
// ---------------------------------------------------------------------------------------

/// The daemon's one window as `flaxative_ui::shell::Lifecycle` runs it: the store's commands go
/// in, the ops come out, and the window's reports go back to the store as the daemon sends
/// them. Opening "succeeds" at once at the asked placement.
struct HeadlessWindow {
    lifecycle: Option<Lifecycle>,
    /// Commands that came before the UI started (none expected; replayed at start).
    pending: Vec<WindowCommand>,
    commands: Vec<WindowCommand>,
    /// Every op, in order.
    ops: Vec<WindowOp>,
    /// Where each window was opened.
    opened: Vec<WindowPlacement>,
    id: Option<window::Id>,
    reports: mpsc::UnboundedSender<WindowRequest>,
}

impl HeadlessWindow {
    /// The daemon's start, from the first snapshot with the settings (`flaxative-ui` `app.rs`).
    fn start(&mut self, app: &App, launch: &Launch) {
        let (lifecycle, ops) = Lifecycle::start(
            WindowSystem::X11,
            start_placement(app, launch),
            opens_at_start(app, launch),
        );
        self.lifecycle = Some(lifecycle);
        self.run(ops);
        for command in std::mem::take(&mut self.pending) {
            self.command(command);
        }
    }

    fn command(&mut self, command: WindowCommand) {
        let Some(lifecycle) = self.lifecycle.as_mut() else {
            self.pending.push(command);
            return;
        };
        self.commands.push(command.clone());
        let ops = lifecycle.command(&command);
        self.run(ops);
    }

    /// The user moved the window to `(x, y)`.
    fn user_moves(&mut self, x: i32, y: i32) {
        let (Some(lifecycle), Some(id)) = (self.lifecycle.as_mut(), self.id) else {
            panic!("no window to move");
        };
        #[expect(clippy::cast_precision_loss, reason = "small test positions")]
        let ops = lifecycle.event(LifecycleEvent::Window(
            id,
            window::Event::Moved(Point::new(x as f32, y as f32)),
        ));
        self.run(ops);
    }

    fn shown(&self) -> bool {
        self.lifecycle.as_ref().is_some_and(Lifecycle::shown)
    }

    fn exited(&self) -> bool {
        self.ops.contains(&WindowOp::Exit)
    }

    fn run(&mut self, ops: Vec<WindowOp>) {
        let mut queue = VecDeque::from(ops);
        while let Some(op) = queue.pop_front() {
            self.ops.push(op.clone());
            let lifecycle = self.lifecycle.as_mut().expect("started");
            match op {
                WindowOp::Open(placement) => {
                    self.opened.push(placement);
                    let id = window::Id::unique();
                    self.id = Some(id);
                    #[expect(clippy::cast_precision_loss, reason = "small test sizes")]
                    let event = window::Event::Opened {
                        position: placement
                            .position
                            .map(|(x, y)| Point::new(x as f32, y as f32)),
                        size: Size::new(placement.size.0 as f32, placement.size.1 as f32),
                    };
                    queue.extend(lifecycle.event(LifecycleEvent::Window(id, event)));
                }
                WindowOp::QueryState(id) => queue.extend(lifecycle.event(LifecycleEvent::State {
                    id,
                    maximized: false,
                    minimized: Some(false),
                })),
                WindowOp::Close(id) => {
                    queue
                        .extend(lifecycle.event(LifecycleEvent::Window(id, window::Event::Closed)));
                }
                WindowOp::Report(request) => {
                    let _ = self.reports.send(request);
                }
                _ => {}
            }
        }
    }
}

struct WindowHandle(Arc<Mutex<HeadlessWindow>>);

impl WindowControl for WindowHandle {
    fn command(&self, command: WindowCommand) {
        self.0.lock().unwrap().command(command);
    }
}

// ---------------------------------------------------------------------------------------
// The rig
// ---------------------------------------------------------------------------------------

/// Where the single-instance channel of a test lives: its own runtime directory and scope.
struct Channel {
    runtime_dir: PathBuf,
    scope: PathBuf,
}

impl Channel {
    fn new(dir: &Path) -> Self {
        let runtime_dir = dir.join("run");
        std::fs::create_dir_all(&runtime_dir).expect("runtime dir");
        Self {
            runtime_dir,
            scope: dir.join("scope"),
        }
    }

    fn primary(&self) -> single_instance::InstanceListener {
        match single_instance::acquire_in(&self.runtime_dir, &self.scope).expect("acquire") {
            Instance::Primary(listener) => listener,
            Instance::Secondary(_) => panic!("another client holds the test's instance"),
        }
    }
}

/// The global shortcut back ends the runtime made, in order.
#[derive(Default)]
struct Backends(Mutex<Vec<(BackendKind, FakeControl)>>);

impl Backends {
    fn last(&self) -> Option<FakeControl> {
        self.0
            .lock()
            .unwrap()
            .last()
            .map(|(_, control)| control.clone())
    }
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Option<Handle>,
    window: Arc<Mutex<HeadlessWindow>>,
    tray: Arc<Mutex<Option<FakeTray>>>,
    badge: FakeBadge,
    backends: Arc<Backends>,
    channel: Channel,
    paths: Paths,
    launch: Launch,
    forwarder: tokio::task::JoinHandle<()>,
}

impl Rig {
    /// Starts the client with `args` (after `--devserver shell`), the tray reporting
    /// `tray`, the settings an earlier run left in `home`.
    fn start(dir: &Path, args: &[&str], tray: TrayAvailability, record: Option<&Path>) -> Rig {
        let channel = Channel::new(dir);
        let paths = Paths::under(&dir.join("home"));
        let config = Config {
            devserver: Some("shell".to_owned()),
            record: record.map(Path::to_path_buf),
            ..Config::parse(
                std::iter::once("flaxative").chain(args.iter().copied()),
                |_| None,
            )
            .expect("config")
        };
        let launch = config.launch();

        let (reports_tx, mut reports_rx) = mpsc::unbounded_channel();
        let window = Arc::new(Mutex::new(HeadlessWindow {
            lifecycle: None,
            pending: Vec::new(),
            commands: Vec::new(),
            ops: Vec::new(),
            opened: Vec::new(),
            id: None,
            reports: reports_tx,
        }));
        let desktop = Desktop::new().with_window(Arc::new(WindowHandle(Arc::clone(&window))));

        let tray_seen = Arc::new(Mutex::new(None));
        let badge = FakeBadge::default();
        let mut shell = ShellPlatform::inert();
        shell.tray = Some({
            let tray_seen = Arc::clone(&tray_seen);
            let factory: TrayFactory = Box::new(move |sink| {
                let fake = FakeTray::new(sink);
                *tray_seen.lock().unwrap() = Some(fake.clone());
                fake.emit(TrayEvent::Availability(tray));
                Box::new(fake)
            });
            factory
        });
        shell.autostart = Arc::new(FakeAutostart::new(AutostartState::On));
        shell.badge = {
            let badge = badge.clone();
            Arc::new(move |_window| Arc::new(badge.clone()))
        };
        shell.displays = Arc::new(|| vec![DISPLAY]);

        let backends = Arc::new(Backends::default());
        let mut shortcuts = ShortcutsPlatform::inert();
        shortcuts.env = Some(Env::linux(SessionType::X11, ShellDesktop::Other));
        shortcuts.backends = {
            let backends = Arc::clone(&backends);
            let factory: BackendFactory = Arc::new(move |kind| {
                let (backend, control) = FakeBackend::new(kind);
                backends.0.lock().unwrap().push((kind, control));
                Some(Box::new(backend) as Box<dyn ShortcutBackend>)
            });
            factory
        };

        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let runtime = Runtime::new(config, paths.clone())
            .with_devserver_settings()
            .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
            .with_desktop(desktop)
            .with_shell(shell)
            .with_shortcuts(shortcuts)
            .with_instance(channel.primary());
        let (events, _applied, handle) = runtime.start();
        // The window's reports reach the store as the daemon sends them.
        let forwarder = {
            let events = events.clone();
            tokio::spawn(async move {
                while let Some(request) = reports_rx.recv().await {
                    let event = CoreEvent::User(UserAction::Shell(ShellAction::Window(request)));
                    if events.send(event).await.is_err() {
                        return;
                    }
                }
            })
        };
        Rig {
            events,
            handle: Some(handle),
            window,
            tray: tray_seen,
            badge,
            backends,
            channel,
            paths,
            launch,
            forwarder,
        }
    }

    fn handle(&self) -> &Handle {
        self.handle.as_ref().expect("the runtime runs")
    }

    fn snapshot(&self) -> AppSnapshot {
        self.handle().snapshot()
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle().snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    async fn act(&self, action: UserAction) {
        self.events
            .send(CoreEvent::User(action))
            .await
            .expect("the runtime runs");
    }

    async fn keybind(&self, action: KeybindAction) {
        self.act(UserAction::Shell(ShellAction::Keybind(action)))
            .await;
    }

    async fn setting(&self, change: ShellSettingChange) {
        self.act(UserAction::Shell(ShellAction::SetSetting(change)))
            .await;
    }

    /// The daemon starts once the settings are loaded, as `flaxative-ui` does from the first
    /// snapshot.
    async fn start_ui(&self) {
        let app = self
            .wait_for("the settings", |app| app.machine.settings.is_some())
            .await;
        self.window.lock().unwrap().start(&app, &self.launch);
    }

    fn tray(&self) -> FakeTray {
        self.tray.lock().unwrap().clone().expect("a tray was made")
    }

    fn tray_model(&self) -> Option<TrayModel> {
        self.tray.lock().unwrap().as_ref().and_then(FakeTray::last)
    }

    fn with_window<T>(&self, f: impl FnOnce(&mut HeadlessWindow) -> T) -> T {
        f(&mut self.window.lock().unwrap())
    }

    async fn stop(mut self) {
        if let Some(handle) = self.handle.take() {
            handle.shutdown().await;
        }
        self.forwarder.abort();
    }
}

/// Polls `condition` every 20 ms until it holds.
async fn until(what: &str, condition: impl Fn() -> bool) {
    tokio::time::timeout(STEP, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for: {what}"));
}

fn labels(items: &[TrayItem]) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        match item {
            TrayItem::Action { label, .. } | TrayItem::Radio { label, .. } => {
                out.push(label.clone());
            }
            TrayItem::Submenu { label, items } => {
                out.push(label.clone());
                out.extend(labels(items));
            }
            TrayItem::Separator => {}
        }
    }
    out
}

fn has_label(model: Option<&TrayModel>, label: &str) -> bool {
    model.is_some_and(|model| labels(&model.menu).iter().any(|shown| shown == label))
}

fn logged_in(app: &App) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. }) && app.guilds.by_id.contains_key(&FORKED)
}

fn connected_to_hangout(app: &App) -> bool {
    matches!(&app.voice.connection, VoiceConnection::Connected { target, .. }
        if target.channel_id == HANGOUT)
}

/// Writes what an earlier run left: "Start minimized" on, the window's last place.
fn earlier_run(paths: &Paths) {
    let mut settings = flaxative_platform::settings::load(paths);
    settings.shell.start_minimized = true;
    let (x, y, w, h) = SAVED_WINDOW;
    settings.window.x = Some(x);
    settings.window.y = Some(y);
    settings.window.w = w;
    settings.window.h = h;
    settings.window.maximized = false;
    flaxative_platform::settings::save(paths, &settings).expect("the earlier run's settings");
}

// ---------------------------------------------------------------------------------------
// Keys from the back end
// ---------------------------------------------------------------------------------------

const NONE: Modifiers = Modifiers {
    ctrl: false,
    alt: false,
    shift: false,
    meta: false,
};

const CTRL_SHIFT: Modifiers = Modifiers {
    ctrl: true,
    alt: false,
    shift: true,
    meta: false,
};

/// A raw code per DOM code, as a hook gives one.
fn raw(code: &str) -> u32 {
    code.bytes().fold(7, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(u32::from(byte))
    })
}

fn key(code: &str, layout: Option<&str>, modifiers: Modifiers, pressed: bool) -> BackendOutput {
    BackendOutput::Input(ShortcutInput {
        code: Some(code.to_owned()),
        layout_key: layout.map(str::to_owned),
        raw_code: raw(code),
        mouse_button: None,
        modifiers,
        unflagged_modifiers: Vec::new(),
        pressed,
    })
}

/// Ctrl+Shift+`code` pressed and let go, as the hook reports it.
fn chord(control: &FakeControl, code: &str, layout: &str) {
    assert!(control.emit(key("ControlLeft", None, NONE, true)));
    assert!(control.emit(key(
        "ShiftLeft",
        None,
        Modifiers { ctrl: true, ..NONE },
        true
    )));
    assert!(control.emit(key(code, Some(layout), CTRL_SHIFT, true)));
    assert!(control.emit(key(code, Some(layout), CTRL_SHIFT, false)));
    assert!(control.emit(key(
        "ShiftLeft",
        None,
        Modifiers { ctrl: true, ..NONE },
        false
    )));
    assert!(control.emit(key("ControlLeft", None, NONE, false)));
}

// ---------------------------------------------------------------------------------------
// The status API, as a companion app uses it
// ---------------------------------------------------------------------------------------

struct StatusClient {
    addr: std::net::SocketAddr,
    token: String,
}

impl StatusClient {
    /// `GET /status` until its `voice_status` satisfies `condition`.
    async fn until(
        &self,
        what: &str,
        condition: impl Fn(&VoiceStatusPayload) -> bool,
    ) -> VoiceStatusPayload {
        let deadline = tokio::time::Instant::now() + STEP;
        let mut last = String::new();
        loop {
            if let Some(status) = self.get(&mut last).await
                && condition(&status)
            {
                return status;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the status API never reported: {what}; last answer: {last}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn get(&self, last: &mut String) -> Option<VoiceStatusPayload> {
        let mut stream = tokio::net::TcpStream::connect(self.addr).await.ok()?;
        let request = format!(
            "GET /status?token={} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
            self.token
        );
        stream.write_all(request.as_bytes()).await.ok()?;
        let mut answer = Vec::new();
        let _ = stream.read_to_end(&mut answer).await;
        *last = String::from_utf8_lossy(&answer).into_owned();
        let (head, body) = last.split_once("\r\n\r\n")?;
        if !head.starts_with("HTTP/1.1 200") {
            return None;
        }
        let body: serde_json::Value = serde_json::from_str(body).ok()?;
        serde_json::from_value(body.get("voice_status")?.clone()).ok()
    }

    /// Opens the WebSocket at `/status`, reads its `hello`, and returns the stream, ready
    /// for ops.
    async fn connect(&self) -> (tokio::net::TcpStream, serde_json::Value) {
        let mut stream = tokio::net::TcpStream::connect(self.addr)
            .await
            .expect("connect the WebSocket");
        let request = format!(
            "GET /status?token={} HTTP/1.1\r\nHost: 127.0.0.1\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n",
            self.token
        );
        stream
            .write_all(request.as_bytes())
            .await
            .expect("write the upgrade");
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.expect("read the upgrade answer"));
        }
        assert!(
            head.starts_with(b"HTTP/1.1 101"),
            "{}",
            String::from_utf8_lossy(&head)
        );
        // The first frame is the `hello` (server frames are unmasked).
        let hello = tokio::time::timeout(STEP, read_text_frame(&mut stream))
            .await
            .expect("the hello")
            .expect("a text frame");
        (stream, hello)
    }
}

/// The next text frame's JSON, passing over pings.
async fn read_text_frame(stream: &mut tokio::net::TcpStream) -> Option<serde_json::Value> {
    loop {
        let first = stream.read_u8().await.ok()?;
        let second = stream.read_u8().await.ok()?;
        let length = match second & 0x7f {
            126 => u64::from(stream.read_u16().await.ok()?),
            127 => stream.read_u64().await.ok()?,
            short => u64::from(short),
        };
        let mut payload = vec![0; usize::try_from(length).ok()?];
        stream.read_exact(&mut payload).await.ok()?;
        if first & 0x0f == 0x1 {
            return serde_json::from_slice(&payload).ok();
        }
    }
}

/// Sends one masked text frame (a client's frames are masked, RFC 6455 §5.3).
async fn send_text(stream: &mut tokio::net::TcpStream, text: &str) {
    let payload = text.as_bytes();
    assert!(payload.len() < 126, "a short op");
    let mask = [0x12, 0x34, 0x56, 0x78];
    let mut frame = vec![0x81, 0x80 | u8::try_from(payload.len()).expect("short")];
    frame.extend_from_slice(&mask);
    frame.extend(
        payload
            .iter()
            .enumerate()
            .map(|(index, byte)| byte ^ mask[index % 4]),
    );
    stream.write_all(&frame).await.expect("send the op");
}

// ---------------------------------------------------------------------------------------
// The log of the test binary
// ---------------------------------------------------------------------------------------

struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Everything this test binary logs at `trace` (the client's own crates), from the first
/// call on.
fn log() -> Arc<Mutex<Vec<u8>>> {
    static LOG: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    Arc::clone(LOG.get_or_init(|| {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::clone(&buffer);
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::new(
                "warn,flaxative=trace,flaxative_core=trace,flaxative_platform=trace,flaxative_ui=trace,\
                 flaxative_status_api=trace",
            ))
            .with_ansi(false)
            .with_writer(move || LogWriter(Arc::clone(&writer)))
            .finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
        buffer
    }))
}

fn files_text(dir: &Path) -> String {
    let mut text = String::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return text;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            text.push_str(&files_text(&path));
        } else if let Ok(bytes) = std::fs::read(&path) {
            text.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    text
}

// ---------------------------------------------------------------------------------------
// The run
// ---------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
#[expect(clippy::too_many_lines, reason = "one end-to-end story, step by step")]
async fn desktop_shell_end_to_end() {
    let log = log();
    let dir = tempfile::tempdir().expect("temp dir");
    let record = tempfile::tempdir().expect("record dir");
    earlier_run(&Paths::under(&dir.path().join("home")));

    // ---- launched at login, "Start minimized" on: no window, the tray is there ------------
    let mut rig = Rig::start(
        dir.path(),
        &["--autostart"],
        TrayAvailability::Available,
        Some(record.path()),
    );
    rig.start_ui().await;
    let app = rig.wait_for("login and READY", logged_in).await;
    assert!(
        app.machine
            .settings
            .as_ref()
            .is_some_and(|settings| settings.shell.start_minimized)
    );
    until("a tray model", || rig.tray_model().is_some()).await;
    assert!(rig.tray().shown(), "the tray icon is shown");
    rig.with_window(|window| {
        assert!(
            window.opened.is_empty(),
            "no window at start: {:?}",
            window.ops
        );
        assert!(!window.shown());
    });
    assert!(
        has_label(rig.tray_model().as_ref(), "Show Aurora"),
        "{:?}",
        rig.tray_model().map(|model| labels(&model.menu))
    );
    // Past the start's tray grace the window is still hidden: the tray came.
    tokio::time::sleep(
        flaxative_core::shell::window::START_TRAY_GRACE + Duration::from_millis(300),
    )
    .await;
    rig.with_window(|window| assert!(window.opened.is_empty(), "{:?}", window.ops));

    // ---- the tray's "Show" opens the window where it was ----------------------------------
    rig.tray().emit(TrayEvent::Item(TrayAction::ShowWindow));
    until("the window opens", || {
        rig.with_window(|window| window.shown())
    })
    .await;
    let (x, y, w, h) = SAVED_WINDOW;
    rig.with_window(|window| {
        assert_eq!(
            window.opened,
            [WindowPlacement {
                size: (w, h),
                position: Some((x, y)),
                maximized: false,
            }],
            "opened at the restored placement"
        );
    });
    rig.wait_for("the store knows the window is shown", |app| {
        app.machine.shell.window.visible
    })
    .await;
    // The user goes back to a game: the window loses the focus.
    rig.act(UserAction::WindowFocus(false)).await;

    // ---- the status API, as a companion app reads it --------------------------------------
    rig.act(UserAction::SetStatusApiEnabled(true)).await;
    let app = rig
        .wait_for("the status API is enabled", |app| {
            app.machine
                .settings
                .as_ref()
                .is_some_and(|settings| settings.status_api.enabled)
        })
        .await;
    let status_token = app
        .machine
        .settings
        .as_ref()
        .expect("settings")
        .status_api
        .token
        .clone();
    let status = StatusClient {
        addr: rig
            .handle()
            .status_api_addr()
            .expect("the status API listens"),
        token: status_token.clone(),
    };

    // ---- join Hangout: the tray's voice rows, the payload's participants ------------------
    rig.act(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
    })
    .await;
    rig.wait_for("connected to Hangout", connected_to_hangout)
        .await;
    until("the tray's voice rows", || {
        let model = rig.tray_model();
        has_label(model.as_ref(), "Mute microphone")
            && has_label(model.as_ref(), "Deafen")
            && model.as_ref().is_some_and(|model| {
                labels(&model.menu)
                    .iter()
                    .any(|label| label.starts_with("Disconnect from") && label.contains("Hangout"))
            })
    })
    .await;
    let payload = status
        .until("connected, with the participants", |status| {
            status.connection_state == VoiceStatusConnectionState::Connected
                && status
                    .channel
                    .as_ref()
                    .is_some_and(|channel| channel.participants.len() == 4)
        })
        .await;
    let ids: Vec<&str> = payload
        .channel
        .as_ref()
        .expect("a channel")
        .participants
        .iter()
        .map(|participant| participant.user_id.as_str())
        .collect();
    for user in [
        "1554240000000000002",
        "1554240000000000004",
        "1554240000000000006",
    ] {
        assert!(ids.contains(&user), "{user} in {ids:?}");
    }

    // ---- push-to-talk held through the back end while unfocused --------------------------
    // The default bindings (Ctrl+Shift+M, Ctrl+Shift+D) are system-wide: the X11 back end runs.
    until("a running back end", || {
        rig.backends.last().is_some_and(|control| control.running())
    })
    .await;
    rig.act(UserAction::SetVoiceSetting(
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    ))
    .await;
    rig.act(UserAction::SetVoiceSetting(
        VoiceSettingChange::PttReleaseDelayMs(
            u16::try_from(RELEASE_DELAY.as_millis()).expect("small"),
        ),
    ))
    .await;
    rig.keybind(KeybindAction::Record(ShortcutAction::PushToTalk))
        .await;
    rig.keybind(KeybindAction::Captured(KeyCombo {
        code: Some("KeyF".to_owned()),
        key: "f".to_owned(),
        global: true,
        ..KeyCombo::default()
    }))
    .await;
    rig.wait_for("push-to-talk applies, muted", |app| {
        app.machine.voice.ptt_active()
            && app.machine.voice.ptt_muted()
            && app.machine.shell.recording.is_none()
    })
    .await;
    until("the back end runs with the new binding", || {
        rig.backends.last().is_some_and(|control| control.running())
    })
    .await;
    let control = rig.backends.last().expect("a back end");
    assert!(!rig.snapshot().machine.ui.window_focused, "unfocused");
    assert!(control.emit(key("KeyF", Some("f"), NONE, true)));
    rig.wait_for("transmitting while held", |app| {
        !app.machine.voice.ptt_muted()
    })
    .await;
    assert!(control.emit(key("KeyF", Some("f"), NONE, false)));
    let released = std::time::Instant::now();
    rig.wait_for("muted again after the delay", |app| {
        app.machine.voice.ptt_muted()
    })
    .await;
    assert!(
        released.elapsed() >= RELEASE_DELAY - Duration::from_millis(50),
        "muted again only after the release delay ({:?})",
        released.elapsed()
    );
    rig.act(UserAction::SetVoiceSetting(
        VoiceSettingChange::TransmitMode(TransmitMode::VoiceActivity),
    ))
    .await;
    rig.wait_for("voice activity again", |app| {
        !app.machine.voice.ptt_active()
    })
    .await;

    // ---- mute and deafen by shortcut and from the tray -----------------------------------
    assert!(!rig.snapshot().machine.voice.local.self_mute);
    chord(&control, "KeyM", "M");
    rig.wait_for("muted by Ctrl+Shift+M", |app| {
        app.machine.voice.local.self_mute
    })
    .await;
    until("the tray says Unmute", || {
        has_label(rig.tray_model().as_ref(), "Unmute microphone")
    })
    .await;
    status
        .until("the payload says muted", |status| status.self_mute)
        .await;
    rig.tray().emit(TrayEvent::Item(TrayAction::ToggleMute));
    rig.wait_for("unmuted from the tray", |app| {
        !app.machine.voice.local.self_mute
    })
    .await;
    until("the tray says Mute", || {
        has_label(rig.tray_model().as_ref(), "Mute microphone")
    })
    .await;
    status
        .until("the payload says unmuted", |status| !status.self_mute)
        .await;
    chord(&control, "KeyD", "D");
    rig.wait_for("deafened by Ctrl+Shift+D", |app| {
        app.machine.voice.local.self_deaf
    })
    .await;
    until("the tray says Undeafen", || {
        has_label(rig.tray_model().as_ref(), "Undeafen")
    })
    .await;
    status
        .until("the payload says deafened", |status| status.self_deaf)
        .await;
    rig.tray().emit(TrayEvent::Item(TrayAction::ToggleDeafen));
    rig.wait_for("undeafened from the tray", |app| {
        !app.machine.voice.local.self_deaf && !app.machine.voice.local.self_mute
    })
    .await;
    until("the tray says Deafen", || {
        has_label(rig.tray_model().as_ref(), "Deafen")
    })
    .await;
    status
        .until("the payload says undeafened", |status| {
            !status.self_deaf && !status.self_mute
        })
        .await;

    // ---- the scripted mention: badge, tray dot, tooltip, attention ------------------------
    // READY already counts one mention in #general (`gateway/voice_ready.json`); grace's
    // (1.5 s) makes two, hedy's request (3.5 s) three. Every scripted event has come once
    // her request and the #lounge message are there.
    rig.wait_for("the scripted events", |app| {
        app.social
            .relationships
            .get(&HEDY)
            .is_some_and(|relationship| relationship.r#type == RelationshipType::IncomingRequest)
            && flaxative_core::read_state::unread(app, LOUNGE)
    })
    .await;
    until("the badge counts the mentions and the request", || {
        rig.badge.current() == BadgeState::Count(3)
    })
    .await;
    assert_eq!(
        rig.badge.states(),
        [
            BadgeState::Count(1),
            BadgeState::Count(2),
            BadgeState::Count(3)
        ],
        "READY's mention, grace's mention, hedy's request, in turn"
    );
    let models = rig.tray().models();
    assert!(
        models
            .iter()
            .any(|model| model.indicator && model.tooltip == "Aurora - Unread messages: 2"),
        "the tray's dot and tooltip for grace's mention"
    );
    let model = rig.tray_model().expect("a model");
    assert!(model.indicator);
    assert_eq!(model.tooltip, "Aurora - Unread messages: 3");
    // grace's mention came while the window was still hidden (before the tray's "Show"):
    // attention is asked of the window all the same (the daemon flashes a window it has).
    rig.with_window(|window| {
        assert!(
            window.commands.contains(&WindowCommand::Attention),
            "attention asked while hidden or unfocused: {:?}",
            window.commands
        );
    });

    // ---- read: all cleared; the unread message shows no dot with the badge setting off ---
    rig.setting(ShellSettingChange::UnreadBadge(false)).await;
    rig.act(UserAction::MarkRead(GENERAL)).await;
    until("the mentions are read", || {
        rig.badge.current() == BadgeState::Count(1)
    })
    .await;
    // hedy withdraws her request: the server's RELATIONSHIP_REMOVE. (Ignoring it from the
    // friends page is refused by the devserver, which does not keep scripted relationships.)
    rig.events
        .send(CoreEvent::Gateway(GatewayEvent::RelationshipRemove {
            id: HEDY,
            r#type: Some(RelationshipType::IncomingRequest),
        }))
        .await
        .expect("the runtime runs");
    rig.wait_for("hedy's request gone", |app| {
        !app.social.relationships.contains_key(&HEDY)
    })
    .await;
    until("the badge is cleared", || {
        rig.badge.current() == BadgeState::None
    })
    .await;
    until("the tray's dot is cleared", || {
        rig.tray_model()
            .is_some_and(|model| !model.indicator && model.tooltip == "Aurora")
    })
    .await;
    assert!(
        flaxative_core::read_state::unread(&rig.snapshot(), LOUNGE),
        "#lounge is still unread: only the setting hides its dot"
    );
    // The focus comes back: attention stops.
    rig.act(UserAction::WindowFocus(true)).await;
    until("attention stops", || {
        rig.with_window(|window| window.commands.contains(&WindowCommand::StopAttention))
    })
    .await;
    // With the setting on, the same unread message is a dot.
    rig.setting(ShellSettingChange::UnreadBadge(true)).await;
    until("the dot with the setting on", || {
        rig.badge.current() == BadgeState::Dot
            && rig.tray_model().is_some_and(|model| model.indicator)
    })
    .await;
    rig.setting(ShellSettingChange::UnreadBadge(false)).await;
    until("no dot with the setting off", || {
        rig.badge.current() == BadgeState::None
    })
    .await;

    // ---- a second launch with an invite link ----------------------------------------------
    let instance = rig.snapshot().session.instance.clone();
    let second_launch = |args: &[&str]| {
        let config = Config::parse(
            std::iter::once("flaxative").chain(args.iter().copied()),
            |_| None,
        )
        .expect("config");
        start_instance(
            &config,
            &rig.channel.scope,
            &rig.channel.runtime_dir,
            None,
            None,
        )
    };
    // `main` exits with success on `Handed` (apps/flaxative/src/main.rs).
    let start = tokio::task::block_in_place(|| second_launch(&[INVITE_LINK]));
    assert!(matches!(start, InstanceStart::Handed), "{start:?}");
    rig.wait_for("the invite's modal", |app| {
        app.invites
            .modal
            .as_ref()
            .is_some_and(|modal| modal.code == "lounge")
    })
    .await;
    rig.act(UserAction::Invite(flaxative_core::InviteAction::Close))
        .await;
    rig.wait_for("the modal closed", |app| app.invites.modal.is_none())
        .await;

    // ---- a link that names an instance: refused, logged by kind ---------------------------
    let start = tokio::task::block_in_place(|| second_launch(&[INSTANCE_LINK]));
    assert!(matches!(start, InstanceStart::Handed), "{start:?}");
    until("the refusal is logged", || {
        String::from_utf8_lossy(&log.lock().unwrap())
            .contains("the link tries to designate an instance")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let app = rig.snapshot();
    assert!(
        app.invites.modal.is_none(),
        "the refused link opened nothing"
    );
    assert!(logged_in(&app), "still logged in");
    assert_eq!(
        app.session.instance, instance,
        "the link did not change the instance"
    );

    // ---- a companion's set_mute: ignored with control off, applied with control on --------
    let (mut socket, hello) = status.connect().await;
    assert!(
        hello.get("capabilities").is_none(),
        "no control announced while off: {hello}"
    );
    send_text(&mut socket, r#"{"op":"set_mute","value":true}"#).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !rig.snapshot().machine.voice.local.self_mute,
        "control is off: set_mute is ignored"
    );
    drop(socket);
    rig.setting(ShellSettingChange::StatusApiControl(true))
        .await;
    rig.wait_for("control is on", |app| {
        app.machine
            .settings
            .as_ref()
            .is_some_and(|settings| settings.shell.status_api_control)
    })
    .await;
    // The change disconnects every client: a companion reconnects and reads the hello.
    let deadline = tokio::time::Instant::now() + STEP;
    let mut socket = loop {
        let (socket, hello) = status.connect().await;
        if hello["capabilities"] == serde_json::json!(["control"]) {
            break socket;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "control never announced: {hello}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    send_text(&mut socket, r#"{"op":"set_mute","value":true}"#).await;
    rig.wait_for("muted by the companion", |app| {
        app.machine.voice.local.self_mute
    })
    .await;
    status
        .until("the payload says muted", |status| status.self_mute)
        .await;
    until("the tray says Unmute", || {
        has_label(rig.tray_model().as_ref(), "Unmute microphone")
    })
    .await;
    drop(socket);

    // ---- the user moves the window, then closes it: hidden, voice continues ---------------
    rig.with_window(|window| window.user_moves(260, 150));
    rig.wait_for("the move is taken", |app| {
        app.machine.settings.as_ref().is_some_and(|settings| {
            settings.window.x == Some(260) && settings.window.y == Some(150)
        })
    })
    .await;
    rig.act(UserAction::Shell(ShellAction::Window(
        WindowRequest::CloseRequested,
    )))
    .await;
    until("the window hides", || {
        rig.with_window(|window| !window.shown() && window.commands.contains(&WindowCommand::Hide))
    })
    .await;
    rig.wait_for("the store knows it is hidden", |app| {
        !app.machine.shell.window.visible
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(connected_to_hangout(&rig.snapshot()), "voice continues");
    assert!(!rig.with_window(|window| window.exited()));
    assert!(!rig.handle().stopped_on_request());

    // ---- the tray's "Quit": a clean shutdown, everything written --------------------------
    rig.tray().emit(TrayEvent::Item(TrayAction::Quit));
    until("the window is told to quit", || {
        rig.with_window(|window| window.exited())
    })
    .await;
    let session_token = rig
        .snapshot()
        .session
        .token()
        .map(|token| token.expose_secret().to_owned());
    let paths = rig.paths.clone();
    let tray = rig.tray();
    // The daemon has exited: `main` sees the window gone and stops the runtime, which closes
    // the session and lets the queued writes land (`supervise`, apps/flaxative/src/main.rs).
    let handle = rig.handle.take().expect("the runtime");
    tokio::time::timeout(STEP, handle.shutdown())
        .await
        .expect("a clean shutdown");
    rig.stop().await;
    assert!(
        tray.removals() > 0,
        "the tray icon is removed at the shutdown"
    );
    let saved = flaxative_platform::settings::load(&paths);
    assert_eq!(
        (
            saved.window.x,
            saved.window.y,
            saved.window.w,
            saved.window.h
        ),
        (Some(260), Some(150), w, h),
        "the window's placement is written"
    );
    assert!(saved.shell.start_minimized);
    assert!(
        saved.shell.status_api_control,
        "the control switch is written"
    );
    assert!(!saved.shell.unread_badge, "the badge switch is written");
    assert!(saved.status_api.enabled);

    // ---- the log and the recording hold no key, no link, no token -------------------------
    let logged = String::from_utf8_lossy(&log.lock().unwrap()).into_owned();
    assert!(logged.contains("shortcut"), "the run's log is captured");
    let recorded = files_text(record.path());
    assert!(!recorded.is_empty(), "the session was recorded");
    for (name, text) in [("log", &logged), ("--record", &recorded)] {
        for code in ["KeyF", "KeyM", "KeyD"] {
            assert!(!text.contains(code), "{code} is in the {name}");
        }
        for character in ["f", "M", "D"] {
            for quoted in [
                format!("\"{character}\""),
                format!("'{character}'"),
                format!("key={character}"),
                format!("key: {character:?}"),
            ] {
                assert!(!text.contains(&quoted), "{quoted} is in the {name}");
            }
        }
        for link in [
            INVITE_LINK,
            INSTANCE_LINK,
            "elsewhere.example",
            "invite/lounge",
        ] {
            assert!(!text.contains(link), "a link is in the {name}");
        }
        assert!(
            !text.contains(&status_token),
            "the status API token is in the {name}"
        );
        if let Some(token) = &session_token {
            assert!(
                !text.contains(token.as_str()),
                "the session token is in the {name}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_tray_start_minimised_opens_and_close_quits() {
    let _log = log();
    let dir = tempfile::tempdir().expect("temp dir");
    earlier_run(&Paths::under(&dir.path().join("home")));
    let rig = Rig::start(dir.path(), &["--autostart"], TrayAvailability::NoHost, None);
    rig.start_ui().await;
    rig.wait_for("login and READY", logged_in).await;
    rig.wait_for("the tray's availability", |app| {
        app.machine.shell.tray == Some(TrayAvailability::NoHost)
    })
    .await;
    // Start-minimised with no tray to bring it back: the window opens.
    until("the window opens", || {
        rig.with_window(|window| window.shown())
    })
    .await;
    let (x, y, w, h) = SAVED_WINDOW;
    rig.with_window(|window| {
        assert_eq!(
            window.opened.first(),
            Some(&WindowPlacement {
                size: (w, h),
                position: Some((x, y)),
                maximized: false,
            })
        );
    });
    rig.act(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
    })
    .await;
    rig.wait_for("connected to Hangout", connected_to_hangout)
        .await;
    // Close quits: nothing would bring a hidden window back.
    rig.act(UserAction::Shell(ShellAction::Window(
        WindowRequest::CloseRequested,
    )))
    .await;
    until("the window quits", || {
        rig.with_window(|window| window.commands.contains(&WindowCommand::Quit))
    })
    .await;
    rig.with_window(|window| {
        assert!(!window.commands.contains(&WindowCommand::Hide));
        assert!(window.exited());
    });
    rig.stop().await;
}

/// #925: a binding recorded in Settings → Keybinds is in `settings.toml` after a clean
/// shutdown, and the next start registers it with the back end as the session did: its chord
/// mutes, the default it replaced does nothing.
#[tokio::test(flavor = "multi_thread")]
async fn recorded_shortcut_survives_a_restart() {
    let _log = log();
    let dir = tempfile::tempdir().expect("temp dir");
    let mute = ShortcutAction::ToggleMute;
    let ctrl_shift_j = KeyCombo {
        code: Some("KeyJ".to_owned()),
        key: "j".to_owned(),
        ctrl: true,
        shift: true,
        global: true,
        ..KeyCombo::default()
    };

    // ---- first run: Toggle mute becomes Ctrl+Shift+J ---------------------------------------
    let rig = Rig::start(dir.path(), &[], TrayAvailability::Available, None);
    rig.start_ui().await;
    rig.wait_for("login and READY", logged_in).await;
    rig.keybind(KeybindAction::Clear(mute, 0)).await;
    rig.keybind(KeybindAction::Record(mute)).await;
    rig.keybind(KeybindAction::Captured(ctrl_shift_j.clone()))
        .await;
    rig.wait_for("the binding is recorded", |app| {
        app.machine.shell.recording.is_none()
            && app.machine.shell.keybinds.effective(mute) == [ctrl_shift_j.clone()]
    })
    .await;
    let paths = rig.paths.clone();
    tokio::time::timeout(STEP, rig.stop())
        .await
        .expect("a clean shutdown");
    let saved = flaxative_platform::settings::load(&paths);
    assert_eq!(
        saved.keybinds.get(mute.id()),
        Some(&[ctrl_shift_j.clone()][..]),
        "the binding is written"
    );

    // ---- restart: loaded, registered, and the chord mutes ----------------------------------
    let rig = Rig::start(dir.path(), &[], TrayAvailability::Available, None);
    let app = rig
        .wait_for("the settings", |app| app.machine.settings.is_some())
        .await;
    assert_eq!(app.machine.shell.keybinds.effective(mute), [ctrl_shift_j]);
    rig.start_ui().await;
    rig.wait_for("login and READY", logged_in).await;
    until("a running back end", || {
        rig.backends.last().is_some_and(|control| control.running())
    })
    .await;
    let control = rig.backends.last().expect("a back end");
    chord(&control, "KeyM", "M");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !rig.snapshot().machine.voice.local.self_mute,
        "the replaced default does nothing"
    );
    chord(&control, "KeyJ", "J");
    rig.wait_for("muted by the loaded Ctrl+Shift+J", |app| {
        app.machine.voice.local.self_mute
    })
    .await;
    rig.stop().await;
}

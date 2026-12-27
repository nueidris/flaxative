//! The daemon's window lifecycle (Desktop shell plan, Task 32; spec §5.3, §7.1), driven with
//! synthetic window events and a fake `WindowHost`, without a display: the shell opens the
//! first window where the store's rules say, reports close requests and the window's changes
//! to the store, carries out its answers per windowing system, and keeps the application and
//! view state across a closed window.

use std::sync::{Arc, Mutex};

use flaxative_core::persist::PersistResult;
use flaxative_core::shell::window::{Launch, restore};
use flaxative_core::shell::{
    ActivationToken, Rect, ShellAction, TrayAvailability, WindowPlacement, WindowRequest,
};
use flaxative_core::voice::SoundBytes;
use flaxative_core::{App, CoreConfig, CoreEvent, LocalSettings, UserAction, WindowCommand};
use flaxative_ui::app::{Services, TestDaemon};
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::shell::{
    Lifecycle, LifecycleEvent, WindowHost, WindowOp, WindowRef, WindowSystem, announce,
};
use flaxative_ui::{UiMessage, WindowEvent};
use flaxative_video::FrameBus;
use iced::futures::future::BoxFuture;
use iced::window::raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WindowHandle, XlibDisplayHandle, XlibWindowHandle,
};
use iced::window::{self, Mode};
use iced::{Point, Size};
use tokio::sync::{mpsc, watch};
use url::Url;
use uuid::Uuid;

const SYSTEMS: [WindowSystem; 3] = [
    WindowSystem::Windows,
    WindowSystem::X11,
    WindowSystem::Wayland,
];

struct NoFiles;

impl SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<SoundBytes, FileError>> {
        Box::pin(async { Err(FileError::Unsupported) })
    }
}

/// What the fake host was told, in order.
#[derive(Default)]
struct FakeHost(Mutex<Vec<String>>);

impl FakeHost {
    fn told(&self) -> Vec<String> {
        self.0.lock().expect("lock").clone()
    }
}

impl WindowHost for FakeHost {
    fn opened(&self, window: WindowRef) {
        let what = match window.window_handle() {
            RawWindowHandle::Xlib(handle) => format!("opened xlib {}", handle.window),
            _ => "opened other".to_owned(),
        };
        self.0.lock().expect("lock").push(what);
    }

    fn closed(&self) {
        self.0.lock().expect("lock").push("closed".to_owned());
    }
}

/// A window as `window::run` hands it over, with made-up X11 handles.
struct FakeWindow;

impl HasWindowHandle for FakeWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = RawWindowHandle::Xlib(XlibWindowHandle::new(42));
        // SAFETY: the handle is never used as a real window; the fake host only reads it.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

impl HasDisplayHandle for FakeWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let raw = RawDisplayHandle::Xlib(XlibDisplayHandle::new(None, 0));
        // SAFETY: as above, never used as a real display.
        Ok(unsafe { DisplayHandle::borrow_raw(raw) })
    }
}

/// A store with its settings loaded (the defaults), logged out.
fn loaded() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.test").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    app
}

struct Booted {
    daemon: TestDaemon,
    events: mpsc::Receiver<flaxative_core::ClientEvent>,
    host: Arc<FakeHost>,
    _snapshots: watch::Sender<Arc<flaxative_core::ClientSnapshot>>,
}

fn boot(app: App, launch: Launch, system: WindowSystem) -> Booted {
    let (snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(app));
    let (events_tx, events) = mpsc::channel(64);
    let host = Arc::new(FakeHost::default());
    let mut services = Services::new(Arc::new(NoFiles), FrameBus::new());
    services.window_host = Some(Arc::clone(&host) as Arc<dyn WindowHost>);
    services.launch = launch;
    let daemon = TestDaemon::boot(snapshots, events_tx, services, system);
    Booted {
        daemon,
        events,
        host,
        _snapshots: snapshots_tx,
    }
}

/// The window requests the shell reported to the store, in order.
fn reported(events: &mut mpsc::Receiver<flaxative_core::ClientEvent>) -> Vec<WindowRequest> {
    let mut requests = Vec::new();
    while let Some(event) = events
        .try_recv()
        .ok()
        .and_then(flaxative_ui::testing::account_event)
    {
        if let CoreEvent::User(UserAction::Shell(ShellAction::Window(request))) = event {
            requests.push(request);
        }
    }
    requests
}

fn event(id: window::Id, event: window::Event) -> UiMessage {
    UiMessage::WindowLifecycle(LifecycleEvent::Window(id, event))
}

fn opened_at(position: Option<Point>, size: Size) -> window::Event {
    window::Event::Opened { position, size }
}

/// The booted daemon's first window, opened as `id`.
fn open_first(booted: &mut Booted) -> window::Id {
    let ops = booted.daemon.take_ops();
    let Some(WindowOp::Open(placement)) = ops.first() else {
        panic!("the first window opens: {ops:?}");
    };
    let id = window::Id::unique();
    #[expect(clippy::cast_precision_loss, reason = "small test sizes")]
    let size = Size::new(placement.size.0 as f32, placement.size.1 as f32);
    booted.daemon.update(event(id, opened_at(None, size)));
    id
}

/// A lifecycle whose first window is open as `id`.
fn lifecycle_opened(system: WindowSystem) -> (Lifecycle, window::Id) {
    let placement = WindowPlacement {
        size: (1280, 800),
        position: None,
        maximized: false,
    };
    let (mut lifecycle, ops) = Lifecycle::start(system, placement, true);
    assert_eq!(ops, vec![WindowOp::Open(placement)]);
    let id = window::Id::unique();
    lifecycle.event(LifecycleEvent::Window(
        id,
        opened_at(None, Size::new(1280.0, 800.0)),
    ));
    (lifecycle, id)
}

#[test]
fn first_window_uses_restored_placement() {
    let mut app = loaded();
    let displays = vec![Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1040,
    }];
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .displays
        .clone_from(&displays);
    let saved = {
        let window = &mut Arc::make_mut(&mut app.machine)
            .settings
            .as_mut()
            .expect("settings")
            .window;
        window.x = Some(100);
        window.y = Some(80);
        window.w = 1000;
        window.h = 700;
        window.maximized = true;
        *window
    };
    let mut booted = boot(app, Launch::default(), WindowSystem::X11);
    let ops = booted.daemon.take_ops();
    let expected = restore(saved, &displays);
    assert_eq!(expected.position, Some((100, 80)));
    assert_eq!(ops.first(), Some(&WindowOp::Open(expected)));
    assert!(booted.daemon.lifecycle().opening());

    // X11 ignores `maximized` at creation: it is asked again once the window is there, and
    // the host gets the window's handles.
    let id = window::Id::unique();
    booted.daemon.update(event(
        id,
        opened_at(Some(Point::new(100.0, 80.0)), Size::new(1000.0, 700.0)),
    ));
    let ops = booted.daemon.take_ops();
    assert!(ops.contains(&WindowOp::Maximize(id, true)), "{ops:?}");
    assert!(ops.contains(&WindowOp::Announce(id)), "{ops:?}");
    assert_eq!(booted.daemon.lifecycle().window(), Some(id));
    assert!(reported(&mut booted.events).contains(&WindowRequest::Shown));

    // `--reset-window-state` ignores the stored state.
    let mut app = loaded();
    Arc::make_mut(&mut app.machine)
        .settings
        .as_mut()
        .expect("settings")
        .window
        .w = 1000;
    let mut booted = boot(
        app,
        Launch {
            reset_window_state: true,
            ..Launch::default()
        },
        WindowSystem::X11,
    );
    let Some(WindowOp::Open(placement)) = booted.daemon.take_ops().first().cloned() else {
        panic!("a window opens");
    };
    assert_eq!(placement.size, (1280, 800));
}

#[test]
fn start_hidden_opens_none() {
    let mut app = loaded();
    {
        let shell = &mut Arc::make_mut(&mut app.machine)
            .settings
            .as_mut()
            .expect("settings")
            .shell;
        shell.start_minimized = true;
    }
    std::sync::Arc::make_mut(&mut app.machine).shell.tray = Some(TrayAvailability::Available);
    let autostart = Launch {
        autostart: true,
        ..Launch::default()
    };
    let mut booted = boot(app.clone(), autostart, WindowSystem::Wayland);
    let ops = booted.daemon.take_ops();
    assert!(
        !ops.iter().any(|op| matches!(op, WindowOp::Open(_))),
        "{ops:?}"
    );
    assert_eq!(booted.daemon.lifecycle().window(), None);
    assert!(!booted.daemon.lifecycle().opening());
    // Reported hidden, so the store shows it if the tray goes away.
    assert_eq!(reported(&mut booted.events), vec![WindowRequest::Hidden]);

    // The tray brings it: a show opens the first window.
    booted
        .daemon
        .update(UiMessage::WindowCommand(WindowCommand::Show));
    assert!(matches!(
        booted.daemon.take_ops().first(),
        Some(WindowOp::Open(_))
    ));

    // Without `--autostart`, the window opens.
    let mut booted = boot(app, Launch::default(), WindowSystem::Wayland);
    assert!(matches!(
        booted.daemon.take_ops().first(),
        Some(WindowOp::Open(_))
    ));
}

#[test]
fn close_request_follows_store() {
    for system in SYSTEMS {
        let mut booted = boot(loaded(), Launch::default(), system);
        let id = open_first(&mut booted);
        booted.daemon.take_ops();
        let _ = reported(&mut booted.events);

        // The shell decides nothing: it asks the store.
        booted
            .daemon
            .update(event(id, window::Event::CloseRequested));
        let ops = booted.daemon.take_ops();
        assert_eq!(
            ops,
            vec![WindowOp::Report(WindowRequest::CloseRequested)],
            "{system:?}"
        );
        assert_eq!(
            reported(&mut booted.events),
            vec![WindowRequest::CloseRequested]
        );
        assert!(booted.daemon.lifecycle().shown(), "{system:?}");

        // The store's answer is carried out: hide…
        booted
            .daemon
            .update(UiMessage::WindowCommand(WindowCommand::Hide));
        assert!(!booted.daemon.lifecycle().shown(), "{system:?}");
        assert!(!booted.daemon.lifecycle().exiting(), "{system:?}");
        assert_eq!(reported(&mut booted.events), vec![WindowRequest::Hidden]);

        // …or quit.
        let mut booted = boot(loaded(), Launch::default(), system);
        let id = open_first(&mut booted);
        booted
            .daemon
            .update(event(id, window::Event::CloseRequested));
        booted
            .daemon
            .update(UiMessage::WindowCommand(WindowCommand::Quit));
        assert_eq!(
            booted.daemon.take_ops().last(),
            Some(&WindowOp::Exit),
            "{system:?}"
        );
    }
}

#[test]
fn hide_and_show_per_platform() {
    for system in SYSTEMS {
        let (mut lifecycle, id) = lifecycle_opened(system);
        let ops = lifecycle.command(&WindowCommand::Hide);
        if system == WindowSystem::Wayland {
            // A Wayland window cannot be hidden: it is closed, the daemon keeps running.
            assert_eq!(
                ops,
                vec![
                    WindowOp::HostClosed,
                    WindowOp::Close(id),
                    WindowOp::Report(WindowRequest::Hidden),
                ]
            );
            assert_eq!(lifecycle.window(), None);
            // A show while it closes opens a new window once `Closed` comes, not before.
            assert_eq!(lifecycle.command(&WindowCommand::Show), Vec::new());
            let ops = lifecycle.event(LifecycleEvent::Window(id, window::Event::Closed));
            assert!(matches!(ops.as_slice(), [WindowOp::Open(_)]), "{ops:?}");
            let reopened = window::Id::unique();
            let ops = lifecycle.event(LifecycleEvent::Window(
                reopened,
                opened_at(None, Size::new(1280.0, 800.0)),
            ));
            assert!(ops.contains(&WindowOp::Announce(reopened)), "{ops:?}");
            assert!(ops.contains(&WindowOp::Report(WindowRequest::Shown)));
            assert_eq!(lifecycle.window(), Some(reopened));
        } else {
            assert_eq!(
                ops,
                vec![
                    WindowOp::SetMode(id, Mode::Hidden),
                    WindowOp::Report(WindowRequest::Hidden),
                ],
                "{system:?}"
            );
            assert_eq!(lifecycle.window(), Some(id), "{system:?}");
            assert_eq!(
                lifecycle.command(&WindowCommand::Show),
                vec![
                    WindowOp::SetMode(id, Mode::Windowed),
                    WindowOp::Focus(id),
                    WindowOp::Report(WindowRequest::Shown),
                ],
                "{system:?}"
            );
        }
        assert!(lifecycle.shown(), "{system:?}");
        // A shown window is focused by a show, and raised (un-minimised) by a raise or an
        // activation.
        let id = lifecycle.window().expect("open");
        assert_eq!(
            lifecycle.command(&WindowCommand::Show),
            vec![WindowOp::Focus(id)]
        );
        assert_eq!(
            lifecycle.command(&WindowCommand::Activate(ActivationToken::new(
                "t".to_owned()
            ))),
            vec![WindowOp::Restore(id), WindowOp::Focus(id)]
        );
        // A hide before `Closed` cancels the reopen (Wayland); a second hide does nothing.
        let ops = lifecycle.command(&WindowCommand::Hide);
        assert!(!ops.is_empty());
        assert_eq!(lifecycle.command(&WindowCommand::Hide), Vec::new());
        if system == WindowSystem::Wayland {
            lifecycle.command(&WindowCommand::Show);
            lifecycle.command(&WindowCommand::Hide);
            assert_eq!(
                lifecycle.event(LifecycleEvent::Window(id, window::Event::Closed)),
                Vec::new()
            );
            assert_eq!(lifecycle.window(), None);
        }
    }

    // `Close` closes the window on every system; the daemon keeps running.
    for system in SYSTEMS {
        let (mut lifecycle, id) = lifecycle_opened(system);
        let ops = lifecycle.command(&WindowCommand::Close);
        assert!(ops.contains(&WindowOp::Close(id)), "{system:?}");
        assert!(!ops.contains(&WindowOp::Exit));
        assert!(!lifecycle.exiting());
    }
}

#[test]
fn reopen_after_close_keeps_app_and_local() {
    let mut booted = boot(loaded(), Launch::default(), WindowSystem::Wayland);
    let id = open_first(&mut booted);
    let app = Arc::clone(booted.daemon.app());
    booted.daemon.local_mut().settings.shift = true;

    booted
        .daemon
        .update(UiMessage::WindowCommand(WindowCommand::Hide));
    assert!(booted.daemon.take_ops().contains(&WindowOp::Close(id)));
    booted.daemon.update(event(id, window::Event::Closed));
    assert_eq!(booted.daemon.lifecycle().window(), None);

    booted
        .daemon
        .update(UiMessage::WindowCommand(WindowCommand::Show));
    let Some(WindowOp::Open(placement)) = booted.daemon.take_ops().first().cloned() else {
        panic!("a new window opens");
    };
    assert_eq!(placement.size, (1280, 800), "at the kept placement");
    let reopened = window::Id::unique();
    booted
        .daemon
        .update(event(reopened, opened_at(None, Size::new(1280.0, 800.0))));
    assert_eq!(booted.daemon.lifecycle().window(), Some(reopened));
    assert!(
        Arc::ptr_eq(booted.daemon.app(), &app),
        "the store's snapshot"
    );
    assert!(booted.daemon.local().settings.shift, "the view state");
}

#[test]
fn raise_targets_the_main_window() {
    // A notification click raises the window the lifecycle opened, never whichever window
    // happens to be the oldest (#623): another window is not the main one.
    let (mut lifecycle, main) = lifecycle_opened(WindowSystem::X11);
    let other = window::Id::unique();
    assert_eq!(
        lifecycle.event(LifecycleEvent::Window(
            other,
            opened_at(None, Size::new(400.0, 300.0)),
        )),
        vec![WindowOp::Close(other)]
    );
    assert_eq!(lifecycle.window(), Some(main));
    assert_eq!(
        lifecycle.command(&WindowCommand::Raise),
        vec![WindowOp::Restore(main), WindowOp::Focus(main)]
    );
}

#[test]
fn quit_command_exits() {
    for system in SYSTEMS {
        let mut booted = boot(loaded(), Launch::default(), system);
        open_first(&mut booted);
        booted.daemon.take_ops();
        booted
            .daemon
            .update(UiMessage::WindowCommand(WindowCommand::Quit));
        assert_eq!(
            booted.daemon.take_ops(),
            vec![WindowOp::HostClosed, WindowOp::Exit],
            "{system:?}"
        );
        assert!(booted.daemon.lifecycle().exiting());
        // Nothing after: a late show opens nothing.
        booted
            .daemon
            .update(UiMessage::WindowCommand(WindowCommand::Show));
        assert_eq!(booted.daemon.take_ops(), Vec::new());
    }

    // Quit without a window (started hidden) ends the daemon too.
    let mut booted = boot(loaded(), Launch::default(), WindowSystem::Wayland);
    booted.daemon.take_ops();
    booted
        .daemon
        .update(UiMessage::WindowCommand(WindowCommand::Quit));
    assert_eq!(booted.daemon.take_ops().last(), Some(&WindowOp::Exit));

    // The runtime gone ends it as well.
    let mut booted = boot(loaded(), Launch::default(), WindowSystem::X11);
    open_first(&mut booted);
    booted.daemon.take_ops();
    booted.daemon.update(UiMessage::Window(WindowEvent::Close));
    assert_eq!(
        booted.daemon.take_ops(),
        vec![WindowOp::HostClosed, WindowOp::Exit]
    );
}

#[test]
fn window_events_reported() {
    let mut booted = boot(loaded(), Launch::default(), WindowSystem::X11);
    let ops = booted.daemon.take_ops();
    let Some(WindowOp::Open(placement)) = ops.first() else {
        panic!("{ops:?}");
    };
    assert_eq!(placement.position, None);
    let id = window::Id::unique();
    booted.daemon.update(event(
        id,
        opened_at(Some(Point::new(40.0, 50.0)), Size::new(1280.0, 800.0)),
    ));
    let _ = reported(&mut booted.events);

    booted
        .daemon
        .update(event(id, window::Event::Moved(Point::new(300.4, 200.6))));
    booted
        .daemon
        .update(event(id, window::Event::Resized(Size::new(1100.0, 700.0))));
    // iced has no maximise or minimise event: the shell asks after a resize.
    assert!(booted.daemon.take_ops().contains(&WindowOp::QueryState(id)));
    booted
        .daemon
        .update(UiMessage::WindowLifecycle(LifecycleEvent::State {
            id,
            maximized: false,
            minimized: Some(false),
        }));
    assert_eq!(
        reported(&mut booted.events),
        vec![
            WindowRequest::Moved { x: 300, y: 201 },
            WindowRequest::Resized {
                width: 1100,
                height: 700,
            },
        ]
    );

    booted
        .daemon
        .update(event(id, window::Event::Resized(Size::new(1920.0, 1040.0))));
    booted
        .daemon
        .update(UiMessage::WindowLifecycle(LifecycleEvent::State {
            id,
            maximized: true,
            minimized: Some(false),
        }));
    assert_eq!(
        reported(&mut booted.events),
        vec![
            WindowRequest::Maximized(true),
            WindowRequest::Resized {
                width: 1920,
                height: 1040,
            },
        ]
    );
    // The placement to reopen at keeps the normal size.
    assert_eq!(
        booted.daemon.lifecycle().placement().size,
        (1100, 700),
        "the normal size"
    );

    // Minimised (asked after the focus went).
    booted.daemon.update(event(id, window::Event::Unfocused));
    assert!(booted.daemon.take_ops().contains(&WindowOp::QueryState(id)));
    booted
        .daemon
        .update(UiMessage::WindowLifecycle(LifecycleEvent::State {
            id,
            maximized: true,
            minimized: Some(true),
        }));
    let requests = reported(&mut booted.events);
    assert!(requests.contains(&WindowRequest::Minimized), "{requests:?}");

    // An answer about a window that is gone changes nothing.
    booted
        .daemon
        .update(UiMessage::WindowLifecycle(LifecycleEvent::State {
            id: window::Id::unique(),
            maximized: false,
            minimized: Some(false),
        }));
    assert_eq!(reported(&mut booted.events), Vec::new());
}

/// X11 reports the client area, one title bar below where the window was placed: the
/// offset is taken off every report, so a restored position does not creep down.
#[test]
fn x11_frame_offset_is_not_saved() {
    let placement = WindowPlacement {
        size: (900, 600),
        position: Some((40, 50)),
        maximized: false,
    };
    let (mut lifecycle, _) = Lifecycle::start(WindowSystem::X11, placement, true);
    let id = window::Id::unique();
    lifecycle.event(LifecycleEvent::Window(
        id,
        opened_at(Some(Point::new(40.0, 78.0)), Size::new(900.0, 600.0)),
    ));
    assert_eq!(lifecycle.placement().position, Some((40, 50)));
    let ops = lifecycle.event(LifecycleEvent::Window(
        id,
        window::Event::Moved(Point::new(140.0, 178.0)),
    ));
    assert_eq!(
        ops,
        vec![WindowOp::Report(WindowRequest::Moved { x: 140, y: 150 })]
    );
}

#[test]
fn fullscreen_uses_monitor_mode_and_preserves_normal_or_maximized_placement() {
    for system in SYSTEMS {
        for maximized in [false, true] {
            let placement = WindowPlacement {
                position: Some((40, 50)),
                size: (900, 600),
                maximized,
            };
            let (mut lifecycle, _) = Lifecycle::start(system, placement, true);
            let id = window::Id::unique();
            lifecycle.event(LifecycleEvent::Window(
                id,
                opened_at(Some(Point::new(40.0, 50.0)), Size::new(900.0, 600.0)),
            ));
            assert!(
                lifecycle
                    .fullscreen(true)
                    .contains(&WindowOp::SetMode(id, Mode::Fullscreen))
            );
            assert!(lifecycle.fullscreen(true).is_empty());
            lifecycle.event(LifecycleEvent::Window(
                id,
                window::Event::Moved(Point::new(0.0, 0.0)),
            ));
            lifecycle.event(LifecycleEvent::Window(
                id,
                window::Event::Resized(Size::new(1920.0, 1080.0)),
            ));
            lifecycle.event(LifecycleEvent::State {
                id,
                maximized: !maximized,
                minimized: Some(false),
            });
            assert_eq!(lifecycle.placement(), placement);
            // A final fullscreen resize whose state query arrives after Exit must not
            // replace the normal placement with full-monitor dimensions.
            lifecycle.event(LifecycleEvent::Window(
                id,
                window::Event::Resized(Size::new(1920.0, 1080.0)),
            ));
            assert!(
                lifecycle
                    .fullscreen(false)
                    .contains(&WindowOp::SetMode(id, Mode::Windowed))
            );
            lifecycle.event(LifecycleEvent::State {
                id,
                maximized,
                minimized: Some(false),
            });
            assert_eq!(lifecycle.placement(), placement);
        }
    }
}

#[test]
fn host_told_on_open_and_close() {
    let mut booted = boot(loaded(), Launch::default(), WindowSystem::Wayland);
    let id = open_first(&mut booted);
    assert!(booted.daemon.take_ops().contains(&WindowOp::Announce(id)));
    // What `window::run` runs for `Announce`.
    announce(booted.host.as_ref(), &FakeWindow);
    assert_eq!(booted.host.told(), vec!["opened xlib 42"]);

    // Told before the close is asked for: `window::run` no longer reaches a closed window.
    booted
        .daemon
        .update(UiMessage::WindowCommand(WindowCommand::Hide));
    let ops = booted.daemon.take_ops();
    assert_eq!(ops.first(), Some(&WindowOp::HostClosed), "{ops:?}");
    assert_eq!(booted.host.told(), vec!["opened xlib 42", "closed"]);
    booted.daemon.update(event(id, window::Event::Closed));
    assert_eq!(booted.host.told().len(), 2, "told once");

    // A window the system closes: the host learns it from `Closed`.
    let mut booted = boot(loaded(), Launch::default(), WindowSystem::X11);
    let id = open_first(&mut booted);
    booted.daemon.update(event(id, window::Event::Closed));
    assert_eq!(booted.host.told(), vec!["closed"]);
    assert!(reported(&mut booted.events).contains(&WindowRequest::Hidden));

    // A hidden X11 window lives on: the host keeps it.
    let mut booted = boot(loaded(), Launch::default(), WindowSystem::X11);
    open_first(&mut booted);
    booted
        .daemon
        .update(UiMessage::WindowCommand(WindowCommand::Hide));
    assert_eq!(booted.host.told(), Vec::<String>::new());

    // The handles are never printed.
    let window = WindowRef::new(
        RawWindowHandle::Xlib(XlibWindowHandle::new(42)),
        RawDisplayHandle::Xlib(XlibDisplayHandle::new(None, 0)),
    );
    assert_eq!(format!("{window:?}"), "WindowRef(Some(X11))");
}

#[test]
fn no_frames_without_window() {
    use flaxative_core::voice::stream::GoLive;
    use flaxative_core::voice::{
        Degradation, EncodeParams, EncoderBackend, SourceChoice, VideoCodec,
    };

    let mut app = loaded();
    // The own screen share is live and has no frame yet: the clock wants to run.
    app.voice.streams.outgoing = GoLive::Live {
        source: SourceChoice::SystemPicker,
        video_sid: None,
        audio_sid: None,
        codec: VideoCodec::Vp8,
        params: EncodeParams {
            width: 1280,
            height: 720,
            fps: 30,
            max_bitrate: 2_500_000,
            degradation: Degradation::MaintainResolution,
            scalability_mode: None,
            encoder_gpu: None,
            backend: EncoderBackend::Auto,
            motion: false,
        },
    };
    for system in SYSTEMS {
        let mut booted = boot(app.clone(), Launch::default(), system);
        assert!(!booted.daemon.clock_running(), "{system:?}: no window yet");
        let id = open_first(&mut booted);
        assert!(booted.daemon.clock_running(), "{system:?}: shown");
        booted.daemon.update(event(id, window::Event::Unfocused));
        assert!(
            booted.daemon.clock_running(),
            "{system:?}: still visible unfocused"
        );
        if system != WindowSystem::Wayland {
            let state = |minimized| {
                UiMessage::WindowLifecycle(LifecycleEvent::State {
                    id,
                    maximized: false,
                    minimized: Some(minimized),
                })
            };
            booted.daemon.update(state(true));
            assert!(!booted.daemon.clock_running(), "{system:?}: minimised");
            let _ = booted.daemon.take_ops();

            // Restoring from the taskbar may only report focus, without a resize.
            booted.daemon.update(event(id, window::Event::Focused));
            assert!(booted.daemon.take_ops().contains(&WindowOp::QueryState(id)));
            booted.daemon.update(state(false));
            assert!(booted.daemon.clock_running(), "{system:?}: restored");
        } else {
            // Wayland supplies no minimisation state.
            booted
                .daemon
                .update(UiMessage::WindowLifecycle(LifecycleEvent::State {
                    id,
                    maximized: false,
                    minimized: None,
                }));
            assert!(booted.daemon.clock_running(), "{system:?}: unknown state");
        }
        booted
            .daemon
            .update(UiMessage::WindowCommand(WindowCommand::Hide));
        assert!(!booted.daemon.clock_running(), "{system:?}: hidden");
        if system == WindowSystem::Wayland {
            booted.daemon.update(event(id, window::Event::Closed));
            assert!(!booted.daemon.clock_running(), "closed");
        }
        booted
            .daemon
            .update(UiMessage::WindowCommand(WindowCommand::Show));
        if system != WindowSystem::Wayland {
            assert!(booted.daemon.clock_running(), "{system:?}: shown again");
        }
    }
}

/// The `WindowVisible` changes the shell told the store, in order.
fn visibility(events: &mut mpsc::Receiver<flaxative_core::ClientEvent>) -> Vec<bool> {
    let mut told = Vec::new();
    while let Some(event) = events
        .try_recv()
        .ok()
        .and_then(flaxative_ui::testing::account_event)
    {
        if let CoreEvent::User(UserAction::WindowVisible(visible)) = event {
            told.push(visible);
        }
    }
    told
}

/// #420: the store hears when the window is minimised or hidden, and when it is visible
/// again, once per change (videos are held meanwhile); the focus alone changes nothing.
#[test]
fn window_visibility_reported() {
    let mut booted = boot(loaded(), Launch::default(), WindowSystem::X11);
    let id = open_first(&mut booted);
    assert_eq!(
        visibility(&mut booted.events),
        Vec::<bool>::new(),
        "visible"
    );

    booted.daemon.update(event(id, window::Event::Unfocused));
    assert_eq!(visibility(&mut booted.events), Vec::<bool>::new());

    let state = |minimized| {
        UiMessage::WindowLifecycle(LifecycleEvent::State {
            id,
            maximized: false,
            minimized: Some(minimized),
        })
    };
    booted.daemon.update(state(true));
    booted.daemon.update(state(true));
    assert_eq!(visibility(&mut booted.events), vec![false], "minimised");
    booted.daemon.update(state(false));
    assert_eq!(visibility(&mut booted.events), vec![true], "restored");

    booted
        .daemon
        .update(UiMessage::WindowCommand(WindowCommand::Hide));
    assert_eq!(visibility(&mut booted.events), vec![false], "hidden");
    booted
        .daemon
        .update(UiMessage::WindowCommand(WindowCommand::Show));
    assert_eq!(
        visibility(&mut booted.events),
        vec![true],
        "shown again (X11)"
    );
}

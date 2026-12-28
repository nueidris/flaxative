//! `activation::activate` (Desktop shell Task 30, spec §10.2): raising the client's own window
//! with an `xdg_activation_v1` token.
//!
//! On every OS: a window that is not a Wayland window is `Unsupported`, and no error or
//! `Debug` output carries the token. On Linux, opt-in (`FLUXER_DESKTOP_TESTS=1` and a
//! `WAYLAND_DISPLAY`): [`second_launch_raises_window`] opens two toplevels on the compositor,
//! the second plays a launcher (it takes the focus and asks for a token), and the first is
//! activated with that token through the shipped call. Run it only inside a private compositor
//! (`kwin_wayland --virtual`, headless sway), never on the desktop in use; the crate README says
//! how.

use std::ffi::c_void;
use std::num::NonZeroIsize;
use std::ptr::NonNull;

use flaxative_core::shell::ActivationToken;
use flaxative_platform::activation::{ActivationError, activate};
use flaxative_platform::notify::{Clicked, Notification};
use flaxative_ui::shell::WindowRef;
use fluxer_proto::Snowflake;
use iced::window::raw_window_handle::{
    RawDisplayHandle, RawWindowHandle, Win32WindowHandle, WindowsDisplayHandle, XcbDisplayHandle,
    XcbWindowHandle, XlibDisplayHandle, XlibWindowHandle,
};

const SECRET: &str = "kwin-activation-token-0123456789";

fn x11_window() -> WindowRef {
    WindowRef::new(
        RawWindowHandle::Xlib(XlibWindowHandle::new(0x0420_0001)),
        RawDisplayHandle::Xlib(XlibDisplayHandle::new(None, 0)),
    )
}

#[test]
fn unsupported_off_wayland() {
    let token = ActivationToken::new(SECRET);
    let xcb = WindowRef::new(
        RawWindowHandle::Xcb(XcbWindowHandle::new(
            std::num::NonZeroU32::new(0x0420_0001).expect("non-zero"),
        )),
        RawDisplayHandle::Xcb(XcbDisplayHandle::new(None, 0)),
    );
    let win32 = WindowRef::new(
        RawWindowHandle::Win32(Win32WindowHandle::new(
            NonZeroIsize::new(0x1234).expect("non-zero"),
        )),
        RawDisplayHandle::Windows(WindowsDisplayHandle::new()),
    );
    for window in [x11_window(), xcb, win32] {
        // SAFETY: a window that is not a Wayland window is answered before any handle is used;
        // these handles are never dereferenced.
        let result = unsafe { activate(&window, &token) };
        assert_eq!(result, Err(ActivationError::Unsupported), "{window:?}");
    }
}

#[test]
fn unsupported_for_a_wayland_surface_on_an_x11_display() {
    // A mixed pair (never produced by winit) is not a Wayland window either.
    let mut dangling = 0u8;
    let surface = NonNull::from(&mut dangling).cast::<c_void>();
    let window = WindowRef::new(
        RawWindowHandle::Wayland(iced::window::raw_window_handle::WaylandWindowHandle::new(
            surface,
        )),
        RawDisplayHandle::Xlib(XlibDisplayHandle::new(None, 0)),
    );
    // SAFETY: the pair is refused before either pointer is used.
    let result = unsafe { activate(&window, &ActivationToken::new(SECRET)) };
    assert_eq!(result, Err(ActivationError::Unsupported));
}

#[test]
fn token_never_in_debug() {
    let token = ActivationToken::new(SECRET);
    let errors = [
        ActivationError::Unsupported,
        ActivationError::EmptyToken,
        ActivationError::NotOffered,
        ActivationError::NoSurface,
        ActivationError::Connection("Broken pipe (os error 32)".to_owned()),
    ];
    for error in &errors {
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains(SECRET), "{shown}");
        assert!(!shown.is_empty());
    }
    let clicked = Clicked {
        notification: Notification {
            title: "ada in #general".to_owned(),
            body: "ping".to_owned(),
            channel_id: Snowflake(1),
            message_id: Snowflake(2),
            scope: None,
            icon: None,
        },
        activation_token: Some(token.clone()),
    };
    let shown = format!("{clicked:?} {token:?}");
    assert!(!shown.contains(SECRET), "{shown}");
    assert!(shown.contains("ActivationToken"), "{shown}");
}

#[test]
fn an_empty_token_is_refused_before_the_window_is_used() {
    // SAFETY: an empty token is refused before the handles are read.
    let result = unsafe { activate(&x11_window(), &ActivationToken::new("")) };
    assert_eq!(result, Err(ActivationError::EmptyToken));
}

/// Opt-in: the first instance's window is raised with the token a launcher (the second
/// launch) asked for. `FLUXER_DESKTOP_TESTS=1`, inside a private compositor only.
#[cfg(target_os = "linux")]
#[test]
fn second_launch_raises_window() {
    if std::env::var_os("FLUXER_DESKTOP_TESTS").is_none()
        || std::env::var_os("WAYLAND_DISPLAY").is_none_or(|display| display.is_empty())
    {
        eprintln!("skipped: needs FLUXER_DESKTOP_TESTS=1 and a (private) Wayland compositor");
        return;
    }
    wayland::second_launch_raises_window();
}

#[cfg(target_os = "linux")]
mod wayland {
    use std::ffi::c_void;
    use std::io::Write;
    use std::os::fd::AsFd;
    use std::ptr::NonNull;
    use std::time::{Duration, Instant};

    use flaxative_core::shell::ActivationToken;
    use flaxative_platform::activation::activate;
    use flaxative_ui::shell::WindowRef;
    use iced::window::raw_window_handle::{
        RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
    };
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_buffer::WlBuffer;
    use wayland_client::protocol::wl_compositor::WlCompositor;
    use wayland_client::protocol::wl_registry::WlRegistry;
    use wayland_client::protocol::wl_shm::{Format, WlShm};
    use wayland_client::protocol::wl_shm_pool::WlShmPool;
    use wayland_client::protocol::wl_surface::WlSurface;
    use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_token_v1::{
        self, XdgActivationTokenV1,
    };
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;
    use wayland_protocols::xdg::shell::client::xdg_surface::{self, XdgSurface};
    use wayland_protocols::xdg::shell::client::xdg_toplevel::{self, XdgToplevel};
    use wayland_protocols::xdg::shell::client::xdg_wm_base::{self, XdgWmBase};

    const WAIT: Duration = Duration::from_secs(10);
    const SIZE: i32 = 64;

    #[derive(Default)]
    struct State {
        activated: bool,
        configured: bool,
        token: Option<String>,
    }

    /// A mapped toplevel on its own connection, as a separate program has.
    struct Toplevel {
        connection: Connection,
        queue: EventQueue<State>,
        state: State,
        surface: WlSurface,
        activation: XdgActivationV1,
        _parts: (XdgWmBase, XdgSurface, XdgToplevel, WlBuffer),
    }

    impl Toplevel {
        fn open(title: &str) -> Self {
            let connection = Connection::connect_to_env().expect("connect to WAYLAND_DISPLAY");
            let (globals, mut queue) = registry_queue_init::<State>(&connection).expect("registry");
            let qh = queue.handle();
            let compositor: WlCompositor = globals.bind(&qh, 1..=4, ()).expect("wl_compositor");
            let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
            let wm_base: XdgWmBase = globals.bind(&qh, 1..=2, ()).expect("xdg_wm_base");
            let activation: XdgActivationV1 =
                globals.bind(&qh, 1..=1, ()).expect("xdg_activation_v1");

            let stride = SIZE * 4;
            let len = usize::try_from(stride * SIZE).expect("size");
            let mut file = tempfile::tempfile().expect("shm file");
            file.write_all(&vec![0xc0; len]).expect("fill the buffer");
            let pool = shm.create_pool(file.as_fd(), stride * SIZE, &qh, ());
            let buffer = pool.create_buffer(0, SIZE, SIZE, stride, Format::Xrgb8888, &qh, ());
            pool.destroy();

            let surface = compositor.create_surface(&qh, ());
            let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
            let toplevel = xdg_surface.get_toplevel(&qh, ());
            toplevel.set_title(title.to_owned());
            toplevel.set_app_id("flaxative-activation-test".to_owned());
            surface.commit();

            let mut state = State::default();
            let deadline = Instant::now() + WAIT;
            while !state.configured {
                assert!(Instant::now() < deadline, "{title}: never configured");
                queue.blocking_dispatch(&mut state).expect("dispatch");
            }
            surface.attach(Some(&buffer), 0, 0);
            surface.damage(0, 0, SIZE, SIZE);
            surface.commit();
            connection.flush().expect("flush");
            Self {
                connection,
                queue,
                state,
                surface,
                activation,
                _parts: (wm_base, xdg_surface, toplevel, buffer),
            }
        }

        /// Reads events until `done` holds, or panics after [`WAIT`].
        fn wait_until(&mut self, what: &str, done: impl Fn(&State) -> bool) {
            let deadline = Instant::now() + WAIT;
            loop {
                self.queue.roundtrip(&mut self.state).expect("roundtrip");
                if done(&self.state) {
                    return;
                }
                assert!(Instant::now() < deadline, "timed out: {what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// What a launcher does: a token asked for its own (focused) surface.
        fn request_token(&mut self) -> String {
            let qh = self.queue.handle();
            let token = self.activation.get_activation_token(&qh, ());
            token.set_surface(&self.surface);
            token.set_app_id("flaxative-activation-test".to_owned());
            token.commit();
            self.state.token = None;
            self.wait_until("the activation token", |state| state.token.is_some());
            token.destroy();
            self.state.token.take().unwrap_or_default()
        }

        /// The window's handles as `window::run` gives them to the `WindowHost`.
        fn window_ref(&self) -> WindowRef {
            let display = NonNull::new(self.connection.backend().display_ptr().cast::<c_void>())
                .expect("a wl_display");
            let surface =
                NonNull::new(self.surface.id().as_ptr().cast::<c_void>()).expect("a wl_surface");
            WindowRef::new(
                RawWindowHandle::Wayland(WaylandWindowHandle::new(surface)),
                RawDisplayHandle::Wayland(WaylandDisplayHandle::new(display)),
            )
        }
    }

    pub fn second_launch_raises_window() {
        let mut first = Toplevel::open("Flaxative activation test: first instance");
        first.wait_until("the first window is focused", |state| state.activated);
        // The second launch's launcher covers it and takes the focus.
        let mut cover = Toplevel::open("Flaxative activation test: launcher");
        cover.wait_until("the launcher is focused", |state| state.activated);
        first.wait_until("the first window lost the focus", |state| !state.activated);

        let token = ActivationToken::new(cover.request_token());
        assert!(!token.as_str().is_empty(), "the compositor gave no token");
        let window = first.window_ref();
        // SAFETY: the toplevel and its connection live until the end of this function, and no
        // other thread uses them.
        let sent = unsafe { activate(&window, &token) };
        assert_eq!(sent, Ok(()));
        first.wait_until("the first window is raised and focused", |state| {
            state.activated
        });
    }

    impl Dispatch<WlRegistry, GlobalListContents> for State {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: <WlRegistry as Proxy>::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<XdgWmBase, ()> for State {
        fn event(
            _: &mut Self,
            wm_base: &XdgWmBase,
            event: xdg_wm_base::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_wm_base::Event::Ping { serial } = event {
                wm_base.pong(serial);
            }
        }
    }

    impl Dispatch<XdgSurface, ()> for State {
        fn event(
            state: &mut Self,
            surface: &XdgSurface,
            event: xdg_surface::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_surface::Event::Configure { serial } = event {
                surface.ack_configure(serial);
                state.configured = true;
            }
        }
    }

    impl Dispatch<XdgToplevel, ()> for State {
        fn event(
            state: &mut Self,
            _: &XdgToplevel,
            event: xdg_toplevel::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_toplevel::Event::Configure { states, .. } = event {
                let activated = xdg_toplevel::State::Activated as u32;
                state.activated = states
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|bytes| u32::from_ne_bytes(*bytes) == activated);
            }
        }
    }

    impl Dispatch<XdgActivationTokenV1, ()> for State {
        fn event(
            state: &mut Self,
            _: &XdgActivationTokenV1,
            event: xdg_activation_token_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_activation_token_v1::Event::Done { token } = event {
                state.token = Some(token);
            }
        }
    }

    delegate_noop!(State: ignore WlShm);
    delegate_noop!(State: ignore WlCompositor);
    delegate_noop!(State: ignore WlSurface);
    delegate_noop!(State: ignore WlShmPool);
    delegate_noop!(State: ignore WlBuffer);
    delegate_noop!(State: ignore XdgActivationV1);
}

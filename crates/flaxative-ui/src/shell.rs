//! The window lifecycle of the daemon (Desktop shell plan, Task 32; spec §5.3, §7.1) and the
//! [`WindowHost`] boundary.
//!
//! The client runs as an `iced::daemon`: the process outlives its window, which close to tray
//! needs on Wayland, where a window cannot be hidden (winit's `set_visible` is empty; the
//! findings are in the crate README, "Window lifecycle"). [`Lifecycle`] keeps the one window's
//! id and decides, as data ([`WindowOp`]), what iced is asked: it never decides what a close
//! or a minimise does. A close request is reported to the store
//! (`WindowRequest::CloseRequested`), whose rules (`flaxative_core::shell::window`) answer with a
//! [`WindowCommand`], which [`Lifecycle::command`] carries out:
//!
//! - `Hide` is `window::set_mode(Hidden)` on Windows and X11, and `window::close` on Wayland;
//!   `Show` reverses it (`Windowed` and focus, or a new window at the kept placement).
//! - `Close` closes the window and the daemon keeps running; `Quit` ends the daemon (the
//!   runtime's shutdown follows in `apps/flaxative`, as when the window used to close).
//! - `Raise` and `Activate` show, un-minimise and focus it; `Attention` and `StopAttention`
//!   ask for the user's attention or stop.
//!
//! The window's moves, sizes, maximise and minimise changes, and whether it is shown, are
//! reported to the store as `WindowRequest`s ([`WindowOp::Report`]), which saves them.
//!
//! [`WindowHost`] is the crate's third sanctioned boundary (`CLAUDE.md`): the UI hands the
//! window's raw handles to the injected host when the window opens (through `window::run`,
//! [`announce`]) and tells it before the window closes, so `flaxative-platform` can put the
//! badge on it and activate it. The UI calls nothing else of it.

use std::fmt;
use std::sync::Arc;

use flaxative_core::WindowCommand;
use flaxative_core::shell::{WindowPlacement, WindowRequest};
use iced::window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use iced::window::{self, Mode};
use iced::{Point, Size};

use crate::widgets::title_bar::Edge;

/// The windowing system the window runs on: it decides what "hide" does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WindowSystem {
    Windows,
    X11,
    Wayland,
}

impl WindowSystem {
    /// The guess before the window exists: winit takes Wayland when `WAYLAND_DISPLAY` is set
    /// and not empty. The window's raw handle corrects it once the window is open.
    #[must_use]
    pub fn guess() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty()) {
            Self::Wayland
        } else {
            Self::X11
        }
    }

    /// The system a raw window handle belongs to; `None` for the others.
    #[must_use]
    pub fn of(handle: &RawWindowHandle) -> Option<Self> {
        match handle {
            RawWindowHandle::Wayland(_) => Some(Self::Wayland),
            RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_) => Some(Self::X11),
            RawWindowHandle::Win32(_) => Some(Self::Windows),
            _ => None,
        }
    }

    /// Whether `window::set_mode(Hidden)` hides a window: not on Wayland, where hiding is
    /// closing the window and showing is opening a new one.
    #[must_use]
    pub fn hides(self) -> bool {
        self != Self::Wayland
    }
}

/// The window's raw window and display handles, handed to the [`WindowHost`] when the window
/// opens. They stay valid until [`WindowHost::closed`]; the host must not use them after.
#[derive(Clone, Copy)]
pub struct WindowRef {
    window: RawWindowHandle,
    display: RawDisplayHandle,
}

// SAFETY: a `WindowRef` only carries the handles (an `HWND`, an X11 window id and display
// pointer, a Wayland surface and display pointer); nothing here dereferences them. The host
// that uses them (`flaxative-platform`'s badge and activation) does so with the platform's own
// thread rules, and only between `WindowHost::opened` and `WindowHost::closed`.
unsafe impl Send for WindowRef {}
// SAFETY: as for `Send`: shared references give out copies of the handles, nothing more.
unsafe impl Sync for WindowRef {}

impl WindowRef {
    #[must_use]
    pub fn new(window: RawWindowHandle, display: RawDisplayHandle) -> Self {
        Self { window, display }
    }

    /// The raw window handle (`HWND`, X11 window, Wayland surface).
    #[must_use]
    pub fn window_handle(&self) -> RawWindowHandle {
        self.window
    }

    /// The raw display handle (the X11 display, the Wayland display).
    #[must_use]
    pub fn display_handle(&self) -> RawDisplayHandle {
        self.display
    }

    /// The windowing system of the window; `None` for one the client does not know.
    #[must_use]
    pub fn system(&self) -> Option<WindowSystem> {
        WindowSystem::of(&self.window)
    }
}

/// Names the system only: handles are addresses and ids, never logged.
impl fmt::Debug for WindowRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("WindowRef").field(&self.system()).finish()
    }
}

/// What the UI tells the platform about its window, injected by `apps/flaxative` like
/// [`Dialogs`](crate::files::Dialogs): the window opened (with its handles), or is about to
/// close. Called on the UI's thread; a host keeps the [`WindowRef`] and drops it on
/// [`WindowHost::closed`].
pub trait WindowHost: Send + Sync {
    /// The window opened; `window` is valid until [`WindowHost::closed`].
    fn opened(&self, window: WindowRef);
    /// Windows may need its actual placement captured before toolkit fullscreen.
    fn before_fullscreen(&self) {}
    /// Correct platform-specific fullscreen bounds after the toolkit mode transition.
    fn after_fullscreen(&self, _fullscreen: bool) {}
    /// The window is about to close (or the client to quit): the last `WindowRef` is gone.
    fn closed(&self);
}

/// Tells `host` that `window` opened, with its raw handles; nothing when they cannot be read.
/// The body of the `window::run` callback ([`WindowOp::Announce`]).
pub fn announce(host: &dyn WindowHost, window: &dyn window::Window) {
    let (Ok(handle), Ok(display)) = (window.window_handle(), window.display_handle()) else {
        return;
    };
    host.opened(WindowRef::new(handle.as_raw(), display.as_raw()));
}

/// What the daemon hears about its window.
#[derive(Clone, Debug, PartialEq)]
pub enum LifecycleEvent {
    /// A window event (`window::events()`; redraws are left out).
    Window(window::Id, window::Event),
    /// The answers of `window::is_maximized` and `window::is_minimized`, asked after each
    /// resize and focus loss: iced has no maximise or minimise event.
    State {
        id: window::Id,
        maximized: bool,
        minimized: Option<bool>,
    },
}

/// What [`Lifecycle`] asks of iced and of the store, as data so tests see the decisions
/// without a display. The shell performs them in order.
#[derive(Clone, Debug, PartialEq)]
pub enum WindowOp {
    /// Open a window at the placement.
    Open(WindowPlacement),
    SetMode(window::Id, Mode),
    Close(window::Id),
    Focus(window::Id),
    /// Un-minimise.
    Restore(window::Id),
    Maximize(window::Id, bool),
    /// Ask for the user's attention (`true`) or stop.
    Attention(window::Id, bool),
    /// Ask `is_maximized` and `is_minimized` ([`LifecycleEvent::State`]).
    QueryState(window::Id),
    /// Hand the window's handles to the [`WindowHost`] (`window::run`, [`announce`]).
    Announce(window::Id),
    /// Tell the [`WindowHost`] the window is about to close; done before the close itself,
    /// as `window::run` no longer reaches a closed window.
    HostClosed,
    /// Report to the store (`UserAction::Shell(ShellAction::Window(..))`).
    Report(WindowRequest),
    /// End the daemon.
    Exit,
    /// The client's title bar (#1500, `widgets::title_bar`): "Minimize window"
    /// (`window::minimize`).
    Minimize(window::Id),
    /// "Maximize window" or "Restore window", or a double click on the bar
    /// (`window::toggle_maximize`).
    ToggleMaximize(window::Id),
    /// A press on the bar that moved: the system's move (`window::drag`).
    Drag(window::Id),
    /// A press on the resize band: the system's resize from that edge (`window::drag_resize`).
    DragResize(window::Id, Edge),
    /// A right press on the bar: the system's window menu (`window::show_system_menu`).
    ShowSystemMenu(window::Id),
    /// "Use the system title bar" changed while the window is open: its decorations are
    /// turned on or off (`window::toggle_decorations`).
    ToggleDecorations(window::Id),
}

/// The largest offset between where a window was placed and where X11 reports it that is
/// taken for the window manager's frame (a title bar and a border).
const MAX_FRAME_OFFSET: i32 = 64;

/// The one window of the daemon: open or not, shown or hidden, and where it is.
#[derive(Clone, Debug)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "the window's independent states"
)]
pub struct Lifecycle {
    system: WindowSystem,
    /// The open window, hidden or not (and while it closes).
    window: Option<window::Id>,
    /// A window was asked for and has not reported `Opened` yet.
    opening: bool,
    /// A hide came while the window was opening: it is hidden once open.
    hide_when_opened: bool,
    /// Hidden with `set_mode(Hidden)`.
    hidden: bool,
    /// Asked to close, `Closed` not reported yet: neither shown nor focusable.
    closing: Option<window::Id>,
    /// A show came while [`Lifecycle::closing`]: a new window opens once `Closed` comes.
    reopen_after_close: bool,
    /// The host was handed the open window and not told it closed.
    announced: bool,
    /// Where the window opens again, kept current from its events.
    placement: WindowPlacement,
    /// The position the window was opened at, until its first report says how far the
    /// window manager's frame moved it (X11).
    requested_position: Option<(i32, i32)>,
    /// What X11 reports minus what was placed (the frame); subtracted from every report.
    frame_offset: (i32, i32),
    /// The last size reported, until `is_maximized` says whether it is the normal size.
    pending_size: Option<(u32, u32)>,
    maximized: bool,
    minimized: bool,
    fullscreen: bool,
    exiting: bool,
    /// The application's scale factor, the zoom (`app::scale_factor`), as iced last
    /// measured the window with: see [`Lifecycle::set_zoom`].
    zoom: f32,
}

impl Lifecycle {
    /// The daemon's start: a window at `placement` when `open`, else none (reported hidden,
    /// so the store opens it if no tray comes).
    #[must_use]
    pub fn start(
        system: WindowSystem,
        placement: WindowPlacement,
        open: bool,
    ) -> (Self, Vec<WindowOp>) {
        let mut lifecycle = Self {
            system,
            window: None,
            opening: false,
            hide_when_opened: false,
            hidden: false,
            closing: None,
            reopen_after_close: false,
            announced: false,
            placement,
            requested_position: None,
            frame_offset: (0, 0),
            pending_size: None,
            maximized: placement.maximized,
            minimized: false,
            fullscreen: false,
            exiting: false,
            zoom: 1.0,
        };
        let ops = if open {
            lifecycle.open()
        } else {
            vec![WindowOp::Report(WindowRequest::Hidden)]
        };
        (lifecycle, ops)
    }

    /// The windowing system, as guessed and then read from the window's handle.
    #[must_use]
    pub fn system(&self) -> WindowSystem {
        self.system
    }

    /// The open window (hidden or not), unless it is closing.
    #[must_use]
    pub fn window(&self) -> Option<window::Id> {
        self.window.filter(|_| self.closing.is_none())
    }

    /// Whether a window is on screen: open, not hidden, not closing. Frames and animations
    /// run only then.
    #[must_use]
    pub fn shown(&self) -> bool {
        self.window().is_some() && !self.hidden
    }

    /// Whether the window is minimised, as far as the window system says (X11 and Windows;
    /// Wayland does not tell, so there it stays `false`).
    #[must_use]
    pub fn minimized(&self) -> bool {
        self.minimized
    }

    /// Whether the window is maximised, as far as the window system said
    /// ([`LifecycleEvent::State`]); the title bar shows "Restore window" then and lays no
    /// resize band.
    #[must_use]
    pub fn maximized(&self) -> bool {
        self.maximized
    }

    /// Whether a window was asked for and has not opened yet.
    #[must_use]
    pub fn opening(&self) -> bool {
        self.opening
    }

    /// Whether the daemon is ending.
    #[must_use]
    pub fn exiting(&self) -> bool {
        self.exiting
    }

    /// Where the window opens again.
    #[must_use]
    pub fn placement(&self) -> WindowPlacement {
        self.placement
    }

    /// Sets the application's scale factor, the zoom (`app::scale_factor`), the shell gives
    /// iced (#1214).
    ///
    /// iced reports the content size (`Opened`, `Resized`) and `Moved`'s position in its own
    /// logical pixels, the monitor's divided by the zoom (`iced_winit` 0.14.1,
    /// `conversion::window_event` with the viewport's factor, monitor × zoom), while
    /// `Opened`'s position is the monitor's (`Window::position`). The placement and the
    /// reports are kept in the monitor's logical pixels, which do not change with the zoom
    /// (and are what every file written before the zoom existed holds): reported sizes and
    /// moves are multiplied by the zoom here, and `app::placement_settings` divides the size
    /// by it, as iced multiplies `Settings::size` by it when it opens a window. A zoom change
    /// does not resize an open window (iced keeps its physical size and rebuilds the
    /// viewport), so nothing saved changes with it.
    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = if zoom.is_finite() && zoom > 0.0 {
            zoom
        } else {
            1.0
        };
    }

    /// The application's scale factor as last set ([`Lifecycle::set_zoom`]).
    #[must_use]
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    /// Corrects the windowing system from the open window's handle.
    pub fn set_system(&mut self, system: WindowSystem) {
        self.system = system;
    }

    fn open(&mut self) -> Vec<WindowOp> {
        self.opening = true;
        self.requested_position = self.placement.position;
        vec![WindowOp::Open(self.placement)]
    }

    /// What a window event does.
    pub fn event(&mut self, event: LifecycleEvent) -> Vec<WindowOp> {
        match event {
            LifecycleEvent::Window(id, event) => self.window_event(id, event),
            LifecycleEvent::State {
                id,
                maximized,
                minimized,
            } => self.state(id, maximized, minimized),
        }
    }

    fn window_event(&mut self, id: window::Id, event: window::Event) -> Vec<WindowOp> {
        match event {
            window::Event::Opened { position, size } => self.opened(id, position, size),
            _ if self.window != Some(id) => Vec::new(),
            window::Event::Closed => self.closed(id),
            // A closing window's late events are not the user's.
            _ if self.closing == Some(id) => Vec::new(),
            window::Event::CloseRequested => {
                vec![WindowOp::Report(WindowRequest::CloseRequested)]
            }
            window::Event::Moved(position) => {
                self.moved(Point::new(position.x * self.zoom, position.y * self.zoom))
            }
            window::Event::Resized(size) => {
                self.pending_size = Some((
                    logical(size.width * self.zoom),
                    logical(size.height * self.zoom),
                ));
                vec![WindowOp::QueryState(id)]
            }
            // Minimising takes the focus away (and Windows reports no resize for it on
            // every version): ask.
            window::Event::Unfocused => vec![WindowOp::QueryState(id)],
            // Restoring a minimised window can take focus without a resize. Query the
            // actual state so visibility-gated render subscriptions resume promptly.
            window::Event::Focused if self.minimized => vec![WindowOp::QueryState(id)],
            _ => Vec::new(),
        }
    }

    fn opened(&mut self, id: window::Id, position: Option<Point>, size: Size) -> Vec<WindowOp> {
        if self.window.is_some_and(|open| open != id) {
            // A second window is never asked for; one that opens anyway is not ours.
            return vec![WindowOp::Close(id)];
        }
        self.window = Some(id);
        self.opening = false;
        self.hidden = false;
        self.minimized = false;
        self.announced = true;
        // The content size is the zoom's; the position is already the monitor's.
        let size = (
            logical(size.width * self.zoom),
            logical(size.height * self.zoom),
        );
        if !self.placement.maximized && size.0 > 0 && size.1 > 0 {
            self.placement.size = size;
        }
        if let Some(position) = position {
            self.note_position(position);
        }
        let mut ops = vec![
            WindowOp::Announce(id),
            WindowOp::QueryState(id),
            WindowOp::Report(WindowRequest::Shown),
        ];
        // X11 window managers ignore `Settings::maximized` (winit asks while the window is
        // still unmapped): asked again once it is there.
        if self.placement.maximized {
            ops.push(WindowOp::Maximize(id, true));
        }
        if self.fullscreen {
            ops.push(WindowOp::SetMode(id, Mode::Fullscreen));
        }
        if std::mem::take(&mut self.hide_when_opened) {
            ops.extend(self.hide());
        }
        ops
    }

    fn closed(&mut self, id: window::Id) -> Vec<WindowOp> {
        let ours = self.closing.take() == Some(id);
        self.window = None;
        self.hidden = false;
        let reopen = ours && std::mem::take(&mut self.reopen_after_close);
        self.reopen_after_close = false;
        let mut ops = Vec::new();
        if std::mem::take(&mut self.announced) {
            // Closed by the system, not by a command: the host learns it now.
            ops.push(WindowOp::HostClosed);
        }
        if !ours {
            ops.push(WindowOp::Report(WindowRequest::Hidden));
        }
        if reopen && !self.exiting {
            ops.extend(self.open());
        }
        ops
    }

    fn moved(&mut self, position: Point) -> Vec<WindowOp> {
        let (x, y) = self.note_position(position);
        if self.maximized || self.fullscreen || self.minimized {
            return Vec::new();
        }
        vec![WindowOp::Report(WindowRequest::Moved { x, y })]
    }

    /// Takes a reported position into the placement, without the X11 frame; the position.
    fn note_position(&mut self, position: Point) -> (i32, i32) {
        let reported = (rounded(position.x), rounded(position.y));
        if let Some(requested) = self.requested_position.take()
            && self.system == WindowSystem::X11
        {
            let offset = (
                reported.0.saturating_sub(requested.0),
                reported.1.saturating_sub(requested.1),
            );
            if offset.0.abs() <= MAX_FRAME_OFFSET && offset.1.abs() <= MAX_FRAME_OFFSET {
                self.frame_offset = offset;
            }
        }
        let position = (
            reported.0.saturating_sub(self.frame_offset.0),
            reported.1.saturating_sub(self.frame_offset.1),
        );
        if !self.maximized && !self.fullscreen && !self.minimized {
            self.placement.position = Some(position);
        }
        position
    }

    fn state(&mut self, id: window::Id, maximized: bool, minimized: Option<bool>) -> Vec<WindowOp> {
        // An answer can come after its window closed.
        if self.window() != Some(id) {
            return Vec::new();
        }
        let mut ops = Vec::new();
        if maximized != self.maximized && !self.fullscreen {
            self.maximized = maximized;
            self.placement.maximized = maximized;
            ops.push(WindowOp::Report(WindowRequest::Maximized(maximized)));
        }
        match minimized {
            Some(true) if !self.minimized => {
                self.minimized = true;
                ops.push(WindowOp::Report(WindowRequest::Minimized));
            }
            Some(false) => self.minimized = false,
            _ => {}
        }
        if let Some((width, height)) = self.pending_size.take()
            && width > 0
            && height > 0
            && !self.minimized
        {
            if !self.maximized && !self.fullscreen {
                self.placement.size = (width, height);
            }
            ops.push(WindowOp::Report(WindowRequest::Resized { width, height }));
        }
        ops
    }

    /// What the store's window command does.
    pub fn command(&mut self, command: &WindowCommand) -> Vec<WindowOp> {
        if self.exiting {
            return Vec::new();
        }
        match command {
            WindowCommand::Show => self.show(false),
            // Platform activation with the token is the runtime's (Desktop shell Task 30).
            WindowCommand::Raise | WindowCommand::Activate(_) => self.show(true),
            WindowCommand::Hide => self.hide(),
            WindowCommand::Close => self.close(),
            WindowCommand::Attention => self
                .window()
                .map(|id| vec![WindowOp::Attention(id, true)])
                .unwrap_or_default(),
            WindowCommand::StopAttention => self
                .window()
                .map(|id| vec![WindowOp::Attention(id, false)])
                .unwrap_or_default(),
            WindowCommand::Quit => self.quit(),
            // The app shell's, which has the theme.
            WindowCommand::TurnOffTheme => Vec::new(),
        }
    }

    /// Ends the daemon: the host is told first.
    pub fn quit(&mut self) -> Vec<WindowOp> {
        if self.exiting {
            return Vec::new();
        }
        self.exiting = true;
        let mut ops = Vec::new();
        if std::mem::take(&mut self.announced) {
            ops.push(WindowOp::HostClosed);
        }
        ops.push(WindowOp::Exit);
        ops
    }

    /// Shows the window: `set_mode(Windowed)` and focus for a hidden one, a new window at the
    /// kept placement when there is none. `raise` also un-minimises it.
    fn show(&mut self, raise: bool) -> Vec<WindowOp> {
        self.hide_when_opened = false;
        if self.closing.is_some() {
            // Focusing a closing window would do nothing and nothing would reopen it.
            self.reopen_after_close = true;
            return Vec::new();
        }
        match self.window {
            Some(id) if self.hidden => {
                self.hidden = false;
                let mode = if self.fullscreen {
                    Mode::Fullscreen
                } else {
                    Mode::Windowed
                };
                vec![
                    WindowOp::SetMode(id, mode),
                    WindowOp::Focus(id),
                    WindowOp::Report(WindowRequest::Shown),
                ]
            }
            Some(id) if raise || self.minimized => {
                self.minimized = false;
                vec![WindowOp::Restore(id), WindowOp::Focus(id)]
            }
            Some(id) => vec![WindowOp::Focus(id)],
            None if self.opening => Vec::new(),
            None => self.open(),
        }
    }

    /// Hides the shown window: `set_mode(Hidden)` where it hides, `close` on Wayland.
    fn hide(&mut self) -> Vec<WindowOp> {
        if self.closing.is_some() {
            // Already going away; a show asked meanwhile is cancelled.
            self.reopen_after_close = false;
            return Vec::new();
        }
        let Some(id) = self.window else {
            if self.opening {
                self.hide_when_opened = true;
            }
            return Vec::new();
        };
        if self.hidden {
            return Vec::new();
        }
        if self.system.hides() {
            self.hidden = true;
            vec![
                WindowOp::SetMode(id, Mode::Hidden),
                WindowOp::Report(WindowRequest::Hidden),
            ]
        } else {
            self.close_window(id)
        }
    }

    /// Closes the window; the daemon keeps running.
    fn close(&mut self) -> Vec<WindowOp> {
        if self.closing.is_some() {
            self.reopen_after_close = false;
            return Vec::new();
        }
        match self.window {
            Some(id) => self.close_window(id),
            None => {
                self.hide_when_opened = self.opening;
                Vec::new()
            }
        }
    }

    fn close_window(&mut self, id: window::Id) -> Vec<WindowOp> {
        self.closing = Some(id);
        let mut ops = Vec::new();
        if std::mem::take(&mut self.announced) {
            ops.push(WindowOp::HostClosed);
        }
        ops.push(WindowOp::Close(id));
        ops.push(WindowOp::Report(WindowRequest::Hidden));
        ops
    }

    /// The call view's or a video's fullscreen changed: the window follows while shown, and
    /// the store learns it (fullscreen is never saved).
    pub fn fullscreen(&mut self, fullscreen: bool) -> Vec<WindowOp> {
        if self.fullscreen == fullscreen {
            return Vec::new();
        }
        // Do not persist a late fullscreen resize as the restored window geometry.
        self.pending_size = None;
        self.fullscreen = fullscreen;
        let mut ops = Vec::new();
        if let Some(id) = self.window().filter(|_| !self.hidden) {
            let mode = if fullscreen {
                Mode::Fullscreen
            } else {
                Mode::Windowed
            };
            ops.push(WindowOp::SetMode(id, mode));
        }
        ops.push(WindowOp::Report(WindowRequest::Fullscreen(fullscreen)));
        ops
    }
}

/// A logical length as whole pixels: rounded, never negative.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "clamped to the u32 range first"
)]
fn logical(length: f32) -> u32 {
    if length.is_finite() {
        length.round().clamp(0.0, u32::MAX as f32) as u32
    } else {
        0
    }
}

/// A logical coordinate as whole pixels.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "clamped to the i32 range first"
)]
fn rounded(coordinate: f32) -> i32 {
    if coordinate.is_finite() {
        coordinate.round().clamp(i32::MIN as f32, i32::MAX as f32) as i32
    } else {
        0
    }
}

/// The host as the shell holds it.
pub(crate) type Host = Option<Arc<dyn WindowHost>>;

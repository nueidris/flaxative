//! The desktop shell's part of the effect runtime (Desktop shell plan, Task 33; spec §5.3,
//! §6, §7, §9, §10): it carries out the store's [`ShellCommand`]s against `flaxative-platform`
//! and reports what the platform says back as `CoreEvent`s.
//!
//! - The tray ([`ShellPlatform::tray`]): made at start (not with `--no-tray`, which reports
//!   [`TrayAvailability::Disabled`]); every new model is handed to it, its clicks come back as
//!   `ShellAction::Tray` and its availability as `ShellEvent::TrayAvailability`. Removed when
//!   the shutdown begins.
//! - Autostart ([`ShellPlatform::autostart`]): its state is read at start and after each
//!   change; `SetAutostart` writes or removes the entry.
//! - The badge ([`ShellPlatform::badge`]): one per window the [`ShellWindowHost`] reports
//!   (the Windows overlay icon belongs to the window), set again when the window opens and
//!   re-applied when it is shown; dark or not as "Use dark taskbar badge" says.
//! - Raising the window with an activation token ([`ShellPlatform::activate`], #941): a
//!   `WindowCommand::Activate` (a second launch's `XDG_ACTIVATION_TOKEN`, or a tray or
//!   notification click's token, [`with_token`]) is handed to `xdg_activation_v1` on the open
//!   window before the command reaches it ([`ShellRuntime::raise`]), under the lock the
//!   [`ShellWindowHost`] keeps the window's handles under. Where that cannot be done on
//!   Wayland, or a raise comes without a token there, a window without the focus asks for
//!   attention instead (a focused one has nothing to ask for).
//! - The displays' work areas, once at start, before the settings are loaded, so the first
//!   window is placed with them.
//! - Whether the system lets notification sounds play ([`ShellPlatform::sound_allowed`]): asked
//!   every [`SOUND_POLL`] (the original keeps the answer for 1 s, `POLICY_CACHE_TTL_MS`) and
//!   reported when it changes, so the store's gate has an answer at most that old when a sound
//!   is about to play.
//! - The desktop entry and the URL schemes, once at start (`InstallDesktopEntry`).
//! - The single-instance channel ([`InstanceServer`]): a second launch's message is answered
//!   `ok` at once and reaches the store as `ShellEvent::Instance`; once the shutdown began it
//!   is answered `busy` (the second launch waits and takes over). The channel is closed, and
//!   the lock released, before any relaunch (#754).
//! - Quit and restart are the runtime's (`runtime.rs`): the existing shutdown, then, for a
//!   restart, [`ShellPlatform::relaunch`] with [`relaunch_args`].
//!
//! [`start_instance`] is what `main` does first of all: take the instance, or hand this
//! launch's message to the client already running.
//!
//! Every blocking call (D-Bus, the registry, the file system) runs on one thread of its own,
//! in order. Nothing here logs a link, a token or a path the user gave.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use flaxative_core::shell::{
    ActivationToken, AutostartState, AutostartUnavailable, BadgeState, InstanceMessage, Rect,
    ShellAction, ShellCommand, ShellEvent, TrayAction, TrayAvailability,
};
use flaxative_core::{CoreEvent, Machine, UserAction, WindowCommand};
use flaxative_platform::activation::ActivationError;
use flaxative_platform::autostart::{Autostart, FakeAutostart};
use flaxative_platform::badge::{Badge, NoBadge};
use flaxative_platform::desktop_entry;
use flaxative_platform::single_instance::{self, Instance, InstanceListener, SendOutcome};
use flaxative_platform::tray::{Tray, TrayEvent, TraySink};
use flaxative_platform::update::appimage;
use flaxative_ui::shell::{WindowHost, WindowRef, WindowSystem};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::audio_rt::Sink;
use crate::config::{Config, is_link_argument};

/// How often the system is asked whether notification sounds may play.
pub const SOUND_POLL: Duration = Duration::from_secs(1);

/// How long a second launch waits for the running client's answer (spec §7.2).
pub const SEND_LIMIT: Duration = Duration::from_secs(2);

/// How long a launch told `busy`, or answered by nobody, waits for the lock (spec §7.2).
pub const TAKEOVER_LIMIT: Duration = Duration::from_secs(10);

/// How long a relaunched process waits for the one that started it (#754).
pub const RELAUNCH_WAIT: Duration = Duration::from_secs(10);

/// The option a relaunched process is given, with the old process's id.
pub const RELAUNCHED_FROM: &str = "--relaunched-from";

/// How often the status API's bind state is read for the companion apps' port warning
/// ([`status_port_loop`]); the API retries its port every 5 s.
pub const STATUS_PORT_POLL: Duration = Duration::from_secs(1);

/// The port behind the settings' "another program holds the port" warning (#889): `port`
/// while the status API cannot bind it because it is in use, else `None`.
#[must_use]
pub fn status_port_in_use(bind_error: Option<io::ErrorKind>, port: u16) -> Option<u16> {
    (bind_error == Some(io::ErrorKind::AddrInUse)).then_some(port)
}

/// Reads `bind_error` every `every` and reports each change of [`status_port_in_use`] as
/// `ShellEvent::StatusApiPortInUse`, the first answer included; ends when `send` fails.
pub async fn status_port_loop(
    bind_error: impl Fn() -> Option<io::ErrorKind>,
    port: u16,
    every: Duration,
    send: impl Fn(CoreEvent) -> bool,
) {
    let mut ticks = tokio::time::interval(every);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last = None;
    loop {
        ticks.tick().await;
        let in_use = status_port_in_use(bind_error(), port);
        if last == Some(in_use) {
            continue;
        }
        if !send(CoreEvent::Shell(ShellEvent::StatusApiPortInUse(in_use))) {
            return;
        }
        last = Some(in_use);
    }
}

/// Makes the tray, given where it delivers its events.
pub type TrayFactory = Box<dyn FnOnce(TraySink) -> Box<dyn Tray> + Send>;

/// Makes the badge of a window (`None`: no window open).
pub type BadgeFactory = Arc<dyn Fn(Option<WindowRef>) -> Arc<dyn Badge> + Send + Sync>;

/// Starts the client again with these arguments; the caller exits right after.
pub type Relauncher = Arc<dyn Fn(&[OsString]) -> io::Result<()> + Send + Sync>;

/// The displays' work areas. Blocks.
pub type DisplaysProbe = Arc<dyn Fn() -> Vec<Rect> + Send + Sync>;

/// Whether the system lets notification sounds play. Blocks.
pub type SoundProbe = Arc<dyn Fn() -> bool + Send + Sync>;

/// Writes or repairs the desktop entry and claims the URL schemes. Blocks.
pub type DesktopEntryInstaller = Arc<dyn Fn(&desktop_entry::Launch) + Send + Sync>;

/// Asks the compositor to raise and focus the window with a token
/// (`flaxative_platform::activation::activate`). Called only with the [`ActiveWindow`]'s lock
/// held, so the window's handles are live for the call. Blocks (a Wayland round trip).
pub type Activator =
    Arc<dyn Fn(&WindowRef, &ActivationToken) -> Result<(), ActivationError> + Send + Sync>;

/// Where an event that came with an activation token (a tray click) goes: the window command
/// it leads to raises the window with the token ([`with_token`]).
pub type ActivatedSink = Arc<dyn Fn(ActivationToken, CoreEvent) + Send + Sync>;

/// Where an [`InstanceServer`] hands the messages it took.
pub type InstanceSink = Arc<dyn Fn(InstanceMessage) + Send + Sync>;

/// What the shell runtime uses of the system, injected so tests use fakes
/// ([`Runtime::with_shell`](crate::Runtime::with_shell)).
pub struct ShellPlatform {
    /// The tray; `None`: this system has none (`NoHost` is reported).
    pub tray: Option<TrayFactory>,
    pub autostart: Arc<dyn Autostart>,
    /// What the desktop starts to run this client (for the autostart entry and the desktop
    /// entry).
    pub launch: desktop_entry::Launch,
    pub badge: BadgeFactory,
    pub displays: DisplaysProbe,
    pub sound_allowed: SoundProbe,
    /// `None`: nothing is written at start.
    pub desktop_entry: Option<DesktopEntryInstaller>,
    pub relaunch: Relauncher,
    /// Raises the window with an activation token (#941).
    pub activate: Activator,
    /// This process's arguments (without the program), for a relaunch.
    pub args: Vec<OsString>,
}

impl std::fmt::Debug for ShellPlatform {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShellPlatform")
            .field("tray", &self.tray.is_some())
            .field("installed", &self.launch.installed)
            .finish_non_exhaustive()
    }
}

impl ShellPlatform {
    /// What a launch with `config` gets: [`Self::system`], or with `--devserver`
    /// [`Self::inert`], so a fixture run never puts an icon in the tray, touches the autostart
    /// entry or writes a desktop entry of the session it runs in.
    #[must_use]
    pub fn for_config(config: &Config) -> Self {
        if config.devserver.is_some() {
            Self::inert()
        } else {
            Self::system()
        }
    }

    /// This system's: the tray, autostart entry, badge, displays and sound state of
    /// `flaxative-platform`, the desktop entry at start, and a relaunch of
    /// [`Launch::executable`](desktop_entry::Launch::executable).
    #[must_use]
    pub fn system() -> Self {
        let launch = std::env::current_exe().map_or_else(
            |_| not_installed(),
            |exe| desktop_entry::Launch::detect(&flaxative_platform::update::ProcessEnv, &exe),
        );
        let executable = launch.executable.clone();
        Self {
            tray: Some(Box::new(flaxative_platform::tray::system_tray)),
            autostart: Arc::from(flaxative_platform::autostart::system_autostart()),
            launch,
            badge: Arc::new(|window| Arc::from(flaxative_platform::badge::system_badge(window))),
            displays: Arc::new(flaxative_platform::displays::displays),
            sound_allowed: Arc::new(flaxative_platform::notify::sound_allowed),
            desktop_entry: Some(Arc::new(install_desktop_entry)),
            relaunch: Arc::new(move |args: &[OsString]| {
                flaxative_platform::update::appimage::relaunch(&executable, args)
            }),
            activate: system_activator(),
            args: std::env::args_os().skip(1).collect(),
        }
    }

    /// Nothing on the desktop: no tray (`NoHost`), autostart not offered, no badge, no
    /// displays known, sounds allowed, no desktop entry, and a relaunch that fails. What a
    /// runtime without [`Runtime::with_shell`](crate::Runtime::with_shell) uses, so tests and
    /// headless runs never touch the desktop they run on.
    #[must_use]
    pub fn inert() -> Self {
        Self {
            tray: None,
            autostart: Arc::new(FakeAutostart::new(AutostartState::Unavailable(
                AutostartUnavailable::DevelopmentBuild,
            ))),
            launch: not_installed(),
            badge: Arc::new(|_| Arc::new(NoBadge)),
            displays: Arc::new(Vec::new),
            sound_allowed: Arc::new(|| true),
            desktop_entry: None,
            relaunch: Arc::new(|_: &[OsString]| {
                Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "this runtime does not relaunch",
                ))
            }),
            // The client's own window only: raising it leaves the rest of the desktop alone,
            // and a `--devserver` run on Wayland is raised as the real one is.
            activate: system_activator(),
            args: Vec::new(),
        }
    }
}

/// `flaxative_platform::activation::activate`.
fn system_activator() -> Activator {
    Arc::new(|window: &WindowRef, token: &ActivationToken| {
        // SAFETY: an `Activator` is only called by `raise_with`, which holds the
        // `ActiveWindow`'s lock for the call; `ShellWindowHost::closed` takes that lock before
        // the UI closes the window, so the handles are live (the `activate` contract).
        unsafe { flaxative_platform::activation::activate(window, token) }
    })
}

fn not_installed() -> desktop_entry::Launch {
    desktop_entry::Launch {
        executable: std::env::current_exe().unwrap_or_default(),
        appimage: None,
        installed: false,
    }
}

/// Writes the desktop entry and claims the URL schemes (spec §10.1, §10.3): Linux, the
/// entry under `$XDG_DATA_HOME/applications` and `xdg-mime`; Windows, the per-user classes.
/// Nothing for a client that is not installed.
fn install_desktop_entry(launch: &desktop_entry::Launch) {
    if !launch.installed {
        tracing::debug!("not an installed client; no desktop entry");
        return;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        use desktop_entry::{Outcome, SkipReason};

        let Some(dirs) = desktop_entry::XdgDirs::from_env(&flaxative_platform::update::ProcessEnv)
        else {
            tracing::debug!("no home directory; no desktop entry");
            return;
        };
        let outcome = desktop_entry::install(launch, &dirs);
        tracing::info!(?outcome, "desktop entry");
        // An entry of the client's name exists (ours, or a package's): it can handle links.
        if matches!(
            outcome,
            Outcome::Written | Outcome::UpToDate | Outcome::Skipped(SkipReason::SystemEntry)
        ) {
            for scheme in desktop_entry::CLAIMED_SCHEMES {
                match desktop_entry::claim(scheme) {
                    Ok(claimed) => tracing::debug!(scheme, claimed, "URL scheme"),
                    Err(error) => {
                        tracing::info!(scheme, kind = %error.kind(), "cannot claim a URL scheme");
                    }
                }
            }
        }
    }
    #[cfg(windows)]
    {
        use desktop_entry::registry::SystemRegistry;
        use desktop_entry::url_scheme;

        for scheme in desktop_entry::CLAIMED_SCHEMES {
            match url_scheme::register(&SystemRegistry, scheme, launch) {
                Ok(registered) => tracing::debug!(scheme, registered, "URL scheme"),
                Err(error) => {
                    tracing::info!(scheme, kind = %error.kind(), "cannot register a URL scheme");
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// The window host
// ---------------------------------------------------------------------------------------

/// The window the UI reported open, with its handles, shared by the [`ShellWindowHost`] and
/// the runtime. Its lock is held while the window is activated ([`raise_with`]) and taken
/// by [`ShellWindowHost::closed`] before the UI closes the window, so an activation never
/// uses the handles of a closed window.
#[derive(Clone, Debug, Default)]
pub struct ActiveWindow(Arc<Mutex<Option<WindowRef>>>);

impl ActiveWindow {
    fn lock(&self) -> MutexGuard<'_, Option<WindowRef>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self, window: Option<WindowRef>) {
        *self.lock() = window;
    }
}

/// The [`WindowHost`] `apps/flaxative` hands the UI: it passes the window's handles on to the
/// runtime, which puts the badge on that window and raises it with activation tokens.
#[derive(Clone, Debug)]
pub struct ShellWindowHost {
    events: mpsc::UnboundedSender<Option<WindowRef>>,
    window: ActiveWindow,
    #[cfg(windows)]
    fullscreen: Arc<Mutex<flaxative_platform::fullscreen::FullscreenWindow>>,
}

impl WindowHost for ShellWindowHost {
    fn opened(&self, window: WindowRef) {
        self.window.set(Some(window));
        let _ = self.events.send(Some(window));
    }

    #[cfg(windows)]
    fn before_fullscreen(&self) {
        let window = *self.window.lock();
        if let Some(window) = window {
            self.fullscreen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .prepare(window.window_handle());
        }
    }

    #[cfg(windows)]
    fn after_fullscreen(&self, fullscreen: bool) {
        let window = *self.window.lock();
        if let Some(window) = window {
            self.fullscreen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .finish(window.window_handle(), fullscreen);
        }
    }

    fn closed(&self) {
        #[cfg(windows)]
        self.fullscreen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .closed();
        // Waits for an activation under way: the window closes after this returns.
        self.window.set(None);
        let _ = self.events.send(None);
    }
}

/// The runtime's end of a [`ShellWindowHost`]
/// ([`Runtime::with_window_host`](crate::Runtime::with_window_host)).
#[derive(Debug)]
pub struct WindowHostEvents {
    pub(crate) events: mpsc::UnboundedReceiver<Option<WindowRef>>,
    pub(crate) window: ActiveWindow,
}

/// A window host for the UI and its end for the runtime.
#[must_use]
pub fn window_host() -> (ShellWindowHost, WindowHostEvents) {
    let (sender, receiver) = mpsc::unbounded_channel();
    let window = ActiveWindow::default();
    (
        ShellWindowHost {
            events: sender,
            window: window.clone(),
            #[cfg(windows)]
            fullscreen: Arc::new(Mutex::new(
                flaxative_platform::fullscreen::FullscreenWindow::default(),
            )),
        },
        WindowHostEvents {
            events: receiver,
            window,
        },
    )
}

/// A raise of the window (`Raise` or `Show`) that came with an activation token is an
/// `Activate` with it (#941): a tray click or a notification click, whose token reaches the
/// runtime beside the event. Anything else, or an empty token, is left as it is.
#[must_use]
pub fn with_token(command: WindowCommand, token: Option<ActivationToken>) -> WindowCommand {
    match (command, token) {
        (WindowCommand::Raise | WindowCommand::Show, Some(token)) if !token.as_str().is_empty() => {
            WindowCommand::Activate(token)
        }
        (command, _) => command,
    }
}

/// What [`raise_with`] did before a window command reaches the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Raised {
    /// Nothing to do here: no window open (the UI opens one), not a raise, or not Wayland
    /// (iced's `gain_focus` raises the window there).
    Nothing,
    /// The compositor was asked to activate the window with the token.
    Activated,
    /// The window cannot be raised on Wayland and does not have the focus: it asks for the
    /// user's attention instead (`WindowCommand::Attention`).
    Attention,
}

/// Raises the open window with the token of a `WindowCommand::Activate` (#941, spec §10.2),
/// holding the window's lock for the call. A Wayland window the compositor cannot be asked to
/// activate (no `xdg_activation_v1`, a connection error), or raised without a token, asks for
/// attention instead, unless it has the keyboard focus (`focused`, the store's
/// `MachineUi::window_focused`): iced's `gain_focus` does nothing there, and a focused window
/// is already where the raise would put it. The token is never logged.
pub fn raise_with(
    window: &ActiveWindow,
    activate: &Activator,
    command: &WindowCommand,
    focused: bool,
) -> Raised {
    let attention = if focused {
        Raised::Nothing
    } else {
        Raised::Attention
    };
    let open = window.lock();
    let Some(open) = open.as_ref() else {
        return Raised::Nothing;
    };
    match command {
        WindowCommand::Activate(token) => match activate(open, token) {
            Ok(()) => Raised::Activated,
            Err(ActivationError::Unsupported) => Raised::Nothing,
            Err(error) => {
                tracing::info!(%error, focused, "cannot activate the window");
                attention
            }
        },
        WindowCommand::Raise if open.system() == Some(WindowSystem::Wayland) => attention,
        _ => Raised::Nothing,
    }
}

// ---------------------------------------------------------------------------------------
// The single instance
// ---------------------------------------------------------------------------------------

/// What [`start_instance`] found.
#[derive(Debug)]
pub enum InstanceStart {
    /// This launch is the client: it listens for later launches.
    Primary(InstanceListener),
    /// The running client took this launch's message: exit successfully.
    Handed,
    /// The running client refused the message (malformed, too long, its queue full): waiting
    /// would not help; exit.
    Refused,
    /// The running client neither took the message nor quit within [`TAKEOVER_LIMIT`]: exit.
    StillRunning,
    /// The channel cannot be made (an unsafe runtime directory, …): run without it.
    Unavailable(io::Error),
    /// This launch waited for a quitting client, which meanwhile installed an update over the
    /// AppImage this launch was started from (#1558): start the new image at `path` with this
    /// launch's arguments and exit, rather than run the old version (which would download the
    /// same update again). The instance is not held.
    Replaced { path: PathBuf },
}

/// What `main` does first (spec §7.2; #754): with `--relaunched-from <pid>`, waits for that
/// process to end (at most [`RELAUNCH_WAIT`]); then takes the instance of `scope` (the data
/// directory), or sends the running client this launch's message
/// ([`Config::instance_message`] with `activation_token`, or `UpdateRelaunch` for a
/// relaunched process whose old process still runs). A client that answers `busy` (it is
/// quitting) or does not answer within [`SEND_LIMIT`] is waited for, at most
/// [`TAKEOVER_LIMIT`], and this launch takes over, unless that client replaced the AppImage
/// this launch runs from meanwhile ([`InstanceStart::Replaced`]; `appimage` is `$APPIMAGE` when
/// running from one, [`flaxative_platform::update::running_appimage`]). Blocks; needs no async
/// runtime.
#[must_use]
pub fn start_instance(
    config: &Config,
    scope: &Path,
    runtime_dir: &Path,
    activation_token: Option<String>,
    appimage: Option<&Path>,
) -> InstanceStart {
    // Before anything waits: the image this process was started from (#1558).
    let image = appimage.and_then(|path| Some((path, appimage::identity(path)?)));
    if let Some(pid) = config.relaunched_from
        && !single_instance::wait_for_pid_exit(pid, RELAUNCH_WAIT)
    {
        tracing::info!("the process that relaunched this one still runs");
    }
    let sender = match single_instance::acquire_in(runtime_dir, scope) {
        Ok(Instance::Primary(listener)) => return InstanceStart::Primary(listener),
        Ok(Instance::Secondary(sender)) => sender,
        Err(error) => return InstanceStart::Unavailable(error),
    };
    let relaunched = config.relaunched_from.is_some();
    let message = if relaunched {
        InstanceMessage::UpdateRelaunch
    } else {
        config.instance_message(activation_token)
    };
    match sender.send(&message, SEND_LIMIT) {
        SendOutcome::Ok if !relaunched => return InstanceStart::Handed,
        SendOutcome::Refused => return InstanceStart::Refused,
        // The old process was told to quit: wait for it.
        SendOutcome::Ok | SendOutcome::Busy | SendOutcome::NoAnswer => {}
    }
    drop(sender);
    match single_instance::wait_and_acquire_in(runtime_dir, scope, TAKEOVER_LIMIT) {
        // A relaunched process is the new image already.
        Ok(Instance::Primary(listener)) => match image.filter(|_| !relaunched) {
            Some((path, before)) if replaced(path, before) => {
                drop(listener);
                InstanceStart::Replaced {
                    path: path.to_path_buf(),
                }
            }
            _ => InstanceStart::Primary(listener),
        },
        Ok(Instance::Secondary(_)) => InstanceStart::StillRunning,
        Err(error) => InstanceStart::Unavailable(error),
    }
}

/// Whether the file at `path` is no longer the one whose identity was `before`: the client
/// this launch waited for swapped in an update (#1558). A file that cannot be read now is not
/// counted as replaced (the launch then runs as it is).
fn replaced(path: &Path, before: appimage::FileIdentity) -> bool {
    appimage::identity(path).is_some_and(|now| now != before)
}

/// Starts the AppImage at `path` with this launch's own arguments
/// ([`InstanceStart::Replaced`]); the caller exits after.
///
/// # Errors
///
/// The process could not be started.
pub fn start_replaced(path: &Path) -> io::Result<()> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    appimage::relaunch(path, &args)
}

/// The primary's side of the single-instance channel: hands every message of a later launch
/// to `sink` after answering it `ok`, or answers `busy` once
/// [`begin_shutdown`](Self::begin_shutdown) was called. Owns the listener, so the instance
/// lock is held until [`close`](Self::close) (or drop).
#[derive(Debug)]
pub struct InstanceServer {
    shutting_down: Arc<AtomicBool>,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl InstanceServer {
    /// Serves `listener` on the current tokio runtime.
    ///
    /// # Panics
    ///
    /// Outside a tokio runtime.
    #[must_use]
    pub fn start(mut listener: InstanceListener, sink: InstanceSink) -> Self {
        let shutting_down = Arc::new(AtomicBool::new(false));
        let (stop, mut stopped) = oneshot::channel();
        let flag = Arc::clone(&shutting_down);
        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stopped => break,
                    next = listener.next() => match next {
                        Some((message, reply)) => {
                            if flag.load(Ordering::SeqCst) {
                                reply.busy();
                            } else {
                                // Answered before it is acted on: the sender waits 2 s at most.
                                reply.ok();
                                tracing::info!(received = ?message, "a second launch");
                                sink(message);
                            }
                        }
                        None => break,
                    },
                }
            }
            listener.close();
        });
        Self {
            shutting_down,
            stop: Some(stop),
            task: Some(task),
        }
    }

    /// From now on later launches are told `busy`: they wait for the lock.
    pub fn begin_shutdown(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
    }

    /// Stops serving and releases the instance lock; returns once it is released.
    pub async fn close(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take()
            && let Err(error) = task.await
            && error.is_panic()
        {
            tracing::error!(%error, "the single-instance task panicked");
        }
    }
}

impl Drop for InstanceServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

/// The arguments of a relaunch (spec §6, #754): this process's, without the one-shot ones
/// (`--autostart`, `--reset-window-state`, `--url`, `--task`, a bare link, an earlier
/// `--relaunched-from`), and `--relaunched-from <pid>`, so the new process waits for this one.
#[must_use]
pub fn relaunch_args(args: impl IntoIterator<Item = OsString>, pid: u32) -> Vec<OsString> {
    const FLAGS: [&str; 2] = ["--autostart", "--reset-window-state"];
    const WITH_VALUE: [&str; 3] = ["--url", "--task", RELAUNCHED_FROM];
    let mut kept = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if let Some(text) = arg.to_str() {
            if FLAGS.contains(&text) || is_link_argument(text) {
                continue;
            }
            if WITH_VALUE.contains(&text) {
                let _ = args.next();
                continue;
            }
            if WITH_VALUE.iter().any(|option| {
                text.strip_prefix(option)
                    .is_some_and(|rest| rest.starts_with('='))
            }) {
                continue;
            }
        }
        kept.push(arg);
    }
    kept.push(OsString::from(RELAUNCHED_FROM));
    kept.push(OsString::from(pid.to_string()));
    kept
}

// ---------------------------------------------------------------------------------------
// The runtime's part
// ---------------------------------------------------------------------------------------

/// Work for the platform thread, done in order.
enum Work {
    /// Write (`Some(true)`), remove (`Some(false)`) or only read (`None`) the autostart
    /// entry, then report its state.
    Autostart(Option<bool>),
    /// A window opened (`Some`) or closed: a badge for it, showing the last state.
    BadgeWindow(Option<WindowRef>),
    Badge(BadgeState),
    BadgeDark(bool),
    BadgeReapply,
    DesktopEntry,
}

/// The shell's part of the effect runtime (the executor holds it).
pub(crate) struct ShellRuntime {
    tray: Option<Box<dyn Tray>>,
    work: std::sync::mpsc::Sender<Work>,
    dark: Option<bool>,
    displays: Option<JoinHandle<Vec<Rect>>>,
    sound_task: Option<JoinHandle<()>>,
    instance: Option<InstanceServer>,
    relaunch: Relauncher,
    activate: Activator,
    /// The window the UI reported open ([`Self::attach_window`]).
    window: ActiveWindow,
    args: Vec<OsString>,
}

impl ShellRuntime {
    /// Starts what the shell runs from the beginning: the tray (unless `no_tray`), the
    /// platform thread (autostart state, the desktop entry), the displays' probe, the sound
    /// poll and the single-instance server. Everything reaches the store through `sink`; a
    /// tray click with an activation token through `activated`.
    pub(crate) fn start(
        platform: ShellPlatform,
        no_tray: bool,
        instance: Option<InstanceListener>,
        sink: &Sink,
        activated: &ActivatedSink,
    ) -> Self {
        let ShellPlatform {
            tray,
            autostart,
            launch,
            badge,
            displays,
            sound_allowed,
            desktop_entry,
            relaunch,
            activate,
            args,
        } = platform;
        let tray = match (no_tray, tray) {
            (true, _) => {
                sink(CoreEvent::Shell(ShellEvent::TrayAvailability(
                    TrayAvailability::Disabled,
                )));
                None
            }
            (false, None) => {
                sink(CoreEvent::Shell(ShellEvent::TrayAvailability(
                    TrayAvailability::NoHost,
                )));
                None
            }
            (false, Some(factory)) => {
                let sink = Arc::clone(sink);
                let activated = Arc::clone(activated);
                Some(factory(Arc::new(move |event| match tray_event(event) {
                    (event, Some(token)) => activated(token, event),
                    (event, None) => sink(event),
                })))
            }
        };
        let work = start_platform_thread(PlatformThread {
            autostart,
            launch,
            badge_factory: badge,
            desktop_entry: desktop_entry.clone(),
            sink: Arc::clone(sink),
        });
        let _ = work.send(Work::Autostart(None));
        if desktop_entry.is_some() {
            let _ = work.send(Work::DesktopEntry);
        }
        let displays = Some(tokio::task::spawn_blocking(move || displays()));
        let sound_task = Some(tokio::spawn(poll_sound(sound_allowed, Arc::clone(sink))));
        let instance = instance.map(|listener| {
            let sink = Arc::clone(sink);
            InstanceServer::start(
                listener,
                Arc::new(move |message| sink(CoreEvent::Shell(ShellEvent::Instance(message)))),
            )
        });
        Self {
            tray,
            work,
            dark: None,
            displays,
            sound_task,
            instance,
            relaunch,
            activate,
            window: ActiveWindow::default(),
            args,
        }
    }

    /// The window the UI's [`ShellWindowHost`] reports, for [`Self::raise`].
    pub(crate) fn attach_window(&mut self, window: ActiveWindow) {
        self.window = window;
    }

    /// Before `command` reaches the window: raises the open window with its activation token
    /// ([`raise_with`]); `focused`: the window has the keyboard focus.
    pub(crate) fn raise(&self, command: &WindowCommand, focused: bool) -> Raised {
        raise_with(&self.window, &self.activate, command, focused)
    }

    /// The displays' work areas, once: awaited before the settings are loaded, so the first
    /// window is restored on them.
    pub(crate) async fn displays(&mut self) -> Option<CoreEvent> {
        let probe = self.displays.take()?;
        match probe.await {
            Ok(displays) => Some(CoreEvent::Shell(ShellEvent::Displays(displays))),
            Err(error) => {
                tracing::warn!(%error, "the displays could not be read");
                None
            }
        }
    }

    /// Carries out `command`. `Quit` and `Restart` are the executor's.
    pub(crate) fn execute(&mut self, command: ShellCommand) {
        match command {
            ShellCommand::Tray(model) => match &mut self.tray {
                Some(tray) => {
                    if let Err(error) = tray.set(&model) {
                        tracing::warn!(%error, "the tray icon cannot be shown");
                    }
                }
                None => tracing::debug!("no tray; the model is not shown"),
            },
            ShellCommand::RemoveTray => {
                if let Some(tray) = &mut self.tray {
                    tray.remove();
                }
            }
            ShellCommand::SetAutostart(on) => self.work(Work::Autostart(Some(on))),
            ShellCommand::SetBadge(state) => self.work(Work::Badge(state)),
            ShellCommand::InstallDesktopEntry => self.work(Work::DesktopEntry),
            ShellCommand::Shortcuts(_) => {
                tracing::debug!("global shortcuts are the shortcuts runtime's (Task 34)");
            }
            ShellCommand::Restart | ShellCommand::Quit => {
                tracing::debug!("quit and restart are carried out by the runtime");
            }
        }
    }

    /// Follows the settings after every event: "Use dark taskbar badge".
    pub(crate) fn follow(&mut self, machine: &Machine) {
        let Some(settings) = &machine.settings else {
            return;
        };
        let dark = settings.shell.dark_taskbar_badge;
        if self.dark != Some(dark) {
            self.dark = Some(dark);
            self.work(Work::BadgeDark(dark));
        }
    }

    /// A command on its way to the window: a window shown again gets its badge again.
    pub(crate) fn window_command(&self, command: &WindowCommand) {
        if matches!(
            command,
            WindowCommand::Show | WindowCommand::Raise | WindowCommand::Activate(_)
        ) {
            self.work(Work::BadgeReapply);
        }
    }

    /// The window opened (`Some`) or closed.
    pub(crate) fn window_changed(&self, window: Option<WindowRef>) {
        self.work(Work::BadgeWindow(window));
    }

    /// The shutdown began: later launches are told `busy`, the tray icon goes, the sound poll
    /// stops.
    pub(crate) fn begin_shutdown(&mut self) {
        if let Some(instance) = &self.instance {
            instance.begin_shutdown();
        }
        if let Some(mut tray) = self.tray.take() {
            tray.remove();
        }
        if let Some(task) = self.sound_task.take() {
            task.abort();
        }
    }

    /// Releases the instance lock (before a relaunch or an install, #754).
    pub(crate) async fn close_instance(&mut self) {
        if let Some(instance) = self.instance.take() {
            instance.close().await;
        }
    }

    /// The arguments a relaunch of this process gets ([`relaunch_args`]).
    pub(crate) fn relaunch_args(&self) -> Vec<OsString> {
        relaunch_args(self.args.iter().cloned(), std::process::id())
    }

    /// Starts the client again (after the shutdown, with the locks released).
    pub(crate) fn relaunch(&self) {
        let args = self.relaunch_args();
        match (self.relaunch)(&args) {
            Ok(()) => tracing::info!("relaunched"),
            Err(error) => tracing::error!(kind = %error.kind(), "cannot relaunch"),
        }
    }

    fn work(&self, work: Work) {
        if self.work.send(work).is_err() {
            tracing::debug!("the shell's platform thread has stopped");
        }
    }
}

/// What the tray reports, as the store's events, with the click's activation token: the
/// window it shows is raised with it on Wayland (#941).
fn tray_event(event: TrayEvent) -> (CoreEvent, Option<ActivationToken>) {
    let tray = |action| CoreEvent::User(UserAction::Shell(ShellAction::Tray(action)));
    match event {
        TrayEvent::Activate { token } => (
            tray(TrayAction::ToggleWindow),
            token.filter(|token| !token.as_str().is_empty()),
        ),
        TrayEvent::ShowRequested => (tray(TrayAction::ShowWindow), None),
        TrayEvent::Item(action) => (tray(action), None),
        TrayEvent::Availability(availability) => (
            CoreEvent::Shell(ShellEvent::TrayAvailability(availability)),
            None,
        ),
    }
}

/// Asks the system every [`SOUND_POLL`] whether notification sounds may play, and reports
/// it when it changed.
async fn poll_sound(probe: SoundProbe, sink: Sink) {
    let mut last = None;
    let mut every = tokio::time::interval(SOUND_POLL);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        let probe = Arc::clone(&probe);
        let Ok(allowed) = tokio::task::spawn_blocking(move || probe()).await else {
            return;
        };
        if last != Some(allowed) {
            last = Some(allowed);
            sink(CoreEvent::Shell(ShellEvent::SoundAllowed(allowed)));
        }
    }
}

/// What the platform thread owns.
struct PlatformThread {
    autostart: Arc<dyn Autostart>,
    launch: desktop_entry::Launch,
    badge_factory: BadgeFactory,
    desktop_entry: Option<DesktopEntryInstaller>,
    sink: Sink,
}

/// Starts the thread that does the shell's blocking work, in order; it ends when the
/// returned sender is dropped.
fn start_platform_thread(thread: PlatformThread) -> std::sync::mpsc::Sender<Work> {
    let (work, queue) = std::sync::mpsc::channel::<Work>();
    let spawned = std::thread::Builder::new()
        .name("shell-platform".to_owned())
        .spawn(move || {
            let PlatformThread {
                autostart,
                launch,
                badge_factory,
                desktop_entry,
                sink,
            } = thread;
            let mut badge = badge_factory(None);
            let mut shown = BadgeState::None;
            let mut dark = false;
            while let Ok(work) = queue.recv() {
                match work {
                    Work::Autostart(wanted) => {
                        let result = match wanted {
                            Some(true) => autostart.enable(&launch),
                            Some(false) => autostart.disable(),
                            None => Ok(()),
                        };
                        if let Err(error) = result {
                            tracing::warn!(kind = %error.kind(), "cannot change the autostart entry");
                        }
                        sink(CoreEvent::Shell(ShellEvent::Autostart(autostart.state())));
                    }
                    Work::BadgeWindow(window) => {
                        let opened = window.is_some();
                        badge = badge_factory(window);
                        badge.set_dark(dark);
                        if opened {
                            badge.set(shown);
                        }
                    }
                    Work::Badge(state) => {
                        shown = state;
                        badge.set(state);
                    }
                    Work::BadgeDark(on) => {
                        dark = on;
                        badge.set_dark(on);
                    }
                    Work::BadgeReapply => badge.reapply(),
                    Work::DesktopEntry => {
                        if let Some(install) = &desktop_entry {
                            install(&launch);
                        }
                    }
                }
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "cannot start the shell's platform thread");
    }
    work
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_devserver_run_leaves_the_desktop_alone() {
        let config = Config {
            devserver: Some("default".to_owned()),
            ..Config::default()
        };
        let platform = ShellPlatform::for_config(&config);
        assert!(platform.tray.is_none(), "a tray icon");
        assert!(platform.desktop_entry.is_none(), "a desktop entry");
        assert!(!platform.launch.installed);
        assert!(
            matches!(platform.autostart.state(), AutostartState::Unavailable(_)),
            "the session's autostart entry"
        );
        assert!((platform.relaunch)(&[]).is_err(), "a relaunch");
    }

    #[test]
    fn tray_events_become_the_stores() {
        let tray = |event, action| {
            matches!(
                tray_event(event),
                (CoreEvent::User(UserAction::Shell(ShellAction::Tray(got))), None) if got == action
            )
        };
        assert!(tray(
            TrayEvent::Activate { token: None },
            TrayAction::ToggleWindow
        ));
        assert!(tray(TrayEvent::ShowRequested, TrayAction::ShowWindow));
        assert!(tray(TrayEvent::Item(TrayAction::Quit), TrayAction::Quit));
        assert!(matches!(
            tray_event(TrayEvent::Availability(TrayAvailability::NoWatcher)),
            (
                CoreEvent::Shell(ShellEvent::TrayAvailability(TrayAvailability::NoWatcher)),
                None
            )
        ));
    }

    /// #941: the token of a tray click comes with its event; an empty one is no token.
    #[test]
    fn a_tray_click_carries_its_activation_token() {
        let (event, token) = tray_event(TrayEvent::Activate {
            token: Some(ActivationToken::new("kwin-1")),
        });
        assert!(matches!(
            event,
            CoreEvent::User(UserAction::Shell(ShellAction::Tray(
                TrayAction::ToggleWindow
            )))
        ));
        assert_eq!(token, Some(ActivationToken::new("kwin-1")));
        let (_, token) = tray_event(TrayEvent::Activate {
            token: Some(ActivationToken::new("")),
        });
        assert_eq!(token, None);
    }

    #[test]
    fn a_raise_with_a_token_is_an_activation() {
        let token = || Some(ActivationToken::new("kwin-1"));
        let activate = WindowCommand::Activate(ActivationToken::new("kwin-1"));
        assert_eq!(with_token(WindowCommand::Raise, token()), activate);
        assert_eq!(with_token(WindowCommand::Show, token()), activate);
        assert_eq!(with_token(WindowCommand::Raise, None), WindowCommand::Raise);
        assert_eq!(
            with_token(WindowCommand::Show, Some(ActivationToken::new(""))),
            WindowCommand::Show
        );
        // A hide stays a hide: the tray's click on a shown window in front hides it (one
        // behind others is shown and raised, #1545).
        assert_eq!(
            with_token(WindowCommand::Hide, token()),
            WindowCommand::Hide
        );
        assert_eq!(
            with_token(WindowCommand::Attention, token()),
            WindowCommand::Attention
        );
    }

    /// A window's handles that are never used: the activators below do not touch them.
    fn fake_window(system: WindowSystem) -> WindowRef {
        use iced::window::raw_window_handle::{
            RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
            XlibDisplayHandle, XlibWindowHandle,
        };
        let dangling = std::ptr::NonNull::<std::ffi::c_void>::dangling();
        match system {
            WindowSystem::Wayland => WindowRef::new(
                RawWindowHandle::Wayland(WaylandWindowHandle::new(dangling)),
                RawDisplayHandle::Wayland(WaylandDisplayHandle::new(dangling)),
            ),
            WindowSystem::X11 | WindowSystem::Windows => WindowRef::new(
                RawWindowHandle::Xlib(XlibWindowHandle::new(7)),
                RawDisplayHandle::Xlib(XlibDisplayHandle::new(None, 0)),
            ),
        }
    }

    /// What a recording activator was given: the window's system and the token.
    type Calls = Arc<Mutex<Vec<(Option<WindowSystem>, String)>>>;

    /// An activator that records the tokens it was given and answers `answer`.
    fn recording(answer: Result<(), ActivationError>) -> (Activator, Calls) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&calls);
        let activate: Activator = Arc::new(move |window: &WindowRef, token: &ActivationToken| {
            seen.lock()
                .expect("calls")
                .push((window.system(), token.as_str().to_owned()));
            answer.clone()
        });
        (activate, calls)
    }

    #[test]
    fn an_activation_hands_the_token_to_the_open_window() {
        let (host, events) = window_host();
        let (activate, calls) = recording(Ok(()));
        let command = WindowCommand::Activate(ActivationToken::new("kwin-1"));

        // No window open: the UI opens one; nothing to activate.
        assert_eq!(
            raise_with(&events.window, &activate, &command, false),
            Raised::Nothing
        );
        assert!(calls.lock().expect("calls").is_empty());

        host.opened(fake_window(WindowSystem::Wayland));
        assert_eq!(
            raise_with(&events.window, &activate, &command, false),
            Raised::Activated
        );
        assert_eq!(
            *calls.lock().expect("calls"),
            [(Some(WindowSystem::Wayland), "kwin-1".to_owned())]
        );

        // Closed: the handles are gone.
        host.closed();
        assert_eq!(
            raise_with(&events.window, &activate, &command, false),
            Raised::Nothing
        );
        assert_eq!(calls.lock().expect("calls").len(), 1);
    }

    #[test]
    fn a_window_that_cannot_be_activated_asks_for_attention() {
        let (host, events) = window_host();
        host.opened(fake_window(WindowSystem::Wayland));
        let command = WindowCommand::Activate(ActivationToken::new("kwin-1"));
        for error in [
            ActivationError::NotOffered,
            ActivationError::NoSurface,
            ActivationError::Connection("broken pipe".to_owned()),
        ] {
            let (activate, _) = recording(Err(error));
            assert_eq!(
                raise_with(&events.window, &activate, &command, false),
                Raised::Attention
            );
        }
        // Not a Wayland window: iced's `gain_focus` raises it.
        let (activate, _) = recording(Err(ActivationError::Unsupported));
        assert_eq!(
            raise_with(&events.window, &activate, &command, false),
            Raised::Nothing
        );
    }

    #[test]
    fn a_raise_without_a_token_asks_for_attention_on_wayland_only() {
        let (activate, calls) = recording(Ok(()));
        let (host, events) = window_host();
        host.opened(fake_window(WindowSystem::Wayland));
        assert_eq!(
            raise_with(&events.window, &activate, &WindowCommand::Raise, false),
            Raised::Attention
        );
        for command in [
            WindowCommand::Show,
            WindowCommand::Hide,
            WindowCommand::Quit,
        ] {
            assert_eq!(
                raise_with(&events.window, &activate, &command, false),
                Raised::Nothing
            );
        }
        host.opened(fake_window(WindowSystem::X11));
        assert_eq!(
            raise_with(&events.window, &activate, &WindowCommand::Raise, false),
            Raised::Nothing
        );
        assert!(calls.lock().expect("calls").is_empty());
    }

    /// A focused window is already in front: neither a raise without a token nor an
    /// activation the compositor cannot be asked for makes it ask for attention.
    #[test]
    fn a_focused_window_never_asks_for_attention() {
        let (host, events) = window_host();
        host.opened(fake_window(WindowSystem::Wayland));
        let (activate, calls) = recording(Err(ActivationError::NotOffered));
        assert_eq!(
            raise_with(&events.window, &activate, &WindowCommand::Raise, true),
            Raised::Nothing
        );
        let command = WindowCommand::Activate(ActivationToken::new("kwin-1"));
        assert_eq!(
            raise_with(&events.window, &activate, &command, true),
            Raised::Nothing
        );
        // The token is still handed over: the focus may be about to move.
        assert_eq!(calls.lock().expect("calls").len(), 1);
        // Unfocused, the same two ask for attention.
        assert_eq!(
            raise_with(&events.window, &activate, &WindowCommand::Raise, false),
            Raised::Attention
        );
        assert_eq!(
            raise_with(&events.window, &activate, &command, false),
            Raised::Attention
        );
        // An accepted activation of a focused window is an activation.
        let (activate, _) = recording(Ok(()));
        assert_eq!(
            raise_with(&events.window, &activate, &command, true),
            Raised::Activated
        );
    }

    /// `closed` waits for an activation under way: the handles outlive the call.
    #[test]
    fn closing_waits_for_an_activation() {
        let (host, events) = window_host();
        host.opened(fake_window(WindowSystem::Wayland));
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        let activate: Activator = Arc::new(move |_: &WindowRef, _: &ActivationToken| {
            let _ = entered_tx.send(());
            let _ = release_rx.lock().expect("release").recv();
            Ok(())
        });
        let window = events.window.clone();
        let activation = std::thread::spawn(move || {
            raise_with(
                &window,
                &activate,
                &WindowCommand::Activate(ActivationToken::new("kwin-1")),
                false,
            )
        });
        entered_rx.recv().expect("the activation started");
        let closed = Arc::new(AtomicBool::new(false));
        let closer = {
            let closed = Arc::clone(&closed);
            std::thread::spawn(move || {
                host.closed();
                closed.store(true, Ordering::SeqCst);
            })
        };
        std::thread::sleep(Duration::from_millis(50));
        assert!(
            !closed.load(Ordering::SeqCst),
            "closed returned during the activation"
        );
        release_tx.send(()).expect("release");
        assert_eq!(activation.join().expect("activation"), Raised::Activated);
        closer.join().expect("closer");
        assert!(closed.load(Ordering::SeqCst));
    }

    #[test]
    fn relaunch_keeps_the_rest_in_order() {
        let args: Vec<OsString> = ["--devserver", "--record", "dir", "--relaunched-from", "3"]
            .into_iter()
            .map(OsString::from)
            .collect();
        assert_eq!(
            relaunch_args(args, 9),
            ["--devserver", "--record", "dir", "--relaunched-from", "9"]
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>()
        );
    }
}

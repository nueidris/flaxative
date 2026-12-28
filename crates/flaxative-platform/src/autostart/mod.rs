//! Autostart at login (Desktop shell 19, spec §7.3): the system's entry that starts the
//! client with `--autostart` when the user logs in, as the original's `D/Autostart.ts`
//! (fluxer-soundboard ba98441b4, AGPL-3.0-or-later).
//!
//! - [`Autostart`]: what the runtime uses — the entry's [`AutostartState`], and writing or
//!   removing it. `flaxative-core::shell::autostart::reconcile` decides which, from the setting
//!   "Launch Flaxative at login" (off by default, spec §18 Q5) and the state.
//! - Linux ([`LinuxAutostart`]): `$XDG_CONFIG_HOME/autostart/flaxative.desktop`
//!   (`D/Autostart.ts:362-381`), `Exec="<AppImage or executable>" --autostart`; its state as
//!   `:472-483` (missing → off), `DisabledBySystem` when the desktop turned it off (`Hidden=true`
//!   or `X-GNOME-Autostart-enabled=false`, never overwritten; #926), and `Stale` when its
//!   command is gone.
//! - Windows ([`WindowsAutostart`]): the value `AuroraContributors.AuroraFluxer` under
//!   `HKCU\…\CurrentVersion\Run` = `"<Velopack stub or exe>" --autostart`
//!   (`D/Autostart.ts:117-143`); `…\Explorer\StartupApproved\Run` is read (first byte 3 →
//!   `DisabledBySystem`, the user turned it off in "Startup apps") and never written. It runs
//!   on every OS against any [`Registry`], so the tests use the in-memory one.
//! - [`FakeAutostart`]: for the runtime's tests.
//!
//! Autostart is not offered for a development build or an executable outside an install or
//! an AppImage ([`unavailable_reason`]). Only paths the client computed are written, quoted;
//! a path with a quote, `%`, a newline or another control character is refused
//! ([`crate::desktop_entry::safe_path`]). An entry the client did not write (the desktop's own
//! autostart settings can copy the application's entry there) is reported but never removed.

mod linux;
mod windows;

use std::io;
use std::sync::{Mutex, PoisonError};

use flaxative_core::shell::{AutostartState, AutostartUnavailable};

use crate::desktop_entry::Launch;
#[cfg(doc)]
use crate::desktop_entry::registry::Registry;

pub use linux::LinuxAutostart;
pub use windows::{RUN_KEY, RUN_VALUE_NAME, STARTUP_APPROVED_KEY, WindowsAutostart};

/// The argument the entry starts the client with (`AUTOSTART_LAUNCH_ARG`,
/// `D/AutostartLaunch.ts`): the window may then stay hidden ("Start minimized").
pub const AUTOSTART_ARG: &str = "--autostart";

/// The system's autostart entry for this client.
pub trait Autostart: Send + Sync {
    /// What the entry says now. Never fails: an entry that cannot be read is reported as
    /// absent (`Off`).
    fn state(&self) -> AutostartState;

    /// Writes (or repairs) the entry so the system starts `launch` with `--autostart` at
    /// login. Writing what is already there changes nothing.
    ///
    /// # Errors
    ///
    /// `Unsupported` when autostart is not offered for this build or `launch` is not
    /// installed, `InvalidInput` when the executable's path cannot be written safely
    /// (nothing written in either case), or the file system / registry refused.
    fn enable(&self, launch: &Launch) -> io::Result<()>;

    /// Removes the entry this client wrote; nothing there is not an error.
    ///
    /// # Errors
    ///
    /// The file system / registry refused.
    fn disable(&self) -> io::Result<()>;
}

/// Why autostart is not offered for `launch`: `None` for an installed client (an AppImage, a
/// Velopack install); otherwise a development build when `development_build`
/// (`cfg!(debug_assertions)` for this process), else an executable outside an install.
#[must_use]
pub const fn unavailable_reason(
    launch: &Launch,
    development_build: bool,
) -> Option<AutostartUnavailable> {
    if launch.installed {
        None
    } else if development_build {
        Some(AutostartUnavailable::DevelopmentBuild)
    } else {
        Some(AutostartUnavailable::NotInstalled)
    }
}

/// The error of [`Autostart::enable`] when autostart is not offered.
fn not_offered() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "autostart is not offered for this build",
    )
}

fn unsafe_path() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "the executable's path cannot be written into an autostart entry",
    )
}

/// The autostart of this process: the `Run` value on Windows, the XDG autostart entry
/// elsewhere, offered when the running client is installed ([`Launch::detect`]). Without a
/// home directory to put the entry in, a [`FakeAutostart`] that reports it unavailable.
#[must_use]
pub fn system_autostart() -> Box<dyn Autostart> {
    let env = crate::update::ProcessEnv;
    let reason = std::env::current_exe().map_or(Some(AutostartUnavailable::NotInstalled), |exe| {
        unavailable_reason(&Launch::detect(&env, &exe), cfg!(debug_assertions))
    });
    #[cfg(windows)]
    {
        Box::new(WindowsAutostart::new(
            std::sync::Arc::new(crate::desktop_entry::registry::SystemRegistry),
            reason,
        ))
    }
    #[cfg(not(windows))]
    {
        match crate::desktop_entry::XdgDirs::from_env(&env) {
            Some(dirs) => Box::new(LinuxAutostart::new(dirs, reason)),
            None => Box::new(FakeAutostart::new(AutostartState::Unavailable(
                reason.unwrap_or(AutostartUnavailable::NotInstalled),
            ))),
        }
    }
}

/// A call [`FakeAutostart`] received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeCall {
    Enable(Launch),
    Disable,
}

/// An [`Autostart`] in memory, for the runtime's tests: it records its calls, and its state
/// follows them as a real entry's would (`DisabledBySystem` and `Unavailable` stay).
#[derive(Debug)]
pub struct FakeAutostart {
    inner: Mutex<FakeInner>,
}

#[derive(Debug)]
struct FakeInner {
    state: AutostartState,
    calls: Vec<FakeCall>,
    fail_next: Option<io::ErrorKind>,
}

impl FakeAutostart {
    /// A fake whose entry is in `state`.
    #[must_use]
    pub const fn new(state: AutostartState) -> Self {
        Self {
            inner: Mutex::new(FakeInner {
                state,
                calls: Vec::new(),
                fail_next: None,
            }),
        }
    }

    /// Changes the entry behind the client's back (the user edited it, the system turned it
    /// off).
    pub fn set_state(&self, state: AutostartState) {
        self.lock().state = state;
    }

    /// The next `enable` or `disable` fails with `kind` and changes nothing.
    pub fn fail_next(&self, kind: io::ErrorKind) {
        self.lock().fail_next = Some(kind);
    }

    /// The calls so far, in order (failed ones included).
    #[must_use]
    pub fn calls(&self) -> Vec<FakeCall> {
        self.lock().calls.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for FakeAutostart {
    fn default() -> Self {
        Self::new(AutostartState::Off)
    }
}

impl Autostart for FakeAutostart {
    fn state(&self) -> AutostartState {
        self.lock().state
    }

    fn enable(&self, launch: &Launch) -> io::Result<()> {
        let mut inner = self.lock();
        inner.calls.push(FakeCall::Enable(launch.clone()));
        if let Some(kind) = inner.fail_next.take() {
            return Err(io::Error::new(kind, "fake failure"));
        }
        match inner.state {
            AutostartState::Unavailable(_) => Err(not_offered()),
            AutostartState::DisabledBySystem => Ok(()),
            AutostartState::Off | AutostartState::On | AutostartState::Stale => {
                inner.state = AutostartState::On;
                Ok(())
            }
        }
    }

    fn disable(&self) -> io::Result<()> {
        let mut inner = self.lock();
        inner.calls.push(FakeCall::Disable);
        if let Some(kind) = inner.fail_next.take() {
            return Err(io::Error::new(kind, "fake failure"));
        }
        if matches!(
            inner.state,
            AutostartState::On | AutostartState::Stale | AutostartState::DisabledBySystem
        ) {
            inner.state = AutostartState::Off;
        }
        Ok(())
    }
}

/// The executable of `launch` as it can be written into an entry: valid UTF-8 without a
/// quote, `%` or a control character ([`crate::desktop_entry::safe_path`]).
fn safe_executable(launch: &Launch) -> io::Result<&str> {
    crate::desktop_entry::safe_path(&launch.executable).ok_or_else(unsafe_path)
}

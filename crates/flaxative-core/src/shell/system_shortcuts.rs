//! System-wide shortcuts (Desktop shell spec §8.3, §8.5; plan Task 12): which back end reads
//! them, the `GlobalShortcuts` portal's consent and state machine, and the "System-wide
//! shortcuts" section and push-to-talk notices with the original's strings.
//!
//! - [`choose_backend`] is `getBackendSelection` of `D/GlobalShortcutsEngine.ts:376-398`:
//!   Windows → its hook; `--input-hook off` → none; Linux with direct input on and a keyboard
//!   readable → evdev; a Wayland session → the portal, unless `--input-hook native`, no portal,
//!   or Plasma 5; else XRecord (pure X11 sessions).
//! - A hook back end (Windows, XRecord, evdev) is asked for only while a global binding exists
//!   or the recorder is open (`D/GlobalShortcutsEngine.ts:476-482`, spec §3 row 77); the
//!   portal runs while it is the session's back end, as the original's, since the desktop
//!   holds its keys.
//! - [`PortalMachine`] is `D/LinuxGlobalShortcutsPortal.ts` without the bus: the platform's
//!   portal back end (Task 28) opens the session on `ShortcutsCommand::Start(Portal)`, binds
//!   on `PortalBind`, configures on `PortalConfigure`, and reports what came back as
//!   [`PortalUpdate`]s; the decisions are here. Consent (`unset | granted | declined`) is the
//!   stored [`PortalConsent`]: nothing is bound before the user pressed "Set up". A denied
//!   bind is "declined" on GNOME and "unsupported" elsewhere; Plasma 5 is unsupported; after
//!   the first bind of "Set up" with every trigger empty (and not on Hyprland) the desktop's
//!   configuration dialog is opened; a lost session is recovered with the back-off
//!   1, 2, 5, 10, 30 s.
//! - [`panel`] and [`ptt_notice`] are `SystemShortcutsSection.tsx` and
//!   `SystemShortcutRowHint.tsx`, with the original's strings; two are new (spec §8.3): the
//!   KDE push-to-talk recommendation and the Windows elevated-window note.
//!
//! Triggers are the desktop's names of keys: they are shown, never logged (spec §12).

use std::collections::BTreeMap;
use std::fmt;
use std::time::Duration;

use super::ShellState;
use super::ports::{
    BackendKind, BackendStatus, KeyCombo, PortalBindOutcome, PortalLoss, PortalOpenFailure,
    PortalShortcut, PortalUpdate, ShellAction, ShellEvent, ShortcutAction, ShortcutsCommand,
    SystemShortcutsAction,
};
use super::settings::{InputHookMode, PortalConsent, ShellSettingChange};
use super::{Keybinds, ShellCommand, ShortcutKind};
use crate::App;
use crate::effect::{Effect, Effects};
use crate::event::SettingsTab;
use crate::event::{CoreEvent, UserAction};
use crate::ids::TimerId;
use crate::machine::settings::MachineSettings;
use crate::voice::TransmitMode;

/// The shared product display name for this build.
pub use crate::APP_DISPLAY_NAME as APP_NAME;

/// The app id the portal knows the client by (`flaxative_platform::APP_ID`, the basename of the
/// desktop entry), as the Hyprland lines name it.
#[cfg(not(feature = "preview"))]
pub const PORTAL_APP_ID: &str = "flaxative";
/// The Flaxative Preview's app id (`flaxative-preview.desktop`; #1319).
#[cfg(feature = "preview")]
pub const PORTAL_APP_ID: &str = "flaxative-preview";

/// The recovery back-off (`PORTAL_RECOVERY_BACKOFF_MS`): the last step repeats.
pub const PORTAL_BACKOFF: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(30),
];

/// How long a portal missing at start is retried (`PORTAL_NO_PORTAL_RETRY_WINDOW_MS`).
pub const PORTAL_STARTUP_RETRY_WINDOW: Duration = Duration::from_secs(30);

/// A second `Closed` loss within this window is an error, not a recovery
/// (`PORTAL_CLOSED_RECOVERY_WINDOW_MS`).
pub const PORTAL_CLOSED_RECOVERY_WINDOW: Duration = Duration::from_secs(60);

// ---------------------------------------------------------------------------------------
// Environment and back-end choice
// ---------------------------------------------------------------------------------------

/// The OS the client runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Os {
    Linux,
    Windows,
}

/// The desktop session's display protocol (`detectLinuxSessionType`). `XWayland` is a
/// Wayland session with the client on XWayland: XRecord would see only X11 clients there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SessionType {
    X11,
    Wayland,
    XWayland,
}

/// The desktop (`detectLinuxDesktop`, `KDE_SESSION_VERSION`). A KDE `major` of 0 is unknown
/// and taken as a current Plasma.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Desktop {
    Kde { major: u32 },
    Gnome,
    Hyprland,
    Other,
}

/// Whether the session bus has the `GlobalShortcuts` portal, and which version.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PortalSupport {
    /// Not looked at (or not answered yet): the portal is tried.
    #[default]
    Unknown,
    /// No portal, or one without `GlobalShortcuts`.
    Absent,
    V1,
    /// `ConfigureShortcuts` (xdg-desktop-portal 1.21 and later).
    V2,
}

/// What the runtime found about the desktop (plan Task 34 builds it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "the engine's inputs, one flag each, as the original's environment"
)]
pub struct Env {
    pub os: Os,
    pub session: SessionType,
    pub desktop: Desktop,
    /// `--input-hook` ([`InputHookMode::Auto`] when not given: the stored setting applies).
    pub input_hook: InputHookMode,
    /// "Use direct input device access" (the store fills it from the settings).
    pub direct_input: bool,
    /// A keyboard under `/dev/input` can be read.
    pub keyboard_readable: bool,
    pub portal: PortalSupport,
}

impl Env {
    /// A Linux session with the defaults: `--input-hook` not given, direct input off and not
    /// readable, the portal not looked at.
    #[must_use]
    pub const fn linux(session: SessionType, desktop: Desktop) -> Self {
        Self {
            os: Os::Linux,
            session,
            desktop,
            input_hook: InputHookMode::Auto,
            direct_input: false,
            keyboard_readable: false,
            portal: PortalSupport::Unknown,
        }
    }

    /// Windows.
    #[must_use]
    pub const fn windows() -> Self {
        Self {
            os: Os::Windows,
            session: SessionType::X11,
            desktop: Desktop::Other,
            input_hook: InputHookMode::Auto,
            direct_input: false,
            keyboard_readable: false,
            portal: PortalSupport::Absent,
        }
    }

    const fn wayland(&self) -> bool {
        matches!(self.session, SessionType::Wayland | SessionType::XWayland)
    }

    /// Plasma 5 (`isKdePlasma5Session`): its portal is not used.
    const fn plasma5(&self) -> bool {
        matches!(self.desktop, Desktop::Kde { major: 5 })
    }

    /// `isDirectInputActive`.
    const fn direct_input_active(&self) -> bool {
        match self.input_hook {
            InputHookMode::Off | InputHookMode::Native => false,
            InputHookMode::Evdev => self.keyboard_readable,
            InputHookMode::Auto => self.keyboard_readable && self.direct_input,
        }
    }

    /// The portal is this session's way to system-wide shortcuts (whether or not it answers).
    const fn portal_applicable(&self) -> bool {
        matches!(self.os, Os::Linux)
            && self.wayland()
            && !matches!(self.input_hook, InputHookMode::Off | InputHookMode::Native)
            && !self.direct_input_active()
            && !self.plasma5()
    }

    /// `canDesktopRunShortcuts`: the desktops whose own shortcuts the direct-input switch's
    /// text points back to.
    const fn desktop_runs_shortcuts(&self) -> bool {
        matches!(self.session, SessionType::Wayland)
            && matches!(
                self.desktop,
                Desktop::Kde { .. } | Desktop::Gnome | Desktop::Hyprland
            )
    }
}

/// The back end for this environment (`D/GlobalShortcutsEngine.ts:376-398`, spec §8.3).
/// There is no fallback chain: a back end that fails is reported, and the shortcuts work
/// while the window is focused.
#[must_use]
pub const fn choose_backend(env: &Env) -> BackendKind {
    if matches!(env.os, Os::Windows) {
        return BackendKind::HookWindows;
    }
    if matches!(env.input_hook, InputHookMode::Off) {
        return BackendKind::None;
    }
    if env.direct_input_active() {
        return BackendKind::Evdev;
    }
    if env.wayland() {
        if matches!(env.input_hook, InputHookMode::Native)
            || matches!(env.portal, PortalSupport::Absent)
            || env.plasma5()
        {
            return BackendKind::None;
        }
        return BackendKind::Portal;
    }
    BackendKind::XRecord
}

// ---------------------------------------------------------------------------------------
// The portal's state machine
// ---------------------------------------------------------------------------------------

/// The portal's state (`GlobalShortcutsPortalState`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PortalState {
    /// The portal is not this session's back end.
    #[default]
    Unknown,
    /// The session is being opened.
    Probing,
    /// Consent not given yet: "Set up".
    NotSetUp,
    /// The desktop shows its dialog: "Waiting for your desktop…".
    Binding,
    /// The shortcuts are bound; the triggers the desktop assigned.
    Bound {
        triggers: PortalTriggers,
    },
    /// The dialog was dismissed (or denied, on GNOME).
    Declined,
    /// The desktop offers no system-wide shortcuts.
    Unsupported,
    Error(PortalError),
    /// The session was lost and is being opened again (when it was not bound).
    Reconnecting,
}

/// Why the portal is in error (the original's `error` strings).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PortalError {
    /// The app id was refused.
    Identity,
    /// The session could not be recovered within the back-off.
    PortalUnavailable,
    Timeout,
    OpenFailed,
    BindFailed,
    /// The desktop closed the session twice within a minute.
    SessionClosed,
}

/// The triggers the desktop assigned, by action; an action without one is not assigned. Its
/// `Debug` prints no trigger.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PortalTriggers(BTreeMap<ShortcutAction, String>);

impl fmt::Debug for PortalTriggers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PortalTriggers({} assigned, …)", self.0.len())
    }
}

impl PortalTriggers {
    /// The desktop's name of the action's trigger.
    #[must_use]
    pub fn get(&self, action: ShortcutAction) -> Option<&str> {
        self.0.get(&action).map(String::as_str)
    }

    /// No action has a trigger.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The triggers of these shortcuts (`replaceTriggers`).
    #[must_use]
    pub fn from_listed(listed: &[PortalShortcut]) -> Self {
        let mut triggers = Self::default();
        triggers.merge(listed);
        triggers
    }

    /// Takes these shortcuts' triggers over (`applyBindings`); a blank one is none.
    fn merge(&mut self, listed: &[PortalShortcut]) {
        for shortcut in listed {
            match shortcut.trigger.as_deref().filter(|t| !t.trim().is_empty()) {
                Some(trigger) => {
                    self.0.insert(shortcut.action, trigger.to_owned());
                }
                None => {
                    self.0.remove(&shortcut.action);
                }
            }
        }
    }
}

/// Which recovery is running (`retry`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Retry {
    /// After a lost session: the back-off, then an error.
    Session,
    /// The portal was missing at start: retried within [`PORTAL_STARTUP_RETRY_WINDOW`].
    Startup,
}

/// The portal's state machine (`LinuxPortalShortcutsManager`), fed by [`PortalUpdate`]s.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PortalMachine {
    pub state: PortalState,
    /// The portal's version, once a session opened.
    pub version: Option<u32>,
    /// Whether the app id is registered (`appIdSource !== 'unregistered'`); the Hyprland
    /// lines need it.
    pub registered: bool,
    /// `ConfigureShortcuts` answered that it is not offered.
    pub configure_unsupported: bool,
    /// A recovery is running ("Reconnecting to your desktop…").
    pub recovering: bool,
    opened: bool,
    attempt: usize,
    retry: Option<Retry>,
    /// The time the startup retries waited so far: the window's clock.
    retry_waited: Duration,
    timer: Option<TimerId>,
    /// Runs for a minute after a `Closed` loss was recovered.
    closed_window: Option<TimerId>,
    /// The user pressed "Set up": bind once the session is open, configure after.
    set_up: bool,
    /// The session is to be opened again (`Start(Portal)` while it runs).
    reopen: bool,
}

/// What the machine asks for while it handles one event.
struct Step<'e, 'a> {
    effects: &'e mut Effects<'a>,
    commands: Vec<ShortcutsCommand>,
    consent: PortalConsent,
    consent_change: Option<PortalConsent>,
    desktop: Desktop,
}

impl Step<'_, '_> {
    fn set_consent(&mut self, consent: PortalConsent) {
        self.consent = consent;
        self.consent_change = Some(consent);
    }
}

impl PortalMachine {
    /// Whether "Check again" applies (`canRecheck`).
    #[must_use]
    pub const fn can_recheck(&self, plasma5: bool) -> bool {
        !plasma5 && matches!(self.state, PortalState::Unsupported | PortalState::Error(_))
    }

    /// Whether "Change in system settings" applies (`canConfigure`).
    #[must_use]
    pub fn can_configure(&self) -> bool {
        matches!(self.state, PortalState::Bound { .. })
            && self.opened
            && !self.recovering
            && self.version.is_some_and(|version| version >= 2)
            && !self.configure_unsupported
    }

    /// The triggers, when bound.
    #[must_use]
    pub const fn triggers(&self) -> Option<&PortalTriggers> {
        match &self.state {
            PortalState::Bound { triggers } => Some(triggers),
            _ => None,
        }
    }

    fn reset_recovery(&mut self) {
        self.retry = None;
        self.recovering = false;
        self.attempt = 0;
        self.retry_waited = Duration::ZERO;
        self.timer = None;
    }

    fn bind(&mut self, step: &mut Step<'_, '_>) {
        self.state = PortalState::Binding;
        step.commands.push(ShortcutsCommand::PortalBind);
    }

    /// `scheduleRecovery`.
    fn schedule_recovery(&mut self, max: Option<Duration>, step: &mut Step<'_, '_>) {
        let index = self.attempt.min(PORTAL_BACKOFF.len() - 1);
        let mut delay = PORTAL_BACKOFF[index];
        if let Some(max) = max {
            delay = delay.min(max);
        }
        self.attempt += 1;
        if self.retry == Some(Retry::Startup) {
            self.retry_waited += delay;
        }
        self.timer = Some(step.effects.schedule(delay));
    }

    /// `openSession` succeeded, then `runStartupSteps`.
    fn opened(
        &mut self,
        version: u32,
        registered: bool,
        listed: &[PortalShortcut],
        step: &mut Step<'_, '_>,
    ) {
        self.opened = true;
        self.version = Some(version);
        self.registered = registered;
        self.configure_unsupported = false;
        self.reset_recovery();
        let triggers = PortalTriggers::from_listed(listed);
        if self.set_up {
            self.bind(step);
            return;
        }
        match step.consent {
            PortalConsent::Declined => self.state = PortalState::Declined,
            PortalConsent::Unset => self.state = PortalState::NotSetUp,
            PortalConsent::Granted => {
                let every_listed = ShortcutAction::ALL
                    .into_iter()
                    .filter(|action| action.global_capable())
                    .all(|action| listed.iter().any(|shortcut| shortcut.action == action));
                if version < 2 && every_listed {
                    self.state = PortalState::Bound { triggers };
                } else if version < 2
                    && matches!(step.desktop, Desktop::Kde { .. })
                    && listed.is_empty()
                {
                    self.state = PortalState::NotSetUp;
                } else {
                    self.bind(step);
                }
            }
        }
    }

    /// `handleOpenFailure`.
    fn open_failed(&mut self, failure: PortalOpenFailure, step: &mut Step<'_, '_>) {
        self.opened = false;
        self.set_up = false;
        match failure {
            PortalOpenFailure::Identity => {
                self.reset_recovery();
                self.state = PortalState::Error(PortalError::Identity);
                return;
            }
            PortalOpenFailure::Unsupported => {
                self.reset_recovery();
                self.state = PortalState::Unsupported;
                return;
            }
            PortalOpenFailure::NoPortal
            | PortalOpenFailure::Timeout
            | PortalOpenFailure::Failed => {}
        }
        if self.retry == Some(Retry::Session) {
            if self.recovering && self.attempt >= PORTAL_BACKOFF.len() {
                self.recovering = false;
                self.state = PortalState::Error(PortalError::PortalUnavailable);
            }
            self.schedule_recovery(None, step);
            return;
        }
        self.retry = Some(Retry::Startup);
        let remaining = PORTAL_STARTUP_RETRY_WINDOW.saturating_sub(self.retry_waited);
        let retryable =
            failure == PortalOpenFailure::NoPortal || step.consent == PortalConsent::Granted;
        self.recovering = retryable && !remaining.is_zero();
        self.state = match failure {
            PortalOpenFailure::NoPortal => PortalState::Unsupported,
            PortalOpenFailure::Timeout => PortalState::Error(PortalError::Timeout),
            _ => PortalState::Error(PortalError::OpenFailed),
        };
        if self.recovering {
            self.schedule_recovery(Some(remaining), step);
        } else {
            self.timer = None;
        }
    }

    /// `applyBindOutcome`, then `setUp`'s configure.
    fn bind_outcome(&mut self, outcome: &PortalBindOutcome, step: &mut Step<'_, '_>) {
        if self.state != PortalState::Binding {
            return;
        }
        let set_up = std::mem::take(&mut self.set_up);
        match outcome {
            PortalBindOutcome::Bound(shortcuts) => {
                let triggers = PortalTriggers::from_listed(shortcuts);
                let configure = set_up
                    && triggers.is_empty()
                    && step.desktop != Desktop::Hyprland
                    && self.version.is_some_and(|version| version >= 2)
                    && !self.configure_unsupported;
                if step.consent != PortalConsent::Granted {
                    step.set_consent(PortalConsent::Granted);
                }
                self.state = PortalState::Bound { triggers };
                if configure {
                    step.commands.push(ShortcutsCommand::PortalConfigure);
                }
            }
            PortalBindOutcome::Denied if step.desktop != Desktop::Gnome => {
                step.set_consent(PortalConsent::Unset);
                self.state = PortalState::Unsupported;
            }
            PortalBindOutcome::Denied | PortalBindOutcome::Cancelled => {
                step.set_consent(PortalConsent::Declined);
                self.state = PortalState::Declined;
            }
            PortalBindOutcome::Failed => {
                self.state = PortalState::Error(PortalError::BindFailed);
            }
        }
    }

    /// `handleSessionLost`.
    fn session_lost(&mut self, reason: PortalLoss, step: &mut Step<'_, '_>) {
        if !self.opened {
            return;
        }
        self.opened = false;
        self.set_up = false;
        if reason == PortalLoss::Closed {
            if self.closed_window.is_some() {
                self.reset_recovery();
                self.state = PortalState::Error(PortalError::SessionClosed);
                return;
            }
            self.closed_window = Some(step.effects.schedule(PORTAL_CLOSED_RECOVERY_WINDOW));
        }
        self.retry = Some(Retry::Session);
        self.recovering = true;
        if !matches!(self.state, PortalState::Bound { .. }) {
            self.state = PortalState::Reconnecting;
        }
        self.schedule_recovery(None, step);
    }

    /// `handlePortalAvailable`.
    fn available(&mut self) {
        if self.opened || self.state == PortalState::Error(PortalError::Identity) {
            return;
        }
        if self.state == PortalState::Unsupported && self.retry != Some(Retry::Startup) {
            return;
        }
        self.timer = None;
        self.reopen = true;
    }

    fn update(&mut self, update: &PortalUpdate, step: &mut Step<'_, '_>) {
        match update {
            PortalUpdate::Opened {
                version,
                registered,
                listed,
            } => self.opened(*version, *registered, listed, step),
            PortalUpdate::OpenFailed(failure) => self.open_failed(*failure, step),
            PortalUpdate::Bind(outcome) => self.bind_outcome(outcome, step),
            PortalUpdate::ConfigureUnsupported => self.configure_unsupported = true,
            PortalUpdate::Triggers(shortcuts) => {
                if let PortalState::Bound { triggers } = &mut self.state {
                    triggers.merge(shortcuts);
                }
            }
            PortalUpdate::SessionLost(reason) => self.session_lost(*reason, step),
            PortalUpdate::Available => self.available(),
        }
    }

    /// "Set up" / "Try again" (`setUp`).
    fn set_up(&mut self, step: &mut Step<'_, '_>) {
        if self.state == PortalState::Unsupported {
            self.check_again();
            return;
        }
        if self.state == PortalState::Binding || self.set_up {
            return;
        }
        self.reset_recovery();
        self.closed_window = None;
        self.set_up = true;
        if self.opened {
            self.bind(step);
        } else {
            self.reopen = true;
        }
    }

    /// "Check again" (`recheck`).
    fn check_again(&mut self) {
        if !matches!(self.state, PortalState::Unsupported | PortalState::Error(_)) {
            return;
        }
        self.reset_recovery();
        self.closed_window = None;
        self.opened = false;
        self.state = PortalState::Probing;
        self.reopen = true;
    }

    /// "Change in system settings" (`configure`).
    fn configure(&self, step: &mut Step<'_, '_>) {
        if self.opened
            && !self.recovering
            && self.version.is_some_and(|version| version >= 2)
            && !self.configure_unsupported
        {
            step.commands.push(ShortcutsCommand::PortalConfigure);
        }
    }

    /// A timer of the machine fired.
    fn timer(&mut self, id: TimerId) {
        if self.closed_window == Some(id) {
            self.closed_window = None;
        }
        if self.timer == Some(id) {
            self.timer = None;
            if !self.opened {
                self.reopen = true;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------
// State and reducer
// ---------------------------------------------------------------------------------------

/// System-wide shortcuts' state, [`ShellState::system_shortcuts`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemShortcutsState {
    /// What the runtime reported; `None` until it did (no back end is asked for before).
    pub env: Option<Env>,
    pub portal: PortalMachine,
    /// The back end last asked for (`None` after `Stop`).
    pub running: BackendKind,
    /// The recorder's capture was asked of the running hook back end.
    pub capturing: bool,
    /// The bindings last sent to the portal back end.
    sent_bindings: Option<Vec<(ShortcutAction, KeyCombo)>>,
}

/// The environment with the settings applied: the stored hook mode where `--input-hook` was
/// not given, and the direct input switch.
fn effective_env(env: &Env, settings: Option<&MachineSettings>) -> Env {
    let mut env = *env;
    if let Some(settings) = settings {
        if env.input_hook == InputHookMode::Auto {
            env.input_hook = settings.shell.input_hook;
        }
        env.direct_input = settings.shell.direct_input;
    }
    env
}

/// The session's back end as the section reports it (`getBackendSelection`): the portal
/// unless it said it is unsupported.
fn selection(state: &SystemShortcutsState, env: &Env) -> BackendKind {
    if env.portal_applicable() {
        return match state.portal.state {
            PortalState::Unknown => BackendKind::None,
            PortalState::Unsupported if !state.portal.recovering => BackendKind::None,
            _ => BackendKind::Portal,
        };
    }
    choose_backend(env)
}

/// Some global-capable action has a global combo.
fn has_global_binding(keybinds: &Keybinds) -> bool {
    ShortcutAction::ALL
        .into_iter()
        .filter(|action| action.global_capable())
        .any(|action| keybinds.effective(action).iter().any(|combo| combo.global))
}

/// The global combos the portal is given as preferred triggers.
fn portal_bindings(keybinds: &Keybinds) -> Vec<(ShortcutAction, KeyCombo)> {
    ShortcutAction::ALL
        .into_iter()
        .filter(|action| action.global_capable())
        .flat_map(|action| {
            keybinds
                .effective(action)
                .into_iter()
                .filter(|combo| combo.global)
                .map(move |combo| (action, combo))
        })
        .collect()
}

/// The back end to run now: the session's, a hook only while a global binding exists or the
/// recorder is open.
fn wanted(shell: &ShellState, env: &Env) -> BackendKind {
    match selection(&shell.system_shortcuts, env) {
        BackendKind::Portal => BackendKind::Portal,
        BackendKind::None => BackendKind::None,
        hook => {
            if has_global_binding(&shell.keybinds) || shell.recording.is_some() {
                hook
            } else {
                BackendKind::None
            }
        }
    }
}

/// The back end the store asks for now (`None` before the environment is known).
#[must_use]
pub fn wanted_backend(app: &App) -> BackendKind {
    app.machine
        .shell
        .system_shortcuts
        .env
        .map_or(BackendKind::None, |env| {
            wanted(
                &app.machine.shell,
                &effective_env(&env, app.machine.settings.as_ref()),
            )
        })
}

/// Follows the environment, the portal's answers, the section's buttons, the bindings and
/// the recorder, and asks for the back end ([`ShortcutsCommand`]s). Runs after `persist`
/// (the settings hold this event's switch) and after the keybinds (the bindings and the
/// recorder are this event's). Returns the consent change to store.
pub(crate) fn reduce(
    shell: &mut ShellState,
    settings: Option<&MachineSettings>,
    event: &CoreEvent,
    effects: &mut Effects<'_>,
) -> Vec<CoreEvent> {
    let consent = settings.map_or(PortalConsent::Unset, |settings| {
        settings.shell.portal_consent
    });
    let previous_env = shell.system_shortcuts.env;
    let mut step = Step {
        effects,
        commands: Vec::new(),
        consent,
        consent_change: None,
        desktop: previous_env.map_or(Desktop::Other, |env| env.desktop),
    };
    let state = &mut shell.system_shortcuts;
    match event {
        CoreEvent::Shell(ShellEvent::Environment(env)) => {
            state.env = Some(*env);
            step.desktop = env.desktop;
        }
        CoreEvent::Shell(ShellEvent::Portal(update)) => {
            if state.running == BackendKind::Portal {
                state.portal.update(update, &mut step);
            }
        }
        CoreEvent::Shell(ShellEvent::Backend(status)) => {
            if state.running != BackendKind::None {
                shell.backend = Some(*status);
            }
        }
        CoreEvent::Timer(id) => state.portal.timer(*id),
        CoreEvent::User(UserAction::Shell(ShellAction::SystemShortcuts(action))) => {
            if let Some(env) = state.env.map(|env| effective_env(&env, settings))
                && env.portal_applicable()
            {
                match action {
                    SystemShortcutsAction::SetUp => state.portal.set_up(&mut step),
                    SystemShortcutsAction::CheckAgain => state.portal.check_again(),
                    SystemShortcutsAction::Configure => state.portal.configure(&mut step),
                }
            }
        }
        _ => {}
    }
    if let Some(env) = state.env.map(|env| effective_env(&env, settings)) {
        follow_portal_env(
            state,
            &env,
            previous_env.map(|p| effective_env(&p, settings)),
        );
        reconcile(shell, &env, &mut step);
    }
    let mut follow_ups = Vec::new();
    for command in step.commands {
        step.effects
            .push(Effect::Shell(ShellCommand::Shortcuts(command)));
    }
    if let Some(changed) = step.consent_change
        && changed != consent
    {
        follow_ups.push(CoreEvent::User(UserAction::Shell(ShellAction::SetSetting(
            ShellSettingChange::PortalConsent(changed),
        ))));
    }
    follow_ups
}

/// The portal's machine follows the environment: it starts probing when the portal becomes
/// the session's way, stops (back to unknown) when it no longer is, and is unsupported on
/// Plasma 5 or without a portal.
fn follow_portal_env(state: &mut SystemShortcutsState, env: &Env, previous: Option<Env>) {
    let portal = &mut state.portal;
    let wayland_linux = matches!(env.os, Os::Linux)
        && env.wayland()
        && !matches!(env.input_hook, InputHookMode::Off | InputHookMode::Native)
        && !env.direct_input_active();
    if wayland_linux && env.plasma5() {
        *portal = PortalMachine {
            state: PortalState::Unsupported,
            ..PortalMachine::default()
        };
        return;
    }
    if !env.portal_applicable() {
        if portal.state != PortalState::Unknown {
            *portal = PortalMachine::default();
        }
        return;
    }
    let appeared = previous.is_some_and(|previous| previous.portal == PortalSupport::Absent)
        && env.portal != PortalSupport::Absent;
    match portal.state {
        PortalState::Unknown if env.portal == PortalSupport::Absent => {
            portal.state = PortalState::Unsupported;
        }
        PortalState::Unknown => {
            portal.registered = true;
            portal.state = PortalState::Probing;
        }
        PortalState::Unsupported if appeared && !portal.opened => {
            portal.state = PortalState::Probing;
            portal.reopen = true;
        }
        _ => {}
    }
}

/// Asks for the wanted back end, the recorder's capture and the portal's bindings.
fn reconcile(shell: &mut ShellState, env: &Env, step: &mut Step<'_, '_>) {
    let wanted = wanted(shell, env);
    let capture = shell.recording.is_some();
    let state = &mut shell.system_shortcuts;
    let reopen = std::mem::take(&mut state.portal.reopen);
    if wanted != state.running {
        if state.running != BackendKind::None {
            step.commands.push(ShortcutsCommand::Stop);
            if state.running == BackendKind::Portal {
                state.portal.opened = false;
            }
            shell.backend = None;
        }
        state.running = wanted;
        state.capturing = false;
        state.sent_bindings = None;
        if wanted != BackendKind::None {
            step.commands.push(ShortcutsCommand::Start(wanted));
        }
    } else if wanted == BackendKind::Portal && reopen {
        step.commands
            .push(ShortcutsCommand::Start(BackendKind::Portal));
    }
    match state.running {
        BackendKind::Portal => {
            let bindings = portal_bindings(&shell.keybinds);
            if state.sent_bindings.as_ref() != Some(&bindings) {
                state.sent_bindings = Some(bindings.clone());
                step.commands.push(ShortcutsCommand::SetBindings(bindings));
            }
        }
        BackendKind::HookWindows | BackendKind::XRecord | BackendKind::Evdev => {
            if capture != state.capturing {
                state.capturing = capture;
                step.commands.push(ShortcutsCommand::Capture(capture));
            }
        }
        BackendKind::None => {}
    }
}

// ---------------------------------------------------------------------------------------
// Strings (`SystemShortcutsSection.tsx`, `SystemShortcutRowHint.tsx`; `{productName}` is
// [`APP_NAME`])
// ---------------------------------------------------------------------------------------

/// The section's title (`SYSTEM_WIDE_SHORTCUTS_DESCRIPTOR`).
pub const TITLE: &str = "System-wide shortcuts";
const NOT_SET_UP: &str = "{productName} can ask your desktop to run its shortcuts while {productName} is not focused. Your desktop asks you to confirm and lets you pick the keys.";
const HYPRLAND_NOT_SET_UP: &str = "{productName} can register its shortcuts with Hyprland so they run while {productName} is not focused. You then bind the keys in your Hyprland config.";
const WAITING_FOR_DESKTOP: &str = "Waiting for your desktop…";
const RECONNECTING: &str = "Reconnecting to your desktop…";
const BOUND_DESCRIPTION: &str =
    "Your desktop runs these shortcuts even while {productName} is not focused.";
const HYPRLAND_BOUND_DESCRIPTION: &str = "{productName} registered its shortcuts with Hyprland. Bind them in your Hyprland config to use them while {productName} is not focused.";
const KEYS_RESERVED: &str =
    "Your desktop keeps these keys for {productName}, so other apps can't use them.";
const KEYS_RESERVED_DIRECT_INPUT: &str = "Your desktop keeps these keys for {productName}, so other apps can't use them. To use the same key in other apps, turn on direct input device access below.";
const ONE_ACTION_PER_KEY: &str = "Each key can run only one system-wide shortcut.";
/// Shown in place of a trigger the desktop did not assign (`NOT_ASSIGNED_DESCRIPTOR`).
pub const NOT_ASSIGNED: &str = "Not assigned";
const KDE_INSTRUCTIONS: &str =
    "To change the keys, go to System Settings > Keyboard > Shortcuts > {productName}.";
const GNOME_INSTRUCTIONS: &str = "To change the keys, go to Settings > Apps > {productName}.";
const HYPRLAND_INSTRUCTIONS: &str = "Hyprland has no shortcut dialog. Add the lines for your Hyprland version to your Hyprland config and replace KEY with the key you want.";
const HYPRLAND_NO_APP_ID: &str =
    "Hyprland has no shortcut dialog. Bind the keys in your Hyprland config.";
const OTHER_DESKTOP_INSTRUCTIONS: &str =
    "To change the keys, open your desktop's keyboard shortcut settings.";
const HYPRLAND_LUA_LINES: &str = "hyprland.lua (Hyprland 0.55 and later)";
const HYPRLAND_CONF_LINES: &str = "hyprland.conf (before Hyprland 0.55)";
const COPY_LINES: &str = "Copy lines";
const COPY_LUA_LINES: &str = "Copy lines for hyprland.lua";
const COPY_CONF_LINES: &str = "Copy lines for hyprland.conf";
const DECLINED: &str = "Your desktop didn't set up system-wide shortcuts.";
const UNSUPPORTED: &str = "This desktop doesn't offer system-wide shortcuts. Shortcuts still work while {productName} is focused.";
const ERROR: &str = "System-wide shortcuts could not be set up.";
const DIRECT_INPUT_LABEL: &str = "Use direct input device access";
const DIRECT_INPUT_DESCRIPTION: &str =
    "Lets {productName} read your keyboard directly. Your system already allows this.";
const DIRECT_INPUT_ENABLED_DESKTOP_DESCRIPTION: &str = "Lets {productName} read your keyboard directly. Turn this off to set up shortcuts through your desktop instead.";
const DIRECT_INPUT_UNAVAILABLE_DESCRIPTION: &str =
    "{productName} can no longer read your keyboard, so your desktop's shortcuts are used instead.";
const DIRECT_INPUT_UNAVAILABLE_X11_DESCRIPTION: &str = "{productName} can no longer read your keyboard, so it listens for shortcuts through X11 instead.";
const DIRECT_INPUT_UNAVAILABLE_FOCUSED_DESCRIPTION: &str = "{productName} can no longer read your keyboard. Shortcuts only work while {productName} is focused.";
const DIRECT_INPUT_PUSH_TO_TALK_WARNING: &str = "Push-to-talk will use the key you set in {productName}. Set one first, or your microphone will use voice activity.";
const DIRECT_INPUT_ERROR: &str =
    "Keyboard access couldn't start. Shortcuts only work while {productName} is focused.";
const GNOME_HOLD_WARNING_PUSH_TO_TALK: &str = "For push-to-talk, use a single key without Ctrl, Alt or Shift. With a combination, let go of the main key first or the microphone can stay on.";
const GNOME_HOLD_WARNING_PUSH_TO_MUTE: &str = "For push-to-mute, use a single key without Ctrl, Alt or Shift. With a combination, let go of the main key first or the microphone can stay muted.";
const GNOME_HOLD_WARNING_GENERIC: &str = "For this shortcut, use a single key without Ctrl, Alt or Shift. With a combination, let go of the main key first or the shortcut can stay active.";
const PTT_NOT_SET_UP: &str = "Push-to-talk only works while {productName} is focused until you set up system-wide shortcuts.";
const PTT_DECLINED: &str = "Push-to-talk only works while {productName} is focused because your desktop didn't set up system-wide shortcuts.";
const PTT_UNSUPPORTED: &str = "This desktop doesn't offer system-wide shortcuts. Push-to-talk only works while {productName} is focused.";
const PTT_UNASSIGNED_KDE: &str = "Push-to-talk has no system-wide key yet. To set one, go to System Settings > Keyboard > Shortcuts > {productName}.";
const PTT_UNASSIGNED_GNOME: &str =
    "Push-to-talk has no system-wide key yet. To set one, go to Settings > Apps > {productName}.";
const PTT_UNASSIGNED_OTHER: &str = "Push-to-talk has no system-wide key yet. To set one, open your desktop's keyboard shortcut settings.";
const PTT_HYPRLAND: &str = "Push-to-talk works outside {productName} only after you bind it in your Hyprland config. Add the line for your Hyprland version and replace KEY with the key you want.";
const PTT_HYPRLAND_NO_APP_ID: &str =
    "Push-to-talk works outside {productName} only after you bind it in your Hyprland config.";
const WORKS_WHILE_FOCUSED: &str = "Works while {productName} is focused";
const IN_APP_KEY: &str = "This key works while {productName} is focused. Your desktop sets the system-wide key, under {settingsTabName} > {sectionName}.";
const SYSTEM_WIDE_TRIGGER: &str = "System-wide: {trigger}";
const SYSTEM_WIDE_NOT_ASSIGNED: &str = "System-wide: not assigned";
const EXTRA_MODIFIERS: &str =
    "Holding Shift, Ctrl or Alt blocks this shortcut. Add alternates in your system settings.";

/// The KDE push-to-talk recommendation (new, spec §8.3): KDE bug 484525 releases a held
/// portal shortcut when another key is tapped.
pub const KDE_PUSH_TO_TALK_RECOMMENDATION: &str = "On KDE Plasma, push-to-talk through your desktop can let go when you press another key. For dependable push-to-talk, turn on direct input device access.";
/// The Windows elevated-window note (new, spec §8.3).
pub const WINDOWS_ELEVATED_NOTE: &str = crate::product_text!("Shortcuts don't reach a window running as administrator unless ", " runs as administrator too.");
/// Windows: the hook runs (new).
pub const WINDOWS_ON: &str = "System-wide shortcuts are on.";
/// Windows: no shortcut is global, so the hook does not run (new).
pub const WINDOWS_NONE: &str = "No shortcut is set to work system-wide.";

fn product(text: &str) -> String {
    text.replace("{productName}", APP_NAME)
}

// ---------------------------------------------------------------------------------------
// The section's model
// ---------------------------------------------------------------------------------------

/// How a part of the section is drawn: a warning alert, or a plain section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelStyle {
    Alert,
    Section,
}

/// A button of the section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelButton {
    SetUp,
    TryAgain,
    CheckAgain,
    ChangeInSystemSettings,
}

impl PanelButton {
    /// The original's label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::SetUp => "Set up",
            Self::TryAgain => "Try again",
            Self::CheckAgain => "Check again",
            Self::ChangeInSystemSettings => "Change in system settings",
        }
    }

    /// What pressing it asks.
    #[must_use]
    pub const fn action(self) -> SystemShortcutsAction {
        match self {
            Self::SetUp | Self::TryAgain => SystemShortcutsAction::SetUp,
            Self::CheckAgain => SystemShortcutsAction::CheckAgain,
            Self::ChangeInSystemSettings => SystemShortcutsAction::Configure,
        }
    }
}

/// A row of the bound shortcuts: the action, and the trigger the desktop assigned (`None`:
/// [`NOT_ASSIGNED`]). Its `Debug` prints no trigger.
#[derive(Clone, PartialEq, Eq)]
pub struct PortalRow {
    pub action: ShortcutAction,
    pub label: &'static str,
    pub trigger: Option<String>,
    /// GNOME, a hold with a combination.
    pub gnome_hold: Option<&'static str>,
}

impl fmt::Debug for PortalRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PortalRow")
            .field("action", &self.action)
            .field("trigger", &self.trigger.as_ref().map(|_| "…"))
            .field("gnome_hold", &self.gnome_hold.is_some())
            .finish()
    }
}

/// The Hyprland config lines, in both formats, with their copy buttons.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HyprlandLines {
    pub lua_label: &'static str,
    pub lua: String,
    /// The Lua block's copy button's accessible name.
    pub lua_copy: &'static str,
    pub conf_label: &'static str,
    pub conf: String,
    pub conf_copy: &'static str,
    /// The copy buttons' label.
    pub copy: &'static str,
}

/// The lines that bind these actions in a Hyprland config (`getHyprlandLuaBindLines`,
/// `getHyprlandConfBindLines`).
#[must_use]
pub fn hyprland_lines(actions: &[ShortcutAction]) -> HyprlandLines {
    let lines = |line: &dyn Fn(&str) -> String| {
        actions
            .iter()
            .map(|action| line(action.id()))
            .collect::<Vec<_>>()
            .join("\n")
    };
    HyprlandLines {
        lua_label: HYPRLAND_LUA_LINES,
        lua: lines(&|id| format!("hl.bind(\"KEY\", hl.dsp.global(\"{PORTAL_APP_ID}:{id}\"))")),
        lua_copy: COPY_LUA_LINES,
        conf_label: HYPRLAND_CONF_LINES,
        conf: lines(&|id| format!("bind = , KEY, global, {PORTAL_APP_ID}:{id}")),
        conf_copy: COPY_CONF_LINES,
        copy: COPY_LINES,
    }
}

/// The portal's part of the section (`PortalStateSection`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortalSection {
    pub style: PanelStyle,
    pub title: &'static str,
    pub body: String,
    /// A spinner: the desktop is asked something.
    pub busy: bool,
    /// Bound while the session is recovered.
    pub reconnecting: Option<&'static str>,
    pub buttons: Vec<PanelButton>,
    /// The bound shortcuts (not on Hyprland).
    pub rows: Vec<PortalRow>,
    /// The texts under the rows: where to change the keys, and the notes.
    pub notes: Vec<String>,
    pub hyprland: Option<HyprlandLines>,
}

/// "Use direct input device access" (`DirectInputSwitch`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectInputSwitch {
    pub label: &'static str,
    pub description: String,
    pub on: bool,
    /// Push-to-talk has only the desktop's key: with direct input it would have none.
    pub push_to_talk_warning: Option<String>,
}

/// Windows: the hook's state and the elevated-window note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsLine {
    pub state: &'static str,
    pub note: &'static str,
}

/// The hint under a global-capable action's row on the portal back end
/// (`SystemShortcutRowHint`). Its `Debug` prints no trigger.
#[derive(Clone, PartialEq, Eq)]
pub struct RowHint {
    /// The key set here works while focused.
    pub focused: String,
    /// "System-wide: {trigger}" or "System-wide: not assigned", once bound (not on Hyprland).
    pub trigger: Option<String>,
    /// A hold whose trigger has no modifiers: holding one blocks it.
    pub extra_modifiers: Option<&'static str>,
    /// GNOME, a hold with a combination (on the Keybinds page only).
    pub gnome_hold: Option<&'static str>,
}

impl fmt::Debug for RowHint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RowHint")
            .field("trigger", &self.trigger.as_ref().map(|_| "…"))
            .finish_non_exhaustive()
    }
}

/// Where a [`RowHint`] is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HintPlace {
    /// Under the action's row of Settings → Keybinds.
    Row,
    /// Under the push-to-talk key of Voice & video.
    VoiceTab,
}

/// The "System-wide shortcuts" section (spec §8.5). Empty where nothing applies.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemShortcutsPanel {
    /// Windows: one line.
    pub windows: Option<WindowsLine>,
    /// Linux, the portal's state.
    pub portal: Option<PortalSection>,
    pub direct_input: Option<DirectInputSwitch>,
    /// Direct input is on and could not start.
    pub direct_input_error: Option<String>,
    /// The hints under the global-capable actions' rows, in [`ShortcutAction::ALL`] order.
    pub hints: Vec<(ShortcutAction, RowHint)>,
}

/// What the section reads.
struct View<'a> {
    app: &'a App,
    env: Env,
    backend: BackendKind,
    portal: &'a PortalMachine,
}

impl<'a> View<'a> {
    fn new(app: &'a App) -> Option<Self> {
        let state = &app.machine.shell.system_shortcuts;
        let env = effective_env(&state.env?, app.machine.settings.as_ref());
        Some(Self {
            app,
            env,
            backend: selection(state, &env),
            portal: &state.portal,
        })
    }

    fn hyprland(&self) -> bool {
        self.env.desktop == Desktop::Hyprland
    }

    fn trigger(&self, action: ShortcutAction) -> Option<&'a str> {
        self.portal
            .triggers()
            .and_then(|triggers| triggers.get(action))
    }

    /// `isPortalStatusBackend` with a portal state to show.
    fn shows_portal(&self) -> bool {
        matches!(self.backend, BackendKind::Portal | BackendKind::None)
            && !matches!(
                self.portal.state,
                PortalState::Unknown | PortalState::Probing
            )
    }

    /// `hasDirectInputError`.
    fn direct_input_error(&self) -> bool {
        self.backend == BackendKind::Evdev
            && matches!(
                self.app.machine.shell.backend,
                Some(BackendStatus::Failed {
                    kind: BackendKind::Evdev,
                    ..
                })
            )
    }

    fn direct_input_on(&self) -> bool {
        self.app
            .machine
            .settings
            .as_ref()
            .is_some_and(|settings| settings.shell.direct_input)
    }

    /// `shouldShowDirectInputSwitch`.
    fn shows_direct_input(&self) -> bool {
        self.env.os == Os::Linux
            && self.env.input_hook == InputHookMode::Auto
            && (self.env.keyboard_readable || self.direct_input_on())
    }

    /// The section is reconnecting (`portalRecovering && state !== 'bound'`).
    fn reconnecting(&self) -> bool {
        (self.portal.recovering && !matches!(self.portal.state, PortalState::Bound { .. }))
            || self.portal.state == PortalState::Reconnecting
    }

    /// `getChangeInstructions`.
    fn instructions(&self) -> String {
        match self.env.desktop {
            Desktop::Kde { .. } => product(KDE_INSTRUCTIONS),
            Desktop::Gnome => product(GNOME_INSTRUCTIONS),
            Desktop::Hyprland if self.portal.registered => HYPRLAND_INSTRUCTIONS.to_owned(),
            Desktop::Hyprland => HYPRLAND_NO_APP_ID.to_owned(),
            Desktop::Other => OTHER_DESKTOP_INSTRUCTIONS.to_owned(),
        }
    }

    /// `isGnomeHoldTriggerRisky`, with its warning.
    fn gnome_hold(&self, action: ShortcutAction, trigger: Option<&str>) -> Option<&'static str> {
        let risky = self.env.desktop == Desktop::Gnome
            && action.kind() == ShortcutKind::Hold
            && trigger.is_some_and(trigger_has_modifiers);
        risky.then(|| gnome_hold_warning(action))
    }

    /// `isPushToTalkDesktopOnly`.
    fn push_to_talk_desktop_only(&self) -> bool {
        self.app.machine.voice.settings.transmit_mode == TransmitMode::PushToTalk
            && self.trigger(ShortcutAction::PushToTalk).is_some()
            && !self
                .app
                .machine
                .shell
                .keybinds
                .effective(ShortcutAction::PushToTalk)
                .iter()
                .any(|combo| combo.global)
    }

    /// The KDE recommendation applies: KDE, and the switch is offered.
    fn kde_recommendation(&self) -> bool {
        matches!(self.env.desktop, Desktop::Kde { .. }) && self.shows_direct_input()
    }

    fn bound_section(&self, triggers: &PortalTriggers) -> PortalSection {
        let hyprland = self.hyprland();
        let actions: Vec<ShortcutAction> = ShortcutAction::ALL
            .into_iter()
            .filter(|action| action.global_capable())
            .collect();
        let rows = if hyprland {
            Vec::new()
        } else {
            actions
                .iter()
                .map(|action| {
                    let trigger = triggers.get(*action);
                    PortalRow {
                        action: *action,
                        label: action.label(),
                        trigger: trigger.map(str::to_owned),
                        gnome_hold: self.gnome_hold(*action, trigger),
                    }
                })
                .collect()
        };
        let mut notes = vec![self.instructions()];
        if !hyprland {
            notes.push(ONE_ACTION_PER_KEY.to_owned());
            notes.push(product(if self.shows_direct_input() {
                KEYS_RESERVED_DIRECT_INPUT
            } else {
                KEYS_RESERVED
            }));
            if self.kde_recommendation() {
                notes.push(KDE_PUSH_TO_TALK_RECOMMENDATION.to_owned());
            }
        }
        PortalSection {
            style: PanelStyle::Section,
            title: TITLE,
            body: product(if hyprland {
                HYPRLAND_BOUND_DESCRIPTION
            } else {
                BOUND_DESCRIPTION
            }),
            busy: false,
            reconnecting: self.portal.recovering.then_some(RECONNECTING),
            buttons: if self.portal.can_configure() {
                vec![PanelButton::ChangeInSystemSettings]
            } else {
                Vec::new()
            },
            rows,
            notes,
            hyprland: (hyprland && self.portal.registered).then(|| hyprland_lines(&actions)),
        }
    }

    fn portal_section(&self) -> Option<PortalSection> {
        let alert = |body: String, buttons: Vec<PanelButton>| PortalSection {
            style: PanelStyle::Alert,
            title: TITLE,
            body,
            busy: false,
            reconnecting: None,
            buttons,
            rows: Vec::new(),
            notes: Vec::new(),
            hyprland: None,
        };
        let busy = |body: &str| PortalSection {
            style: PanelStyle::Section,
            busy: true,
            ..alert(body.to_owned(), Vec::new())
        };
        if self.reconnecting() {
            return Some(busy(RECONNECTING));
        }
        Some(match &self.portal.state {
            PortalState::Unknown | PortalState::Probing | PortalState::Reconnecting => return None,
            PortalState::NotSetUp => alert(
                product(if self.hyprland() {
                    HYPRLAND_NOT_SET_UP
                } else {
                    NOT_SET_UP
                }),
                vec![PanelButton::SetUp],
            ),
            PortalState::Binding => busy(WAITING_FOR_DESKTOP),
            PortalState::Bound { triggers } => self.bound_section(triggers),
            PortalState::Declined => alert(DECLINED.to_owned(), vec![PanelButton::TryAgain]),
            PortalState::Unsupported => alert(
                product(UNSUPPORTED),
                if self.portal.can_recheck(self.env.plasma5()) {
                    vec![PanelButton::CheckAgain]
                } else {
                    Vec::new()
                },
            ),
            PortalState::Error(_) => alert(ERROR.to_owned(), vec![PanelButton::TryAgain]),
        })
    }

    /// `getDirectInputDescription`.
    fn direct_input_description(&self) -> String {
        let text = if self.env.keyboard_readable {
            if self.backend == BackendKind::Evdev && self.env.desktop_runs_shortcuts() {
                DIRECT_INPUT_ENABLED_DESKTOP_DESCRIPTION
            } else {
                DIRECT_INPUT_DESCRIPTION
            }
        } else if self.backend == BackendKind::XRecord {
            DIRECT_INPUT_UNAVAILABLE_X11_DESCRIPTION
        } else if self.backend == BackendKind::Portal
            && matches!(self.portal.state, PortalState::Bound { .. })
        {
            DIRECT_INPUT_UNAVAILABLE_DESCRIPTION
        } else {
            DIRECT_INPUT_UNAVAILABLE_FOCUSED_DESCRIPTION
        };
        product(text)
    }

    fn direct_input_switch(&self) -> Option<DirectInputSwitch> {
        if !self.shows_direct_input() {
            return None;
        }
        let on = self.direct_input_on();
        Some(DirectInputSwitch {
            label: DIRECT_INPUT_LABEL,
            description: self.direct_input_description(),
            on,
            push_to_talk_warning: (!on && self.push_to_talk_desktop_only())
                .then(|| product(DIRECT_INPUT_PUSH_TO_TALK_WARNING)),
        })
    }

    /// `SystemShortcutRowHint`.
    fn row_hint(&self, action: ShortcutAction, place: HintPlace) -> Option<RowHint> {
        if self.backend != BackendKind::Portal || !action.global_capable() {
            return None;
        }
        let show_trigger =
            matches!(self.portal.state, PortalState::Bound { .. }) && !self.hyprland();
        let trigger = self.trigger(action);
        let focused = match place {
            HintPlace::Row => product(WORKS_WHILE_FOCUSED),
            HintPlace::VoiceTab => product(IN_APP_KEY)
                .replace("{settingsTabName}", SettingsTab::Keybinds.label())
                .replace("{sectionName}", TITLE),
        };
        Some(RowHint {
            focused,
            trigger: show_trigger.then(|| {
                trigger.map_or_else(
                    || SYSTEM_WIDE_NOT_ASSIGNED.to_owned(),
                    |trigger| SYSTEM_WIDE_TRIGGER.replace("{trigger}", trigger),
                )
            }),
            extra_modifiers: (show_trigger
                && action.kind() == ShortcutKind::Hold
                && trigger.is_some_and(|trigger| !trigger_has_modifiers(trigger)))
            .then_some(EXTRA_MODIFIERS),
            gnome_hold: if show_trigger && place == HintPlace::Row {
                self.gnome_hold(action, trigger)
            } else {
                None
            },
        })
    }

    fn windows_line(&self) -> WindowsLine {
        let state = match self.app.machine.shell.backend {
            Some(BackendStatus::Failed { .. }) => ERROR,
            _ if self.app.machine.shell.system_shortcuts.running == BackendKind::HookWindows => {
                WINDOWS_ON
            }
            _ => WINDOWS_NONE,
        };
        WindowsLine {
            state,
            note: WINDOWS_ELEVATED_NOTE,
        }
    }
}

/// `triggerHasModifiers`: a desktop's trigger name with a `+` in it.
fn trigger_has_modifiers(trigger: &str) -> bool {
    trigger.chars().count() > 1 && trigger.contains('+')
}

/// `getGnomeHoldWarning`.
const fn gnome_hold_warning(action: ShortcutAction) -> &'static str {
    match action {
        ShortcutAction::PushToTalk => GNOME_HOLD_WARNING_PUSH_TO_TALK,
        ShortcutAction::PushToMute => GNOME_HOLD_WARNING_PUSH_TO_MUTE,
        _ => GNOME_HOLD_WARNING_GENERIC,
    }
}

/// The "System-wide shortcuts" section (`SystemShortcutsSection`): on Windows one line with
/// the hook's state and the elevated-window note; on Linux the portal's state, the direct
/// input switch and its error, and the rows' hints.
#[must_use]
pub fn panel(app: &App) -> SystemShortcutsPanel {
    let Some(view) = View::new(app) else {
        return SystemShortcutsPanel::default();
    };
    if view.env.os == Os::Windows {
        return SystemShortcutsPanel {
            windows: Some(view.windows_line()),
            ..SystemShortcutsPanel::default()
        };
    }
    SystemShortcutsPanel {
        windows: None,
        portal: if view.shows_portal() {
            view.portal_section()
        } else {
            None
        },
        direct_input: view.direct_input_switch(),
        direct_input_error: view
            .direct_input_error()
            .then(|| product(DIRECT_INPUT_ERROR)),
        hints: ShortcutAction::ALL
            .into_iter()
            .filter_map(|action| Some((action, view.row_hint(action, HintPlace::Row)?)))
            .collect(),
    }
}

/// The hint under an action's row, or under the push-to-talk key of Voice & video
/// (`SystemShortcutRowHint`); `None` off the portal back end.
#[must_use]
pub fn row_hint(app: &App, action: ShortcutAction, place: HintPlace) -> Option<RowHint> {
    View::new(app)?.row_hint(action, place)
}

/// The notice under the push-to-talk controls of Voice & video
/// (`SystemShortcutsPushToTalkAlert`; Linux), with the KDE recommendation where the desktop
/// runs push-to-talk.
#[must_use]
pub fn ptt_notice(app: &App) -> Option<String> {
    let view = View::new(app)?;
    if view.env.os != Os::Linux {
        return None;
    }
    if view.direct_input_error() {
        return Some(product(DIRECT_INPUT_ERROR));
    }
    if !view.shows_portal() {
        return None;
    }
    if view.reconnecting() {
        return Some(RECONNECTING.to_owned());
    }
    let text = match &view.portal.state {
        PortalState::Unknown | PortalState::Probing | PortalState::Reconnecting => return None,
        PortalState::NotSetUp => product(PTT_NOT_SET_UP),
        PortalState::Binding => WAITING_FOR_DESKTOP.to_owned(),
        PortalState::Declined => product(PTT_DECLINED),
        PortalState::Error(_) => ERROR.to_owned(),
        PortalState::Unsupported => product(PTT_UNSUPPORTED),
        PortalState::Bound { triggers } => {
            if view.hyprland() {
                return Some(product(if view.portal.registered {
                    PTT_HYPRLAND
                } else {
                    PTT_HYPRLAND_NO_APP_ID
                }));
            }
            match triggers.get(ShortcutAction::PushToTalk) {
                Some(trigger) => {
                    if let Some(warning) =
                        view.gnome_hold(ShortcutAction::PushToTalk, Some(trigger))
                    {
                        warning.to_owned()
                    } else if view.kde_recommendation() {
                        KDE_PUSH_TO_TALK_RECOMMENDATION.to_owned()
                    } else {
                        return None;
                    }
                }
                None => match view.env.desktop {
                    Desktop::Kde { .. } => product(PTT_UNASSIGNED_KDE),
                    Desktop::Gnome => product(PTT_UNASSIGNED_GNOME),
                    Desktop::Hyprland | Desktop::Other => PTT_UNASSIGNED_OTHER.to_owned(),
                },
            }
        }
    };
    Some(text)
}

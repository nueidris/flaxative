//! The desktop shell (sub-project 6, Desktop shell spec §5.1): tray, window lifecycle,
//! single instance and links, autostart, badge, global shortcuts.
//!
//! Everything is decided here, in pure reducers and selectors; `flaxative-platform` talks to
//! the OS and `apps/flaxative` executes [`ShellCommand`]s. One state value, [`App::shell`]
//! ([`ShellState`]), and one settings value,
//! [`LocalSettings::shell`](crate::LocalSettings::shell) ([`ShellSettings`]).
//!
//! The ports ([`ports`]) exist in their final shapes; the reducer below ignores what the
//! later tasks of the plan give a behaviour. [`ShellAction::SetSetting`] is taken into the
//! settings by `persist`, which writes them.
//!
//! [`App::shell`]: crate::App::shell

pub mod autostart;
pub mod badge;
pub mod companion;
pub mod instance;
pub mod keybinds;
pub mod links;
pub mod notif_prefs;
pub mod ports;
pub mod settings;
pub mod system_shortcuts;
pub mod title_bar;
pub mod tray;
pub mod window;

pub use keybinds::{Keybinds, Matcher, ShortcutKind};

/// What a `Debug` prints in place of a key code, key name or typed text (spec §12, #919).
pub const REDACTED_KEY: &str = "…";
pub use notif_prefs::{
    MentionPreference, NotificationPrefs, NotificationPrefsAction, NotificationSound,
    SoundPackOverride,
};
pub use ports::{
    ActivationToken, AutostartState, AutostartUnavailable, BackendFailure, BackendKind,
    BackendStatus, BadgeState, InstanceMessage, KeyCombo, KeybindAction, Modifiers,
    PortalBindOutcome, PortalLoss, PortalOpenFailure, PortalShortcut, PortalUpdate, Rect,
    SessionEvent, ShellAction, ShellCommand, ShellEvent, ShellTask, ShortcutAction, ShortcutEvent,
    ShortcutInput, ShortcutsCommand, StorageProblem, SystemShortcutsAction, TrayAccount,
    TrayAction, TrayAppearance, TrayAvailability, TrayItem, TrayModel, WindowRequest,
};
pub use settings::{
    InputHookMode, PortalConsent, ShellSettingChange, ShellSettingKey, ShellSettings,
};
pub use system_shortcuts::{
    Desktop, Env, Os, PortalState, PortalSupport, SessionType, SystemShortcutsState,
};
pub use window::{Launch, WindowPlacement, WindowState};

use crate::effect::Effects;
use crate::event::{CoreEvent, UserAction};

/// The desktop shell's state, [`App::shell`](crate::App::shell). The later tasks of the plan
/// fill it from [`ShellEvent`]s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellState {
    /// Whether the tray icon can be shown; `None` until the platform said (Task 8).
    pub tray: Option<TrayAvailability>,
    /// What the system's autostart entry says; `None` until the platform said (Task 16).
    pub autostart: Option<AutostartState>,
    /// The displays' work areas; empty when unknown (Task 9).
    pub displays: Vec<Rect>,
    /// The badge last sent to the platform (Task 13).
    pub badge: BadgeState,
    /// Whether the system lets notification sounds play; true until told (Task 13).
    pub sound_allowed: bool,
    /// The shortcut back end's last report; `None` while none was asked for (Task 12).
    pub backend: Option<BackendStatus>,
    /// The duplicate rule and the link kept while logged out (Task 10).
    pub links: instance::LinkState,
    /// The mention preference writes on their way (Task 14).
    pub notif_prefs: notif_prefs::NotifPrefsState,
    /// The autostart change last asked of the platform, so a report that it did not take is
    /// not answered by asking again (Task 16); cleared when the user flips the switch.
    pub autostart_asked: Option<bool>,
    /// The bindings of the shortcuts (Task 11).
    pub keybinds: Keybinds,
    /// The global shortcut matcher, over the armed actions' global combos (Task 11).
    pub matcher: Matcher,
    /// The action Settings → Keybinds is recording a combo for (Task 11).
    pub recording: Option<ShortcutAction>,
    /// The port the status API could not listen on because another program holds it
    /// (Task 15); `None` while it listens, is off, or nothing was said.
    pub status_api_port_in_use: Option<u16>,
    /// Whether an attention request is waiting for the next focus (Task 13).
    pub attention: badge::Attention,
    /// What the window reported, and the timers of its rules (Task 9).
    pub window: WindowState,
    /// The environment, the back end asked for and the portal's state machine (Task 12).
    pub system_shortcuts: SystemShortcutsState,
    /// The tray model last sent to the runtime; `None` while no icon is shown (Task 8).
    pub tray_model: Option<TrayModel>,
    /// Local storage runs read-only this session, and why (review of #1278, F4); shown as a
    /// banner ([`crate::selectors::storage_notice`]).
    pub storage_problem: Option<ports::StorageProblem>,
    /// Whether the window wears the user's CSS theme, as it last said.
    pub custom_theme: bool,
}

impl Default for ShellState {
    fn default() -> Self {
        Self {
            tray: None,
            autostart: None,
            displays: Vec::new(),
            badge: BadgeState::None,
            sound_allowed: true,
            backend: None,
            links: instance::LinkState::default(),
            notif_prefs: notif_prefs::NotifPrefsState::default(),
            autostart_asked: None,
            keybinds: Keybinds::default(),
            matcher: Matcher::default(),
            recording: None,
            status_api_port_in_use: None,
            attention: badge::Attention::default(),
            window: WindowState::default(),
            system_shortcuts: SystemShortcutsState::default(),
            tray_model: None,
            storage_problem: None,
            custom_theme: false,
        }
    }
}

/// Reduces an event into the shell's state. A stub: every group is given its behaviour by a
/// later task of the plan (Tasks 8–16), which adds its arm here. `toast` gets what a failed
/// write says.
pub(crate) fn reduce(
    shell: &mut ShellState,
    event: &CoreEvent,
    toast: &mut Option<String>,
    effects: &mut Effects<'_>,
) {
    // The mention preference writes (Task 14).
    notif_prefs::reduce(&mut shell.notif_prefs, event, toast, effects);
    match event {
        CoreEvent::Shell(shell_event) => match shell_event {
            // The tray's availability and rows: `tray::reduce`, which `App::apply` calls
            // with the updater's state and takes the actions the rows stand for from; what a
            // tray going away does to the window: `window::reduce`.
            ShellEvent::TrayAvailability(_)
            | ShellEvent::Instance(_)
            | ShellEvent::Autostart(_)
            | ShellEvent::Displays(_)
            | ShellEvent::Shortcut(_)
            | ShellEvent::ShortcutInput(_)
            | ShellEvent::Backend(_)
            | ShellEvent::SoundAllowed(_)
            | ShellEvent::Session(_)
            | ShellEvent::Environment(_)
            | ShellEvent::Portal(_) => {}
            ShellEvent::StatusApiPortInUse(port) => shell.status_api_port_in_use = *port,
            ShellEvent::StorageProblem(problem) => shell.storage_problem = *problem,
        },
        CoreEvent::User(UserAction::Shell(action)) => match action {
            // Taken into the settings by `persist::reduce`.
            ShellAction::SetSetting(_)
            | ShellAction::Tray(_)
            | ShellAction::Window(_)
            | ShellAction::Link(_)
            | ShellAction::Task(_)
            | ShellAction::Keybind(_)
            | ShellAction::SystemShortcuts(_) => {}
            // The sounds are taken by `persist::reduce`, the timeout by the presence, the
            // mention preference by `notif_prefs::reduce` above, the preview by
            // `notif_prefs::follow`.
            ShellAction::NotificationPrefs(_) => {}
            ShellAction::CustomTheme(worn) => shell.custom_theme = *worn,
        },
        _ => {}
    }
}

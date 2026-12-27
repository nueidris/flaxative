//! Autostart and the Desktop settings model (Desktop shell plan, Task 16; spec §6, §7.3).
//!
//! The setting ("Launch Flaxative at login", [`ShellSettings::autostart`]) is what the user
//! wants; [`ShellState::autostart`] is what the system's entry says, as the platform reports
//! it ([`ShellEvent::Autostart`], at start and after every change). [`reconcile`] is the
//! command that brings the second to the first; [`reduce`] asks for it when either changes,
//! once per answer, so an entry the platform cannot write is not asked for again and again.
//!
//! [`desktop_model`] is Settings → Desktop's "Desktop window" section, as the original's
//! `DesktopSettingsTab.tsx` lays it out, with a note on every row that cannot do what it says
//! here (no tray host, autostart turned off by the system or not offered for this build).
//!
//! [`ShellSettings::autostart`]: super::ShellSettings::autostart
//! [`ShellState::autostart`]: super::ShellState::autostart

use super::{
    AutostartState, AutostartUnavailable, ShellAction, ShellCommand, ShellEvent,
    ShellSettingChange, ShellSettingKey, ShellSettings, ShellState, TrayAvailability,
};
use crate::App;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::machine::settings::MachineSettings;
use crate::persist::PersistResult;

/// The note of the tray's rows when no tray host shows the icon (spec §6; a new string).
pub const TRAY_UNAVAILABLE_NOTE: &str =
    "Your desktop has no system tray. On GNOME, install the AppIndicator extension.";

/// The note of "Launch Flaxative at login" when Windows' "Startup apps" turned it off (spec
/// §7.3; a new string).
pub const DISABLED_BY_SYSTEM_NOTE: &str = "Turned off in Windows settings.";

/// The same note on Linux, where the desktop's autostart settings turned the entry off
/// (`Hidden=true` or `X-GNOME-Autostart-enabled=false`; #926, a new string).
pub const DISABLED_BY_DESKTOP_NOTE: &str = "Turned off in your desktop's autostart settings.";

impl DesktopOs {
    /// The note of "Launch Flaxative at login" when the system turned autostart off.
    #[must_use]
    pub const fn disabled_by_system_note(self) -> &'static str {
        match self {
            Self::Linux => DISABLED_BY_DESKTOP_NOTE,
            Self::Windows => DISABLED_BY_SYSTEM_NOTE,
        }
    }
}

impl AutostartUnavailable {
    /// Why "Launch Flaxative at login" is not offered, as the row's note (spec §7.3; new
    /// strings).
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::DevelopmentBuild => "Not available in a development build.",
            Self::NotInstalled => "Only available for an installed build.",
        }
    }
}

/// The command that brings the system's entry (`actual`) to the setting (`desired`); `None`
/// when they agree or the entry is not ours to change.
///
/// Wanted on: written when missing (`Off`), rewritten when its command moved (`Stale`, the
/// AppImage was moved). Wanted off: removed when present (`On`, and a `Stale` one, which the
/// switch wrote, and a `DisabledBySystem` one: turned off in the system's settings, our
/// value is still there, and re-enabling it there would launch the client with the switch
/// off). Wanted on and `DisabledBySystem` is the user's choice in the system's settings, left
/// alone and shown; `Unavailable` cannot be written at all.
#[must_use]
pub const fn reconcile(desired: bool, actual: AutostartState) -> Option<ShellCommand> {
    match (desired, actual) {
        (true, AutostartState::Off | AutostartState::Stale) => {
            Some(ShellCommand::SetAutostart(true))
        }
        (false, AutostartState::On | AutostartState::Stale | AutostartState::DisabledBySystem) => {
            Some(ShellCommand::SetAutostart(false))
        }
        (true, AutostartState::On | AutostartState::DisabledBySystem)
        | (false, AutostartState::Off)
        | (_, AutostartState::Unavailable(_)) => None,
    }
}

/// Takes the platform's report and the switch's changes, and asks for the [`reconcile`]
/// command. Runs after `persist`, so the settings hold this event's change.
///
/// A command is asked for once: a report that the entry is still not as wanted (the platform
/// could not write it) does not ask again until the user flips the switch.
pub(crate) fn reduce(
    shell: &mut ShellState,
    settings: Option<&MachineSettings>,
    event: &CoreEvent,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::Shell(ShellEvent::Autostart(state)) => shell.autostart = Some(*state),
        CoreEvent::User(UserAction::Shell(ShellAction::SetSetting(
            ShellSettingChange::Autostart(_),
        ))) => shell.autostart_asked = None,
        CoreEvent::Persisted(PersistResult::Loaded { .. }) => {}
        _ => return,
    }
    let (Some(settings), Some(actual)) = (settings, shell.autostart) else {
        return;
    };
    let Some(ShellCommand::SetAutostart(on)) = reconcile(settings.shell.autostart, actual) else {
        return;
    };
    if shell.autostart_asked != Some(on) {
        shell.autostart_asked = Some(on);
        effects.push(Effect::Shell(ShellCommand::SetAutostart(on)));
    }
}

/// The OS whose rows Settings → Desktop shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DesktopOs {
    Linux,
    /// Adds "Use dark taskbar badge".
    Windows,
}

impl DesktopOs {
    /// The OS the client was built for.
    #[must_use]
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// Settings → Desktop, the shell's part (`DesktopSettingsTab.tsx`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopSettingsModel {
    pub sections: Vec<DesktopSection>,
}

/// A section of the page, its rows in the original's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopSection {
    pub title: &'static str,
    pub rows: Vec<DesktopRow>,
}

/// A switch of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopRow {
    /// The setting the switch changes.
    pub key: ShellSettingKey,
    pub label: &'static str,
    /// The original's description under the label.
    pub description: Option<&'static str>,
    /// The switch's position.
    pub value: bool,
    /// Whether the switch can be flipped.
    pub enabled: bool,
    /// Why the row cannot do what it says here, under the description.
    pub note: Option<&'static str>,
}

impl DesktopRow {
    /// The action flipping the switch to `on` emits; `None` for a row whose setting is not a
    /// switch (no row of this page is one).
    #[must_use]
    pub fn toggle(&self, on: bool) -> Option<ShellAction> {
        ShellSettingChange::switch(self.key, on).map(ShellAction::SetSetting)
    }
}

/// Settings → Desktop for the OS the client runs on.
#[must_use]
pub fn desktop_model(app: &App) -> DesktopSettingsModel {
    desktop_model_for(app, DesktopOs::current())
}

/// Settings → Desktop as it shows on `os`: the "Desktop window" section of
/// `DesktopSettingsTab.tsx:170-261`, its rows in the original's order. Without loaded
/// settings, the defaults.
#[must_use]
pub fn desktop_model_for(app: &App, os: DesktopOs) -> DesktopSettingsModel {
    let settings = app
        .machine
        .settings
        .as_ref()
        .map_or_else(ShellSettings::default, |local| *local.shell);
    let shell = &app.machine.shell;

    let tray_missing = matches!(
        shell.tray,
        Some(TrayAvailability::NoHost | TrayAvailability::NoWatcher)
    );
    // A row that needs the tray: off with the icon (the original's rule), and off with a
    // note while no host shows it.
    let tray_row = |key, label, description, value| DesktopRow {
        key,
        label,
        description,
        value,
        enabled: settings.show_tray_icon && !tray_missing,
        note: (settings.show_tray_icon && tray_missing).then_some(TRAY_UNAVAILABLE_NOTE),
    };

    let unavailable = match shell.autostart {
        Some(AutostartState::Unavailable(reason)) => Some(reason),
        _ => None,
    };
    let autostart_on = settings.autostart && unavailable.is_none();
    let launch = DesktopRow {
        key: ShellSettingKey::Autostart,
        label: crate::product_text!("Launch ", " at login"),
        description: None,
        value: autostart_on,
        enabled: unavailable.is_none(),
        note: match (unavailable, shell.autostart) {
            (Some(reason), _) => Some(reason.text()),
            (None, Some(AutostartState::DisabledBySystem)) => Some(os.disabled_by_system_note()),
            _ => None,
        },
    };
    let mut start_minimized = tray_row(
        ShellSettingKey::StartMinimized,
        "Start minimized",
        Some("When launched at login, start in the system tray instead of opening the window"),
        settings.start_minimized,
    );
    start_minimized.enabled &= autostart_on;

    let mut rows = vec![
        launch,
        start_minimized,
        DesktopRow {
            key: ShellSettingKey::RememberWindowState,
            label: "Remember window size and position",
            description: None,
            value: settings.remember_window_state,
            enabled: true,
            note: None,
        },
        DesktopRow {
            key: ShellSettingKey::ShowTrayIcon,
            label: "Show system tray icon",
            description: None,
            value: settings.show_tray_icon,
            enabled: true,
            note: tray_missing.then_some(TRAY_UNAVAILABLE_NOTE),
        },
        tray_row(
            ShellSettingKey::ColoredTrayIcon,
            "Use colored tray icon",
            Some(
                crate::product_text!("Show the full-color ", " icon instead of a monochrome one that matches your taskbar."),
            ),
            settings.colored_tray_icon,
        ),
    ];
    if os == DesktopOs::Windows {
        rows.push(DesktopRow {
            key: ShellSettingKey::DarkTaskbarBadge,
            label: "Use dark taskbar badge",
            description: Some(
                crate::product_text!("Draw the unread badge on the ", " taskbar button in dark gray instead of red."),
            ),
            value: settings.dark_taskbar_badge,
            enabled: true,
            note: None,
        });
    }
    rows.push(tray_row(
        ShellSettingKey::MinimizeToTray,
        "Minimize to tray",
        None,
        settings.minimize_to_tray,
    ));
    rows.push(tray_row(
        ShellSettingKey::CloseToTray,
        "Close to tray",
        None,
        settings.close_to_tray,
    ));

    DesktopSettingsModel {
        sections: vec![DesktopSection {
            title: "Desktop window",
            rows,
        }],
    }
}

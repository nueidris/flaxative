//! Autostart and the Desktop settings model (Desktop shell plan, Task 16; spec §6, §7.3):
//! what the store asks of the system's autostart entry, and the rows of Settings → Desktop
//! as the original's `DesktopSettingsTab.tsx` shows them.

use flaxative_core::persist::PersistResult;
use flaxative_core::shell::autostart::{
    self, DISABLED_BY_DESKTOP_NOTE, DISABLED_BY_SYSTEM_NOTE, DesktopOs, DesktopRow,
    DesktopSettingsModel, TRAY_UNAVAILABLE_NOTE,
};
use flaxative_core::shell::{
    AutostartState, AutostartUnavailable, ShellAction, ShellCommand, ShellEvent,
    ShellSettingChange, ShellSettingKey, TrayAvailability,
};
use flaxative_core::{App, CoreConfig, CoreEvent, Effect, LocalSettings, UserAction};
use url::Url;
use uuid::Uuid;

const UNAVAILABLE: [AutostartUnavailable; 2] = [
    AutostartUnavailable::DevelopmentBuild,
    AutostartUnavailable::NotInstalled,
];

/// A store with its settings loaded, logged out.
fn loaded() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    app
}

fn set(app: &mut App, change: ShellSettingChange) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Shell(ShellAction::SetSetting(
        change,
    ))))
}

fn report(app: &mut App, state: AutostartState) -> Vec<Effect> {
    app.apply(CoreEvent::Shell(ShellEvent::Autostart(state)))
}

fn autostart_commands(effects: &[Effect]) -> Vec<bool> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Shell(ShellCommand::SetAutostart(on)) => Some(*on),
            _ => None,
        })
        .collect()
}

fn row(model: &DesktopSettingsModel, key: ShellSettingKey) -> &DesktopRow {
    model
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .find(|row| row.key == key)
        .unwrap_or_else(|| panic!("no row for {key:?}"))
}

fn has_row(model: &DesktopSettingsModel, key: ShellSettingKey) -> bool {
    model
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .any(|row| row.key == key)
}

fn labels(model: &DesktopSettingsModel) -> Vec<&'static str> {
    model
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .map(|row| row.label)
        .collect()
}

#[test]
fn reconcile_cases() {
    use AutostartState::{DisabledBySystem, Off, On, Stale, Unavailable};
    let on = Some(ShellCommand::SetAutostart(true));
    let off = Some(ShellCommand::SetAutostart(false));
    let cases = [
        // Wanted on: written when missing, repaired when its command moved.
        (true, Off, on.clone()),
        (true, Stale, on),
        (true, On, None),
        (true, DisabledBySystem, None),
        (
            true,
            Unavailable(AutostartUnavailable::DevelopmentBuild),
            None,
        ),
        (true, Unavailable(AutostartUnavailable::NotInstalled), None),
        // Wanted off: our entry is removed, a stale one too.
        (false, On, off.clone()),
        (false, Stale, off.clone()),
        (false, Off, None),
        // Turned off in the system's settings, but our Run value is still there: the switch
        // that wrote it removes it (`Autostart.ts:529-552` always deletes it).
        (false, DisabledBySystem, off.clone()),
        (
            false,
            Unavailable(AutostartUnavailable::DevelopmentBuild),
            None,
        ),
        (false, Unavailable(AutostartUnavailable::NotInstalled), None),
    ];
    for (desired, actual, expected) in cases {
        assert_eq!(
            autostart::reconcile(desired, actual),
            expected,
            "desired {desired}, actual {actual:?}"
        );
    }
}

#[test]
fn store_reconciles_when_the_state_arrives_and_on_a_change() {
    let mut app = loaded();
    assert_eq!(app.machine.shell.autostart, None);
    // Off by default (spec §18 Q5): an entry left by an earlier run is removed.
    let effects = report(&mut app, AutostartState::On);
    assert_eq!(app.machine.shell.autostart, Some(AutostartState::On));
    assert_eq!(autostart_commands(&effects), [false]);
    let effects = report(&mut app, AutostartState::Off);
    assert!(autostart_commands(&effects).is_empty());

    // The switch turns it on, and off again.
    let effects = set(&mut app, ShellSettingChange::Autostart(true));
    assert_eq!(autostart_commands(&effects), [true]);
    let effects = report(&mut app, AutostartState::On);
    assert!(autostart_commands(&effects).is_empty());
    let effects = set(&mut app, ShellSettingChange::Autostart(false));
    assert_eq!(autostart_commands(&effects), [false]);
}

#[test]
fn nothing_is_asked_before_the_state_is_known() {
    let mut app = loaded();
    let effects = set(&mut app, ShellSettingChange::Autostart(true));
    assert!(autostart_commands(&effects).is_empty());
    // The state arrives at start: the setting is applied then.
    let effects = report(&mut app, AutostartState::Off);
    assert_eq!(autostart_commands(&effects), [true]);
}

#[test]
fn state_before_settings_reconciled_on_load() {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    assert!(autostart_commands(&report(&mut app, AutostartState::Stale)).is_empty());
    let mut settings = LocalSettings::new(Uuid::nil(), "token".to_owned());
    settings.shell.autostart = true;
    let effects = app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    // Repaired at start when the setting is on (spec §7.3).
    assert_eq!(autostart_commands(&effects), [true]);
}

#[test]
fn a_failed_change_is_not_retried_in_a_loop() {
    let mut app = loaded();
    report(&mut app, AutostartState::Off);
    assert_eq!(
        autostart_commands(&set(&mut app, ShellSettingChange::Autostart(true))),
        [true]
    );
    // The runtime reports the state after the change: still off (it could not write).
    assert!(autostart_commands(&report(&mut app, AutostartState::Off)).is_empty());
    assert!(autostart_commands(&report(&mut app, AutostartState::Off)).is_empty());
    // The user tries again: asked again.
    set(&mut app, ShellSettingChange::Autostart(false));
    assert_eq!(
        autostart_commands(&set(&mut app, ShellSettingChange::Autostart(true))),
        [true]
    );
}

#[test]
fn disabled_by_system_not_overwritten() {
    let mut app = loaded();
    set(&mut app, ShellSettingChange::Autostart(true));
    // Turned off in Windows "Startup apps": `StartupApproved` is never written.
    let effects = report(&mut app, AutostartState::DisabledBySystem);
    assert!(autostart_commands(&effects).is_empty());
    // Wanted on again while still turned off there: left alone.
    let effects = set(&mut app, ShellSettingChange::Autostart(true));
    assert!(autostart_commands(&effects).is_empty());

    // Shown: the switch stays usable and says why it does not start.
    let model = autostart::desktop_model_for(&app, DesktopOs::Windows);
    let launch = row(&model, ShellSettingKey::Autostart);
    assert!(launch.enabled);
    assert!(launch.value);
    assert_eq!(launch.note, Some(DISABLED_BY_SYSTEM_NOTE));
    assert_eq!(DISABLED_BY_SYSTEM_NOTE, "Turned off in Windows settings.");

    // On Linux the desktop's autostart settings turned the entry off (`Hidden=true`,
    // `X-GNOME-Autostart-enabled=false`; #926): the note names them, not Windows.
    let model = autostart::desktop_model_for(&app, DesktopOs::Linux);
    let launch = row(&model, ShellSettingKey::Autostart);
    assert!(launch.enabled && launch.value);
    assert_eq!(launch.note, Some(DISABLED_BY_DESKTOP_NOTE));
    assert_eq!(
        DISABLED_BY_DESKTOP_NOTE,
        "Turned off in your desktop's autostart settings."
    );
}

#[test]
fn switch_off_removes_entry_disabled_by_system() {
    // Review Focus 8: the switch that wrote the Run value removes it, even while Windows
    // "Startup apps" has it turned off; else re-enabling it there would launch Flaxative
    // with the switch off.
    let mut app = loaded();
    set(&mut app, ShellSettingChange::Autostart(true));
    report(&mut app, AutostartState::DisabledBySystem);
    let effects = set(&mut app, ShellSettingChange::Autostart(false));
    assert_eq!(autostart_commands(&effects), [false]);
    // The platform could not delete it: not asked again until the switch flips.
    assert!(autostart_commands(&report(&mut app, AutostartState::DisabledBySystem)).is_empty());
    // Deleted: nothing more to do.
    assert!(autostart_commands(&report(&mut app, AutostartState::Off)).is_empty());

    // Found at start with the switch off: removed too.
    let mut app = loaded();
    set(&mut app, ShellSettingChange::Autostart(false));
    let effects = report(&mut app, AutostartState::DisabledBySystem);
    assert_eq!(autostart_commands(&effects), [false]);
}

#[test]
fn start_minimized_needs_autostart_and_tray() {
    // `DesktopSettingsTab.tsx:176-199`: disabled unless autostart and the tray icon are on.
    for autostart_on in [false, true] {
        for tray_icon in [false, true] {
            for availability in [
                None,
                Some(TrayAvailability::Available),
                Some(TrayAvailability::NoHost),
                Some(TrayAvailability::NoWatcher),
            ] {
                let mut app = loaded();
                set(&mut app, ShellSettingChange::Autostart(autostart_on));
                set(&mut app, ShellSettingChange::ShowTrayIcon(tray_icon));
                report(&mut app, AutostartState::On);
                std::sync::Arc::make_mut(&mut app.machine).shell.tray = availability;
                let model = autostart::desktop_model_for(&app, DesktopOs::Linux);
                let start = row(&model, ShellSettingKey::StartMinimized);
                let tray_missing = matches!(
                    availability,
                    Some(TrayAvailability::NoHost | TrayAvailability::NoWatcher)
                );
                assert_eq!(
                    start.enabled,
                    autostart_on && tray_icon && !tray_missing,
                    "autostart {autostart_on}, tray icon {tray_icon}, {availability:?}"
                );
                assert_eq!(
                    start.description,
                    Some(
                        "When launched at login, start in the system tray instead of opening the window"
                    )
                );
                if tray_missing && tray_icon {
                    assert_eq!(start.note, Some(TRAY_UNAVAILABLE_NOTE));
                }
            }
        }
    }

    // An autostart that is not offered cannot start minimised either.
    let mut app = loaded();
    set(&mut app, ShellSettingChange::Autostart(true));
    report(
        &mut app,
        AutostartState::Unavailable(AutostartUnavailable::DevelopmentBuild),
    );
    let model = autostart::desktop_model_for(&app, DesktopOs::Linux);
    assert!(!row(&model, ShellSettingKey::StartMinimized).enabled);
}

#[test]
fn rows_per_os_and_availability() {
    let app = loaded();
    let linux = autostart::desktop_model_for(&app, DesktopOs::Linux);
    assert_eq!(linux.sections.len(), 1);
    assert_eq!(linux.sections[0].title, "Desktop window");
    // The original's order (`DesktopSettingsTab.tsx:175-258`).
    assert_eq!(
        labels(&linux),
        [
            "Launch Aurora at login",
            "Start minimized",
            "Remember window size and position",
            "Show system tray icon",
            "Use colored tray icon",
            "Minimize to tray",
            "Close to tray",
        ]
    );
    assert!(!has_row(&linux, ShellSettingKey::DarkTaskbarBadge));

    let windows = autostart::desktop_model_for(&app, DesktopOs::Windows);
    assert_eq!(
        labels(&windows),
        [
            "Launch Aurora at login",
            "Start minimized",
            "Remember window size and position",
            "Show system tray icon",
            "Use colored tray icon",
            "Use dark taskbar badge",
            "Minimize to tray",
            "Close to tray",
        ]
    );
    let badge = row(&windows, ShellSettingKey::DarkTaskbarBadge);
    assert!(badge.enabled);
    assert_eq!(
        badge.description,
        Some("Draw the unread badge on the Aurora taskbar button in dark gray instead of red.")
    );
    assert_eq!(
        row(&windows, ShellSettingKey::ColoredTrayIcon).description,
        Some(
            "Show the full-color Aurora icon instead of a monochrome one that matches your taskbar."
        )
    );

    // Defaults: the values are the settings', every row usable but "Start minimized".
    for key in [
        ShellSettingKey::Autostart,
        ShellSettingKey::RememberWindowState,
        ShellSettingKey::ShowTrayIcon,
        ShellSettingKey::ColoredTrayIcon,
        ShellSettingKey::MinimizeToTray,
        ShellSettingKey::CloseToTray,
    ] {
        let row = row(&linux, key);
        assert!(row.enabled, "{key:?}");
        assert_eq!(row.note, None, "{key:?}");
    }
    assert!(row(&linux, ShellSettingKey::CloseToTray).value);
    assert!(!row(&linux, ShellSettingKey::MinimizeToTray).value);
    assert!(!row(&linux, ShellSettingKey::Autostart).value);

    // The tray icon off: the tray's rows are off and disabled, without a note.
    let mut app = loaded();
    set(&mut app, ShellSettingChange::ShowTrayIcon(false));
    let model = autostart::desktop_model_for(&app, DesktopOs::Linux);
    for key in [
        ShellSettingKey::ColoredTrayIcon,
        ShellSettingKey::MinimizeToTray,
        ShellSettingKey::CloseToTray,
    ] {
        let row = row(&model, key);
        assert!(!row.enabled, "{key:?}");
        assert_eq!(row.note, None, "{key:?}");
    }
    assert!(row(&model, ShellSettingKey::ShowTrayIcon).enabled);
    assert!(!row(&model, ShellSettingKey::CloseToTray).value);

    // No tray host: the switch stays usable and says why, the rows that need a tray are
    // disabled with the same note.
    for missing in [TrayAvailability::NoHost, TrayAvailability::NoWatcher] {
        let mut app = loaded();
        std::sync::Arc::make_mut(&mut app.machine).shell.tray = Some(missing);
        let model = autostart::desktop_model_for(&app, DesktopOs::Linux);
        let show = row(&model, ShellSettingKey::ShowTrayIcon);
        assert!(show.enabled);
        assert_eq!(show.note, Some(TRAY_UNAVAILABLE_NOTE));
        for key in [
            ShellSettingKey::ColoredTrayIcon,
            ShellSettingKey::MinimizeToTray,
            ShellSettingKey::CloseToTray,
        ] {
            let row = row(&model, key);
            assert!(!row.enabled, "{missing:?} {key:?}");
            assert_eq!(row.note, Some(TRAY_UNAVAILABLE_NOTE), "{missing:?} {key:?}");
        }
    }
    assert_eq!(
        TRAY_UNAVAILABLE_NOTE,
        "Your desktop has no system tray. On GNOME, install the AppIndicator extension."
    );

    // An available or turned-off tray is no reason for a note.
    for availability in [TrayAvailability::Available, TrayAvailability::Disabled] {
        let mut app = loaded();
        std::sync::Arc::make_mut(&mut app.machine).shell.tray = Some(availability);
        let model = autostart::desktop_model_for(&app, DesktopOs::Linux);
        assert_eq!(row(&model, ShellSettingKey::ShowTrayIcon).note, None);
        assert!(row(&model, ShellSettingKey::CloseToTray).enabled);
    }

    // Without loaded settings the defaults are shown.
    let app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    assert_eq!(autostart::desktop_model_for(&app, DesktopOs::Linux), linux);
    // `desktop_model` is the model of the OS the client runs on.
    let current = if cfg!(windows) {
        DesktopOs::Windows
    } else {
        DesktopOs::Linux
    };
    assert_eq!(DesktopOs::current(), current);
    assert_eq!(
        autostart::desktop_model(&app),
        autostart::desktop_model_for(&app, current)
    );
}

#[test]
fn toggles_are_setting_changes() {
    let mut app = loaded();
    report(&mut app, AutostartState::Off);
    let model = autostart::desktop_model_for(&app, DesktopOs::Windows);
    for row in model.sections.iter().flat_map(|section| &section.rows) {
        let action = row.toggle(!row.value).expect("every row is a switch");
        let ShellAction::SetSetting(change) = action else {
            panic!("{:?} toggles into {action:?}", row.key);
        };
        assert_eq!(change.key(), row.key);
    }
    // Through the store, a toggle lands in the settings.
    let close = row(&model, ShellSettingKey::CloseToTray)
        .toggle(false)
        .expect("a switch");
    app.apply(CoreEvent::User(UserAction::Shell(close)));
    let settings = app.machine.settings.as_ref().expect("settings");
    assert!(!settings.shell.close_to_tray);
}

#[test]
fn non_switch_rows_do_not_toggle() {
    // `DesktopRow`'s fields are public: a row built for a setting that is not a switch has
    // no toggle, and never panics.
    for key in [ShellSettingKey::InputHook, ShellSettingKey::PortalConsent] {
        let row = DesktopRow {
            key,
            label: "x",
            description: None,
            value: false,
            enabled: true,
            note: None,
        };
        assert_eq!(row.toggle(true), None, "{key:?}");
    }
}

#[test]
fn unavailable_reasons_have_text() {
    let mut texts = Vec::new();
    for reason in UNAVAILABLE {
        let text = reason.text();
        assert!(!text.trim().is_empty(), "{reason:?}");
        assert!(!texts.contains(&text), "{reason:?} shares its text");
        texts.push(text);

        let mut app = loaded();
        set(&mut app, ShellSettingChange::Autostart(true));
        let effects = report(&mut app, AutostartState::Unavailable(reason));
        assert!(autostart_commands(&effects).is_empty());
        for os in [DesktopOs::Linux, DesktopOs::Windows] {
            let model = autostart::desktop_model_for(&app, os);
            let launch = row(&model, ShellSettingKey::Autostart);
            assert!(!launch.enabled, "{reason:?}");
            assert!(!launch.value, "{reason:?}");
            assert_eq!(launch.note, Some(text), "{reason:?}");
        }
    }
    assert_eq!(
        AutostartUnavailable::NotInstalled.text(),
        "Only available for an installed build."
    );
}

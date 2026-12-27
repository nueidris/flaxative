//! Settings → Desktop (Desktop shell plan, Task 38; spec §6, §7.3): the "Desktop window"
//! section drawn from `flaxative_core::shell::autostart::desktop_model`, above the Companion
//! apps section, its switches sending the shell's setting changes to the store. The store is
//! driven through `App::apply` with the fixtures.

use flaxative_core::shell::autostart::{
    self, DISABLED_BY_SYSTEM_NOTE, DesktopOs, DesktopRow, DesktopSettingsModel,
    TRAY_UNAVAILABLE_NOTE,
};
use flaxative_core::shell::{
    AutostartState, AutostartUnavailable, ShellAction, ShellEvent, ShellSettingChange,
    ShellSettingKey, TrayAvailability,
};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, PersistResult,
    SettingsTab, UserAction,
};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel, desktop};
use fluxer_proto::GatewayEvent;
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// Logged in as charlie with the local settings loaded, Settings → Desktop open.
fn desktop_tab() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let frame: Value = serde_json::from_str(READY).expect("fixture frame");
    let ready = GatewayEvent::from_dispatch("READY", frame["d"].clone()).expect("typed dispatch");
    app.apply(CoreEvent::Gateway(ready));
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::DesktopSettings,
    ))));
    app
}

fn shell_event(app: &mut App, event: ShellEvent) {
    app.apply(CoreEvent::Shell(event));
}

fn set(app: &mut App, change: ShellSettingChange) {
    app.apply(CoreEvent::User(UserAction::Shell(ShellAction::SetSetting(
        change,
    ))));
}

/// The page's Desktop panel.
fn desktop_panel(app: &App) -> DesktopSettingsModel {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::Desktop(model) => Some(*model),
            _ => None,
        })
        .expect("the Desktop tab has the Desktop window section")
}

fn row(model: &DesktopSettingsModel, key: ShellSettingKey) -> &DesktopRow {
    model
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .find(|row| row.key == key)
        .unwrap_or_else(|| panic!("no row for {key:?}"))
}

fn toggle(key: ShellSettingKey, on: bool) -> Message {
    Message::Desktop(desktop::Message::Toggled(key, on))
}

/// Runs a settings message through `update` and the store; returns the store's effects.
fn act(app: &mut App, message: Message) -> Vec<Effect> {
    match settings::update(message, app) {
        Outcome::Action(action) => app.apply(CoreEvent::User(action)),
        Outcome::None => Vec::new(),
        other => panic!("expected an action, got {other:?}"),
    }
}

#[test]
fn rows_and_states_per_model() {
    let mut app = desktop_tab();
    shell_event(
        &mut app,
        ShellEvent::TrayAvailability(TrayAvailability::Available),
    );
    shell_event(&mut app, ShellEvent::Autostart(AutostartState::Off));

    // The Desktop window section first, then Companion apps, then the tab's other settings
    // (owner 6 until the parity task re-owns them); the Updates rows stay in Advanced.
    let panels = settings::model(&app).panels;
    assert!(
        matches!(panels.first(), Some(Panel::Desktop(_))),
        "{panels:?}"
    );
    assert!(
        matches!(panels.get(1), Some(Panel::CompanionApps(_))),
        "{panels:?}"
    );
    assert!(
        !panels
            .iter()
            .any(|panel| matches!(panel, Panel::Updates(_))),
        "{panels:?}"
    );

    // The panel is the core's model for the OS the client runs on, unchanged.
    let model = desktop_panel(&app);
    assert_eq!(model, autostart::desktop_model(&app));
    assert_eq!(
        model.sections.iter().map(|s| s.title).collect::<Vec<_>>(),
        ["Desktop window"]
    );
    let labels: Vec<_> = model.sections[0].rows.iter().map(|row| row.label).collect();
    let mut expected = vec![
        "Launch Aurora at login",
        "Start minimized",
        "Remember window size and position",
        "Show system tray icon",
        "Use colored tray icon",
    ];
    if DesktopOs::current() == DesktopOs::Windows {
        expected.push("Use dark taskbar badge");
    }
    expected.extend(["Minimize to tray", "Close to tray"]);
    assert_eq!(labels, expected);
    // The original's defaults (autostart off: spec §18 Q5; the coloured tray icon on: #1538),
    // with a tray: no note anywhere.
    assert!(model.sections[0].rows.iter().all(|row| row.note.is_none()));
    assert!(row(&model, ShellSettingKey::CloseToTray).value);
    assert!(row(&model, ShellSettingKey::CloseToTray).enabled);
    assert!(!row(&model, ShellSettingKey::Autostart).value);
    // The coloured tray icon is on by default, unlike the original (#1538).
    assert!(row(&model, ShellSettingKey::ColoredTrayIcon).value);

    // No tray host: the tray's rows are disabled and say why.
    shell_event(
        &mut app,
        ShellEvent::TrayAvailability(TrayAvailability::NoHost),
    );
    let model = desktop_panel(&app);
    for key in [
        ShellSettingKey::ColoredTrayIcon,
        ShellSettingKey::MinimizeToTray,
        ShellSettingKey::CloseToTray,
    ] {
        let row = row(&model, key);
        assert!(!row.enabled, "{key:?}");
        assert_eq!(row.note, Some(TRAY_UNAVAILABLE_NOTE), "{key:?}");
    }
    assert_eq!(
        row(&model, ShellSettingKey::ShowTrayIcon).note,
        Some(TRAY_UNAVAILABLE_NOTE)
    );
    assert_eq!(
        TRAY_UNAVAILABLE_NOTE,
        "Your desktop has no system tray. On GNOME, install the AppIndicator extension."
    );
    // A disabled row's switch sends nothing.
    assert!(matches!(
        settings::update(toggle(ShellSettingKey::CloseToTray, false), &app),
        Outcome::None
    ));

    // Autostart turned off in the system's settings, or not offered for this build.
    shell_event(
        &mut app,
        ShellEvent::Autostart(AutostartState::DisabledBySystem),
    );
    let launch = row(&desktop_panel(&app), ShellSettingKey::Autostart).clone();
    assert_eq!(
        launch.note,
        Some(DesktopOs::current().disabled_by_system_note())
    );
    assert_eq!(DISABLED_BY_SYSTEM_NOTE, "Turned off in Windows settings.");
    shell_event(
        &mut app,
        ShellEvent::Autostart(AutostartState::Unavailable(
            AutostartUnavailable::NotInstalled,
        )),
    );
    let launch = row(&desktop_panel(&app), ShellSettingKey::Autostart).clone();
    assert!(!launch.enabled);
    assert_eq!(launch.note, Some("Only available for an installed build."));

    // Windows adds "Use dark taskbar badge" after the colored icon.
    let windows = autostart::desktop_model_for(&app, DesktopOs::Windows);
    let labels: Vec<_> = windows.sections[0]
        .rows
        .iter()
        .map(|row| row.label)
        .collect();
    assert_eq!(labels[5], "Use dark taskbar badge");
}

#[test]
fn start_minimized_disabled_without_autostart_or_tray() {
    let mut app = desktop_tab();
    shell_event(
        &mut app,
        ShellEvent::TrayAvailability(TrayAvailability::Available),
    );
    shell_event(&mut app, ShellEvent::Autostart(AutostartState::Off));

    // Autostart off (the default): disabled, and its switch sends nothing.
    assert!(!row(&desktop_panel(&app), ShellSettingKey::StartMinimized).enabled);
    assert!(act(&mut app, toggle(ShellSettingKey::StartMinimized, true)).is_empty());

    // Autostart on, the tray icon on: enabled.
    set(&mut app, ShellSettingChange::Autostart(true));
    shell_event(&mut app, ShellEvent::Autostart(AutostartState::On));
    assert!(row(&desktop_panel(&app), ShellSettingKey::StartMinimized).enabled);

    // The tray icon off: disabled again, as the other tray rows.
    let effects = act(&mut app, toggle(ShellSettingKey::ShowTrayIcon, false));
    assert!(!effects.is_empty(), "the switch was flipped");
    let model = desktop_panel(&app);
    for key in [
        ShellSettingKey::StartMinimized,
        ShellSettingKey::ColoredTrayIcon,
        ShellSettingKey::MinimizeToTray,
        ShellSettingKey::CloseToTray,
    ] {
        assert!(!row(&model, key).enabled, "{key:?}");
    }

    // No tray host, the icon on: disabled with the note.
    set(&mut app, ShellSettingChange::ShowTrayIcon(true));
    shell_event(
        &mut app,
        ShellEvent::TrayAvailability(TrayAvailability::NoWatcher),
    );
    let start = row(&desktop_panel(&app), ShellSettingKey::StartMinimized).clone();
    assert!(!start.enabled);
    assert_eq!(start.note, Some(TRAY_UNAVAILABLE_NOTE));
}

#[test]
fn toggle_emits_setting_change() {
    let mut app = desktop_tab();
    shell_event(
        &mut app,
        ShellEvent::TrayAvailability(TrayAvailability::Available),
    );
    shell_event(&mut app, ShellEvent::Autostart(AutostartState::Off));

    // Each switch of the page sends its own setting.
    let cases = [
        (
            ShellSettingKey::CloseToTray,
            false,
            ShellSettingChange::CloseToTray(false),
        ),
        (
            ShellSettingKey::MinimizeToTray,
            true,
            ShellSettingChange::MinimizeToTray(true),
        ),
        (
            ShellSettingKey::RememberWindowState,
            false,
            ShellSettingChange::RememberWindowState(false),
        ),
        (
            ShellSettingKey::ColoredTrayIcon,
            false,
            ShellSettingChange::ColoredTrayIcon(false),
        ),
        (
            ShellSettingKey::ShowTrayIcon,
            false,
            ShellSettingChange::ShowTrayIcon(false),
        ),
        (
            ShellSettingKey::Autostart,
            true,
            ShellSettingChange::Autostart(true),
        ),
    ];
    for (key, on, change) in cases {
        let mut app = app.clone();
        match settings::update(toggle(key, on), &app) {
            Outcome::Action(action) => {
                assert!(
                    matches!(
                        action,
                        UserAction::Shell(ShellAction::SetSetting(sent)) if sent == change
                    ),
                    "{key:?}: {action:?}"
                );
                app.apply(CoreEvent::User(action));
            }
            other => panic!("{key:?}: expected an action, got {other:?}"),
        }
        assert_eq!(row(&desktop_panel(&app), key).value, on, "{key:?}");
    }

    // The change is saved, and "Launch at login" asks the platform for the entry.
    let effects = act(&mut app, toggle(ShellSettingKey::CloseToTray, false));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Persist(PersistOp::SaveMachineSettings(_) | PersistOp::SaveAccountLocal(_))
        )),
        "{effects:?}"
    );
    assert!(
        !app.machine
            .settings
            .as_ref()
            .expect("loaded")
            .shell
            .close_to_tray,
        "stored"
    );
    let effects = act(&mut app, toggle(ShellSettingKey::Autostart, true));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Shell(flaxative_core::shell::ShellCommand::SetAutostart(true))
        )),
        "{effects:?}"
    );

    // "Use dark taskbar badge" (Windows) sends its setting too where the page has it.
    if DesktopOs::current() == DesktopOs::Windows {
        assert!(!act(&mut app, toggle(ShellSettingKey::DarkTaskbarBadge, true)).is_empty());
    } else {
        // Not on this OS's page: nothing.
        assert!(matches!(
            settings::update(toggle(ShellSettingKey::DarkTaskbarBadge, true), &app),
            Outcome::None
        ));
    }
}

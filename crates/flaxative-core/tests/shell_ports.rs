//! The desktop shell's ports (Desktop shell plan, Task 6): the `[shell]` settings, the
//! actions, events and commands, and the `app.machine.shell` skeleton. The reducers are stubs; the
//! tasks that fill them (8–16) test their behaviour.

use flaxative_core::persist::PersistResult;
use flaxative_core::shell::{
    ActivationToken, BackendFailure, BackendKind, BackendStatus, BadgeState, InputHookMode,
    InstanceMessage, KeyCombo, KeybindAction, Modifiers, PortalConsent, SessionEvent, ShellAction,
    ShellCommand, ShellEvent, ShellSettingChange, ShellSettingKey, ShellSettings, ShellState,
    ShellTask, ShortcutAction, ShortcutInput, ShortcutsCommand, TrayAction, TrayAppearance,
    TrayItem, TrayModel,
};
use flaxative_core::voice::StoredValue;
use flaxative_core::{
    ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, UserAction,
    WindowCommand,
};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, UserStatus, WellKnown};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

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

/// A store with its settings loaded, logged in, after `READY`.
fn logged_in() -> App {
    let mut app = loaded();
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

#[test]
fn defaults_are_the_originals_but_autostart_and_the_coloured_icon() {
    // `DC/DesktopConfig.ts:110-128`; autostart off (spec §18 Q5); the coloured tray icon on
    // (#1538).
    let settings = ShellSettings::default();
    assert!(settings.show_tray_icon);
    assert!(settings.close_to_tray);
    assert!(!settings.minimize_to_tray);
    assert!(!settings.start_minimized);
    assert!(settings.remember_window_state);
    assert!(settings.colored_tray_icon);
    assert!(!settings.dark_taskbar_badge);
    assert!(!settings.autostart);
    assert!(settings.unread_badge);
    assert_eq!(settings.input_hook, InputHookMode::Auto);
    assert!(!settings.direct_input);
    assert_eq!(settings.portal_consent, PortalConsent::Unset);
    assert!(!settings.status_api_control);
    assert!(!settings.disable_builtin_keybinds);

    let local = LocalSettings::new(Uuid::nil(), String::new());
    assert_eq!(*local.shell, ShellSettings::default());
    // The matcher holds the default global combos once loaded (Task 11).
    let shell = loaded().machine.shell.clone();
    assert_eq!(
        shell,
        ShellState {
            matcher: shell.matcher.clone(),
            ..ShellState::default()
        }
    );
    assert!(ShellState::default().sound_allowed);
    assert_eq!(ShellState::default().badge, BadgeState::None);
}

#[test]
fn no_tray_icon_turns_tray_behaviours_off() {
    // `DC/DesktopConfig.ts:424-428`.
    let mut settings = ShellSettings {
        minimize_to_tray: true,
        start_minimized: true,
        ..ShellSettings::default()
    };
    settings.apply(ShellSettingChange::ShowTrayIcon(false));
    assert!(!settings.minimize_to_tray);
    assert!(!settings.close_to_tray);
    assert!(!settings.start_minimized);
    // Turning one on without the icon leaves it off.
    settings.apply(ShellSettingChange::CloseToTray(true));
    assert!(!settings.close_to_tray);
    // The icon back on does not bring them back.
    settings.apply(ShellSettingChange::ShowTrayIcon(true));
    assert!(!settings.close_to_tray);
    settings.apply(ShellSettingChange::CloseToTray(true));
    assert!(settings.close_to_tray);

    // A file cannot keep them on either, whatever the order of its entries.
    let mut loaded = ShellSettings::default();
    loaded.apply_stored([
        ("close_to_tray", StoredValue::Bool(true)),
        ("show_tray_icon", StoredValue::Bool(false)),
        ("minimize_to_tray", StoredValue::Bool(true)),
    ]);
    assert!(!loaded.show_tray_icon);
    assert!(!loaded.close_to_tray);
    assert!(!loaded.minimize_to_tray);

    // Nor a settings file loaded into the store.
    let mut file = LocalSettings::new(Uuid::nil(), "token".to_owned());
    file.shell.show_tray_icon = false;
    file.shell.close_to_tray = true;
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: file,
        cached_ready: None,
    }));
    let settings = app.machine.settings.as_ref().expect("loaded");
    assert!(!settings.shell.close_to_tray);
}

/// A value of every key that differs from the default.
fn changed(key: ShellSettingKey) -> ShellSettingChange {
    match key {
        ShellSettingKey::ShowTrayIcon => ShellSettingChange::ShowTrayIcon(false),
        ShellSettingKey::ColoredTrayIcon => ShellSettingChange::ColoredTrayIcon(false),
        ShellSettingKey::DarkTaskbarBadge => ShellSettingChange::DarkTaskbarBadge(true),
        ShellSettingKey::MinimizeToTray => ShellSettingChange::MinimizeToTray(true),
        ShellSettingKey::CloseToTray => ShellSettingChange::CloseToTray(false),
        ShellSettingKey::StartMinimized => ShellSettingChange::StartMinimized(true),
        ShellSettingKey::RememberWindowState => ShellSettingChange::RememberWindowState(false),
        ShellSettingKey::Autostart => ShellSettingChange::Autostart(true),
        ShellSettingKey::UnreadBadge => ShellSettingChange::UnreadBadge(false),
        ShellSettingKey::InputHook => ShellSettingChange::InputHook(InputHookMode::Evdev),
        ShellSettingKey::DirectInput => ShellSettingChange::DirectInput(true),
        ShellSettingKey::PortalConsent => {
            ShellSettingChange::PortalConsent(PortalConsent::Declined)
        }
        ShellSettingKey::StatusApiControl => ShellSettingChange::StatusApiControl(true),
        ShellSettingKey::DisableBuiltinKeybinds => {
            ShellSettingChange::DisableBuiltinKeybinds(true)
        }
    }
}

#[test]
fn stored_round_trip_every_key() {
    let defaults = ShellSettings::default();
    let stored = defaults.stored();
    let names: Vec<&str> = stored.iter().map(|(name, _)| *name).collect();
    let expected: Vec<&str> = ShellSettingKey::ALL
        .iter()
        .map(|key| key.as_str())
        .collect();
    assert_eq!(
        names, expected,
        "one entry per key, in the registry's order"
    );

    for key in ShellSettingKey::ALL {
        assert_eq!(ShellSettingKey::parse(key.as_str()), Some(key));
        let change = changed(key);
        assert_eq!(change.key(), key);
        let mut settings = ShellSettings::default();
        settings.apply(change);
        assert_ne!(settings, defaults, "{key:?} differs from its default");
        let mut back = ShellSettings::default();
        back.apply_stored(settings.stored().iter().map(|(n, v)| (*n, v.clone())));
        assert_eq!(back, settings, "{key:?} round-trips");
    }

    // Every value of the two enums round-trips too.
    for mode in InputHookMode::ALL {
        assert_eq!(InputHookMode::parse(mode.as_str()), Some(mode));
    }
    for consent in PortalConsent::ALL {
        assert_eq!(PortalConsent::parse(consent.as_str()), Some(consent));
    }
    assert_eq!(InputHookMode::Native.as_str(), "native");

    // A wrong type or an unknown value costs only itself; an unknown name is ignored.
    let mut settings = ShellSettings::default();
    settings.apply_stored([
        ("autostart", StoredValue::Text("yes".to_owned())),
        ("input_hook", StoredValue::Text("telepathy".to_owned())),
        ("portal_consent", StoredValue::Bool(true)),
        ("from_the_future", StoredValue::Bool(true)),
        ("unread_badge", StoredValue::Bool(false)),
    ]);
    assert_eq!(
        settings,
        ShellSettings {
            unread_badge: false,
            ..ShellSettings::default()
        }
    );
}

/// #1538: the coloured tray icon went from off to on by default. Every profile written before
/// has `colored_tray_icon = false` only because that was the default, so the setting lives
/// under a new name and the old one is no longer read.
#[test]
fn coloured_tray_icon_is_on_also_for_profiles_with_the_old_key() {
    // Stored under its new name only.
    let stored = ShellSettings::default().stored();
    assert!(
        stored.contains(&("tray_icon_colored", StoredValue::Bool(true))),
        "{stored:?}"
    );
    assert!(
        stored.iter().all(|(name, _)| *name != "colored_tray_icon"),
        "{stored:?}"
    );
    assert_eq!(
        ShellSettingKey::ColoredTrayIcon.as_str(),
        "tray_icon_colored"
    );
    assert_eq!(ShellSettingKey::parse("colored_tray_icon"), None);

    // A profile from before, with the old key off (the old default): coloured.
    let mut old = ShellSettings::default();
    old.apply_stored([("colored_tray_icon", StoredValue::Bool(false))]);
    assert!(old.colored_tray_icon);
    assert_eq!(old, ShellSettings::default());
    // The old key on says nothing either: on is the default.
    let mut old_on = ShellSettings::default();
    old_on.apply_stored([("colored_tray_icon", StoredValue::Bool(true))]);
    assert!(old_on.colored_tray_icon);

    // Turned off under the new name: it stays off, whatever the old name says.
    let mut off = ShellSettings::default();
    off.apply_stored([
        ("colored_tray_icon", StoredValue::Bool(true)),
        ("tray_icon_colored", StoredValue::Bool(false)),
    ]);
    assert!(!off.colored_tray_icon);
    let mut off_alone = ShellSettings::default();
    off_alone.apply_stored([("tray_icon_colored", StoredValue::Bool(false))]);
    assert!(!off_alone.colored_tray_icon);
    assert!(
        off_alone
            .stored()
            .contains(&("tray_icon_colored", StoredValue::Bool(false)))
    );

    // The switch turns it off, and the choice is saved under the new name.
    let mut app = loaded();
    let effects = app.apply(CoreEvent::User(UserAction::Shell(ShellAction::SetSetting(
        ShellSettingChange::ColoredTrayIcon(false),
    ))));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persist(PersistOp::SaveMachineSettings(saved))
            if !saved.shell.colored_tray_icon
                && saved.shell.stored().contains(&("tray_icon_colored", StoredValue::Bool(false)))
    )));
}

#[test]
fn set_setting_is_saved() {
    let mut app = loaded();
    let effects = app.apply(CoreEvent::User(UserAction::Shell(ShellAction::SetSetting(
        ShellSettingChange::Autostart(true),
    ))));
    let settings = app.machine.settings.as_ref().expect("loaded");
    assert!(settings.shell.autostart);
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Persist(PersistOp::SaveMachineSettings(saved)) if saved.shell.autostart
    )));
    // The same value again writes nothing.
    let effects = app.apply(CoreEvent::User(UserAction::Shell(ShellAction::SetSetting(
        ShellSettingChange::Autostart(true),
    ))));
    assert!(!effects.iter().any(|effect| matches!(
        effect,
        Effect::Persist(PersistOp::SaveMachineSettings(_) | PersistOp::SaveAccountLocal(_))
    )));
}

// One exhaustive `match` per registry: a new variant fails to compile here until it is in
// `ALL`, and `ALL` must list every variant once, in the match's order.

fn shell_setting_key_index(key: ShellSettingKey) -> usize {
    match key {
        ShellSettingKey::ShowTrayIcon => 0,
        ShellSettingKey::ColoredTrayIcon => 1,
        ShellSettingKey::DarkTaskbarBadge => 2,
        ShellSettingKey::MinimizeToTray => 3,
        ShellSettingKey::CloseToTray => 4,
        ShellSettingKey::StartMinimized => 5,
        ShellSettingKey::RememberWindowState => 6,
        ShellSettingKey::Autostart => 7,
        ShellSettingKey::UnreadBadge => 8,
        ShellSettingKey::InputHook => 9,
        ShellSettingKey::DirectInput => 10,
        ShellSettingKey::PortalConsent => 11,
        ShellSettingKey::StatusApiControl => 12,
        ShellSettingKey::DisableBuiltinKeybinds => 13,
    }
}

fn tray_action_index(action: &TrayAction) -> usize {
    match action {
        TrayAction::ToggleWindow => 0,
        TrayAction::ShowWindow => 1,
        TrayAction::OpenSettings => 2,
        TrayAction::SetStatus(UserStatus::Online) => 3,
        TrayAction::SetStatus(UserStatus::Idle) => 4,
        TrayAction::SetStatus(UserStatus::Dnd) => 5,
        TrayAction::SetStatus(UserStatus::Invisible) => 6,
        // Not offered by the tray (`D/DesktopTray.ts:458-463`).
        TrayAction::SetStatus(UserStatus::Offline | UserStatus::Unknown(_)) => usize::MAX,
        TrayAction::ToggleMute => 7,
        TrayAction::ToggleDeafen => 8,
        TrayAction::DisconnectVoice => 9,
        TrayAction::UpdateNow => 10,
        TrayAction::CheckForUpdates => 11,
        TrayAction::CopyBuildInfo => 12,
        TrayAction::Restart => 13,
        TrayAction::Quit => 14,
        TrayAction::TurnOffCamera => 15,
        TrayAction::StreamGame => 16,
        // Carries data: an account's row of "Accounts ▸" (multi-instance plan Task 28).
        TrayAction::Account(_) => usize::MAX,
        TrayAction::AddAccount => 17,
        // "Hide Flaxative", no longer the icon's toggle (#1545).
        TrayAction::HideWindow => 18,
        TrayAction::TurnOffTheme => 19,
    }
}

fn shell_task_index(task: ShellTask) -> usize {
    match task {
        ShellTask::OpenSettings => 0,
        ShellTask::NewDirectMessage => 1,
    }
}

fn shortcut_action_index(action: ShortcutAction) -> usize {
    match action {
        ShortcutAction::ToggleMute => 0,
        ShortcutAction::ToggleDeafen => 1,
        ShortcutAction::PushToTalk => 2,
        ShortcutAction::PushToMute => 3,
        ShortcutAction::ToggleVoiceActivity => 4,
        ShortcutAction::Disconnect => 5,
        ShortcutAction::AnswerCall => 6,
        ShortcutAction::DeclineCall => 7,
        ShortcutAction::ToggleSoundboard => 8,
        ShortcutAction::ToggleCompactCallView => 9,
        ShortcutAction::VoiceToggleCamera => 10,
        ShortcutAction::ToggleOverlay => 11,
        ShortcutAction::QuickShareGame => 12,
    }
}

fn assert_in_order(indices: impl IntoIterator<Item = usize>) {
    let indices: Vec<usize> = indices.into_iter().collect();
    let expected: Vec<usize> = (0..indices.len()).collect();
    assert_eq!(indices, expected);
}

#[test]
fn all_arrays_are_exhaustive() {
    assert_in_order(ShellSettingKey::ALL.map(shell_setting_key_index));
    assert_in_order(TrayAction::ALL.iter().map(tray_action_index));
    assert_in_order(ShellTask::ALL.map(shell_task_index));
    assert_in_order(ShortcutAction::ALL.map(shortcut_action_index));
}

/// A combo and an input whose values a log must never show.
fn secret_combo() -> KeyCombo {
    KeyCombo {
        code: Some("KeyQ".to_owned()),
        key: "q".to_owned(),
        ctrl: true,
        alt: false,
        shift: true,
        meta: false,
        mouse_button: Some(4),
        modifier_only: false,
        both_sides: false,
        global: true,
    }
}

fn secret_input() -> ShortcutInput {
    ShortcutInput {
        code: Some("KeyQ".to_owned()),
        layout_key: Some("Q".to_owned()),
        raw_code: 24,
        mouse_button: None,
        modifiers: Modifiers {
            ctrl: true,
            alt: false,
            shift: false,
            meta: false,
        },
        unflagged_modifiers: vec!["ShiftLeft".to_owned()],
        pressed: true,
    }
}

#[test]
fn key_types_debug_print_no_value() {
    let token = ActivationToken::new("secret-activation-token");
    assert_eq!(token.as_str(), "secret-activation-token");
    let texts = [
        format!("{:?}", secret_combo()),
        format!("{:?}", secret_input()),
        format!("{token:?}"),
        format!(
            "{:?}",
            InstanceMessage::OpenUrl("fluxer://invite/secret-code".to_owned())
        ),
        format!(
            "{:?}",
            InstanceMessage::Activate {
                token: Some(token.clone())
            }
        ),
        format!("{:?}", KeybindAction::Captured(secret_combo())),
        format!(
            "{:?}",
            ShellCommand::Shortcuts(ShortcutsCommand::SetBindings(vec![(
                ShortcutAction::PushToTalk,
                secret_combo()
            )]))
        ),
        format!("{:?}", ShellEvent::ShortcutInput(secret_input())),
        format!(
            "{:?}",
            UserAction::Shell(ShellAction::Link("fluxer://invite/secret".to_owned()))
        ),
    ];
    for text in &texts {
        for secret in [
            "KeyQ",
            "\"q\"",
            "\"Q\"",
            "24",
            "ShiftLeft",
            "ctrl",
            "secret",
        ] {
            assert!(!text.contains(secret), "{text} shows {secret}");
        }
        assert!(text.contains('…'), "{text} marks what it hides");
    }
}

/// One of every action and event the stubs receive.
fn every_shell_input() -> Vec<CoreEvent> {
    let mut events = Vec::new();
    let mut action = |action: ShellAction| events.push(CoreEvent::User(UserAction::Shell(action)));
    // `ShellAction::Tray` and `ShellEvent::TrayAvailability` have their behaviour since Task 8
    // (`tests/shell_tray.rs`); `ShellAction::Window` and `ShellEvent::Displays` since Task 9
    // (`tests/shell_window.rs`).
    action(ShellAction::Link("fluxer://invite/abc".to_owned()));
    for task in ShellTask::ALL {
        action(ShellAction::Task(task));
    }
    // `ShellAction::Keybind`, `ShellEvent::Shortcut` and `ShellEvent::ShortcutInput` have
    // their behaviour since Task 11 (`tests/shell_keybinds.rs`).

    let mut event = |event: ShellEvent| events.push(CoreEvent::Shell(event));
    for message in [
        InstanceMessage::Activate { token: None },
        InstanceMessage::Activate {
            token: Some(ActivationToken::new("t")),
        },
        InstanceMessage::OpenUrl("fluxer://channels/@me".to_owned()),
        InstanceMessage::Task(ShellTask::OpenSettings),
        InstanceMessage::UpdateRelaunch,
    ] {
        event(ShellEvent::Instance(message));
    }
    // The autostart reports have their behaviour since Task 16 (`tests/shell_autostart.rs`).
    for status in [
        BackendStatus::Started(BackendKind::Portal),
        BackendStatus::Started(BackendKind::HookWindows),
        BackendStatus::Started(BackendKind::XRecord),
        BackendStatus::Started(BackendKind::Evdev),
        BackendStatus::Started(BackendKind::None),
        BackendStatus::Stopped,
        BackendStatus::Failed {
            kind: BackendKind::Evdev,
            failure: BackendFailure::Permission,
        },
        BackendStatus::Failed {
            kind: BackendKind::XRecord,
            failure: BackendFailure::StartFailed,
        },
        BackendStatus::Failed {
            kind: BackendKind::Portal,
            failure: BackendFailure::Unsupported,
        },
    ] {
        event(ShellEvent::Backend(status));
    }
    event(ShellEvent::SoundAllowed(false));
    event(ShellEvent::SoundAllowed(true));
    for session in [
        SessionEvent::Locked,
        SessionEvent::Unlocked,
        SessionEvent::Suspending,
    ] {
        event(ShellEvent::Session(session));
    }
    events
}

/// The inputs a later task of the plan gave a behaviour, tested there.
fn given_behaviour(event: &CoreEvent) -> bool {
    matches!(
        event,
        // Task 10 (`tests/shell_instance.rs`, `shell_links.rs`).
        CoreEvent::Shell(ShellEvent::Instance(_))
            | CoreEvent::User(UserAction::Shell(
                ShellAction::Link(_) | ShellAction::Task(_)
            ))
            // Task 13 (`tests/shell_badge.rs`): the sound gate.
            | CoreEvent::Shell(ShellEvent::SoundAllowed(_))
    )
}

#[test]
fn stub_reducers_change_nothing() {
    for mut app in [loaded(), logged_in()] {
        let settings = app.local_settings();
        let shell = app.machine.shell.clone();
        for event in every_shell_input() {
            if given_behaviour(&event) {
                continue;
            }
            let effects = app.apply(event.clone());
            assert!(effects.is_empty(), "{event:?} asked for {effects:?}");
            assert_eq!(
                app.machine.shell, shell,
                "{event:?} changed the shell state"
            );
            assert_eq!(
                app.local_settings(),
                settings,
                "{event:?} changed the settings"
            );
        }
    }
}

#[test]
fn commands_and_models_have_their_shapes() {
    // The commands later tasks emit, in their final shapes.
    let model = TrayModel {
        tooltip: "Flaxative".to_owned(),
        indicator: false,
        appearance: TrayAppearance::Mono,
        menu: vec![
            TrayItem::Action {
                label: "Show Flaxative".to_owned(),
                action: TrayAction::ShowWindow,
                enabled: true,
            },
            TrayItem::Separator,
            TrayItem::Submenu {
                label: "Status".to_owned(),
                items: vec![TrayItem::Radio {
                    label: "Online".to_owned(),
                    action: TrayAction::SetStatus(UserStatus::Online),
                    checked: true,
                }],
            },
        ],
        accounts: Vec::new(),
    };
    let commands = [
        ShellCommand::Tray(model),
        ShellCommand::RemoveTray,
        ShellCommand::SetAutostart(true),
        ShellCommand::SetBadge(BadgeState::Count(3)),
        ShellCommand::SetBadge(BadgeState::Dot),
        ShellCommand::Shortcuts(ShortcutsCommand::Start(BackendKind::Portal)),
        ShellCommand::Shortcuts(ShortcutsCommand::Stop),
        ShellCommand::Shortcuts(ShortcutsCommand::PortalBind),
        ShellCommand::Shortcuts(ShortcutsCommand::PortalConfigure),
        ShellCommand::Shortcuts(ShortcutsCommand::Capture(true)),
        ShellCommand::InstallDesktopEntry,
        ShellCommand::Restart,
        ShellCommand::Quit,
    ];
    for command in commands {
        let effect = Effect::Shell(command.clone());
        assert!(matches!(effect, Effect::Shell(inner) if inner == command));
    }
    // `WindowCommand` gained its variants after `Raise`, which keeps its shape.
    for command in [
        WindowCommand::Raise,
        WindowCommand::Show,
        WindowCommand::Hide,
        WindowCommand::Close,
        WindowCommand::Attention,
        WindowCommand::StopAttention,
        WindowCommand::Quit,
        WindowCommand::Activate(ActivationToken::new("t")),
    ] {
        let effect = Effect::Window(command.clone());
        assert!(matches!(effect, Effect::Window(inner) if inner == command));
    }
    assert_eq!(TrayAppearance::default(), TrayAppearance::Colored);
    assert_eq!(BackendKind::default(), BackendKind::None);
}

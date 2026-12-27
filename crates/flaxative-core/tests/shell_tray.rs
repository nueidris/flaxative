//! The tray icon and its menu (Desktop shell plan, Task 8; spec §6): the model per state of
//! the store and what each row does. The window's visibility is the window module's (Task 9):
//! the menu reads what the window reported, its rows ask that module to show or hide the
//! window, and a hidden window is shown again exactly once when the tray goes away
//! (`D/DesktopTray.ts:594-600`).

use flaxative_core::chat::port::ClipboardWrite;
use flaxative_core::persist::PersistResult;
use flaxative_core::shell::tray::tray_model;
use flaxative_core::shell::{
    ActivationToken, BadgeState, InstanceMessage, ShellAction, ShellCommand, ShellEvent,
    ShellSettingChange, TrayAction, TrayAppearance, TrayAvailability, TrayItem, TrayModel,
    WindowRequest,
};
use flaxative_core::update::{
    BuildInfo, InstallCapability, UpdateAction, UpdateEvent, UpdateStatus,
};
use flaxative_core::voice::camera::{CameraAction, CameraCommand};
use flaxative_core::voice::{LocalVoiceState, VoiceConnection, VoiceEvent, VoiceTarget};
use flaxative_core::{
    ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, LocalSettings, UserAction, WindowCommand,
};
use fluxer_proto::update::{Channel, Manifest, PlatformKey, ReleaseVersion, parse_manifest};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, UserStatus, WellKnown};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");
const NIGHTLY: &[u8] = include_bytes!("../../../fixtures/update/nightly_v1.json");
const FEED: &str = "https://git.forked.io/charles/fluxer-native/releases/download/update-feed/";

const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Forked's voice channel, "Hangout".
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The DM with ada, which has no name.
const DM_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

/// A store with its settings loaded, logged out, whose tray the platform reported.
fn loaded() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    app.apply(availability(TrayAvailability::Available));
    app
}

/// [`loaded`], logged in, after `READY`.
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

/// [`logged_in`], connected to voice in `channel_id` with the user's `switches`.
fn in_voice(guild_id: Option<Snowflake>, channel_id: Snowflake, switches: LocalVoiceState) -> App {
    let mut app = logged_in();
    app.voice.connection = VoiceConnection::Connected {
        target: VoiceTarget {
            guild_id,
            channel_id,
        },
        connection_id: "amber-kestrel".to_owned(),
        endpoint: "wss://livekit.example".to_owned(),
        since: fluxer_proto::Timestamp::UNIX_EPOCH,
    };
    std::sync::Arc::make_mut(&mut app.machine).voice.local = switches;
    app
}

fn v(text: &str) -> ReleaseVersion {
    text.parse().expect("a release version")
}

fn nightly() -> Manifest {
    parse_manifest(
        NIGHTLY,
        &Url::parse(FEED).expect("feed URL"),
        Channel::Nightly,
    )
    .expect("fixture parses")
}

/// The updater of a release build started, with a newer release offered when `offered`.
fn with_updater(app: &mut App, offered: bool) {
    app.apply(CoreEvent::Update(UpdateEvent::Started {
        build: BuildInfo {
            version: Some(v("2026.1101.7")),
            channel: Channel::Nightly,
            commit: "0123456789ab".to_owned(),
            platform: Some(PlatformKey::LinuxX86_64),
        },
        install: InstallCapability::Restart,
        install_location: None,
        now_ms: 1_000,
    }));
    if offered {
        // Not automatic: the newer release waits for a click.
        app.apply(CoreEvent::User(UserAction::Update(
            UpdateAction::SetAutomatic(false),
        )));
        let timer = app.machine.update.next_check.expect("a check is scheduled");
        app.apply(CoreEvent::Timer(timer));
        app.apply(CoreEvent::Update(UpdateEvent::Checked {
            channel: Channel::Nightly,
            result: Ok(Some(nightly())),
            now_ms: 20_000,
        }));
        assert!(
            matches!(
                app.machine.update.status,
                UpdateStatus::Available { .. } | UpdateStatus::Ready { .. }
            ),
            "{:?}",
            app.machine.update.status
        );
    }
}

fn availability(availability: TrayAvailability) -> CoreEvent {
    CoreEvent::Shell(ShellEvent::TrayAvailability(availability))
}

fn tray(action: TrayAction) -> CoreEvent {
    CoreEvent::User(UserAction::Shell(ShellAction::Tray(action)))
}

/// What the window reports to the store (Task 32 carries out the commands and reports).
fn report(app: &mut App, request: WindowRequest) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Shell(ShellAction::Window(
        request,
    ))))
}

fn setting(change: ShellSettingChange) -> CoreEvent {
    CoreEvent::User(UserAction::Shell(ShellAction::SetSetting(change)))
}

/// The menu as text: one line per row, `—` for a separator, `(x)` / `( )` for a radio and
/// `▸` before a submenu's rows.
fn rows(model: &TrayModel) -> Vec<String> {
    fn walk(items: &[TrayItem], depth: usize, out: &mut Vec<String>) {
        let indent = "  ".repeat(depth);
        for item in items {
            match item {
                TrayItem::Action { label, enabled, .. } => {
                    let off = if *enabled { "" } else { " [off]" };
                    out.push(format!("{indent}{label}{off}"));
                }
                TrayItem::Radio { label, checked, .. } => {
                    let mark = if *checked { "(x)" } else { "( )" };
                    out.push(format!("{indent}{mark} {label}"));
                }
                TrayItem::Submenu { label, items } => {
                    out.push(format!("{indent}{label} ▸"));
                    walk(items, depth + 1, out);
                }
                TrayItem::Separator => out.push(format!("{indent}—")),
            }
        }
    }
    let mut out = Vec::new();
    walk(&model.menu, 0, &mut out);
    out
}

fn model(app: &App) -> TrayModel {
    tray_model(&flaxative_core::ClientView::solo(app)).expect("the tray is shown")
}

/// The models the effects send, `None` for a removal.
fn sent(effects: &[Effect]) -> Vec<Option<TrayModel>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Shell(ShellCommand::Tray(model)) => Some(Some(model.clone())),
            Effect::Shell(ShellCommand::RemoveTray) => Some(None),
            _ => None,
        })
        .collect()
}

fn window_commands(effects: &[Effect]) -> Vec<WindowCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Window(command) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

fn s(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| (*line).to_owned()).collect()
}

const STATUS_NONE: [&str; 5] = [
    "Status ▸",
    "  ( ) Online",
    "  ( ) Idle",
    "  ( ) Do not disturb",
    "  ( ) Invisible",
];

const STATUS_ONLINE: [&str; 5] = [
    "Status ▸",
    "  (x) Online",
    "  ( ) Idle",
    "  ( ) Do not disturb",
    "  ( ) Invisible",
];

/// "Accounts ▸" of a store on its own (multi-instance plan Task 28): its row, by its host.
const ACCOUNTS_ONE: [&str; 4] = [
    "Accounts ▸",
    "  (x) fluxer.forked.io",
    "  —",
    "  Add an account",
];

fn menu(head: &[&str], status: &[&str], voice: &[&str], tail: &[&str]) -> Vec<String> {
    let mut lines = s(head);
    lines.extend(s(&["Open settings", "—"]));
    lines.extend(s(status));
    // "Accounts ▸" (multi-instance plan Task 28): shown also with one account, the store's.
    lines.extend(s(&ACCOUNTS_ONE));
    if !voice.is_empty() {
        lines.push("—".to_owned());
        lines.extend(s(voice));
    }
    lines.push("—".to_owned());
    lines.extend(s(tail));
    lines.extend(s(&["—", "Restart Aurora", "Quit Aurora"]));
    lines
}

#[test]
fn menu_rows_per_state() {
    let fsi = '\u{2068}';
    let pdi = '\u{2069}';
    let hangout = format!("Disconnect from {fsi}Hangout{pdi}");
    let mut hidden = logged_in();
    report(&mut hidden, WindowRequest::Hidden);
    let mut minimised = logged_in();
    report(&mut minimised, WindowRequest::Minimized);
    let mut update_ready = logged_in();
    with_updater(&mut update_ready, true);
    let mut up_to_date = logged_in();
    with_updater(&mut up_to_date, false);
    let muted = LocalVoiceState {
        self_mute: true,
        self_deaf: false,
    };
    let deafened = LocalVoiceState {
        self_mute: true,
        self_deaf: true,
    };
    let cases: Vec<(&str, App, Vec<String>)> = vec![
        (
            "logged out",
            loaded(),
            menu(&["Hide Aurora"], &STATUS_NONE, &[], &[]),
        ),
        (
            "logged in",
            logged_in(),
            menu(&["Hide Aurora"], &STATUS_ONLINE, &[], &[]),
        ),
        (
            "in voice",
            in_voice(Some(FORKED), HANGOUT, LocalVoiceState::default()),
            menu(
                &["Hide Aurora"],
                &STATUS_ONLINE,
                &["Mute microphone", "Deafen", &hangout],
                &[],
            ),
        ),
        (
            "in voice, muted",
            in_voice(Some(FORKED), HANGOUT, muted),
            menu(
                &["Hide Aurora"],
                &STATUS_ONLINE,
                &["Unmute microphone", "Deafen", &hangout],
                &[],
            ),
        ),
        (
            "in voice, deafened",
            in_voice(Some(FORKED), HANGOUT, deafened),
            menu(
                &["Hide Aurora"],
                &STATUS_ONLINE,
                &["Unmute microphone", "Undeafen", &hangout],
                &[],
            ),
        ),
        (
            "in a DM call",
            in_voice(None, DM_ADA, LocalVoiceState::default()),
            menu(
                &["Hide Aurora"],
                &STATUS_ONLINE,
                &["Mute microphone", "Deafen", "Disconnect from voice"],
                &[],
            ),
        ),
        (
            "update offered",
            update_ready,
            menu(
                &["Hide Aurora"],
                &STATUS_ONLINE,
                &[],
                &[
                    "Update Aurora now",
                    "Check for updates",
                    "Copy build info",
                ],
            ),
        ),
        (
            "updater running, nothing offered",
            up_to_date,
            menu(
                &["Hide Aurora"],
                &STATUS_ONLINE,
                &[],
                &["Check for updates", "Copy build info"],
            ),
        ),
        (
            "hidden window",
            hidden,
            menu(&["Show Aurora"], &STATUS_ONLINE, &[], &[]),
        ),
        (
            "minimised window",
            minimised,
            menu(&["Show Aurora"], &STATUS_ONLINE, &[], &[]),
        ),
    ];
    for (name, app, expected) in cases {
        let mut expected = expected;
        // No two separators in a row: the optional block left empty leaves one.
        expected.dedup_by(|a, b| a == "—" && b == "—");
        assert_eq!(rows(&model(&app)), expected, "{name}");
    }
}

#[test]
fn rows_carry_their_actions() {
    let mut app = in_voice(Some(FORKED), HANGOUT, LocalVoiceState::default());
    with_updater(&mut app, true);
    let mut actions = Vec::new();
    fn walk(items: &[TrayItem], out: &mut Vec<TrayAction>) {
        for item in items {
            match item {
                TrayItem::Action { action, .. } | TrayItem::Radio { action, .. } => {
                    out.push(action.clone());
                }
                TrayItem::Submenu { items, .. } => walk(items, out),
                TrayItem::Separator => {}
            }
        }
    }
    walk(&model(&app).menu, &mut actions);
    assert_eq!(
        actions,
        vec![
            TrayAction::HideWindow,
            TrayAction::OpenSettings,
            TrayAction::SetStatus(UserStatus::Online),
            TrayAction::SetStatus(UserStatus::Idle),
            TrayAction::SetStatus(UserStatus::Dnd),
            TrayAction::SetStatus(UserStatus::Invisible),
            // "Accounts ▸" (multi-instance plan Task 28): shown also with one account.
            TrayAction::Account(flaxative_core::AccountKey::FIRST),
            TrayAction::AddAccount,
            TrayAction::ToggleMute,
            TrayAction::ToggleDeafen,
            TrayAction::DisconnectVoice,
            TrayAction::UpdateNow,
            TrayAction::CheckForUpdates,
            TrayAction::CopyBuildInfo,
            TrayAction::Restart,
            TrayAction::Quit,
        ]
    );
    report(&mut app, WindowRequest::Hidden);
    assert!(matches!(
        model(&app).menu.first(),
        Some(TrayItem::Action {
            action: TrayAction::ShowWindow,
            enabled: true,
            ..
        })
    ));
}

#[test]
fn status_radio_follows_presence() {
    let mut app = logged_in();
    for status in [
        UserStatus::Dnd,
        UserStatus::Idle,
        UserStatus::Invisible,
        UserStatus::Online,
    ] {
        app.apply(CoreEvent::User(UserAction::SetStatus {
            status: status.clone(),
            duration: None,
        }));
        let model = model(&app);
        let Some(TrayItem::Submenu { label, items }) = model.menu.get(3) else {
            panic!("the status submenu is the fourth row: {model:?}");
        };
        assert_eq!(label, "Status");
        let checked: Vec<&TrayAction> = items
            .iter()
            .filter_map(|item| match item {
                TrayItem::Radio {
                    action, checked, ..
                } => checked.then_some(action),
                _ => None,
            })
            .collect();
        assert_eq!(checked, vec![&TrayAction::SetStatus(status.clone())]);
    }
}

#[test]
fn tooltip_per_badge() {
    let mut app = logged_in();
    for (badge, tooltip, indicator) in [
        (BadgeState::None, "Aurora", false),
        (BadgeState::Dot, "Aurora - Unread messages", true),
        (BadgeState::Count(3), "Aurora - Unread messages: 3", true),
        (
            BadgeState::Count(12_345),
            "Aurora - Unread messages: 12,345",
            true,
        ),
        (BadgeState::Count(0), "Aurora", false),
    ] {
        std::sync::Arc::make_mut(&mut app.machine).shell.badge = badge;
        let model = model(&app);
        assert_eq!(model.tooltip, tooltip, "{badge:?}");
        assert_eq!(model.indicator, indicator, "{badge:?}");
    }
}

#[test]
fn appearance_follows_colored_setting() {
    // Coloured by default (#1538); the switch turns it monochrome and back.
    let mut app = logged_in();
    assert_eq!(model(&app).appearance, TrayAppearance::Colored);
    app.apply(setting(ShellSettingChange::ColoredTrayIcon(false)));
    assert_eq!(model(&app).appearance, TrayAppearance::Mono);
    app.apply(setting(ShellSettingChange::ColoredTrayIcon(true)));
    assert_eq!(model(&app).appearance, TrayAppearance::Colored);
}

#[test]
fn no_model_without_icon_or_tray() {
    // Before the settings, before the platform said, with `--no-tray`, with the icon off.
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    assert_eq!(tray_model(&flaxative_core::ClientView::solo(&app)), None);
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    assert_eq!(tray_model(&flaxative_core::ClientView::solo(&app)), None);
    for shown in [
        TrayAvailability::Available,
        TrayAvailability::NoHost,
        TrayAvailability::NoWatcher,
    ] {
        app.apply(availability(shown));
        assert!(
            tray_model(&flaxative_core::ClientView::solo(&app)).is_some(),
            "{shown:?}"
        );
    }
    app.apply(availability(TrayAvailability::Disabled));
    assert_eq!(tray_model(&flaxative_core::ClientView::solo(&app)), None);
    app.apply(availability(TrayAvailability::Available));
    app.apply(setting(ShellSettingChange::ShowTrayIcon(false)));
    assert_eq!(tray_model(&flaxative_core::ClientView::solo(&app)), None);
}

#[test]
fn model_emitted_only_on_change() {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let effects = app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    assert!(
        sent(&effects).is_empty(),
        "nothing before the platform said"
    );

    let effects = app.apply(availability(TrayAvailability::Available));
    assert_eq!(
        sent(&effects),
        vec![tray_model(&flaxative_core::ClientView::solo(&app))]
    );
    assert_eq!(app.machine.shell.tray, Some(TrayAvailability::Available));

    // The same state again, and an event that changes nothing the tray shows.
    assert!(sent(&app.apply(availability(TrayAvailability::Available))).is_empty());
    assert!(sent(&app.apply(CoreEvent::User(UserAction::WindowFocus(false)))).is_empty());

    // A host going away keeps the item registered: the model stands.
    assert!(sent(&app.apply(availability(TrayAvailability::NoHost))).is_empty());

    // A change the tray shows: one new model.
    let effects = app.apply(setting(ShellSettingChange::ColoredTrayIcon(false)));
    let models = sent(&effects);
    assert_eq!(models.len(), 1);
    assert_eq!(
        models[0].as_ref().map(|model| model.appearance),
        Some(TrayAppearance::Mono)
    );

    // The icon turned off: removed once; on again: sent again.
    let effects = app.apply(setting(ShellSettingChange::ShowTrayIcon(false)));
    assert_eq!(sent(&effects), vec![None]);
    assert!(sent(&app.apply(setting(ShellSettingChange::ColoredTrayIcon(true)))).is_empty());
    let effects = app.apply(setting(ShellSettingChange::ShowTrayIcon(true)));
    assert_eq!(
        sent(&effects),
        vec![tray_model(&flaxative_core::ClientView::solo(&app))]
    );
    assert!(tray_model(&flaxative_core::ClientView::solo(&app)).is_some());
}

#[test]
fn every_action_maps() {
    for action in TrayAction::ALL {
        let mut app = in_voice(Some(FORKED), HANGOUT, LocalVoiceState::default());
        with_updater(&mut app, true);
        let status_before = app.machine.update.status.clone();
        let effects = app.apply(tray(action.clone()));
        let windows = window_commands(&effects);
        match &action {
            TrayAction::ToggleWindow => {
                // Hides, then shows: the label follows what the window reports.
                assert_eq!(windows, vec![WindowCommand::Hide]);
                report(&mut app, WindowRequest::Hidden);
                assert_eq!(rows(&model(&app))[0], "Show Aurora");
                let effects = app.apply(tray(TrayAction::ToggleWindow));
                assert_eq!(window_commands(&effects), vec![WindowCommand::Show]);
                report(&mut app, WindowRequest::Shown);
                assert_eq!(rows(&model(&app))[0], "Hide Aurora");
                // A minimised window is shown, not hidden.
                report(&mut app, WindowRequest::Minimized);
                let effects = app.apply(tray(TrayAction::ToggleWindow));
                assert_eq!(window_commands(&effects), vec![WindowCommand::Show]);
            }
            TrayAction::ShowWindow => assert_eq!(windows, vec![WindowCommand::Show]),
            TrayAction::HideWindow => assert_eq!(windows, vec![WindowCommand::Hide]),
            TrayAction::OpenSettings => {
                assert_eq!(windows, vec![WindowCommand::Show]);
                assert!(app.ui.settings.is_some(), "the settings opened");
            }
            TrayAction::SetStatus(status) => {
                assert_eq!(
                    flaxative_core::presence::own_status(&app).as_ref(),
                    Some(status)
                );
            }
            TrayAction::ToggleMute => {
                assert!(app.machine.voice.local.self_mute);
                assert!(!app.machine.voice.local.self_deaf);
                assert_eq!(rows(&model(&app))[13], "Unmute microphone");
            }
            TrayAction::ToggleDeafen => {
                assert!(app.machine.voice.local.self_deaf);
                assert_eq!(rows(&model(&app))[14], "Undeafen");
            }
            TrayAction::DisconnectVoice => {
                assert_eq!(app.voice.connection, VoiceConnection::Idle);
                assert!(
                    !rows(&model(&app))
                        .iter()
                        .any(|row| row.starts_with("Disconnect"))
                );
            }
            TrayAction::UpdateNow => {
                assert_ne!(
                    app.machine.update.status, status_before,
                    "the update started"
                );
            }
            TrayAction::CheckForUpdates => {
                assert!(
                    matches!(
                        app.machine.update.status,
                        UpdateStatus::Checking { manual: true }
                    ),
                    "{:?}",
                    app.machine.update.status
                );
            }
            TrayAction::CopyBuildInfo => {
                let copied: Vec<&ClipboardWrite> = effects
                    .iter()
                    .filter_map(|effect| match effect {
                        Effect::Clipboard(write) => Some(write),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    copied,
                    vec![&ClipboardWrite::Text(
                        "Nightly Desktop 2026.1101.7 (0123456789ab)".to_owned()
                    )]
                );
            }
            TrayAction::Restart => {
                assert!(
                    effects
                        .iter()
                        .any(|effect| matches!(effect, Effect::Shell(ShellCommand::Restart))),
                    "{effects:?}"
                );
            }
            TrayAction::Quit => assert_eq!(windows, vec![WindowCommand::Quit]),
            // The camera is off here: nothing to turn off (`tray_action_turns_camera_off`).
            TrayAction::TurnOffCamera => {
                assert!(windows.is_empty());
                assert!(!app.voice.camera.is_on());
            }
            // Quick share does nothing until Game activity plan Task 14; the window stays.
            TrayAction::StreamGame => assert!(windows.is_empty()),
            // A store on its own: the window is shown (it is already) and nothing else; the
            // client brings the account forward or starts adding (multi-instance plan
            // Task 28).
            TrayAction::Account(_) | TrayAction::AddAccount => {
                assert!(
                    windows.iter().all(|window| *window == WindowCommand::Show),
                    "{windows:?}"
                );
            }
            TrayAction::TurnOffTheme => {
                assert_eq!(windows, vec![WindowCommand::TurnOffTheme]);
            }
        }
    }
}

#[test]
fn the_theme_can_be_turned_off_while_the_window_wears_it() {
    let mut app = logged_in();
    let mut worn = |worn| {
        let effects = app.apply(CoreEvent::User(UserAction::Shell(
            ShellAction::CustomTheme(worn),
        )));
        let models = sent(&effects);
        assert!(models.len() <= 1);
        let model = models.into_iter().next();
        model.map(|model| rows(&model.expect("the tray is shown")))
    };
    let mut without = menu(&["Hide Aurora"], &STATUS_ONLINE, &[], &[]);
    without.dedup_by(|a, b| a == "—" && b == "—");
    assert_eq!(
        worn(true).expect("a new menu"),
        menu(
            &["Hide Aurora"],
            &STATUS_ONLINE,
            &[],
            &["Turn off custom theme"]
        )
    );
    assert_eq!(worn(true), None);
    assert_eq!(worn(false), Some(without));
}

#[test]
fn copy_build_info_of_a_development_build() {
    let mut app = logged_in();
    app.apply(CoreEvent::Update(UpdateEvent::Started {
        build: BuildInfo {
            version: None,
            channel: Channel::Stable,
            commit: "fedcba987654".to_owned(),
            platform: None,
        },
        install: InstallCapability::Restart,
        install_location: None,
        now_ms: 1_000,
    }));
    // A development build checks for nothing: "Check for updates" is left out.
    assert_eq!(
        rows(&model(&app)),
        menu(
            &["Hide Aurora"],
            &STATUS_ONLINE,
            &[],
            &["Copy build info"]
        )
    );
    let effects = app.apply(tray(TrayAction::CopyBuildInfo));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Clipboard(ClipboardWrite::Text(text)) if text == "Stable Desktop dev (fedcba987654)"
    )));
}

/// [`logged_in`], its window hidden as both the window (`WindowRequest::Hidden`) and the
/// view (`UserAction::WindowVisible`) report it.
fn hidden() -> App {
    let mut app = logged_in();
    report(&mut app, WindowRequest::Hidden);
    app.apply(CoreEvent::User(UserAction::WindowVisible(false)));
    assert_eq!(rows(&model(&app))[0], "Show Aurora");
    app
}

fn shows(effects: &[Effect]) -> usize {
    window_commands(effects)
        .iter()
        .filter(|command| **command == WindowCommand::Show)
        .count()
}

#[test]
fn tray_lost_while_hidden_shows_window_once() {
    // `D/DesktopTray.ts:594-600`: without a tray, a hidden window is revealed.
    for lost in [
        TrayAvailability::NoHost,
        TrayAvailability::NoWatcher,
        TrayAvailability::Disabled,
    ] {
        let mut app = hidden();
        let effects = app.apply(availability(lost));
        assert_eq!(
            window_commands(&effects),
            vec![WindowCommand::Show],
            "{lost:?}"
        );
        report(&mut app, WindowRequest::Shown);
        assert_eq!(rows(&model_or_hide(&app))[0], "Hide Aurora");
    }

    // A visible window stays as it is; a tray that is there changes nothing.
    let mut app = logged_in();
    assert!(window_commands(&app.apply(availability(TrayAvailability::NoHost))).is_empty());
    app.apply(availability(TrayAvailability::Available));
    report(&mut app, WindowRequest::Hidden);
    assert!(window_commands(&app.apply(availability(TrayAvailability::Available))).is_empty());
}

#[test]
fn tray_icon_turned_off_while_hidden_shows_window_once() {
    let mut app = hidden();
    let effects = app.apply(setting(ShellSettingChange::ShowTrayIcon(false)));
    assert_eq!(window_commands(&effects), vec![WindowCommand::Show]);
    assert_eq!(sent(&effects), vec![None]);
}

#[test]
fn tray_show_clicked_shows_window_once() {
    let mut app = hidden();
    assert!(matches!(
        model(&app).menu.first(),
        Some(TrayItem::Action {
            action: TrayAction::ShowWindow,
            ..
        })
    ));
    let effects = app.apply(tray(TrayAction::ShowWindow));
    assert_eq!(window_commands(&effects), vec![WindowCommand::Show]);
    let effects = app.apply(tray(TrayAction::OpenSettings));
    assert_eq!(shows(&effects), 1);
}

#[test]
fn second_instance_activation_raises_window_once() {
    // `shell::instance` (Task 10) answers a second instance with one `Raise` (un-minimise,
    // show, focus), or `Activate(token)`; neither the tray nor the window rules add a `Show`.
    let mut app = hidden();
    let effects = app.apply(CoreEvent::Shell(ShellEvent::Instance(
        InstanceMessage::Activate { token: None },
    )));
    assert_eq!(window_commands(&effects), vec![WindowCommand::Raise]);
    assert_eq!(shows(&effects), 0);

    let mut app = hidden();
    let token = ActivationToken::new("token");
    let effects = app.apply(CoreEvent::Shell(ShellEvent::Instance(
        InstanceMessage::Activate {
            token: Some(token.clone()),
        },
    )));
    assert_eq!(
        window_commands(&effects),
        vec![WindowCommand::Activate(token)]
    );
}

#[test]
fn close_to_tray_hide_shows_in_the_menu() {
    // "Close to tray" is on by default and the tray is available: a close hides.
    let mut app = logged_in();
    let effects = report(&mut app, WindowRequest::CloseRequested);
    assert_eq!(window_commands(&effects), vec![WindowCommand::Hide]);
    let effects = report(&mut app, WindowRequest::Hidden);
    assert!(window_commands(&effects).is_empty());
    let models = sent(&effects);
    assert_eq!(models.len(), 1, "the menu changed");
    assert_eq!(
        models[0].as_ref().map(|model| rows(model)[0].clone()),
        Some("Show Aurora".to_owned())
    );
    let effects = app.apply(tray(TrayAction::ToggleWindow));
    assert_eq!(window_commands(&effects), vec![WindowCommand::Show]);
}

/// The store's clock fixed at `millis` after the Unix epoch.
fn clock_at(app: &mut App, millis: i64) {
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            fluxer_proto::Timestamp::from_unix_millis(millis).expect("timestamp"),
        ));
}

fn focus(app: &mut App, focused: bool) {
    app.apply(CoreEvent::User(UserAction::WindowFocus(focused)));
}

/// #1545: the icon's click hides a window in front, raises one behind others and shows a
/// hidden or minimised one.
#[test]
fn tray_click_hides_a_front_window_and_raises_one_behind() {
    const T0: i64 = 1_800_000_000_000;
    // Shown and focused: hidden.
    let mut app = logged_in();
    clock_at(&mut app, T0);
    assert!(app.machine.ui.window_focused);
    let effects = app.apply(tray(TrayAction::ToggleWindow));
    assert_eq!(window_commands(&effects), vec![WindowCommand::Hide]);

    // Shown, focus lost long before the click (behind other windows): shown, i.e. raised.
    let mut app = logged_in();
    clock_at(&mut app, T0);
    focus(&mut app, false);
    clock_at(&mut app, T0 + 2_000);
    let effects = app.apply(tray(TrayAction::ToggleWindow));
    assert_eq!(window_commands(&effects), vec![WindowCommand::Show]);
    // The menu's "Hide Flaxative" still hides it.
    assert_eq!(rows(&model(&app))[0], "Hide Aurora");
    let effects = app.apply(tray(TrayAction::HideWindow));
    assert_eq!(window_commands(&effects), vec![WindowCommand::Hide]);

    // Hidden: shown, focused or not.
    report(&mut app, WindowRequest::Hidden);
    let effects = app.apply(tray(TrayAction::ToggleWindow));
    assert_eq!(window_commands(&effects), vec![WindowCommand::Show]);
    report(&mut app, WindowRequest::Shown);

    // Minimised: shown, even with the focus.
    focus(&mut app, true);
    report(&mut app, WindowRequest::Minimized);
    let effects = app.apply(tray(TrayAction::ToggleWindow));
    assert_eq!(window_commands(&effects), vec![WindowCommand::Show]);
}

/// #1545: a click on the tray may take the focus just before it arrives (Windows, some Linux
/// panels): a window that lost it within the grace still counts as in front.
#[test]
fn tray_click_right_after_the_focus_went_hides() {
    const T0: i64 = 1_800_000_000_000;
    let mut app = logged_in();
    clock_at(&mut app, T0);
    focus(&mut app, false);
    clock_at(&mut app, T0 + 100);
    let effects = app.apply(tray(TrayAction::ToggleWindow));
    assert_eq!(window_commands(&effects), vec![WindowCommand::Hide]);

    // A repeated "unfocused" report does not restart the grace.
    let mut app = logged_in();
    clock_at(&mut app, T0);
    focus(&mut app, false);
    clock_at(&mut app, T0 + 1_900);
    focus(&mut app, false);
    clock_at(&mut app, T0 + 2_000);
    let effects = app.apply(tray(TrayAction::ToggleWindow));
    assert_eq!(window_commands(&effects), vec![WindowCommand::Show]);
}

/// The first row of the model, or of the menu a tray would show (the tray may be gone).
fn model_or_hide(app: &App) -> TrayModel {
    tray_model(&flaxative_core::ClientView::solo(app)).unwrap_or_else(|| TrayModel {
        tooltip: String::new(),
        indicator: false,
        appearance: TrayAppearance::Mono,
        menu: vec![TrayItem::Action {
            label: if app.machine.shell.window.shown() {
                "Hide Aurora".to_owned()
            } else {
                "Show Aurora".to_owned()
            },
            action: if app.machine.shell.window.shown() {
                TrayAction::HideWindow
            } else {
                TrayAction::ShowWindow
            },
            enabled: true,
        }],
        accounts: Vec::new(),
    })
}

// ---------------------------------------------------------------------------------------
// The camera (Camera plan, Task 17; spec §12, §16 D9)
// ---------------------------------------------------------------------------------------

/// The user of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);

fn dispatch(app: &mut App, t: &str, d: serde_json::Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn camera(app: &mut App, action: CameraAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Camera(action)))
}

/// [`logged_in`], connected to "Hangout" through the voice reducers (the camera's rules read
/// the real connection).
fn connected() -> App {
    let mut app = logged_in();
    app.apply(CoreEvent::User(UserAction::JoinVoice {
        guild_id: Some(FORKED),
        channel_id: HANGOUT,
    }));
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        serde_json::json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": "amber-kestrel",
            "mute": false,
            "deaf": false,
            "self_mute": false,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
        }),
    );
    let frame: serde_json::Value =
        serde_json::from_str(VOICE_SERVER_UPDATE).expect("voice_server_update fixture");
    dispatch(&mut app, "VOICE_SERVER_UPDATE", frame["d"].clone());
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    app
}

/// [`connected`], the camera turned on (by the shortcut's action: no preview).
fn camera_on() -> App {
    let mut app = connected();
    camera(&mut app, CameraAction::Toggle);
    assert!(app.voice.camera.is_on());
    app
}

#[test]
fn tray_row_only_while_camera_on() {
    let fsi = '\u{2068}';
    let pdi = '\u{2069}';
    let hangout = format!("Disconnect from {fsi}Hangout{pdi}");
    // The menu hosts collapse the separator the empty update group leaves.
    let collapsed = |mut lines: Vec<String>| {
        lines.dedup_by(|a, b| a == "—" && b == "—");
        lines
    };
    let without = collapsed(menu(
        &["Hide Aurora"],
        &STATUS_ONLINE,
        &["Mute microphone", "Deafen", &hangout],
        &[],
    ));
    let with = collapsed(menu(
        &["Hide Aurora"],
        &STATUS_ONLINE,
        &["Mute microphone", "Deafen", "Turn off camera", &hangout],
        &[],
    ));

    // Not on: no row (and never a "Turn on camera" row).
    let mut app = connected();
    assert_eq!(rows(&model(&app)), without);
    // The preview alone holds the capture: the camera is not on, no row.
    camera(&mut app, CameraAction::OpenPreview);
    assert!(app.voice.camera.capture_open());
    assert_eq!(rows(&model(&app)), without);
    camera(&mut app, CameraAction::ClosePreview);

    // On: the row after "Deafen", with its action; the menu is sent again.
    let effects = camera(&mut app, CameraAction::Toggle);
    assert_eq!(rows(&model(&app)), with);
    assert_eq!(sent(&effects).len(), 1, "the menu changed");
    assert!(model(&app).menu.contains(&TrayItem::Action {
        label: "Turn off camera".to_owned(),
        action: TrayAction::TurnOffCamera,
        enabled: true,
    }));

    // Closing to the tray keeps the camera on, and the row (spec §19 Q6).
    let effects = report(&mut app, WindowRequest::CloseRequested);
    assert_eq!(window_commands(&effects), vec![WindowCommand::Hide]);
    report(&mut app, WindowRequest::Hidden);
    assert!(app.voice.camera.is_on());
    assert!(rows(&model(&app)).contains(&"Turn off camera".to_owned()));

    // Off again: the row goes.
    report(&mut app, WindowRequest::Shown);
    camera(&mut app, CameraAction::TurnOff);
    assert_eq!(rows(&model(&app)), without);
}

#[test]
fn tray_action_turns_camera_off() {
    let mut app = camera_on();
    let effects = app.apply(tray(TrayAction::TurnOffCamera));
    assert!(!app.voice.camera.is_on());
    assert!(!app.voice.camera.capture_open());
    // As the button: the capture is stopped.
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Camera(CameraCommand::Stop))),
        "{effects:#?}"
    );
    // The window is not touched.
    assert!(window_commands(&effects).is_empty());
    assert!(!rows(&model(&app)).contains(&"Turn off camera".to_owned()));
    // A second click (a stale menu) changes nothing.
    let effects = app.apply(tray(TrayAction::TurnOffCamera));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Camera(_))),
        "{effects:#?}"
    );
}

#[test]
fn tooltip_suffix() {
    let mut app = connected();
    std::sync::Arc::make_mut(&mut app.machine).shell.badge = BadgeState::None;
    assert_eq!(model(&app).tooltip, "Aurora");
    camera(&mut app, CameraAction::Toggle);
    std::sync::Arc::make_mut(&mut app.machine).shell.badge = BadgeState::None;
    assert_eq!(model(&app).tooltip, "Aurora - Camera on");
    // After the unread badge.
    std::sync::Arc::make_mut(&mut app.machine).shell.badge = BadgeState::Count(12_345);
    assert_eq!(
        model(&app).tooltip,
        "Aurora - Unread messages: 12,345 - Camera on"
    );
    std::sync::Arc::make_mut(&mut app.machine).shell.badge = BadgeState::Dot;
    assert_eq!(
        model(&app).tooltip,
        "Aurora - Unread messages - Camera on"
    );
    camera(&mut app, CameraAction::TurnOff);
    std::sync::Arc::make_mut(&mut app.machine).shell.badge = BadgeState::Dot;
    assert_eq!(model(&app).tooltip, "Aurora - Unread messages");
}

/// Streaming privacy's "Hide personal information" (Settings plan Task 22; spec §11): the
/// tray's tooltip and menu carry no name. A private channel's name (a group DM's, which is
/// often its members' names) gives way to "Disconnect from voice"; a community channel's
/// name stays, and everything returns when streaming privacy is off.
#[test]
fn no_private_channel_name_while_personal_information_is_masked() {
    use flaxative_core::settings::{LocalChange, SettingsAction, StreamerKey};
    let fsi = '\u{2068}';
    let pdi = '\u{2069}';
    let group = Snowflake(1_554_251_000_000_000_000);
    let streaming = |app: &mut App, on: bool| {
        app.apply(CoreEvent::User(UserAction::Settings(
            SettingsAction::Local(LocalChange::Streamer(StreamerKey::Enabled, on)),
        )));
    };
    let mut app = in_voice(None, group, LocalVoiceState::default());
    let event = GatewayEvent::from_dispatch(
        "CHANNEL_CREATE",
        serde_json::json!({"id": group.0.to_string(), "type": 3, "name": "ada and grace", "recipients": []}),
    )
    .expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event));
    let named = format!("Disconnect from {fsi}ada and grace{pdi}");
    assert!(
        rows(&model(&app)).contains(&named),
        "{:?}",
        rows(&model(&app))
    );

    streaming(&mut app, true);
    let masked = model(&app);
    let lines = rows(&masked);
    assert!(
        lines.iter().any(|line| line == "Disconnect from voice"),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("ada")) && !masked.tooltip.contains("ada"),
        "{lines:?} {:?}",
        masked.tooltip
    );

    // A community channel is not a person's: its name stays.
    let mut guild = in_voice(Some(FORKED), HANGOUT, LocalVoiceState::default());
    streaming(&mut guild, true);
    let hangout = format!("Disconnect from {fsi}Hangout{pdi}");
    assert!(rows(&model(&guild)).contains(&hangout));

    streaming(&mut app, false);
    assert!(rows(&model(&app)).contains(&named));
}

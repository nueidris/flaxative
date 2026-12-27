//! Settings → Keybinds → "System-wide shortcuts" and the push-to-talk notices of Voice & video
//! (Desktop shell plan, Task 37; spec §8.3, §8.5), after the original's
//! `SystemShortcutsSection.tsx` (`SystemShortcutsSection`, `SystemShortcutsPushToTalkAlert`)
//! and `keybinds_tab/SystemShortcutRowHint.tsx`: one model test per state of the section, the
//! hints under the rows, the direct input switch, the Windows line, and the notice under the
//! push-to-talk controls. The store is driven through `App::apply` with the fixtures and the
//! portal's answers as the platform back end reports them (`ShellEvent::Portal`).

use flaxative_core::shell::system_shortcuts::{
    KDE_PUSH_TO_TALK_RECOMMENDATION, PanelButton, PanelStyle, SystemShortcutsPanel,
    WINDOWS_ELEVATED_NOTE, WINDOWS_NONE, WINDOWS_ON,
};
use flaxative_core::shell::{
    Desktop, Env, PortalBindOutcome, PortalConsent, PortalShortcut, PortalState, PortalSupport,
    PortalUpdate, SessionType, ShellEvent, ShortcutAction,
};
use flaxative_core::voice::{TransmitMode, VoiceSettingChange};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, LocalSettings, PersistResult, SettingsTab, UserAction,
};
use flaxative_ui::screens::settings::system_shortcuts::{self, PttNotice};
use flaxative_ui::screens::settings::voice_video::{self, processing};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel};
use fluxer_proto::GatewayEvent;
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The original's strings (`SystemShortcutsSection.tsx`, `SystemShortcutRowHint.tsx`), with
/// `{productName}` as Flaxative.
const NOT_SET_UP: &str = "Aurora can ask your desktop to run its shortcuts while Aurora is not focused. Your desktop asks you to confirm and lets you pick the keys.";
const WAITING: &str = "Waiting for your desktop…";
const BOUND: &str = "Your desktop runs these shortcuts even while Aurora is not focused.";
const KDE_INSTRUCTIONS: &str =
    "To change the keys, go to System Settings > Keyboard > Shortcuts > Aurora.";
const DECLINED: &str = "Your desktop didn't set up system-wide shortcuts.";
const UNSUPPORTED: &str = "This desktop doesn't offer system-wide shortcuts. Shortcuts still work while Aurora is focused.";
const ERROR: &str = "System-wide shortcuts could not be set up.";
const RECONNECTING: &str = "Reconnecting to your desktop…";
const HYPRLAND_BOUND: &str = "Aurora registered its shortcuts with Hyprland. Bind them in your Hyprland config to use them while Aurora is not focused.";
const DIRECT_INPUT: &str = "Use direct input device access";
const PTT_NOT_SET_UP: &str =
    "Push-to-talk only works while Aurora is focused until you set up system-wide shortcuts.";

/// Logged in as charlie with the local settings (portal consent `consent`) loaded, Settings
/// → `tab` open.
fn logged_in(consent: PortalConsent, tab: SettingsTab) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    let mut settings = LocalSettings::new(Uuid::nil(), "token".to_owned());
    settings.shell.portal_consent = consent;
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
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
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(tab))));
    app
}

fn shell(app: &mut App, event: ShellEvent) {
    app.apply(CoreEvent::Shell(event));
}

fn wayland(desktop: Desktop) -> Env {
    Env {
        portal: PortalSupport::V2,
        ..Env::linux(SessionType::Wayland, desktop)
    }
}

/// The portal session opened on `desktop` (Wayland, version 2, the app id registered).
fn portal_opened(consent: PortalConsent, desktop: Desktop, tab: SettingsTab) -> App {
    let mut app = logged_in(consent, tab);
    shell(&mut app, ShellEvent::Environment(wayland(desktop)));
    shell(
        &mut app,
        ShellEvent::Portal(PortalUpdate::Opened {
            version: 2,
            registered: true,
            listed: Vec::new(),
        }),
    );
    app
}

/// The portal bound on `desktop` with `trigger` for push-to-talk and nothing for the others.
fn bound(desktop: Desktop, trigger: &str, tab: SettingsTab) -> App {
    let mut app = portal_opened(PortalConsent::Granted, desktop, tab);
    assert_eq!(
        app.machine.shell.system_shortcuts.portal.state,
        PortalState::Binding
    );
    bind(
        &mut app,
        PortalBindOutcome::Bound(vec![ptt_trigger(trigger)]),
    );
    app
}

fn ptt_trigger(trigger: &str) -> PortalShortcut {
    PortalShortcut {
        action: ShortcutAction::PushToTalk,
        trigger: Some(trigger.to_owned()),
    }
}

fn bind(app: &mut App, outcome: PortalBindOutcome) {
    shell(app, ShellEvent::Portal(PortalUpdate::Bind(outcome)));
}

/// What the settings screen makes of `message`, applied to the store; a copy is returned.
fn act(app: &mut App, message: Message) -> Option<String> {
    match settings::update(message, app) {
        Outcome::Action(action) => {
            app.apply(CoreEvent::User(action));
        }
        Outcome::Actions(actions) => {
            for action in actions {
                app.apply(CoreEvent::User(action));
            }
        }
        Outcome::Copy(text) => return Some(text),
        Outcome::None => {}
        other => panic!("unexpected outcome {other:?}"),
    }
    None
}

/// The page's panels, by kind.
fn kinds(app: &App) -> Vec<&'static str> {
    settings::model(app)
        .panels
        .iter()
        .map(|panel| match panel {
            Panel::Keybinds(_) => "custom",
            Panel::SystemShortcuts(_) => "system",
            Panel::DefaultShortcuts(_) => "defaults",
            Panel::Placeholder {
                section: Some(settings::keybinds::MISSING_CONTROLS),
                ..
            } => "missing-controls",
            Panel::Placeholder { .. } => "unexpected-placeholder",
            _ => "other",
        })
        .collect()
}

/// The "System-wide shortcuts" panel of the Keybinds page.
fn section(app: &App) -> SystemShortcutsPanel {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::SystemShortcuts(panel) => Some(*panel),
            _ => None,
        })
        .expect("the System-wide shortcuts panel")
}

/// The push-to-talk details of Voice & video.
fn ptt_details(app: &App) -> processing::PttDetails {
    let model = settings::model(app);
    let voice = model
        .panels
        .iter()
        .find_map(|panel| match panel {
            Panel::VoiceVideo(voice) => Some(voice.clone()),
            _ => None,
        })
        .expect("the voice panel");
    voice
        .processing
        .ptt
        .and_then(|ptt| ptt.details)
        .expect("push-to-talk on")
}

fn push_to_talk(app: &mut App) {
    app.apply(CoreEvent::User(UserAction::SetVoiceSetting(
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    )));
}

#[test]
fn nothing_before_the_environment_is_known() {
    let app = logged_in(PortalConsent::Unset, SettingsTab::Keybinds);
    assert_eq!(system_shortcuts::model(&app), None);
    assert_eq!(kinds(&app), ["custom", "defaults", "missing-controls"]);
}

#[test]
fn not_set_up_offers_set_up() {
    let mut app = portal_opened(
        PortalConsent::Unset,
        Desktop::Kde { major: 6 },
        SettingsTab::Keybinds,
    );
    // Between the custom list and the defaults, as `KeybindsTab.tsx`.
    assert_eq!(
        kinds(&app),
        ["custom", "system", "defaults", "missing-controls"]
    );
    let panel = section(&app);
    let portal = panel.portal.expect("the portal's part");
    assert_eq!(portal.style, PanelStyle::Alert);
    assert_eq!(portal.title, "System-wide shortcuts");
    assert_eq!(portal.body, NOT_SET_UP);
    assert_eq!(portal.buttons, [PanelButton::SetUp]);
    assert_eq!(PanelButton::SetUp.label(), "Set up");

    // "Set up" asks the desktop: the section waits.
    act(
        &mut app,
        Message::SystemShortcuts(system_shortcuts::Message::Button(PanelButton::SetUp)),
    );
    assert_eq!(
        app.machine.shell.system_shortcuts.portal.state,
        PortalState::Binding
    );
    let portal = section(&app).portal.expect("the portal's part");
    assert_eq!(portal.style, PanelStyle::Section);
    assert!(portal.busy);
    assert_eq!(portal.body, WAITING);
    assert!(portal.buttons.is_empty());
}

#[test]
fn bound_kde_lists_the_triggers_and_hints_the_rows() {
    let mut app = bound(Desktop::Kde { major: 6 }, "F8", SettingsTab::Keybinds);
    let portal = section(&app).portal.expect("the portal's part");
    assert_eq!(portal.style, PanelStyle::Section);
    assert_eq!(portal.body, BOUND);
    assert_eq!(portal.buttons, [PanelButton::ChangeInSystemSettings]);
    assert_eq!(
        PanelButton::ChangeInSystemSettings.label(),
        "Change in system settings"
    );
    let rows: Vec<(ShortcutAction, Option<&str>)> = portal
        .rows
        .iter()
        .map(|row| (row.action, row.trigger.as_deref()))
        .collect();
    assert_eq!(
        rows,
        [
            (ShortcutAction::ToggleMute, None),
            (ShortcutAction::ToggleDeafen, None),
            (ShortcutAction::PushToTalk, Some("F8")),
            (ShortcutAction::PushToMute, None),
            (ShortcutAction::ToggleVoiceActivity, None),
            (ShortcutAction::Disconnect, None),
            (ShortcutAction::VoiceToggleCamera, None),
            (ShortcutAction::ToggleOverlay, None),
            (ShortcutAction::QuickShareGame, None),
        ]
    );
    assert_eq!(portal.notes[0], KDE_INSTRUCTIONS);
    assert!(portal.hyprland.is_none());

    // The custom list's rows: "System-wide: F8" under push-to-talk, "not assigned" under
    // the other global-capable ones, nothing under the others.
    let custom = settings::model(&app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::Keybinds(model) => Some(*model),
            _ => None,
        })
        .expect("custom shortcuts");
    for row in &custom.rows {
        let hint = row.hint.as_ref();
        if !row.action.global_capable() {
            assert!(hint.is_none(), "{:?}", row.action);
            continue;
        }
        let hint = hint.expect("a hint");
        assert_eq!(hint.focused, "Works while Aurora is focused");
        let expected = if row.action == ShortcutAction::PushToTalk {
            "System-wide: F8"
        } else {
            "System-wide: not assigned"
        };
        assert_eq!(hint.trigger.as_deref(), Some(expected), "{:?}", row.action);
    }
    let ptt = custom
        .rows
        .iter()
        .find(|row| row.action == ShortcutAction::PushToTalk)
        .and_then(|row| row.hint.clone())
        .expect("push-to-talk hint");
    assert_eq!(
        ptt.extra_modifiers,
        Some(
            "Holding Shift, Ctrl or Alt blocks this shortcut. Add alternates in your system settings."
        )
    );

    // "Change in system settings" asks the desktop's dialog.
    act(
        &mut app,
        Message::SystemShortcuts(system_shortcuts::Message::Button(
            PanelButton::ChangeInSystemSettings,
        )),
    );
}

#[test]
fn bound_kde_with_a_readable_keyboard_recommends_direct_input() {
    let mut app = logged_in(PortalConsent::Granted, SettingsTab::Keybinds);
    shell(
        &mut app,
        ShellEvent::Environment(Env {
            keyboard_readable: true,
            ..wayland(Desktop::Kde { major: 6 })
        }),
    );
    shell(
        &mut app,
        ShellEvent::Portal(PortalUpdate::Opened {
            version: 2,
            registered: true,
            listed: Vec::new(),
        }),
    );
    bind(&mut app, PortalBindOutcome::Bound(vec![ptt_trigger("F8")]));
    let panel = section(&app);
    let portal = panel.portal.expect("the portal's part");
    assert!(
        portal
            .notes
            .iter()
            .any(|note| note == KDE_PUSH_TO_TALK_RECOMMENDATION),
        "{:?}",
        portal.notes
    );
    let switch = panel.direct_input.expect("the switch");
    assert_eq!(switch.label, DIRECT_INPUT);
    assert!(!switch.on);
}

#[test]
fn declined_on_gnome_offers_try_again() {
    let mut app = portal_opened(
        PortalConsent::Granted,
        Desktop::Gnome,
        SettingsTab::Keybinds,
    );
    bind(&mut app, PortalBindOutcome::Denied);
    let portal = section(&app).portal.expect("the portal's part");
    assert_eq!(portal.style, PanelStyle::Alert);
    assert_eq!(portal.body, DECLINED);
    assert_eq!(portal.buttons, [PanelButton::TryAgain]);
    assert_eq!(PanelButton::TryAgain.label(), "Try again");
    act(
        &mut app,
        Message::SystemShortcuts(system_shortcuts::Message::Button(PanelButton::TryAgain)),
    );
    assert_eq!(
        app.machine.shell.system_shortcuts.portal.state,
        PortalState::Binding
    );
}

#[test]
fn unsupported_offers_check_again() {
    let mut app = portal_opened(
        PortalConsent::Granted,
        Desktop::Kde { major: 6 },
        SettingsTab::Keybinds,
    );
    bind(&mut app, PortalBindOutcome::Denied);
    let portal = section(&app).portal.expect("the portal's part");
    assert_eq!(portal.style, PanelStyle::Alert);
    assert_eq!(portal.body, UNSUPPORTED);
    assert_eq!(portal.buttons, [PanelButton::CheckAgain]);
    assert_eq!(PanelButton::CheckAgain.label(), "Check again");
    act(
        &mut app,
        Message::SystemShortcuts(system_shortcuts::Message::Button(PanelButton::CheckAgain)),
    );
    assert_eq!(
        app.machine.shell.system_shortcuts.portal.state,
        PortalState::Probing
    );
}

#[test]
fn error_offers_try_again() {
    let mut app = portal_opened(
        PortalConsent::Granted,
        Desktop::Other,
        SettingsTab::Keybinds,
    );
    bind(&mut app, PortalBindOutcome::Failed);
    let portal = section(&app).portal.expect("the portal's part");
    assert_eq!(portal.style, PanelStyle::Alert);
    assert_eq!(portal.body, ERROR);
    assert_eq!(portal.buttons, [PanelButton::TryAgain]);
}

#[test]
fn reconnecting_waits() {
    let mut app = portal_opened(PortalConsent::Unset, Desktop::Other, SettingsTab::Keybinds);
    std::sync::Arc::make_mut(&mut app.machine)
        .shell
        .system_shortcuts
        .portal
        .state = PortalState::Reconnecting;
    let portal = section(&app).portal.expect("the portal's part");
    assert!(portal.busy);
    assert_eq!(portal.body, RECONNECTING);
    assert!(portal.buttons.is_empty());
}

#[test]
fn hyprland_lines_are_copied() {
    let mut app = bound(Desktop::Hyprland, "F8", SettingsTab::Keybinds);
    let portal = section(&app).portal.expect("the portal's part");
    assert_eq!(portal.body, HYPRLAND_BOUND);
    assert!(portal.rows.is_empty(), "Hyprland lists no keys");
    let lines = portal.hyprland.expect("the config lines");
    assert_eq!(lines.lua_label, "hyprland.lua (Hyprland 0.55 and later)");
    assert_eq!(lines.conf_label, "hyprland.conf (before Hyprland 0.55)");
    assert_eq!(lines.copy, "Copy lines");
    assert!(
        lines
            .lua
            .starts_with("hl.bind(\"KEY\", hl.dsp.global(\"flaxative:"),
        "{}",
        lines.lua
    );
    assert!(lines.conf.starts_with("bind = , KEY, global, flaxative:"));
    let copied = act(
        &mut app,
        Message::SystemShortcuts(system_shortcuts::Message::Copy(lines.conf.clone())),
    );
    assert_eq!(copied.as_deref(), Some(lines.conf.as_str()));
}

#[test]
fn direct_input_switch_is_the_setting() {
    let mut app = logged_in(PortalConsent::Unset, SettingsTab::Keybinds);
    shell(
        &mut app,
        ShellEvent::Environment(Env {
            keyboard_readable: true,
            ..Env::linux(SessionType::X11, Desktop::Other)
        }),
    );
    let panel = section(&app);
    assert!(panel.portal.is_none(), "X11 has no portal");
    let switch = panel.direct_input.expect("the switch");
    assert_eq!(switch.label, DIRECT_INPUT);
    assert_eq!(
        switch.description,
        "Lets Aurora read your keyboard directly. Your system already allows this."
    );
    assert!(!switch.on);
    act(
        &mut app,
        Message::SystemShortcuts(system_shortcuts::Message::DirectInput(true)),
    );
    assert!(
        app.machine
            .settings
            .as_ref()
            .is_some_and(|settings| settings.shell.direct_input)
    );
    assert!(section(&app).direct_input.expect("the switch").on);
}

#[test]
fn windows_is_one_line() {
    let mut app = logged_in(PortalConsent::Unset, SettingsTab::Keybinds);
    shell(&mut app, ShellEvent::Environment(Env::windows()));
    let panel = section(&app);
    let line = panel.windows.expect("the Windows line");
    // The defaults have global combos, so the hook was asked for; until it reports, the
    // line follows what the store asked.
    assert!(
        line.state == WINDOWS_NONE || line.state == WINDOWS_ON,
        "{}",
        line.state
    );
    assert_eq!(line.note, WINDOWS_ELEVATED_NOTE);
    assert!(panel.portal.is_none());
    assert!(panel.direct_input.is_none());
}

#[test]
fn ptt_notice_under_push_to_talk() {
    // Push-to-talk off: nothing.
    let mut app = portal_opened(
        PortalConsent::Unset,
        Desktop::Gnome,
        SettingsTab::VoiceVideo,
    );
    assert!(
        settings::model(&app)
            .panels
            .iter()
            .any(|panel| matches!(panel, Panel::VoiceVideo(voice) if voice.processing.ptt.as_ref().is_some_and(|ptt| ptt.details.is_none())))
    );

    // On, not set up: the notice with "Set up", and the hint under the key.
    push_to_talk(&mut app);
    let details = ptt_details(&app);
    let notice: PttNotice = details.notice.clone().expect("the notice");
    assert_eq!(notice.text, PTT_NOT_SET_UP);
    assert_eq!(notice.buttons, [PanelButton::SetUp]);
    assert!(notice.hyprland.is_none());
    let hint = details.hint.expect("the hint under the key");
    assert_eq!(
        hint.focused,
        "This key works while Aurora is focused. Your desktop sets the system-wide key, under Shortcuts > System-wide shortcuts."
    );
    assert_eq!(hint.trigger, None, "not bound yet");

    // "Set up" from the notice asks the desktop.
    act(
        &mut app,
        Message::Voice(voice_video::Message::SystemShortcuts(
            system_shortcuts::Message::Button(PanelButton::SetUp),
        )),
    );
    assert_eq!(
        app.machine.shell.system_shortcuts.portal.state,
        PortalState::Binding
    );
    let notice = ptt_details(&app).notice.expect("the notice");
    assert_eq!(notice.text, WAITING);
    assert!(notice.buttons.is_empty());

    // Bound with a key: no notice on GNOME for a bare key.
    bind(&mut app, PortalBindOutcome::Bound(vec![ptt_trigger("F8")]));
    assert_eq!(ptt_details(&app).notice, None);

    // A combination on GNOME: the hold warning.
    shell(
        &mut app,
        ShellEvent::Portal(PortalUpdate::Triggers(vec![ptt_trigger("Ctrl+F8")])),
    );
    let notice = ptt_details(&app).notice.expect("the GNOME hold warning");
    assert_eq!(
        notice.text,
        "For push-to-talk, use a single key without Ctrl, Alt or Shift. With a combination, let go of the main key first or the microphone can stay on."
    );
}

#[test]
fn ptt_notice_unassigned_offers_the_dialog_and_hyprland_its_line() {
    let mut app = portal_opened(
        PortalConsent::Granted,
        Desktop::Kde { major: 6 },
        SettingsTab::VoiceVideo,
    );
    push_to_talk(&mut app);
    bind(&mut app, PortalBindOutcome::Bound(Vec::new()));
    let notice = ptt_details(&app).notice.expect("the notice");
    assert_eq!(
        notice.text,
        "Push-to-talk has no system-wide key yet. To set one, go to System Settings > Keyboard > Shortcuts > Aurora."
    );
    assert_eq!(notice.buttons, [PanelButton::ChangeInSystemSettings]);

    let mut app = bound(Desktop::Hyprland, "F8", SettingsTab::VoiceVideo);
    push_to_talk(&mut app);
    let notice = ptt_details(&app).notice.expect("the notice");
    assert!(
        notice
            .text
            .starts_with("Push-to-talk works outside Aurora only after")
    );
    let lines = notice.hyprland.expect("the push-to-talk line");
    assert_eq!(
        lines.conf,
        "bind = , KEY, global, flaxative:voice_push_to_talk"
    );
    let copied = act(
        &mut app,
        Message::Voice(voice_video::Message::SystemShortcuts(
            system_shortcuts::Message::Copy(lines.lua.clone()),
        )),
    );
    assert_eq!(copied, Some(lines.lua));
}

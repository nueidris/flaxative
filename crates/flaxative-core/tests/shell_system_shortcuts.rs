//! System-wide shortcuts (Desktop shell plan, Task 12; spec §8.3, §8.5): the back end per
//! environment (`D/GlobalShortcutsEngine.ts:376-398`), when one runs, the portal's state
//! machine (`D/LinuxGlobalShortcutsPortal.ts`) and the section's strings
//! (`SystemShortcutsSection.tsx`, `SystemShortcutRowHint.tsx`), driven through `App::apply`.

use std::time::Duration;

use flaxative_core::shell::system_shortcuts::{
    self, HintPlace, KDE_PUSH_TO_TALK_RECOMMENDATION, NOT_ASSIGNED, PanelButton, PanelStyle,
    PortalError, PortalTriggers, WINDOWS_ELEVATED_NOTE, WINDOWS_NONE, WINDOWS_ON, choose_backend,
};
use flaxative_core::shell::{
    BackendFailure, BackendKind, BackendStatus, Desktop, Env, InputHookMode, KeyCombo,
    KeybindAction, PortalBindOutcome, PortalConsent, PortalLoss, PortalOpenFailure, PortalShortcut,
    PortalState, PortalSupport, PortalUpdate, SessionType, ShellAction, ShellCommand, ShellEvent,
    ShellSettingChange, ShortcutAction, ShortcutsCommand, SystemShortcutsAction,
};
use flaxative_core::voice::{TransmitMode, VoiceSettingChange};
use flaxative_core::{
    App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistResult, UserAction,
};
use url::Url;
use uuid::Uuid;

// ---------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------

fn loaded_with(change: impl FnOnce(&mut LocalSettings)) -> App {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned());
    change(&mut settings);
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    app
}

fn loaded() -> App {
    loaded_with(|_| {})
}

fn consent(consent: PortalConsent) -> App {
    loaded_with(|settings| settings.shell.portal_consent = consent)
}

fn shell(app: &mut App, event: ShellEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Shell(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn button(app: &mut App, action: SystemShortcutsAction) -> Vec<Effect> {
    user(app, UserAction::Shell(ShellAction::SystemShortcuts(action)))
}

fn keybind(app: &mut App, action: KeybindAction) -> Vec<Effect> {
    user(app, UserAction::Shell(ShellAction::Keybind(action)))
}

fn portal(app: &mut App, update: PortalUpdate) -> Vec<Effect> {
    shell(app, ShellEvent::Portal(update))
}

/// The shortcut commands among the effects, in order.
fn commands(effects: &[Effect]) -> Vec<ShortcutsCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Shell(ShellCommand::Shortcuts(command)) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

/// The commands other than the bindings sent along with the portal's start.
fn asks(effects: &[Effect]) -> Vec<ShortcutsCommand> {
    commands(effects)
        .into_iter()
        .filter(|command| !matches!(command, ShortcutsCommand::SetBindings(_)))
        .collect()
}

/// The timers the effects start, as `(id, after)`.
fn timers(effects: &[Effect]) -> Vec<(flaxative_core::TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn state(app: &App) -> &PortalState {
    &app.machine.shell.system_shortcuts.portal.state
}

fn stored_consent(app: &App) -> PortalConsent {
    app.machine
        .settings
        .as_ref()
        .expect("settings")
        .shell
        .portal_consent
}

const fn kde() -> Desktop {
    Desktop::Kde { major: 6 }
}

fn wayland(desktop: Desktop, portal: PortalSupport) -> Env {
    Env {
        portal,
        ..Env::linux(SessionType::Wayland, desktop)
    }
}

fn listed(pairs: &[(ShortcutAction, Option<&str>)]) -> Vec<PortalShortcut> {
    pairs
        .iter()
        .map(|(action, trigger)| PortalShortcut {
            action: *action,
            trigger: trigger.map(str::to_owned),
        })
        .collect()
}

fn opened(version: u32, shortcuts: &[(ShortcutAction, Option<&str>)]) -> PortalUpdate {
    PortalUpdate::Opened {
        version,
        registered: true,
        listed: listed(shortcuts),
    }
}

const GLOBAL: [ShortcutAction; 9] = [
    ShortcutAction::ToggleMute,
    ShortcutAction::ToggleDeafen,
    ShortcutAction::PushToTalk,
    ShortcutAction::PushToMute,
    ShortcutAction::ToggleVoiceActivity,
    ShortcutAction::Disconnect,
    ShortcutAction::VoiceToggleCamera,
    ShortcutAction::ToggleOverlay,
    ShortcutAction::QuickShareGame,
];

fn all_listed(trigger: Option<&str>) -> Vec<(ShortcutAction, Option<&str>)> {
    GLOBAL.iter().map(|action| (*action, trigger)).collect()
}

/// A store on this environment whose portal session opened.
fn portal_open(app: &mut App, env: Env, version: u32) -> Vec<Effect> {
    let started = shell(app, ShellEvent::Environment(env));
    assert_eq!(
        asks(&started),
        vec![ShortcutsCommand::Start(BackendKind::Portal)]
    );
    portal(app, opened(version, &[]))
}

/// A store bound on KDE (consent granted, version 2) with these triggers.
fn bound(env: Env, triggers: &[(ShortcutAction, Option<&str>)]) -> App {
    let mut app = consent(PortalConsent::Granted);
    let effects = portal_open(&mut app, env, 2);
    assert_eq!(asks(&effects), vec![ShortcutsCommand::PortalBind]);
    portal(
        &mut app,
        PortalUpdate::Bind(PortalBindOutcome::Bound(listed(triggers))),
    );
    assert!(matches!(state(&app), PortalState::Bound { .. }));
    app
}

// ---------------------------------------------------------------------------------------
// Back end per environment
// ---------------------------------------------------------------------------------------

#[test]
fn backend_per_env() {
    let x11 = Env::linux(SessionType::X11, Desktop::Other);
    let with = |env: Env, change: &dyn Fn(&mut Env)| {
        let mut env = env;
        change(&mut env);
        env
    };
    let readable = |env: &mut Env| {
        env.direct_input = true;
        env.keyboard_readable = true;
    };
    let cases: Vec<(&str, Env, BackendKind)> = vec![
        ("windows", Env::windows(), BackendKind::HookWindows),
        (
            "windows ignores --input-hook off",
            with(Env::windows(), &|env| env.input_hook = InputHookMode::Off),
            BackendKind::HookWindows,
        ),
        ("x11", x11, BackendKind::XRecord),
        (
            "x11 off",
            with(x11, &|env| env.input_hook = InputHookMode::Off),
            BackendKind::None,
        ),
        (
            "x11 native",
            with(x11, &|env| env.input_hook = InputHookMode::Native),
            BackendKind::XRecord,
        ),
        ("x11 direct input", with(x11, &readable), BackendKind::Evdev),
        (
            "x11 direct input unreadable",
            with(x11, &|env| env.direct_input = true),
            BackendKind::XRecord,
        ),
        (
            "readable without the switch",
            with(x11, &|env| env.keyboard_readable = true),
            BackendKind::XRecord,
        ),
        (
            "--input-hook evdev, readable",
            with(x11, &|env| {
                env.input_hook = InputHookMode::Evdev;
                env.keyboard_readable = true;
            }),
            BackendKind::Evdev,
        ),
        (
            "direct input with --input-hook native",
            with(x11, &|env| {
                readable(env);
                env.input_hook = InputHookMode::Native;
            }),
            BackendKind::XRecord,
        ),
        (
            "kde v2",
            wayland(kde(), PortalSupport::V2),
            BackendKind::Portal,
        ),
        (
            "gnome v1",
            wayland(Desktop::Gnome, PortalSupport::V1),
            BackendKind::Portal,
        ),
        (
            "portal not looked at",
            wayland(Desktop::Other, PortalSupport::Unknown),
            BackendKind::Portal,
        ),
        (
            "hyprland",
            wayland(Desktop::Hyprland, PortalSupport::V1),
            BackendKind::Portal,
        ),
        (
            "no portal (sway)",
            wayland(Desktop::Other, PortalSupport::Absent),
            BackendKind::None,
        ),
        (
            "plasma 5",
            wayland(Desktop::Kde { major: 5 }, PortalSupport::V1),
            BackendKind::None,
        ),
        (
            "wayland native",
            with(wayland(kde(), PortalSupport::V2), &|env| {
                env.input_hook = InputHookMode::Native;
            }),
            BackendKind::None,
        ),
        (
            "wayland direct input",
            with(wayland(Desktop::Other, PortalSupport::Absent), &readable),
            BackendKind::Evdev,
        ),
        (
            "wayland --input-hook evdev unreadable",
            with(wayland(kde(), PortalSupport::V2), &|env| {
                env.input_hook = InputHookMode::Evdev;
            }),
            BackendKind::Portal,
        ),
        (
            "xwayland",
            Env {
                portal: PortalSupport::V2,
                ..Env::linux(SessionType::XWayland, kde())
            },
            BackendKind::Portal,
        ),
        (
            "xwayland without portal never records",
            Env {
                portal: PortalSupport::Absent,
                ..Env::linux(SessionType::XWayland, Desktop::Other)
            },
            BackendKind::None,
        ),
    ];
    for (name, env, expected) in cases {
        assert_eq!(choose_backend(&env), expected, "{name}");
    }
}

#[test]
fn stored_settings_choose_where_no_option_was_given() {
    let x11 = Env {
        keyboard_readable: true,
        ..Env::linux(SessionType::X11, Desktop::Other)
    };
    let mut app = loaded();
    let effects = shell(&mut app, ShellEvent::Environment(x11));
    assert_eq!(
        asks(&effects),
        [ShortcutsCommand::Start(BackendKind::XRecord)]
    );
    // The switch moves to direct input.
    let effects = user(
        &mut app,
        UserAction::Shell(ShellAction::SetSetting(ShellSettingChange::DirectInput(
            true,
        ))),
    );
    assert_eq!(
        asks(&effects),
        [
            ShortcutsCommand::Stop,
            ShortcutsCommand::Start(BackendKind::Evdev)
        ]
    );
    // The stored mode applies without `--input-hook`.
    let effects = user(
        &mut app,
        UserAction::Shell(ShellAction::SetSetting(ShellSettingChange::InputHook(
            InputHookMode::Off,
        ))),
    );
    assert_eq!(asks(&effects), [ShortcutsCommand::Stop]);
    assert_eq!(system_shortcuts::wanted_backend(&app), BackendKind::None);
}

#[test]
fn no_backend_without_bindings_or_recorder() {
    let mut app = loaded();
    // Nothing before the environment is known.
    assert_eq!(system_shortcuts::wanted_backend(&app), BackendKind::None);
    // The defaults: Ctrl+Shift+M, Ctrl+Shift+D and Ctrl+Shift+O are global.
    let effects = shell(
        &mut app,
        ShellEvent::Environment(Env::linux(SessionType::X11, Desktop::Other)),
    );
    assert_eq!(
        asks(&effects),
        [ShortcutsCommand::Start(BackendKind::XRecord)]
    );
    keybind(
        &mut app,
        KeybindAction::SetGlobal(ShortcutAction::ToggleMute, 0, false),
    );
    keybind(
        &mut app,
        KeybindAction::SetGlobal(ShortcutAction::ToggleDeafen, 0, false),
    );
    let effects = keybind(
        &mut app,
        KeybindAction::SetGlobal(ShortcutAction::ToggleOverlay, 0, false),
    );
    assert_eq!(asks(&effects), [ShortcutsCommand::Stop]);
    // An in-window binding does not start it.
    let effects = keybind(
        &mut app,
        KeybindAction::Record(ShortcutAction::ToggleSoundboard),
    );
    assert_eq!(
        asks(&effects),
        [
            ShortcutsCommand::Start(BackendKind::XRecord),
            ShortcutsCommand::Capture(true)
        ],
        "the recorder runs the hook"
    );
    let effects = keybind(&mut app, KeybindAction::CancelRecord);
    assert_eq!(asks(&effects), [ShortcutsCommand::Stop]);
    // A global push-to-talk key starts it again.
    let effects = keybind(&mut app, KeybindAction::Record(ShortcutAction::PushToTalk));
    assert_eq!(
        asks(&effects),
        [
            ShortcutsCommand::Start(BackendKind::XRecord),
            ShortcutsCommand::Capture(true)
        ]
    );
    let effects = keybind(
        &mut app,
        KeybindAction::Captured(KeyCombo {
            code: Some("KeyV".to_owned()),
            key: "v".to_owned(),
            global: true,
            ..KeyCombo::default()
        }),
    );
    assert_eq!(asks(&effects), [ShortcutsCommand::Capture(false)]);
    assert_eq!(system_shortcuts::wanted_backend(&app), BackendKind::XRecord);
    // A back end's reports are kept while one was asked for.
    let failed = BackendStatus::Failed {
        kind: BackendKind::XRecord,
        failure: BackendFailure::StartFailed,
    };
    shell(&mut app, ShellEvent::Backend(failed));
    assert_eq!(app.machine.shell.backend, Some(failed));
    // The portal does not wait for a binding: the desktop holds its keys.
    let mut app = loaded();
    for action in [
        ShortcutAction::ToggleMute,
        ShortcutAction::ToggleDeafen,
        ShortcutAction::ToggleOverlay,
    ] {
        keybind(&mut app, KeybindAction::SetGlobal(action, 0, false));
    }
    let effects = shell(
        &mut app,
        ShellEvent::Environment(wayland(kde(), PortalSupport::V2)),
    );
    assert_eq!(
        asks(&effects),
        [ShortcutsCommand::Start(BackendKind::Portal)]
    );
    assert_eq!(
        commands(&effects).last(),
        Some(&ShortcutsCommand::SetBindings(Vec::new()))
    );
}

#[test]
fn reports_without_a_backend_are_ignored() {
    let mut app = loaded();
    shell(
        &mut app,
        ShellEvent::Backend(BackendStatus::Started(BackendKind::Evdev)),
    );
    assert_eq!(app.machine.shell.backend, None);
    let effects = portal(&mut app, opened(2, &[]));
    assert!(effects.is_empty());
    assert_eq!(state(&app), &PortalState::Unknown);
}

// ---------------------------------------------------------------------------------------
// The portal's state machine
// ---------------------------------------------------------------------------------------

/// One step of a transition case: what happens, and the state and requests after it.
enum Do {
    Update(PortalUpdate),
    Press(SystemShortcutsAction),
    /// The machine's timer fires.
    Fire,
}

#[test]
fn portal_transitions() {
    use PortalState as S;
    use ShortcutsCommand as C;
    let bound_all = || PortalUpdate::Bind(PortalBindOutcome::Bound(listed(&all_listed(None))));
    type Case = (
        &'static str,
        PortalConsent,
        Desktop,
        Vec<(Do, PortalState, Vec<ShortcutsCommand>)>,
    );
    let start = || vec![C::Start(BackendKind::Portal)];
    let cases: Vec<Case> = vec![
        (
            "unset: not set up, then set up and bound",
            PortalConsent::Unset,
            kde(),
            vec![
                (Do::Update(opened(2, &[])), S::NotSetUp, vec![]),
                (
                    Do::Press(SystemShortcutsAction::SetUp),
                    S::Binding,
                    vec![C::PortalBind],
                ),
                (
                    Do::Update(PortalUpdate::Bind(PortalBindOutcome::Bound(listed(&[(
                        ShortcutAction::ToggleMute,
                        Some("Ctrl+Shift+M"),
                    )])))),
                    S::Bound {
                        triggers: PortalTriggers::from_listed(&listed(&[(
                            ShortcutAction::ToggleMute,
                            Some("Ctrl+Shift+M"),
                        )])),
                    },
                    vec![],
                ),
            ],
        ),
        (
            "declined stays declined until Try again",
            PortalConsent::Declined,
            kde(),
            vec![
                (Do::Update(opened(2, &[])), S::Declined, vec![]),
                (
                    Do::Press(SystemShortcutsAction::SetUp),
                    S::Binding,
                    vec![C::PortalBind],
                ),
                (
                    Do::Update(PortalUpdate::Bind(PortalBindOutcome::Cancelled)),
                    S::Declined,
                    vec![],
                ),
            ],
        ),
        (
            "granted, version 2: binds at start",
            PortalConsent::Granted,
            kde(),
            vec![
                (Do::Update(opened(2, &[])), S::Binding, vec![C::PortalBind]),
                (
                    Do::Update(bound_all()),
                    S::Bound {
                        triggers: PortalTriggers::default(),
                    },
                    vec![],
                ),
            ],
        ),
        (
            "granted, version 1, every action listed: bound without a dialog",
            PortalConsent::Granted,
            Desktop::Gnome,
            vec![(
                Do::Update(opened(1, &all_listed(None))),
                S::Bound {
                    triggers: PortalTriggers::default(),
                },
                vec![],
            )],
        ),
        (
            "granted, version 1 on KDE with nothing listed: not set up",
            PortalConsent::Granted,
            kde(),
            vec![(Do::Update(opened(1, &[])), S::NotSetUp, vec![])],
        ),
        (
            "a failed bind is an error; Try again opens the session again",
            PortalConsent::Granted,
            kde(),
            vec![
                (Do::Update(opened(2, &[])), S::Binding, vec![C::PortalBind]),
                (
                    Do::Update(PortalUpdate::Bind(PortalBindOutcome::Failed)),
                    S::Error(PortalError::BindFailed),
                    vec![],
                ),
                (
                    Do::Press(SystemShortcutsAction::SetUp),
                    S::Binding,
                    vec![C::PortalBind],
                ),
            ],
        ),
        (
            "the app id refused",
            PortalConsent::Unset,
            kde(),
            vec![(
                Do::Update(PortalUpdate::OpenFailed(PortalOpenFailure::Identity)),
                S::Error(PortalError::Identity),
                vec![],
            )],
        ),
        (
            "unsupported stops the back end; Check again probes",
            PortalConsent::Unset,
            Desktop::Other,
            vec![
                (
                    Do::Update(PortalUpdate::OpenFailed(PortalOpenFailure::Unsupported)),
                    S::Unsupported,
                    vec![C::Stop],
                ),
                (
                    Do::Press(SystemShortcutsAction::CheckAgain),
                    S::Probing,
                    start(),
                ),
                (Do::Update(opened(2, &[])), S::NotSetUp, vec![]),
            ],
        ),
        (
            "a lost session while not bound reconnects",
            PortalConsent::Unset,
            kde(),
            vec![
                (Do::Update(opened(2, &[])), S::NotSetUp, vec![]),
                (
                    Do::Update(PortalUpdate::SessionLost(PortalLoss::PortalRestarted)),
                    S::Reconnecting,
                    vec![],
                ),
                (Do::Fire, S::Reconnecting, start()),
                (Do::Update(opened(2, &[])), S::NotSetUp, vec![]),
            ],
        ),
        (
            "a lost session while bound keeps the triggers",
            PortalConsent::Granted,
            kde(),
            vec![
                (Do::Update(opened(2, &[])), S::Binding, vec![C::PortalBind]),
                (
                    Do::Update(bound_all()),
                    S::Bound {
                        triggers: PortalTriggers::default(),
                    },
                    vec![],
                ),
                (
                    Do::Update(PortalUpdate::SessionLost(PortalLoss::BusError)),
                    S::Bound {
                        triggers: PortalTriggers::default(),
                    },
                    vec![],
                ),
                (
                    Do::Fire,
                    S::Bound {
                        triggers: PortalTriggers::default(),
                    },
                    start(),
                ),
                (Do::Update(opened(2, &[])), S::Binding, vec![C::PortalBind]),
            ],
        ),
        (
            "closed twice within a minute is an error",
            PortalConsent::Unset,
            kde(),
            vec![
                (Do::Update(opened(2, &[])), S::NotSetUp, vec![]),
                (
                    Do::Update(PortalUpdate::SessionLost(PortalLoss::Closed)),
                    S::Reconnecting,
                    vec![],
                ),
                (Do::Fire, S::Reconnecting, start()),
                (Do::Update(opened(2, &[])), S::NotSetUp, vec![]),
                (
                    Do::Update(PortalUpdate::SessionLost(PortalLoss::Closed)),
                    S::Error(PortalError::SessionClosed),
                    vec![],
                ),
            ],
        ),
        (
            "changed triggers are taken while bound",
            PortalConsent::Granted,
            kde(),
            vec![
                (Do::Update(opened(2, &[])), S::Binding, vec![C::PortalBind]),
                (
                    Do::Update(bound_all()),
                    S::Bound {
                        triggers: PortalTriggers::default(),
                    },
                    vec![],
                ),
                (
                    Do::Update(PortalUpdate::Triggers(listed(&[(
                        ShortcutAction::PushToTalk,
                        Some("F9"),
                    )]))),
                    S::Bound {
                        triggers: PortalTriggers::from_listed(&listed(&[(
                            ShortcutAction::PushToTalk,
                            Some("F9"),
                        )])),
                    },
                    vec![],
                ),
            ],
        ),
        (
            "the portal appearing during the startup retries reopens at once",
            PortalConsent::Unset,
            Desktop::Gnome,
            vec![
                (
                    Do::Update(PortalUpdate::OpenFailed(PortalOpenFailure::NoPortal)),
                    S::Unsupported,
                    vec![],
                ),
                (Do::Update(PortalUpdate::Available), S::Unsupported, start()),
                (Do::Update(opened(2, &[])), S::NotSetUp, vec![]),
            ],
        ),
    ];
    for (name, consent_given, desktop, steps) in cases {
        let mut app = consent(consent_given);
        let effects = shell(
            &mut app,
            ShellEvent::Environment(wayland(desktop, PortalSupport::V2)),
        );
        assert_eq!(asks(&effects), start(), "{name}: start");
        assert_eq!(state(&app), &PortalState::Probing, "{name}: probing");
        let mut pending = Vec::new();
        for (index, (action, expected_state, expected)) in steps.into_iter().enumerate() {
            let effects = match action {
                Do::Update(update) => portal(&mut app, update),
                Do::Press(action) => button(&mut app, action),
                Do::Fire => {
                    let (id, _) = pending.pop().expect("a timer to fire");
                    app.apply(CoreEvent::Timer(id))
                }
            };
            pending.extend(
                timers(&effects)
                    .into_iter()
                    .filter(|(_, after)| *after < system_shortcuts::PORTAL_CLOSED_RECOVERY_WINDOW),
            );
            assert_eq!(state(&app), &expected_state, "{name}: step {index}");
            assert_eq!(asks(&effects), expected, "{name}: step {index} asks");
        }
    }
}

#[test]
fn denied_differs_gnome_and_others() {
    for (desktop, expected, stored) in [
        (
            Desktop::Gnome,
            PortalState::Declined,
            PortalConsent::Declined,
        ),
        (kde(), PortalState::Unsupported, PortalConsent::Unset),
        (
            Desktop::Other,
            PortalState::Unsupported,
            PortalConsent::Unset,
        ),
    ] {
        let mut app = consent(PortalConsent::Granted);
        let effects = portal_open(&mut app, wayland(desktop, PortalSupport::V2), 2);
        assert_eq!(asks(&effects), [ShortcutsCommand::PortalBind]);
        let effects = portal(&mut app, PortalUpdate::Bind(PortalBindOutcome::Denied));
        assert_eq!(state(&app), &expected, "{desktop:?}");
        assert_eq!(stored_consent(&app), stored, "{desktop:?}");
        assert!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::Persist(_))),
            "{desktop:?}: the consent is saved"
        );
        if expected == PortalState::Unsupported {
            assert_eq!(asks(&effects), [ShortcutsCommand::Stop], "{desktop:?}");
            assert_eq!(
                system_shortcuts::panel(&app)
                    .portal
                    .expect("section")
                    .buttons,
                [PanelButton::CheckAgain]
            );
        }
    }
    // A bind of "Set up" grants consent.
    let mut app = consent(PortalConsent::Unset);
    portal_open(&mut app, wayland(kde(), PortalSupport::V2), 2);
    button(&mut app, SystemShortcutsAction::SetUp);
    portal(
        &mut app,
        PortalUpdate::Bind(PortalBindOutcome::Bound(listed(&all_listed(Some("F1"))))),
    );
    assert_eq!(stored_consent(&app), PortalConsent::Granted);
}

#[test]
fn plasma5_unsupported() {
    let mut app = consent(PortalConsent::Granted);
    let effects = shell(
        &mut app,
        ShellEvent::Environment(wayland(Desktop::Kde { major: 5 }, PortalSupport::V1)),
    );
    assert!(asks(&effects).is_empty(), "no back end on Plasma 5");
    assert_eq!(state(&app), &PortalState::Unsupported);
    for action in [
        SystemShortcutsAction::SetUp,
        SystemShortcutsAction::CheckAgain,
        SystemShortcutsAction::Configure,
    ] {
        assert!(asks(&button(&mut app, action)).is_empty(), "{action:?}");
        assert_eq!(state(&app), &PortalState::Unsupported);
    }
    let section = system_shortcuts::panel(&app)
        .portal
        .expect("the section says why");
    assert!(section.buttons.is_empty(), "no Check again on Plasma 5");
    assert_eq!(
        section.body,
        "This desktop doesn't offer system-wide shortcuts. Shortcuts still work while Aurora is focused."
    );
}

#[test]
fn autoconfigure_rule() {
    // (desktop, version, triggers bound, configured)
    let cases = [
        (kde(), 2, None, true),
        (Desktop::Gnome, 2, None, true),
        (Desktop::Hyprland, 2, None, false),
        (kde(), 2, Some("Ctrl+Shift+M"), false),
        (kde(), 1, None, false),
    ];
    for (desktop, version, trigger, configured) in cases {
        let mut app = consent(PortalConsent::Unset);
        portal_open(&mut app, wayland(desktop, PortalSupport::V2), version);
        assert_eq!(state(&app), &PortalState::NotSetUp);
        let effects = button(&mut app, SystemShortcutsAction::SetUp);
        assert_eq!(asks(&effects), [ShortcutsCommand::PortalBind]);
        let effects = portal(
            &mut app,
            PortalUpdate::Bind(PortalBindOutcome::Bound(listed(&all_listed(trigger)))),
        );
        let expected = if configured {
            vec![ShortcutsCommand::PortalConfigure]
        } else {
            Vec::new()
        };
        assert_eq!(
            asks(&effects),
            expected,
            "{desktop:?} v{version} {}",
            trigger.is_some()
        );
    }
    // A bind at start (not "Set up") never opens the dialog.
    let mut app = consent(PortalConsent::Granted);
    portal_open(&mut app, wayland(kde(), PortalSupport::V2), 2);
    let effects = portal(
        &mut app,
        PortalUpdate::Bind(PortalBindOutcome::Bound(listed(&all_listed(None)))),
    );
    assert!(asks(&effects).is_empty());
    // "Change in system settings" opens it on version 2, while open.
    let effects = button(&mut app, SystemShortcutsAction::Configure);
    assert_eq!(asks(&effects), [ShortcutsCommand::PortalConfigure]);
    portal(&mut app, PortalUpdate::ConfigureUnsupported);
    assert!(asks(&button(&mut app, SystemShortcutsAction::Configure)).is_empty());
}

#[test]
fn backoff_sequence() {
    let secs = Duration::from_secs;
    // A lost session: 1, 2, 5, 10, 30, then 30 again; after the fifth failed attempt the
    // section says so, and the retries go on.
    let mut app = bound(wayland(kde(), PortalSupport::V2), &[]);
    let effects = portal(
        &mut app,
        PortalUpdate::SessionLost(PortalLoss::PortalRestarted),
    );
    let mut delays = Vec::new();
    let mut next = timers(&effects);
    for _ in 0..6 {
        let (id, after) = next.pop().expect("a retry");
        delays.push(after);
        let effects = app.apply(CoreEvent::Timer(id));
        assert_eq!(
            asks(&effects),
            [ShortcutsCommand::Start(BackendKind::Portal)]
        );
        next = timers(&portal(
            &mut app,
            PortalUpdate::OpenFailed(PortalOpenFailure::Failed),
        ));
    }
    assert_eq!(
        delays,
        [secs(1), secs(2), secs(5), secs(10), secs(30), secs(30)]
    );
    assert_eq!(
        state(&app),
        &PortalState::Error(PortalError::PortalUnavailable)
    );
    assert!(!app.machine.shell.system_shortcuts.portal.recovering);

    // A portal missing at start is retried for 30 s at most: 1, 2, 5, 10, then the 12 s left.
    let mut app = consent(PortalConsent::Unset);
    shell(
        &mut app,
        ShellEvent::Environment(wayland(Desktop::Gnome, PortalSupport::Unknown)),
    );
    let mut delays = Vec::new();
    let mut next = timers(&portal(
        &mut app,
        PortalUpdate::OpenFailed(PortalOpenFailure::NoPortal),
    ));
    while let Some((id, after)) = next.pop() {
        delays.push(after);
        app.apply(CoreEvent::Timer(id));
        next = timers(&portal(
            &mut app,
            PortalUpdate::OpenFailed(PortalOpenFailure::NoPortal),
        ));
    }
    assert_eq!(delays, [secs(1), secs(2), secs(5), secs(10), secs(12)]);
    assert_eq!(state(&app), &PortalState::Unsupported);
    assert_eq!(system_shortcuts::wanted_backend(&app), BackendKind::None);

    // A failed open without consent is not retried.
    let mut app = consent(PortalConsent::Unset);
    shell(
        &mut app,
        ShellEvent::Environment(wayland(kde(), PortalSupport::V2)),
    );
    let effects = portal(
        &mut app,
        PortalUpdate::OpenFailed(PortalOpenFailure::Timeout),
    );
    assert!(timers(&effects).is_empty());
    assert_eq!(state(&app), &PortalState::Error(PortalError::Timeout));
}

#[test]
fn environment_changes_follow() {
    // No portal on the bus: unsupported at once, probed when it appears.
    let mut app = loaded();
    let effects = shell(
        &mut app,
        ShellEvent::Environment(wayland(Desktop::Other, PortalSupport::Absent)),
    );
    assert!(asks(&effects).is_empty());
    assert_eq!(state(&app), &PortalState::Unsupported);
    let effects = shell(
        &mut app,
        ShellEvent::Environment(wayland(Desktop::Other, PortalSupport::V1)),
    );
    assert_eq!(
        asks(&effects),
        [ShortcutsCommand::Start(BackendKind::Portal)]
    );
    assert_eq!(state(&app), &PortalState::Probing);
    // Direct input taking over stops the portal and forgets its state.
    portal(&mut app, opened(1, &[]));
    assert_eq!(state(&app), &PortalState::NotSetUp);
    let effects = shell(
        &mut app,
        ShellEvent::Environment(Env {
            keyboard_readable: true,
            ..wayland(Desktop::Other, PortalSupport::V1)
        }),
    );
    assert!(asks(&effects).is_empty(), "the switch is off");
    let effects = user(
        &mut app,
        UserAction::Shell(ShellAction::SetSetting(ShellSettingChange::DirectInput(
            true,
        ))),
    );
    assert_eq!(
        asks(&effects),
        [
            ShortcutsCommand::Stop,
            ShortcutsCommand::Start(BackendKind::Evdev)
        ]
    );
    assert_eq!(state(&app), &PortalState::Unknown);
}

// ---------------------------------------------------------------------------------------
// The section's strings
// ---------------------------------------------------------------------------------------

#[test]
fn panel_strings_per_state_and_desktop() {
    // Nothing before the environment, nothing while probing.
    let mut app = loaded();
    assert_eq!(
        system_shortcuts::panel(&app),
        system_shortcuts::SystemShortcutsPanel::default()
    );
    shell(
        &mut app,
        ShellEvent::Environment(wayland(kde(), PortalSupport::V2)),
    );
    assert_eq!(system_shortcuts::panel(&app).portal, None);

    // Not set up.
    portal(&mut app, opened(2, &[]));
    let section = system_shortcuts::panel(&app).portal.expect("not set up");
    assert_eq!(section.style, PanelStyle::Alert);
    assert_eq!(section.title, "System-wide shortcuts");
    assert_eq!(
        section.body,
        "Aurora can ask your desktop to run its shortcuts while Aurora is not focused. Your desktop asks you to confirm and lets you pick the keys."
    );
    assert_eq!(section.buttons, [PanelButton::SetUp]);
    assert_eq!(PanelButton::SetUp.label(), "Set up");
    // Waiting.
    button(&mut app, SystemShortcutsAction::SetUp);
    let section = system_shortcuts::panel(&app).portal.expect("binding");
    assert_eq!(section.body, "Waiting for your desktop…");
    assert!(section.busy);
    // Bound on KDE: the rows, the instructions, the notes; the configure button.
    portal(
        &mut app,
        PortalUpdate::Bind(PortalBindOutcome::Bound(listed(&[
            (ShortcutAction::ToggleMute, Some("Ctrl+Shift+M")),
            (ShortcutAction::PushToTalk, Some("F9")),
        ]))),
    );
    let section = system_shortcuts::panel(&app).portal.expect("bound");
    assert_eq!(section.style, PanelStyle::Section);
    assert_eq!(
        section.body,
        "Your desktop runs these shortcuts even while Aurora is not focused."
    );
    assert_eq!(section.buttons, [PanelButton::ChangeInSystemSettings]);
    assert_eq!(
        PanelButton::ChangeInSystemSettings.label(),
        "Change in system settings"
    );
    let rows: Vec<(ShortcutAction, Option<&str>)> = section
        .rows
        .iter()
        .map(|row| (row.action, row.trigger.as_deref()))
        .collect();
    assert_eq!(
        rows,
        [
            (ShortcutAction::ToggleMute, Some("Ctrl+Shift+M")),
            (ShortcutAction::ToggleDeafen, None),
            (ShortcutAction::PushToTalk, Some("F9")),
            (ShortcutAction::PushToMute, None),
            (ShortcutAction::ToggleVoiceActivity, None),
            (ShortcutAction::Disconnect, None),
            (ShortcutAction::VoiceToggleCamera, None),
            (ShortcutAction::ToggleOverlay, None),
            (ShortcutAction::QuickShareGame, None),
        ]
    );
    assert_eq!(NOT_ASSIGNED, "Not assigned");
    assert_eq!(
        section.notes,
        [
            "To change the keys, go to System Settings > Keyboard > Shortcuts > Aurora.",
            "Each key can run only one system-wide shortcut.",
            "Your desktop keeps these keys for Aurora, so other apps can't use them.",
        ]
    );
    assert_eq!(section.hyprland, None);
    // The hints under the rows.
    let panel = system_shortcuts::panel(&app);
    let hint = |action| {
        panel
            .hints
            .iter()
            .find(|(a, _)| *a == action)
            .map(|(_, hint)| hint.clone())
            .expect("a hint")
    };
    assert_eq!(panel.hints.len(), 9, "every global-capable action");
    let mute = hint(ShortcutAction::ToggleMute);
    assert_eq!(mute.focused, "Works while Aurora is focused");
    assert_eq!(mute.trigger.as_deref(), Some("System-wide: Ctrl+Shift+M"));
    assert_eq!(mute.extra_modifiers, None);
    assert_eq!(
        hint(ShortcutAction::ToggleDeafen).trigger.as_deref(),
        Some("System-wide: not assigned")
    );
    assert_eq!(
        hint(ShortcutAction::PushToTalk).extra_modifiers,
        Some(
            "Holding Shift, Ctrl or Alt blocks this shortcut. Add alternates in your system settings."
        )
    );
    let voice = system_shortcuts::row_hint(&app, ShortcutAction::PushToTalk, HintPlace::VoiceTab)
        .expect("voice tab hint");
    assert_eq!(
        voice.focused,
        "This key works while Aurora is focused. Your desktop sets the system-wide key, under Shortcuts > System-wide shortcuts."
    );
    assert_eq!(
        system_shortcuts::row_hint(&app, ShortcutAction::AnswerCall, HintPlace::Row),
        None
    );

    // Bound on GNOME with a combination for a hold: the warning on the row and hint.
    let app = bound(
        wayland(Desktop::Gnome, PortalSupport::V2),
        &[(ShortcutAction::PushToTalk, Some("Ctrl+Space"))],
    );
    let panel = system_shortcuts::panel(&app);
    let section = panel.portal.expect("bound");
    let ptt = section
        .rows
        .iter()
        .find(|row| row.action == ShortcutAction::PushToTalk)
        .expect("row");
    let warning = "For push-to-talk, use a single key without Ctrl, Alt or Shift. With a combination, let go of the main key first or the microphone can stay on.";
    assert_eq!(ptt.gnome_hold, Some(warning));
    assert_eq!(
        section.notes[0],
        "To change the keys, go to Settings > Apps > Aurora."
    );
    assert_eq!(
        system_shortcuts::row_hint(&app, ShortcutAction::PushToTalk, HintPlace::Row)
            .and_then(|hint| hint.gnome_hold),
        Some(warning)
    );

    // Hyprland: no rows, the config lines.
    let app = bound(wayland(Desktop::Hyprland, PortalSupport::V1), &[]);
    let section = system_shortcuts::panel(&app).portal.expect("bound");
    assert!(section.rows.is_empty());
    assert_eq!(section.buttons, [PanelButton::ChangeInSystemSettings]);
    assert_eq!(
        section.body,
        "Aurora registered its shortcuts with Hyprland. Bind them in your Hyprland config to use them while Aurora is not focused."
    );
    assert_eq!(
        section.notes,
        [
            "Hyprland has no shortcut dialog. Add the lines for your Hyprland version to your Hyprland config and replace KEY with the key you want."
        ]
    );
    let lines = section.hyprland.expect("lines");
    assert_eq!(lines.lua_label, "hyprland.lua (Hyprland 0.55 and later)");
    assert_eq!(lines.conf_label, "hyprland.conf (before Hyprland 0.55)");
    assert_eq!(lines.copy, "Copy lines");
    assert_eq!(
        lines.lua.lines().next(),
        Some("hl.bind(\"KEY\", hl.dsp.global(\"flaxative:voice_toggle_mute\"))")
    );
    assert_eq!(
        lines.conf.lines().collect::<Vec<_>>(),
        [
            "bind = , KEY, global, flaxative:voice_toggle_mute",
            "bind = , KEY, global, flaxative:voice_toggle_deafen",
            "bind = , KEY, global, flaxative:voice_push_to_talk",
            "bind = , KEY, global, flaxative:voice_push_to_mute",
            "bind = , KEY, global, flaxative:voice_toggle_vad",
            "bind = , KEY, global, flaxative:voice_disconnect",
            "bind = , KEY, global, flaxative:voice_toggle_camera",
            "bind = , KEY, global, flaxative:overlay_toggle",
            "bind = , KEY, global, flaxative:stream_game",
        ]
    );
    // The hints show no trigger on Hyprland.
    assert_eq!(
        system_shortcuts::row_hint(&app, ShortcutAction::ToggleMute, HintPlace::Row)
            .and_then(|hint| hint.trigger),
        None
    );

    // Declined, error, unsupported.
    let mut app = consent(PortalConsent::Declined);
    portal_open(&mut app, wayland(kde(), PortalSupport::V2), 2);
    let section = system_shortcuts::panel(&app).portal.expect("declined");
    assert_eq!(
        section.body,
        "Your desktop didn't set up system-wide shortcuts."
    );
    assert_eq!(section.buttons, [PanelButton::TryAgain]);
    assert_eq!(PanelButton::TryAgain.label(), "Try again");
    assert_eq!(PanelButton::TryAgain.action(), SystemShortcutsAction::SetUp);
    let mut app = loaded();
    shell(
        &mut app,
        ShellEvent::Environment(wayland(kde(), PortalSupport::V2)),
    );
    portal(
        &mut app,
        PortalUpdate::OpenFailed(PortalOpenFailure::Identity),
    );
    let section = system_shortcuts::panel(&app).portal.expect("error");
    assert_eq!(section.body, "System-wide shortcuts could not be set up.");
    assert_eq!(section.buttons, [PanelButton::TryAgain]);
    let mut app = loaded();
    shell(
        &mut app,
        ShellEvent::Environment(wayland(Desktop::Other, PortalSupport::Absent)),
    );
    let section = system_shortcuts::panel(&app).portal.expect("unsupported");
    assert_eq!(section.buttons, [PanelButton::CheckAgain]);
    assert_eq!(PanelButton::CheckAgain.label(), "Check again");

    // Reconnecting, not bound.
    let mut app = loaded();
    portal_open(&mut app, wayland(kde(), PortalSupport::V2), 2);
    portal(&mut app, PortalUpdate::SessionLost(PortalLoss::BusError));
    let section = system_shortcuts::panel(&app).portal.expect("reconnecting");
    assert_eq!(section.body, "Reconnecting to your desktop…");
    assert!(section.busy);
    // Bound while reconnecting: the rows and the hint.
    let mut app = bound(wayland(kde(), PortalSupport::V2), &[]);
    portal(&mut app, PortalUpdate::SessionLost(PortalLoss::BusError));
    let section = system_shortcuts::panel(&app).portal.expect("bound");
    assert_eq!(section.reconnecting, Some("Reconnecting to your desktop…"));
    assert_eq!(section.rows.len(), 9);
    assert!(section.buttons.is_empty(), "no configure while recovering");

    // Windows: one line.
    let mut app = loaded();
    shell(&mut app, ShellEvent::Environment(Env::windows()));
    let line = system_shortcuts::panel(&app).windows.expect("windows line");
    assert_eq!(line.state, WINDOWS_ON);
    assert_eq!(line.note, WINDOWS_ELEVATED_NOTE);
    assert_eq!(system_shortcuts::panel(&app).portal, None);
    for action in [
        ShortcutAction::ToggleMute,
        ShortcutAction::ToggleDeafen,
        ShortcutAction::ToggleOverlay,
    ] {
        keybind(&mut app, KeybindAction::SetGlobal(action, 0, false));
    }
    assert_eq!(
        system_shortcuts::panel(&app).windows.expect("line").state,
        WINDOWS_NONE
    );
}

#[test]
fn direct_input_switch_texts() {
    // Offered when a keyboard can be read: the plain text.
    let readable = |env: Env| Env {
        keyboard_readable: true,
        ..env
    };
    let mut app = loaded();
    shell(
        &mut app,
        ShellEvent::Environment(readable(Env::linux(SessionType::X11, Desktop::Other))),
    );
    let switch = system_shortcuts::panel(&app).direct_input.expect("offered");
    assert_eq!(switch.label, "Use direct input device access");
    assert_eq!(
        switch.description,
        "Lets Aurora read your keyboard directly. Your system already allows this."
    );
    assert!(!switch.on);
    // On a desktop that runs shortcuts itself, on: how to go back.
    let mut app = loaded_with(|settings| settings.shell.direct_input = true);
    shell(
        &mut app,
        ShellEvent::Environment(readable(wayland(kde(), PortalSupport::V2))),
    );
    let switch = system_shortcuts::panel(&app).direct_input.expect("on");
    assert!(switch.on);
    assert_eq!(
        switch.description,
        "Lets Aurora read your keyboard directly. Turn this off to set up shortcuts through your desktop instead."
    );
    // On, but no longer readable: X11, the desktop's bound shortcuts, focused only.
    let mut app = loaded_with(|settings| settings.shell.direct_input = true);
    shell(
        &mut app,
        ShellEvent::Environment(Env::linux(SessionType::X11, Desktop::Other)),
    );
    assert_eq!(
        system_shortcuts::panel(&app)
            .direct_input
            .expect("on")
            .description,
        "Aurora can no longer read your keyboard, so it listens for shortcuts through X11 instead."
    );
    let mut app = loaded_with(|settings| {
        settings.shell.direct_input = true;
        settings.shell.portal_consent = PortalConsent::Granted;
    });
    portal_open(&mut app, wayland(kde(), PortalSupport::V2), 2);
    portal(
        &mut app,
        PortalUpdate::Bind(PortalBindOutcome::Bound(listed(&[]))),
    );
    assert_eq!(
        system_shortcuts::panel(&app)
            .direct_input
            .expect("on")
            .description,
        "Aurora can no longer read your keyboard, so your desktop's shortcuts are used instead."
    );
    let mut app = loaded_with(|settings| settings.shell.direct_input = true);
    shell(
        &mut app,
        ShellEvent::Environment(wayland(Desktop::Other, PortalSupport::Absent)),
    );
    assert_eq!(
        system_shortcuts::panel(&app)
            .direct_input
            .expect("on")
            .description,
        "Aurora can no longer read your keyboard. Shortcuts only work while Aurora is focused."
    );
    // Not offered when `--input-hook` decides, or when nothing can be read and it is off.
    let mut app = loaded();
    shell(
        &mut app,
        ShellEvent::Environment(Env {
            input_hook: InputHookMode::Native,
            ..readable(Env::linux(SessionType::X11, Desktop::Other))
        }),
    );
    assert_eq!(system_shortcuts::panel(&app).direct_input, None);
    let mut app = loaded();
    shell(
        &mut app,
        ShellEvent::Environment(Env::linux(SessionType::X11, Desktop::Other)),
    );
    assert_eq!(system_shortcuts::panel(&app).direct_input, None);
    // Direct input failed to start.
    let mut app = loaded_with(|settings| settings.shell.direct_input = true);
    shell(
        &mut app,
        ShellEvent::Environment(readable(Env::linux(SessionType::X11, Desktop::Other))),
    );
    shell(
        &mut app,
        ShellEvent::Backend(BackendStatus::Failed {
            kind: BackendKind::Evdev,
            failure: BackendFailure::Permission,
        }),
    );
    let error = "Keyboard access couldn't start. Shortcuts only work while Aurora is focused.";
    assert_eq!(
        system_shortcuts::panel(&app).direct_input_error.as_deref(),
        Some(error)
    );
    assert_eq!(system_shortcuts::ptt_notice(&app).as_deref(), Some(error));
    // Push-to-talk only on the desktop's key: the warning, and the KDE recommendation.
    let mut app = bound(
        readable(wayland(kde(), PortalSupport::V2)),
        &[(ShortcutAction::PushToTalk, Some("F9"))],
    );
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk)),
    );
    let panel = system_shortcuts::panel(&app);
    assert_eq!(
        panel
            .direct_input
            .expect("offered")
            .push_to_talk_warning
            .as_deref(),
        Some(
            "Push-to-talk will use the key you set in Aurora. Set one first, or your microphone will use voice activity."
        )
    );
    let section = panel.portal.expect("bound");
    assert!(
        section
            .notes
            .contains(&KDE_PUSH_TO_TALK_RECOMMENDATION.to_owned())
    );
    assert!(section.notes.contains(
        &"Your desktop keeps these keys for Aurora, so other apps can't use them. To use the same key in other apps, turn on direct input device access below."
            .to_owned()
    ));
}

#[test]
fn ptt_notice_per_state() {
    let notice = |app: &App| system_shortcuts::ptt_notice(app);
    // Nothing before the environment, on X11 or on Windows.
    let mut app = loaded();
    assert_eq!(notice(&app), None);
    shell(
        &mut app,
        ShellEvent::Environment(Env::linux(SessionType::X11, Desktop::Other)),
    );
    assert_eq!(notice(&app), None);
    let mut app = loaded();
    shell(&mut app, ShellEvent::Environment(Env::windows()));
    assert_eq!(notice(&app), None);

    let mut app = loaded();
    portal_open(&mut app, wayland(kde(), PortalSupport::V2), 2);
    assert_eq!(
        notice(&app).as_deref(),
        Some(
            "Push-to-talk only works while Aurora is focused until you set up system-wide shortcuts."
        )
    );
    button(&mut app, SystemShortcutsAction::SetUp);
    assert_eq!(notice(&app).as_deref(), Some("Waiting for your desktop…"));
    portal(&mut app, PortalUpdate::Bind(PortalBindOutcome::Cancelled));
    assert_eq!(
        notice(&app).as_deref(),
        Some(
            "Push-to-talk only works while Aurora is focused because your desktop didn't set up system-wide shortcuts."
        )
    );

    let mut app = loaded();
    shell(
        &mut app,
        ShellEvent::Environment(wayland(Desktop::Other, PortalSupport::Absent)),
    );
    assert_eq!(
        notice(&app).as_deref(),
        Some(
            "This desktop doesn't offer system-wide shortcuts. Push-to-talk only works while Aurora is focused."
        )
    );

    let mut app = loaded();
    shell(
        &mut app,
        ShellEvent::Environment(wayland(kde(), PortalSupport::V2)),
    );
    portal(
        &mut app,
        PortalUpdate::OpenFailed(PortalOpenFailure::Identity),
    );
    assert_eq!(
        notice(&app).as_deref(),
        Some("System-wide shortcuts could not be set up.")
    );

    // Bound, push-to-talk unassigned: where to set it, per desktop.
    for (desktop, text) in [
        (
            kde(),
            "Push-to-talk has no system-wide key yet. To set one, go to System Settings > Keyboard > Shortcuts > Aurora.",
        ),
        (
            Desktop::Gnome,
            "Push-to-talk has no system-wide key yet. To set one, go to Settings > Apps > Aurora.",
        ),
        (
            Desktop::Other,
            "Push-to-talk has no system-wide key yet. To set one, open your desktop's keyboard shortcut settings.",
        ),
    ] {
        let app = bound(wayland(desktop, PortalSupport::V2), &[]);
        assert_eq!(notice(&app).as_deref(), Some(text), "{desktop:?}");
    }
    // Assigned: nothing, the GNOME hold warning, or the KDE recommendation.
    let app = bound(
        wayland(Desktop::Gnome, PortalSupport::V2),
        &[(ShortcutAction::PushToTalk, Some("F9"))],
    );
    assert_eq!(notice(&app), None);
    let app = bound(
        wayland(Desktop::Gnome, PortalSupport::V2),
        &[(ShortcutAction::PushToTalk, Some("Ctrl+F9"))],
    );
    assert_eq!(
        notice(&app).as_deref(),
        Some(
            "For push-to-talk, use a single key without Ctrl, Alt or Shift. With a combination, let go of the main key first or the microphone can stay on."
        )
    );
    let app = bound(
        Env {
            keyboard_readable: true,
            ..wayland(kde(), PortalSupport::V2)
        },
        &[(ShortcutAction::PushToTalk, Some("F9"))],
    );
    assert_eq!(
        notice(&app).as_deref(),
        Some(KDE_PUSH_TO_TALK_RECOMMENDATION)
    );
    // Hyprland.
    let app = bound(wayland(Desktop::Hyprland, PortalSupport::V1), &[]);
    assert_eq!(
        notice(&app).as_deref(),
        Some(
            "Push-to-talk works outside Aurora only after you bind it in your Hyprland config. Add the line for your Hyprland version and replace KEY with the key you want."
        )
    );
    // Reconnecting.
    let mut app = loaded();
    portal_open(&mut app, wayland(kde(), PortalSupport::V2), 2);
    portal(&mut app, PortalUpdate::SessionLost(PortalLoss::Closed));
    assert_eq!(
        notice(&app).as_deref(),
        Some("Reconnecting to your desktop…")
    );
}

#[test]
fn triggers_never_in_debug() {
    let app = bound(
        wayland(kde(), PortalSupport::V2),
        &[(ShortcutAction::PushToTalk, Some("SecretKey9"))],
    );
    let texts = [
        format!("{:?}", app.machine.shell),
        format!("{:?}", system_shortcuts::panel(&app)),
        format!(
            "{:?}",
            PortalUpdate::Triggers(listed(&[(ShortcutAction::PushToTalk, Some("SecretKey9"))]))
        ),
    ];
    for text in texts {
        assert!(!text.contains("SecretKey9"), "{text}");
    }
}

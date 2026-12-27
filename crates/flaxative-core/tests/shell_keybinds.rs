//! The keybind model, the matcher and the hold sources (Desktop shell plan, Task 11; spec
//! §8.1, §8.2): the actions with the original's ids, labels and defaults
//! (`feat/input/state/InputKeybind.ts`), the matcher of `D/GlobalShortcutMatcher.ts`, the
//! holds armed per transmit mode (`feat/app/keybindings/utils/RuntimeKeybinds.ts`) and the hold
//! sources of `feat/input/state/HoldSources.ts`, driven through `App::apply`.

use std::time::Duration;

use flaxative_core::MachineSettings;
use flaxative_core::settings::SettingsAction;
use flaxative_core::shell::keybinds::{self, Keybinds, Matcher, ShortcutKind};
use flaxative_core::shell::{
    BackendKind, BackendStatus, KeyCombo, KeybindAction, Modifiers, SessionEvent, ShellAction,
    ShellEvent, ShellSettingChange, ShortcutAction, ShortcutEvent, ShortcutInput,
};
use flaxative_core::voice::camera::CameraCommand;
use flaxative_core::voice::{
    HoldSource, TransmitMode, VoiceCommand, VoiceConnection, VoiceEvent, VoiceSettingChange,
    VoiceTarget, effective_mute,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp,
    PersistResult, TimerId, UserAction,
};
use fluxer_proto::prefs::{KeybindEdit, SyncedPreferences};
use fluxer_proto::{GatewayEvent, Snowflake};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";

// ---------------------------------------------------------------------------------------
// Store helpers
// ---------------------------------------------------------------------------------------

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn set(app: &mut App, change: VoiceSettingChange) -> Vec<Effect> {
    user(app, UserAction::SetVoiceSetting(change))
}

fn keybind(app: &mut App, action: KeybindAction) -> Vec<Effect> {
    user(app, UserAction::Shell(ShellAction::Keybind(action)))
}

fn shell(app: &mut App, event: ShellEvent) -> Vec<Effect> {
    app.apply(CoreEvent::Shell(event))
}

fn shortcut(app: &mut App, action: ShortcutAction, pressed: bool) -> Vec<Effect> {
    shell(app, ShellEvent::Shortcut(ShortcutEvent { action, pressed }))
}

fn settings_with(change: impl FnOnce(&mut LocalSettings)) -> LocalSettings {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned());
    change(&mut settings);
    settings
}

fn loaded_with(settings: LocalSettings) -> App {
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
    loaded_with(settings_with(|_| {}))
}

fn log_in(app: &mut App) {
    user(
        app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
}

/// A logged-in store connected to "Hangout".
fn connected() -> App {
    let mut app = loaded();
    connect(&mut app);
    app
}

/// Logs `app` in and connects it to "Hangout".
fn connect(app: &mut App) {
    log_in(app);
    user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": MINE,
            "mute": false,
            "deaf": false,
            "self_mute": false,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
        }),
    );
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(
        matches!(
            &app.voice.connection,
            VoiceConnection::Connected { target, .. }
                if *target == VoiceTarget { guild_id: Some(FORKED), channel_id: HANGOUT }
        ),
        "{:?}",
        app.voice.connection
    );
}

/// What the microphone track was told, in order.
fn mic_mutes(effects: &[Effect]) -> Vec<bool> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(VoiceCommand::SetMicrophoneMuted(muted)) => Some(*muted),
            _ => None,
        })
        .collect()
}

fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// Input helpers
// ---------------------------------------------------------------------------------------

const NONE: Modifiers = Modifiers {
    ctrl: false,
    alt: false,
    shift: false,
    meta: false,
};
const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..NONE
};
const CTRL_SHIFT: Modifiers = Modifiers {
    ctrl: true,
    shift: true,
    ..NONE
};
const CTRL_ALT_SHIFT: Modifiers = Modifiers {
    ctrl: true,
    alt: true,
    shift: true,
    meta: false,
};

/// A key by DOM code, with the layout's key for printable ones, as a back end reports it.
fn key(
    code: &str,
    layout: Option<&str>,
    raw: u32,
    modifiers: Modifiers,
    pressed: bool,
) -> ShortcutInput {
    ShortcutInput {
        code: Some(code.to_owned()),
        layout_key: layout.map(str::to_owned),
        raw_code: raw,
        mouse_button: None,
        modifiers,
        unflagged_modifiers: Vec::new(),
        pressed,
    }
}

fn mouse(button: u8, modifiers: Modifiers, pressed: bool) -> ShortcutInput {
    ShortcutInput {
        code: None,
        layout_key: None,
        raw_code: 0,
        mouse_button: Some(button),
        modifiers,
        unflagged_modifiers: Vec::new(),
        pressed,
    }
}

fn combo(key: &str, code: Option<&str>, modifiers: Modifiers) -> KeyCombo {
    KeyCombo {
        code: code.map(str::to_owned),
        key: key.to_owned(),
        ctrl: modifiers.ctrl,
        alt: modifiers.alt,
        shift: modifiers.shift,
        meta: modifiers.meta,
        global: true,
        ..KeyCombo::default()
    }
}

fn modifier_only(code: &str, modifiers: Modifiers, both_sides: bool) -> KeyCombo {
    KeyCombo {
        modifier_only: true,
        both_sides,
        ..combo(code, Some(code), modifiers)
    }
}

fn mouse_combo(button: u8) -> KeyCombo {
    KeyCombo {
        mouse_button: Some(button),
        global: true,
        ..KeyCombo::default()
    }
}

fn press(action: ShortcutAction) -> ShortcutEvent {
    ShortcutEvent {
        action,
        pressed: true,
    }
}

fn release(action: ShortcutAction) -> ShortcutEvent {
    ShortcutEvent {
        action,
        pressed: false,
    }
}

// ---------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------

#[test]
fn actions_have_original_ids_and_defaults() {
    use ShortcutAction as A;
    let expected = [
        (A::ToggleMute, "voice_toggle_mute", "Toggle mute"),
        (A::ToggleDeafen, "voice_toggle_deafen", "Toggle deafen"),
        (A::PushToTalk, "voice_push_to_talk", "Push to talk"),
        (A::PushToMute, "voice_push_to_mute", "Push to mute"),
        (
            A::ToggleVoiceActivity,
            "voice_toggle_vad",
            "Toggle voice activity",
        ),
        (A::Disconnect, "voice_disconnect", "Disconnect from voice"),
        (
            A::AnswerCall,
            "voice_answer_call",
            "Answer the incoming call",
        ),
        (
            A::DeclineCall,
            "voice_decline_call",
            "Decline the incoming call",
        ),
        (
            A::ToggleSoundboard,
            "voice_toggle_soundboard",
            "Toggle the soundboard",
        ),
        (
            A::ToggleCompactCallView,
            "voice_toggle_compact_call_view",
            "Expand or collapse compact call view",
        ),
        (A::VoiceToggleCamera, "voice_toggle_camera", "Toggle camera"),
        (A::ToggleOverlay, "overlay_toggle", "Toggle voice overlay"),
        (
            A::QuickShareGame,
            "stream_game",
            "Stream the game I'm playing",
        ),
    ];
    assert_eq!(expected.len(), A::ALL.len());
    for ((action, id, label), listed) in expected.into_iter().zip(A::ALL) {
        assert_eq!(action, listed);
        assert_eq!(action.id(), id);
        assert_eq!(action.label(), label);
        assert_eq!(A::from_id(id), Some(action));
    }
    // An id of the original this client does not offer.
    assert_eq!(A::from_id("voice_switch_channel"), None);
    assert_eq!(A::from_id(""), None);

    for action in A::ALL {
        let hold = matches!(action, A::PushToTalk | A::PushToMute);
        assert_eq!(
            action.kind(),
            if hold {
                ShortcutKind::Hold
            } else {
                ShortcutKind::Press
            },
            "{action:?}"
        );
        let global = matches!(
            action,
            A::ToggleMute
                | A::ToggleDeafen
                | A::PushToTalk
                | A::PushToMute
                | A::ToggleVoiceActivity
                | A::Disconnect
                | A::VoiceToggleCamera
                | A::ToggleOverlay
                | A::QuickShareGame
        );
        assert_eq!(action.global_capable(), global, "{action:?}");
    }

    // `InputKeybind.ts:679-728`, `ctrlOrMeta` being Ctrl off macOS.
    let defaults = |action: A| action.default_combos();
    assert_eq!(defaults(A::ToggleMute), vec![combo("m", None, CTRL_SHIFT)]);
    assert_eq!(
        defaults(A::ToggleDeafen),
        vec![combo("d", None, CTRL_SHIFT)]
    );
    for action in [
        A::PushToTalk,
        A::PushToMute,
        A::ToggleVoiceActivity,
        A::Disconnect,
        A::VoiceToggleCamera,
        // New (Game activity spec §19 Q11): no default key.
        A::QuickShareGame,
    ] {
        assert!(defaults(action).is_empty(), "{action:?}");
    }
    let local = |combo: KeyCombo| KeyCombo {
        global: false,
        ..combo
    };
    assert_eq!(
        defaults(A::AnswerCall),
        vec![local(combo("Enter", None, CTRL))]
    );
    assert_eq!(
        defaults(A::DeclineCall),
        vec![local(combo("Escape", None, NONE))]
    );
    assert_eq!(
        defaults(A::ToggleSoundboard),
        vec![local(combo("b", None, CTRL_SHIFT))]
    );
    assert_eq!(
        defaults(A::ToggleCompactCallView),
        vec![local(combo("v", Some("KeyV"), CTRL_SHIFT))]
    );
    // New (Overlay spec §18 Q9): the original has no overlay.
    assert_eq!(
        defaults(A::ToggleOverlay),
        vec![combo("o", None, CTRL_SHIFT)]
    );

    // Nothing customised: every action has its defaults.
    let keybinds = Keybinds::default();
    for action in A::ALL {
        assert_eq!(keybinds.effective(action), action.default_combos());
    }
    let app = loaded();
    assert_eq!(app.machine.shell.keybinds, Keybinds::default());
}

/// One case of the matcher table: the bindings, then inputs and what each must produce.
struct MatcherCase {
    name: &'static str,
    bindings: Vec<(ShortcutAction, KeyCombo)>,
    steps: Vec<(ShortcutInput, Vec<ShortcutEvent>)>,
}

#[test]
#[allow(clippy::too_many_lines, reason = "one table of cases")]
fn matcher_cases() {
    use ShortcutAction::{Disconnect, PushToMute, PushToTalk, ToggleDeafen, ToggleMute};
    let cases = vec![
        MatcherCase {
            name: "a bare key matches whatever modifiers are held",
            bindings: vec![(PushToTalk, combo("F8", Some("F8"), NONE))],
            steps: vec![
                (
                    key("F8", None, 74, CTRL_ALT_SHIFT, true),
                    vec![press(PushToTalk)],
                ),
                // A repeat while held is nothing new.
                (key("F8", None, 74, CTRL_ALT_SHIFT, true), vec![]),
                (key("F8", None, 74, NONE, false), vec![release(PushToTalk)]),
                (key("F8", None, 74, NONE, true), vec![press(PushToTalk)]),
                (key("F8", None, 74, NONE, false), vec![release(PushToTalk)]),
            ],
        },
        MatcherCase {
            name: "with modifiers, all four must match",
            bindings: vec![(ToggleMute, combo("m", None, CTRL_SHIFT))],
            steps: vec![
                (key("KeyM", Some("M"), 58, CTRL, true), vec![]),
                (key("KeyM", Some("M"), 58, CTRL, false), vec![]),
                (key("KeyM", Some("M"), 58, CTRL_ALT_SHIFT, true), vec![]),
                (key("KeyM", Some("M"), 58, CTRL_ALT_SHIFT, false), vec![]),
                (
                    key("KeyM", Some("M"), 58, CTRL_SHIFT, true),
                    vec![press(ToggleMute)],
                ),
                (
                    key("KeyM", Some("M"), 58, CTRL_SHIFT, false),
                    vec![release(ToggleMute)],
                ),
            ],
        },
        MatcherCase {
            name: "a printable key follows the layout",
            bindings: vec![(ToggleMute, combo("m", Some("KeyM"), CTRL_SHIFT))],
            steps: vec![
                // AZERTY: "M" is where QWERTY has ";".
                (
                    key("Semicolon", Some("M"), 47, CTRL_SHIFT, true),
                    vec![press(ToggleMute)],
                ),
                (
                    key("Semicolon", Some("M"), 47, CTRL_SHIFT, false),
                    vec![release(ToggleMute)],
                ),
                // The physical KeyM types another letter there: not "M".
                (key("KeyM", Some("Q"), 58, CTRL_SHIFT, true), vec![]),
                (key("KeyM", Some("Q"), 58, CTRL_SHIFT, false), vec![]),
                // A back end without the layout's key: the code decides.
                (
                    key("KeyM", None, 58, CTRL_SHIFT, true),
                    vec![press(ToggleMute)],
                ),
                (
                    key("KeyM", None, 58, CTRL_SHIFT, false),
                    vec![release(ToggleMute)],
                ),
            ],
        },
        MatcherCase {
            name: "numpad keys match by code only",
            bindings: vec![(ToggleDeafen, combo("1", Some("Numpad1"), NONE))],
            steps: vec![
                (key("Digit1", Some("1"), 10, NONE, true), vec![]),
                (key("Digit1", Some("1"), 10, NONE, false), vec![]),
                (
                    key("Numpad1", Some("1"), 87, NONE, true),
                    vec![press(ToggleDeafen)],
                ),
                (
                    key("Numpad1", Some("1"), 87, NONE, false),
                    vec![release(ToggleDeafen)],
                ),
            ],
        },
        MatcherCase {
            name: "mouse buttons",
            bindings: vec![
                (PushToTalk, mouse_combo(4)),
                (
                    Disconnect,
                    KeyCombo {
                        ctrl: true,
                        ..mouse_combo(3)
                    },
                ),
            ],
            steps: vec![
                (mouse(4, SHIFT, true), vec![press(PushToTalk)]),
                (mouse(3, NONE, true), vec![]),
                (mouse(3, NONE, false), vec![]),
                (mouse(3, CTRL, true), vec![press(Disconnect)]),
                (mouse(4, SHIFT, false), vec![release(PushToTalk)]),
                (mouse(3, CTRL, false), vec![release(Disconnect)]),
                // A key with the same number is not the button.
                (key("Digit4", Some("4"), 4, NONE, true), vec![]),
            ],
        },
        MatcherCase {
            name: "modifier only, either side, several modifiers",
            bindings: vec![
                (PushToTalk, modifier_only("ControlLeft", CTRL, false)),
                (PushToMute, modifier_only("ShiftLeft", CTRL_SHIFT, false)),
            ],
            steps: vec![
                (
                    key("ControlRight", None, 105, CTRL, true),
                    vec![press(PushToTalk)],
                ),
                (
                    key("ShiftLeft", None, 50, CTRL_SHIFT, true),
                    vec![press(PushToMute)],
                ),
                (
                    key("ShiftLeft", None, 50, CTRL, false),
                    vec![release(PushToMute)],
                ),
                (
                    key("ControlRight", None, 105, NONE, false),
                    vec![release(PushToTalk)],
                ),
                // Already satisfied before this key: not pressed again by another key.
                (
                    key("ControlLeft", None, 37, CTRL, true),
                    vec![press(PushToTalk)],
                ),
                (key("KeyA", Some("A"), 38, CTRL, true), vec![]),
                (key("KeyA", Some("A"), 38, CTRL, false), vec![]),
                (
                    key("ControlLeft", None, 37, NONE, false),
                    vec![release(PushToTalk)],
                ),
            ],
        },
        MatcherCase {
            name: "modifier only on both sides",
            bindings: vec![(PushToTalk, modifier_only("ShiftLeft", SHIFT, true))],
            steps: vec![
                (key("ShiftLeft", None, 50, SHIFT, true), vec![]),
                (
                    key("ShiftRight", None, 62, SHIFT, true),
                    vec![press(PushToTalk)],
                ),
                (
                    key("ShiftLeft", None, 50, SHIFT, false),
                    vec![release(PushToTalk)],
                ),
                (key("ShiftRight", None, 62, NONE, false), vec![]),
            ],
        },
        MatcherCase {
            name: "a modifier the flags no longer show is not held",
            bindings: vec![(PushToTalk, modifier_only("ControlLeft", CTRL, false))],
            steps: vec![
                (
                    key("ControlLeft", None, 37, CTRL, true),
                    vec![press(PushToTalk)],
                ),
                // Its release was missed (focus change); the next event's flags say so.
                (mouse(4, NONE, true), vec![release(PushToTalk)]),
            ],
        },
        MatcherCase {
            name: "release is keyed on the key that pressed, not on modifiers",
            bindings: vec![(ToggleMute, combo("m", None, CTRL_SHIFT))],
            steps: vec![
                (key("ControlLeft", None, 37, CTRL, true), vec![]),
                (key("ShiftLeft", None, 50, CTRL_SHIFT, true), vec![]),
                (
                    key("KeyM", Some("M"), 58, CTRL_SHIFT, true),
                    vec![press(ToggleMute)],
                ),
                (key("ControlLeft", None, 37, SHIFT, false), vec![]),
                (key("ShiftLeft", None, 50, NONE, false), vec![]),
                (
                    key("KeyM", Some("M"), 58, NONE, false),
                    vec![release(ToggleMute)],
                ),
            ],
        },
        MatcherCase {
            name: "two combos of one action press and release it once",
            bindings: vec![
                (PushToTalk, combo("F8", Some("F8"), NONE)),
                (PushToTalk, mouse_combo(4)),
            ],
            steps: vec![
                (key("F8", None, 74, NONE, true), vec![press(PushToTalk)]),
                (mouse(4, NONE, true), vec![]),
                (key("F8", None, 74, NONE, false), vec![]),
                (mouse(4, NONE, false), vec![release(PushToTalk)]),
            ],
        },
    ];
    for case in cases {
        let mut matcher = Matcher::default();
        assert!(
            matcher.set_bindings(&case.bindings).is_empty(),
            "{}",
            case.name
        );
        for (index, (input, expected)) in case.steps.iter().enumerate() {
            assert_eq!(
                &matcher.feed(input),
                expected,
                "{}: step {index}",
                case.name
            );
        }
    }
}

#[test]
fn matcher_bindings_changed_while_held_release() {
    let mut matcher = Matcher::default();
    let f8 = (ShortcutAction::PushToTalk, combo("F8", Some("F8"), NONE));
    matcher.set_bindings(std::slice::from_ref(&f8));
    assert_eq!(
        matcher.feed(&key("F8", None, 74, NONE, true)),
        vec![press(ShortcutAction::PushToTalk)]
    );
    // The same bindings again: still held.
    assert!(matcher.set_bindings(std::slice::from_ref(&f8)).is_empty());
    assert!(matcher.is_held(ShortcutAction::PushToTalk));
    // Gone: released.
    assert_eq!(
        matcher.set_bindings(&[]),
        vec![release(ShortcutAction::PushToTalk)]
    );
    assert!(!matcher.is_held(ShortcutAction::PushToTalk));

    // Paused (the recorder is open): releases only.
    matcher.set_bindings(std::slice::from_ref(&f8));
    matcher.feed(&key("F8", None, 74, NONE, true));
    matcher.set_paused(true);
    assert_eq!(
        matcher.feed(&key("F8", None, 74, NONE, false)),
        vec![release(ShortcutAction::PushToTalk)]
    );
    assert!(matcher.feed(&key("F8", None, 74, NONE, true)).is_empty());
}

#[test]
fn only_mode_holds_armed() {
    let mut app = loaded();
    let press_actions: Vec<ShortcutAction> = ShortcutAction::ALL
        .into_iter()
        .filter(|action| action.kind() == ShortcutKind::Press)
        .collect();

    // Voice activity: push-to-mute, not push-to-talk.
    let armed = keybinds::armed(&app);
    assert!(armed.contains(&ShortcutAction::PushToMute));
    assert!(!armed.contains(&ShortcutAction::PushToTalk));
    assert!(press_actions.iter().all(|action| armed.contains(action)));

    set(
        &mut app,
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    );
    let armed = keybinds::armed(&app);
    assert!(armed.contains(&ShortcutAction::PushToTalk));
    assert!(!armed.contains(&ShortcutAction::PushToMute));
    assert!(press_actions.iter().all(|action| armed.contains(action)));

    // The matcher only holds what is armed: a push-to-mute key in push-to-talk mode is
    // not matched.
    keybind(&mut app, KeybindAction::Record(ShortcutAction::PushToMute));
    keybind(
        &mut app,
        KeybindAction::Captured(combo("F9", Some("F9"), NONE)),
    );
    shell(
        &mut app,
        ShellEvent::ShortcutInput(key("F9", None, 75, NONE, true)),
    );
    assert!(
        !app.machine
            .shell
            .matcher
            .is_held(ShortcutAction::PushToMute)
    );
    assert!(!app.machine.voice.transmit.holding(HoldSource::Global));
}

/// Push-to-talk on `F8` (the window's key and the first binding), with this delay.
fn enable_ptt(app: &mut App, release_delay_ms: u16) {
    set(app, VoiceSettingChange::PttKey(Some("F8".to_owned())));
    set(app, VoiceSettingChange::PttReleaseDelayMs(release_delay_ms));
    set(
        app,
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    );
}

#[test]
fn ptt_release_delay_only_on_last_source() {
    let mut app = connected();
    enable_ptt(&mut app, 250);
    assert!(effective_mute(&app));

    // The window's key and a global press: live once.
    let effects = user(&mut app, UserAction::PttKey { down: true });
    assert_eq!(mic_mutes(&effects), vec![false], "{effects:?}");
    let effects = shortcut(&mut app, ShortcutAction::PushToTalk, true);
    assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
    assert!(app.machine.voice.transmit.holding(HoldSource::Window));
    assert!(app.machine.voice.transmit.holding(HoldSource::Global));

    // The window lets go: the global source still holds, no delay starts.
    let effects = user(&mut app, UserAction::PttKey { down: false });
    assert!(timers(&effects).is_empty(), "{effects:?}");
    assert!(!effective_mute(&app));

    // The last source lets go: the delay, then the mute.
    let effects = shortcut(&mut app, ShortcutAction::PushToTalk, false);
    let started = timers(&effects);
    assert_eq!(started.len(), 1, "{effects:?}");
    assert_eq!(started[0].1, Duration::from_millis(250));
    assert!(!effective_mute(&app));
    let effects = app.apply(CoreEvent::Timer(started[0].0));
    assert_eq!(mic_mutes(&effects), vec![true], "{effects:?}");
    assert!(effective_mute(&app));

    // A press within the delay calls the release off.
    shortcut(&mut app, ShortcutAction::PushToTalk, true);
    let effects = shortcut(&mut app, ShortcutAction::PushToTalk, false);
    let pending = timers(&effects)[0].0;
    shortcut(&mut app, ShortcutAction::PushToTalk, true);
    let effects = app.apply(CoreEvent::Timer(pending));
    assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
    assert!(!effective_mute(&app));

    // The focus going away releases the window's source only.
    user(&mut app, UserAction::PttKey { down: true });
    let effects = user(&mut app, UserAction::WindowFocus(false));
    assert!(timers(&effects).is_empty(), "{effects:?}");
    assert!(!app.machine.voice.transmit.holding(HoldSource::Window));
    assert!(app.machine.voice.transmit.holding(HoldSource::Global));
}

#[test]
fn push_to_mute_ors_with_self_mute() {
    let mut app = connected();
    assert!(!effective_mute(&app));

    // Voice activity: held → muted at once, released → live at once.
    let effects = shortcut(&mut app, ShortcutAction::PushToMute, true);
    assert_eq!(mic_mutes(&effects), vec![true], "{effects:?}");
    assert!(effective_mute(&app));
    let effects = shortcut(&mut app, ShortcutAction::PushToMute, false);
    assert_eq!(mic_mutes(&effects), vec![false], "{effects:?}");
    assert!(timers(&effects).is_empty(), "{effects:?}");
    assert!(!effective_mute(&app));

    // With the user's own mute on, letting go leaves it muted, and the switch untouched.
    user(&mut app, UserAction::ToggleSelfMute);
    shortcut(&mut app, ShortcutAction::PushToMute, true);
    let effects = shortcut(&mut app, ShortcutAction::PushToMute, false);
    assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
    assert!(effective_mute(&app));
    assert!(app.machine.voice.local.self_mute);
    user(&mut app, UserAction::ToggleSelfMute);
    assert!(!effective_mute(&app));

    // Push-to-talk mode: push-to-mute is not armed.
    enable_ptt(&mut app, 20);
    user(&mut app, UserAction::PttKey { down: true });
    assert!(!effective_mute(&app));
    let effects = shortcut(&mut app, ShortcutAction::PushToMute, true);
    assert!(mic_mutes(&effects).is_empty(), "{effects:?}");
    assert!(!effective_mute(&app));
}

#[test]
fn press_actions_map_to_voice_actions() {
    let mut app = connected();
    shortcut(&mut app, ShortcutAction::ToggleMute, true);
    assert!(app.machine.voice.local.self_mute);
    // The release does nothing.
    shortcut(&mut app, ShortcutAction::ToggleMute, false);
    assert!(app.machine.voice.local.self_mute);
    shortcut(&mut app, ShortcutAction::ToggleMute, true);
    assert!(!app.machine.voice.local.self_mute);

    shortcut(&mut app, ShortcutAction::ToggleDeafen, true);
    assert!(app.machine.voice.local.self_deaf);
    shortcut(&mut app, ShortcutAction::ToggleDeafen, true);
    assert!(!app.machine.voice.local.self_deaf);

    shortcut(&mut app, ShortcutAction::ToggleVoiceActivity, true);
    assert_eq!(
        app.machine.voice.settings.transmit_mode,
        TransmitMode::PushToTalk
    );
    shortcut(&mut app, ShortcutAction::ToggleVoiceActivity, true);
    assert_eq!(
        app.machine.voice.settings.transmit_mode,
        TransmitMode::VoiceActivity
    );

    // Through the matcher: the default Ctrl+Shift+M is global.
    shell(
        &mut app,
        ShellEvent::ShortcutInput(key("KeyM", Some("M"), 58, CTRL_SHIFT, true)),
    );
    assert!(app.machine.voice.local.self_mute);
    shell(
        &mut app,
        ShellEvent::ShortcutInput(key("KeyM", Some("M"), 58, CTRL_SHIFT, false)),
    );
    assert!(app.machine.voice.local.self_mute);

    shortcut(&mut app, ShortcutAction::Disconnect, true);
    assert!(
        !matches!(app.voice.connection, VoiceConnection::Connected { .. }),
        "{:?}",
        app.voice.connection
    );
}

#[test]
fn conflicts_found() {
    let mut app = loaded();
    assert!(keybinds::conflicts(&app.machine.shell.keybinds).is_empty());

    // The soundboard on the mute's Ctrl+Shift+M.
    keybind(
        &mut app,
        KeybindAction::Record(ShortcutAction::ToggleSoundboard),
    );
    keybind(
        &mut app,
        KeybindAction::Captured(combo("m", None, CTRL_SHIFT)),
    );
    assert_eq!(
        keybinds::conflicts(&app.machine.shell.keybinds),
        vec![(ShortcutAction::ToggleMute, ShortcutAction::ToggleSoundboard)]
    );
    // Loose equality ignores the global switch, not the code.
    let mut keybinds = Keybinds::default();
    keybinds.custom.insert(
        ShortcutAction::PushToTalk,
        vec![KeyCombo {
            global: false,
            ..combo("d", None, CTRL_SHIFT)
        }],
    );
    keybinds.custom.insert(
        ShortcutAction::Disconnect,
        vec![combo("m", Some("KeyM"), CTRL_SHIFT)],
    );
    assert_eq!(
        keybinds::conflicts(&keybinds),
        vec![(ShortcutAction::ToggleDeafen, ShortcutAction::PushToTalk)]
    );

    // Back to the defaults: no conflict.
    keybind(
        &mut app,
        KeybindAction::ResetDefaults(ShortcutAction::ToggleSoundboard),
    );
    assert!(keybinds::conflicts(&app.machine.shell.keybinds).is_empty());
}

#[test]
fn keybind_actions_edit_the_bindings() {
    let mut app = loaded();
    let mute = ShortcutAction::ToggleMute;

    // The global switch of a default combo makes it the user's.
    keybind(&mut app, KeybindAction::SetGlobal(mute, 0, false));
    assert_eq!(
        app.machine.shell.keybinds.effective(mute),
        vec![KeyCombo {
            global: false,
            ..combo("m", None, CTRL_SHIFT)
        }]
    );
    // Not for an action that cannot be global.
    keybind(
        &mut app,
        KeybindAction::SetGlobal(ShortcutAction::DeclineCall, 0, true),
    );
    assert!(
        !app.machine
            .shell
            .keybinds
            .effective(ShortcutAction::DeclineCall)[0]
            .global
    );

    // A second combo, recorded; the same one again is not added twice.
    keybind(&mut app, KeybindAction::Record(mute));
    assert_eq!(app.machine.shell.recording, Some(mute));
    keybind(&mut app, KeybindAction::Captured(mouse_combo(4)));
    assert_eq!(app.machine.shell.recording, None);
    keybind(&mut app, KeybindAction::Record(mute));
    keybind(&mut app, KeybindAction::Captured(mouse_combo(4)));
    assert_eq!(app.machine.shell.keybinds.effective(mute).len(), 2);
    // A capture without an open recorder, or a combo without a trigger, is dropped.
    keybind(&mut app, KeybindAction::Captured(mouse_combo(3)));
    keybind(&mut app, KeybindAction::Record(mute));
    keybind(&mut app, KeybindAction::Captured(KeyCombo::default()));
    assert_eq!(app.machine.shell.keybinds.effective(mute).len(), 2);
    keybind(&mut app, KeybindAction::CancelRecord);
    assert_eq!(app.machine.shell.recording, None);

    // Cleared one by one: an empty list is unbound, not the defaults.
    keybind(&mut app, KeybindAction::Clear(mute, 0));
    assert_eq!(
        app.machine.shell.keybinds.effective(mute),
        vec![mouse_combo(4)]
    );
    keybind(&mut app, KeybindAction::Clear(mute, 5));
    keybind(&mut app, KeybindAction::Clear(mute, 0));
    assert!(app.machine.shell.keybinds.effective(mute).is_empty());
    keybind(&mut app, KeybindAction::ResetDefaults(mute));
    assert_eq!(
        app.machine.shell.keybinds.effective(mute),
        mute.default_combos()
    );

    // Stored by the original's ids; read back the same; unknown ids ignored.
    keybind(
        &mut app,
        KeybindAction::Clear(ShortcutAction::ToggleDeafen, 0),
    );
    let stored = app.machine.shell.keybinds.stored();
    assert_eq!(stored, vec![("voice_toggle_deafen", &[][..])]);
    let mut read = Keybinds::default();
    read.apply_stored(
        stored
            .iter()
            .map(|(id, combos)| (*id, combos.to_vec()))
            .chain([("voice_switch_channel", vec![mouse_combo(4)])]),
    );
    assert_eq!(read, app.machine.shell.keybinds);
}

#[test]
fn ptt_key_setting_is_first_combo() {
    let ptt = ShortcutAction::PushToTalk;

    // An older file's key becomes the first binding, global as the original's.
    let app = loaded_with(settings_with(|settings| {
        settings.voice_settings.ptt_key = Some("KeyF".to_owned());
    }));
    assert_eq!(
        app.machine.shell.keybinds.effective(ptt),
        vec![combo("KeyF", Some("KeyF"), NONE)]
    );
    assert_eq!(
        app.machine.shell.keybinds.ptt_key().as_deref(),
        Some("KeyF")
    );

    // Setting the key replaces the first binding only.
    let mut app = loaded();
    set(&mut app, VoiceSettingChange::PttKey(Some("F8".to_owned())));
    assert_eq!(
        app.machine.shell.keybinds.effective(ptt),
        vec![combo("F8", Some("F8"), NONE)]
    );
    keybind(&mut app, KeybindAction::Record(ptt));
    keybind(&mut app, KeybindAction::Captured(mouse_combo(4)));
    set(&mut app, VoiceSettingChange::PttKey(Some("F9".to_owned())));
    assert_eq!(
        app.machine.shell.keybinds.effective(ptt),
        vec![combo("F9", Some("F9"), NONE), mouse_combo(4)]
    );
    assert_eq!(app.machine.voice.settings.ptt_key.as_deref(), Some("F9"));

    // Editing the bindings writes the key: a mouse button is named, so push-to-talk still
    // applies; nothing bound is no key.
    keybind(&mut app, KeybindAction::Clear(ptt, 0));
    assert_eq!(
        app.machine.voice.settings.ptt_key.as_deref(),
        Some("Mouse4")
    );
    assert_eq!(
        app.machine.shell.keybinds.effective(ptt),
        vec![mouse_combo(4)]
    );
    keybind(&mut app, KeybindAction::Clear(ptt, 0));
    assert_eq!(app.machine.voice.settings.ptt_key, None);
    assert!(app.machine.shell.keybinds.effective(ptt).is_empty());

    // A recorded key with modifiers keeps them; the key setting names its code.
    keybind(&mut app, KeybindAction::Record(ptt));
    keybind(
        &mut app,
        KeybindAction::Captured(combo("g", Some("KeyG"), CTRL)),
    );
    assert_eq!(app.machine.voice.settings.ptt_key.as_deref(), Some("KeyG"));
    assert_eq!(
        app.machine.shell.keybinds.effective(ptt),
        vec![combo("g", Some("KeyG"), CTRL)]
    );

    // No key: no binding.
    set(&mut app, VoiceSettingChange::PttKey(None));
    assert!(app.machine.shell.keybinds.effective(ptt).is_empty());
}

#[test]
fn lock_and_backend_stop_release_all() {
    for stop in [
        ShellEvent::Session(SessionEvent::Locked),
        ShellEvent::Session(SessionEvent::Suspending),
        ShellEvent::Backend(BackendStatus::Stopped),
        ShellEvent::Backend(BackendStatus::Failed {
            kind: BackendKind::Portal,
            failure: flaxative_core::shell::BackendFailure::StartFailed,
        }),
    ] {
        let mut app = connected();
        enable_ptt(&mut app, 20);
        // Through the matcher (the F8 binding) and from the portal straight.
        shell(
            &mut app,
            ShellEvent::ShortcutInput(key("F8", None, 74, NONE, true)),
        );
        assert!(
            app.machine
                .shell
                .matcher
                .is_held(ShortcutAction::PushToTalk)
        );
        assert!(app.machine.voice.transmit.holding(HoldSource::Global));
        assert!(!effective_mute(&app));

        let effects = shell(&mut app, stop.clone());
        assert!(
            !app.machine
                .shell
                .matcher
                .is_held(ShortcutAction::PushToTalk),
            "{stop:?}"
        );
        assert!(
            !app.machine.voice.transmit.holding(HoldSource::Global),
            "{stop:?}"
        );
        let started = timers(&effects);
        assert_eq!(started.len(), 1, "{stop:?}: {effects:?}");
        app.apply(CoreEvent::Timer(started[0].0));
        assert!(effective_mute(&app), "{stop:?}");

        // Push-to-mute held by the portal (no matcher) is released too.
        set(
            &mut app,
            VoiceSettingChange::TransmitMode(TransmitMode::VoiceActivity),
        );
        shortcut(&mut app, ShortcutAction::PushToMute, true);
        assert!(effective_mute(&app));
        shell(&mut app, stop.clone());
        assert!(!effective_mute(&app), "{stop:?}");
    }
}

#[test]
fn combo_debug_prints_no_key() {
    let secret = combo("q", Some("KeyQ"), CTRL);
    let mut keybinds = Keybinds::default();
    keybinds
        .custom
        .insert(ShortcutAction::PushToTalk, vec![secret.clone()]);
    let mut matcher = Matcher::default();
    matcher.set_bindings(&[(ShortcutAction::PushToTalk, secret.clone())]);
    matcher.feed(&key("KeyQ", Some("Q"), 24, CTRL, true));
    let printed = [
        format!("{secret:?}"),
        format!("{keybinds:?}"),
        format!("{matcher:?}"),
        format!("{:?}", KeybindAction::Captured(secret.clone())),
        format!("{:?}", key("KeyQ", Some("Q"), 24, CTRL, true)),
    ];
    for text in printed {
        assert!(!text.contains("KeyQ"), "{text}");
        assert!(!text.contains("\"q\""), "{text}");
        assert!(!text.contains("\"Q\""), "{text}");
        assert!(!text.contains("24"), "{text}");
    }
    let mut app = loaded();
    keybind(&mut app, KeybindAction::Record(ShortcutAction::PushToTalk));
    keybind(&mut app, KeybindAction::Captured(secret));
    let state = format!("{:?}", app.machine.shell);
    assert!(!state.contains("KeyQ"), "{state}");
}

/// An input from a small alphabet of keys, buttons and modifiers.
fn arbitrary_input() -> impl Strategy<Value = ShortcutInput> {
    let codes = prop::sample::select(vec![
        ("F8", None, 74),
        ("KeyM", Some("M"), 58),
        ("Semicolon", Some("M"), 47),
        ("ControlLeft", None, 37),
        ("ControlRight", None, 105),
        ("ShiftLeft", None, 50),
        ("ShiftRight", None, 62),
        ("Numpad1", Some("1"), 87),
    ]);
    let modifiers = (any::<bool>(), any::<bool>(), any::<bool>(), any::<bool>()).prop_map(
        |(ctrl, alt, shift, meta)| Modifiers {
            ctrl,
            alt,
            shift,
            meta,
        },
    );
    prop_oneof![
        (codes, modifiers.clone(), any::<bool>()).prop_map(
            |((code, layout, raw), modifiers, pressed)| key(code, layout, raw, modifiers, pressed)
        ),
        (3_u8..=5, modifiers, any::<bool>())
            .prop_map(|(button, modifiers, pressed)| mouse(button, modifiers, pressed)),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn any_input_sequence_then_reset_leaves_nothing_held(
        inputs in prop::collection::vec(arbitrary_input(), 0..40),
        ptt_mode in any::<bool>(),
    ) {
        let mut app = loaded();
        set(&mut app, VoiceSettingChange::PttKey(Some("F8".to_owned())));
        let ptt = ShortcutAction::PushToTalk;
        let ptm = ShortcutAction::PushToMute;
        for (action, combo) in [
            (ptt, mouse_combo(4)),
            (ptt, modifier_only("ShiftLeft", SHIFT, true)),
            (ptm, modifier_only("ControlLeft", CTRL, false)),
            (ptm, combo("1", Some("Numpad1"), NONE)),
        ] {
            keybind(&mut app, KeybindAction::Record(action));
            keybind(&mut app, KeybindAction::Captured(combo));
        }
        if ptt_mode {
            set(&mut app, VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk));
        }
        for input in &inputs {
            shell(&mut app, ShellEvent::ShortcutInput(input.clone()));
        }
        shell(&mut app, ShellEvent::Session(SessionEvent::Locked));
        for action in ShortcutAction::ALL {
            prop_assert!(!app.machine.shell.matcher.is_held(action));
        }
        prop_assert!(!app.machine.voice.transmit.holding(HoldSource::Global));
        prop_assert!(!app.machine.voice.ptm_held());

        // The bare matcher too.
        let mut matcher = Matcher::default();
        matcher.set_bindings(&[(ptt, mouse_combo(4)), (ptm, combo("m", None, CTRL_SHIFT))]);
        for input in &inputs {
            matcher.feed(input);
        }
        matcher.reset();
        for action in ShortcutAction::ALL {
            prop_assert!(!matcher.is_held(action));
        }
    }
}

/// The settings the effects write; the last one when there are several.
fn saved(effects: &[Effect]) -> Option<&MachineSettings> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

/// Ctrl+Shift+`code` pressed and let go, as a back end reports it.
fn chord(app: &mut App, code: &str, layout: &str) {
    let ctrl = Modifiers { ctrl: true, ..NONE };
    for input in [
        key("ControlLeft", None, 29, NONE, true),
        key("ShiftLeft", None, 42, ctrl, true),
        key(code, Some(layout), 36, CTRL_SHIFT, true),
        key(code, Some(layout), 36, CTRL_SHIFT, false),
        key("ShiftLeft", None, 42, ctrl, false),
        key("ControlLeft", None, 29, NONE, false),
    ] {
        shell(app, ShellEvent::ShortcutInput(input));
    }
}

/// #925: the `[keybinds]` table and the bindings are one. The startup load applies the
/// table (and the matcher follows it as it follows a recorded binding); every edit writes the
/// action's entry back; ids this version does not know stay.
#[test]
fn keybinds_load_from_and_save_to_the_settings_table() {
    let mute = ShortcutAction::ToggleMute;
    let deafen = ShortcutAction::ToggleDeafen;
    let disconnect = ShortcutAction::Disconnect;
    let ctrl_shift_j = combo("j", Some("KeyJ"), CTRL_SHIFT);
    let mut app = loaded_with(settings_with(|settings| {
        settings
            .keybinds
            .set("voice_toggle_mute", vec![ctrl_shift_j.clone()]);
        settings.keybinds.set("voice_toggle_deafen", Vec::new());
        settings
            .keybinds
            .set("voice_toggle_camera", vec![mouse_combo(4)]);
        settings
            .keybinds
            .set("voice_switch_channel", vec![mouse_combo(6)]);
    }));
    assert_eq!(
        app.machine.shell.keybinds.effective(mute),
        vec![ctrl_shift_j.clone()]
    );
    // An older file's "Toggle camera" binding applies now (Camera spec §12).
    assert_eq!(
        app.machine
            .shell
            .keybinds
            .effective(ShortcutAction::VoiceToggleCamera),
        vec![mouse_combo(4)]
    );
    assert!(app.machine.shell.keybinds.effective(deafen).is_empty());
    assert!(app.machine.shell.keybinds.effective(disconnect).is_empty());

    // The loaded binding is live: Ctrl+Shift+J mutes, the default Ctrl+Shift+M no longer does.
    log_in(&mut app);
    chord(&mut app, "KeyM", "m");
    assert!(!app.machine.voice.local.self_mute);
    chord(&mut app, "KeyJ", "j");
    assert!(app.machine.voice.local.self_mute);

    // Recorded: written with the others, the unknown id kept.
    keybind(&mut app, KeybindAction::Record(disconnect));
    let effects = keybind(&mut app, KeybindAction::Captured(mouse_combo(5)));
    let stored = &saved(&effects)
        .expect("a recorded binding is saved")
        .keybinds;
    assert_eq!(stored.get("voice_disconnect"), Some(&[mouse_combo(5)][..]));
    assert_eq!(stored.get("voice_toggle_mute"), Some(&[ctrl_shift_j][..]));
    assert_eq!(stored.get("voice_toggle_deafen"), Some(&[][..]));
    assert_eq!(
        stored.get("voice_toggle_camera"),
        Some(&[mouse_combo(4)][..])
    );
    assert_eq!(
        stored.get("voice_switch_channel"),
        Some(&[mouse_combo(6)][..])
    );

    // Cleared: an empty list, not a missing entry.
    let effects = keybind(&mut app, KeybindAction::Clear(mute, 0));
    let stored = &saved(&effects)
        .expect("a cleared binding is saved")
        .keybinds;
    assert_eq!(stored.get("voice_toggle_mute"), Some(&[][..]));

    // The global switch.
    let effects = keybind(&mut app, KeybindAction::SetGlobal(disconnect, 0, false));
    let stored = &saved(&effects)
        .expect("the global switch is saved")
        .keybinds;
    assert!(!stored.get("voice_disconnect").expect("an entry")[0].global);

    // Reset to the defaults: the entry goes, the unknown id stays.
    let effects = keybind(&mut app, KeybindAction::ResetDefaults(deafen));
    let stored = &saved(&effects).expect("a reset is saved").keybinds;
    assert_eq!(stored.get("voice_toggle_deafen"), None);
    assert_eq!(
        stored.get("voice_toggle_camera"),
        Some(&[mouse_combo(4)][..])
    );
    assert_eq!(
        stored.get("voice_switch_channel"),
        Some(&[mouse_combo(6)][..])
    );

    // Starting the recorder or cancelling it changes nothing to write.
    assert!(saved(&keybind(&mut app, KeybindAction::Record(mute))).is_none());
    assert!(saved(&keybind(&mut app, KeybindAction::CancelRecord)).is_none());

    // What was saved loads back as the same bindings.
    let settings = app.local_settings().expect("settings");
    let reloaded = loaded_with(settings);
    assert_eq!(reloaded.machine.shell.keybinds, app.machine.shell.keybinds);
}

/// #925: the push-to-talk key set on the Voice & video page is written to `[keybinds]` too,
/// so both say the same at the next start.
#[test]
fn ptt_key_change_writes_the_keybinds_table() {
    let mut app = loaded();
    let effects = set(&mut app, VoiceSettingChange::PttKey(Some("F8".to_owned())));
    let saved = saved(&effects).expect("saved");
    assert_eq!(saved.voice_settings.ptt_key.as_deref(), Some("F8"));
    assert_eq!(
        saved.keybinds.get("voice_push_to_talk"),
        Some(&[combo("F8", Some("F8"), NONE)][..])
    );
    let reloaded = loaded_with(LocalSettings::join(
        saved.clone(),
        app.local.clone().expect("loaded"),
    ));
    assert_eq!(reloaded.machine.shell.keybinds, app.machine.shell.keybinds);
}

// ---------------------------------------------------------------------------------------
// "Toggle camera" (Camera plan, Task 17; spec §12)
// ---------------------------------------------------------------------------------------

#[test]
fn toggle_camera_in_all_and_from_id() {
    let action = ShortcutAction::VoiceToggleCamera;
    // Appended: the registry is append-only (the overlay's toggle came after it).
    assert_eq!(ShortcutAction::ALL[10], action);
    assert_eq!(ShortcutAction::from_id("voice_toggle_camera"), Some(action));
    assert_eq!(action.id(), "voice_toggle_camera");
    assert_eq!(action.label(), "Toggle camera");
    // `InputKeybind.ts:897-905`: unbound, may be global, fires on press.
    assert!(action.default_combos().is_empty());
    assert!(action.global_capable());
    assert_eq!(action.kind(), ShortcutKind::Press);
    assert!(Keybinds::default().effective(action).is_empty());
    // A press action: armed in either transmit mode.
    let mut app = loaded();
    assert!(keybinds::armed(&app).contains(&action));
    set(
        &mut app,
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    );
    assert!(keybinds::armed(&app).contains(&action));
}

#[test]
fn stored_binding_from_before_applies() {
    // An older file's (or the original's) binding for the id is kept and now fires.
    let ctrl_shift_c = combo("c", Some("KeyC"), CTRL_SHIFT);
    let mut app = loaded_with(settings_with(|settings| {
        settings
            .keybinds
            .set("voice_toggle_camera", vec![ctrl_shift_c.clone()]);
    }));
    let camera = ShortcutAction::VoiceToggleCamera;
    assert_eq!(
        app.machine.shell.keybinds.effective(camera),
        vec![ctrl_shift_c]
    );
    assert_eq!(
        app.machine.shell.keybinds.stored(),
        vec![(
            "voice_toggle_camera",
            &[combo("c", Some("KeyC"), CTRL_SHIFT)][..]
        )]
    );
    connect(&mut app);
    // Through the matcher, as a global back end reports the keys.
    chord(&mut app, "KeyC", "c");
    assert!(app.voice.camera.is_on());
    chord(&mut app, "KeyC", "c");
    assert!(!app.voice.camera.is_on());
}

#[test]
fn shortcut_toggles_without_preview() {
    let mut app = connected();
    let effects = shortcut(&mut app, ShortcutAction::VoiceToggleCamera, true);
    // Turned on at once: the capture starts, no preview opens.
    assert!(app.voice.camera.is_on());
    assert!(!app.voice.camera.preview_open());
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Camera(CameraCommand::Start { .. }))),
        "{effects:#?}"
    );
    // The release does nothing.
    shortcut(&mut app, ShortcutAction::VoiceToggleCamera, false);
    assert!(app.voice.camera.is_on());
    // Pressed again: off, the capture stopped.
    let effects = shortcut(&mut app, ShortcutAction::VoiceToggleCamera, true);
    assert!(!app.voice.camera.is_on());
    assert!(!app.voice.camera.capture_open());
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Camera(CameraCommand::Stop))),
        "{effects:#?}"
    );
}

#[test]
fn shortcut_ignored_when_disabled_or_disconnected() {
    let camera_effects = |effects: &[Effect]| {
        effects
            .iter()
            .filter(|effect| matches!(effect, Effect::Camera(_)))
            .count()
    };
    // Not in voice.
    let mut app = loaded();
    log_in(&mut app);
    let effects = shortcut(&mut app, ShortcutAction::VoiceToggleCamera, true);
    assert_eq!(camera_effects(&effects), 0, "{effects:#?}");
    assert!(!app.voice.camera.is_on());
    assert!(!app.voice.camera.capture_open());

    // In voice without STREAM: Ada becomes the owner of "Forked", whose `@everyone` lacks it.
    let mut app = connected();
    let mut guild = payload(READY)["guilds"][0]["properties"].clone();
    guild["owner_id"] = json!("1554240000000000002");
    dispatch(&mut app, "GUILD_UPDATE", guild);
    let effects = shortcut(&mut app, ShortcutAction::VoiceToggleCamera, true);
    assert_eq!(camera_effects(&effects), 0, "{effects:#?}");
    assert!(!app.voice.camera.is_on());
    assert!(!app.voice.camera.capture_open());
}

fn disable_builtins(app: &mut App, on: bool) -> Vec<Effect> {
    user(
        app,
        UserAction::Shell(ShellAction::SetSetting(
            ShellSettingChange::DisableBuiltinKeybinds(on),
        )),
    )
}

/// "Disable built-ins" (`KeybindManager.ts:267-280`): the defaults stop, custom combos work.
#[test]
fn disabled_builtins_leave_only_custom_shortcuts() {
    let mute = ShortcutAction::ToggleMute;
    let ctrl_shift_j = combo("j", Some("KeyJ"), CTRL_SHIFT);
    let mut app = loaded();
    log_in(&mut app);
    chord(&mut app, "KeyM", "m");
    assert!(app.machine.voice.local.self_mute);

    let effects = disable_builtins(&mut app, true);
    assert!(
        saved(&effects)
            .expect("saved")
            .shell
            .disable_builtin_keybinds
    );
    for action in ShortcutAction::ALL {
        assert!(
            app.machine.shell.keybinds.effective(action).is_empty(),
            "{action:?}"
        );
    }
    chord(&mut app, "KeyM", "m");
    assert!(
        app.machine.voice.local.self_mute,
        "the default no longer toggles"
    );

    keybind(&mut app, KeybindAction::Record(mute));
    keybind(&mut app, KeybindAction::Captured(ctrl_shift_j.clone()));
    assert_eq!(
        app.machine.shell.keybinds.effective(mute),
        vec![ctrl_shift_j.clone()]
    );
    chord(&mut app, "KeyJ", "j");
    assert!(!app.machine.voice.local.self_mute);

    let reloaded = loaded_with(app.local_settings().expect("settings"));
    assert!(reloaded.machine.shell.keybinds.builtins_disabled);
    assert_eq!(reloaded.machine.shell.keybinds, app.machine.shell.keybinds);

    disable_builtins(&mut app, false);
    assert_eq!(
        app.machine.shell.keybinds.effective(mute),
        vec![ctrl_shift_j]
    );
    let deafen = ShortcutAction::ToggleDeafen;
    assert_eq!(
        app.machine.shell.keybinds.effective(deafen),
        deafen.default_combos()
    );
}

#[test]
fn disabling_builtins_releases_a_held_default() {
    let mute = ShortcutAction::ToggleMute;
    let mut app = loaded();
    shell(
        &mut app,
        ShellEvent::ShortcutInput(key("KeyM", Some("m"), 36, CTRL_SHIFT, true)),
    );
    assert!(app.machine.shell.matcher.is_held(mute));
    disable_builtins(&mut app, true);
    assert!(!app.machine.shell.matcher.is_held(mute));
}

fn settings_writes(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::Api {
                    req: ApiRequest::WriteUserSettings { .. },
                    ..
                }
            )
        })
        .count()
}

/// The account's synced shortcuts are shown and edited on their own: this computer's
/// shortcuts and transmit mode stay as they are.
#[test]
fn account_keybinds_leave_the_local_ones_alone() {
    // `keybinds` (111): "a" binds `toggle_mute` to F9; the transmit mode is voice activity.
    let raw = b"\xFA\x06\x2A\x0A\x18\x0A\x01a\x12\x0Btoggle_mute\x1A\x04\x0A\x02F9\x20\x01\
        \x12\x0Evoice_activity";
    let prefs = SyncedPreferences::from_bytes(raw.to_vec()).expect("a readable snapshot");
    let mut app = loaded();
    log_in(&mut app);
    set(
        &mut app,
        VoiceSettingChange::TransmitMode(TransmitMode::PushToTalk),
    );
    let local = app.machine.shell.keybinds.clone();
    let voice = app.machine.voice.settings.clone();

    let effects = dispatch(
        &mut app,
        "USER_SETTINGS_UPDATE",
        json!({"synced_preferences": prefs.encode()}),
    );
    assert_eq!(settings_writes(&effects), 0, "reading writes nothing");
    assert!(saved(&effects).is_none());
    let shown = &app.user_settings.queue.prefs().expect("readable").keybinds;
    assert_eq!(shown.transmit_mode(), "voice_activity");
    assert_eq!(
        shown.custom_keybinds()[0].action.as_deref(),
        Some("toggle_mute")
    );

    let effects = user(
        &mut app,
        UserAction::Settings(SettingsAction::EditSyncedKeybind(Box::new(KeybindEdit {
            id: "a".to_owned(),
            enabled: Some(false),
            combo: None,
        }))),
    );
    assert_eq!(settings_writes(&effects), 1);
    assert!(saved(&effects).is_none());
    assert_eq!(app.machine.shell.keybinds, local);
    assert_eq!(app.machine.voice.settings, voice);
}

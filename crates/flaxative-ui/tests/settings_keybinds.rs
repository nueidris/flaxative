//! Settings → Keybinds (Desktop shell plan, Task 36; spec §8.5): "Custom shortcuts" with a row
//! per action of `ShortcutAction::ALL` (its combos as key caps, the recorder, clear, add,
//! "Conflicts with {label}", the "Global shortcut" switch hidden on the portal back end),
//! "Default shortcuts" (the fixed table of `keybinds.rs`, grouped as the original), and
//! Ctrl+/ and Ctrl+Shift+H opening the page. The store is driven through `App::apply` with
//! the fixtures; the recorder's capture through `iced` events.

use flaxative_core::shell::{
    Desktop, Env, KeyCombo, PortalSupport, PortalUpdate, SessionType, ShellEvent, ShortcutAction,
};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, LocalSettings, PersistResult, SettingsTab, UserAction,
};
use flaxative_ui::keybinds::{Chord, Command, Context, Focus, Key, lookup, resolve};
use flaxative_ui::screens::settings::keybinds::{self, DefaultsModel, KeybindRow, KeybindsModel};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel};
use flaxative_ui::widgets::keybind_recorder::{Capture, Captured};
use fluxer_proto::GatewayEvent;
use iced::keyboard::{self, Location, Modifiers, key};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// Logged in as charlie with the local settings loaded, Settings → Keybinds open.
fn keybinds_tab() -> App {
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
        SettingsTab::Keybinds,
    ))));
    app
}

/// What the settings screen makes of `message`, applied to the store.
fn act(app: &mut App, message: Message) {
    match settings::update(message, app) {
        Outcome::Action(action) => {
            app.apply(CoreEvent::User(action));
        }
        Outcome::Actions(actions) => {
            for action in actions {
                app.apply(CoreEvent::User(action));
            }
        }
        Outcome::None => {}
        other => panic!("unexpected outcome {other:?}"),
    }
}

fn keybind(app: &mut App, message: keybinds::Message) {
    act(app, Message::Keybinds(message));
}

/// The page's "Custom shortcuts" panel.
fn custom(app: &App) -> KeybindsModel {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::Keybinds(model) => Some(*model),
            _ => None,
        })
        .expect("the Keybinds tab has the Custom shortcuts section")
}

/// The page's "Default shortcuts" panel.
fn defaults(app: &App) -> DefaultsModel {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::DefaultShortcuts(model) => Some(*model),
            _ => None,
        })
        .expect("the Keybinds tab has the Default shortcuts section")
}

fn row(model: &KeybindsModel, action: ShortcutAction) -> &KeybindRow {
    model
        .rows
        .iter()
        .find(|row| row.action == action)
        .unwrap_or_else(|| panic!("a row for {action:?}"))
}

/// The key caps of the action's combos.
fn caps(app: &App, action: ShortcutAction) -> Vec<Vec<String>> {
    row(&custom(app), action)
        .combos
        .iter()
        .map(|combo| combo.caps.clone())
        .collect()
}

fn strings(caps: &[&str]) -> Vec<String> {
    caps.iter().map(|cap| (*cap).to_owned()).collect()
}

// ---------------------------------------------------------------------------------------
// iced events
// ---------------------------------------------------------------------------------------

fn press(key: keyboard::Key, code: key::Code, modifiers: Modifiers) -> iced::Event {
    iced::Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key: key.clone(),
        key,
        physical_key: key::Physical::Code(code),
        location: Location::Standard,
        modifiers,
        text: None,
        repeat: false,
    })
}

fn release(key: keyboard::Key, code: key::Code, modifiers: Modifiers) -> iced::Event {
    iced::Event::Keyboard(keyboard::Event::KeyReleased {
        modified_key: key.clone(),
        key,
        physical_key: key::Physical::Code(code),
        location: Location::Standard,
        modifiers,
    })
}

fn named(named: key::Named) -> keyboard::Key {
    keyboard::Key::Named(named)
}

fn mouse(button: iced::mouse::Button) -> iced::Event {
    iced::Event::Mouse(iced::mouse::Event::ButtonPressed(button))
}

/// Feeds the events to a fresh capture; every one is taken, the last one ends it.
fn capture(events: &[iced::Event]) -> Captured {
    let mut capture = Capture::default();
    let mut outcome = None;
    for event in events {
        let (taken, captured) = capture.feed(event);
        let modifiers = matches!(
            event,
            iced::Event::Keyboard(keyboard::Event::ModifiersChanged(_))
        );
        assert_eq!(taken, !modifiers, "the recorder takes every key and button");
        assert!(outcome.is_none(), "nothing after the capture ended");
        outcome = captured;
    }
    outcome.expect("the capture ended")
}

fn combo(captured: Captured) -> KeyCombo {
    match captured {
        Captured::Combo(combo) => combo,
        Captured::Cancel => panic!("cancelled"),
    }
}

// ---------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------

#[test]
fn rows_per_action() {
    let app = keybinds_tab();
    let model = custom(&app);
    let actions: Vec<ShortcutAction> = model.rows.iter().map(|row| row.action).collect();
    assert_eq!(actions, ShortcutAction::ALL);
    for row in &model.rows {
        assert_eq!(row.label, row.action.label());
        assert!(!row.recording);
        assert!(!row.custom);
        assert_eq!(row.conflict, None);
    }
    assert_eq!(model.recording, None);

    // The defaults (`InputKeybind.ts:679-728`) as key caps; the global ones with the switch.
    assert_eq!(
        caps(&app, ShortcutAction::ToggleMute),
        [strings(&["Ctrl", "Shift", "M"])]
    );
    assert_eq!(
        row(&model, ShortcutAction::ToggleMute).combos[0].global,
        Some(true)
    );
    assert_eq!(
        caps(&app, ShortcutAction::ToggleDeafen),
        [strings(&["Ctrl", "Shift", "D"])]
    );
    assert_eq!(
        caps(&app, ShortcutAction::AnswerCall),
        [strings(&["Ctrl", "Enter"])]
    );
    assert_eq!(
        row(&model, ShortcutAction::AnswerCall).combos[0].global,
        None,
        "not global-capable: no switch"
    );
    assert_eq!(caps(&app, ShortcutAction::DeclineCall), [strings(&["Esc"])]);
    assert_eq!(
        caps(&app, ShortcutAction::ToggleCompactCallView),
        [strings(&["Ctrl", "Shift", "V"])]
    );
    assert!(caps(&app, ShortcutAction::PushToTalk).is_empty());

    // Both working lists remain, followed by a precise notice for the missing controls.
    let panels = settings::model(&app).panels;
    assert!(matches!(panels[0], Panel::Keybinds(_)), "{panels:?}");
    assert!(
        matches!(panels[1], Panel::DefaultShortcuts(_)),
        "{panels:?}"
    );
    assert_eq!(
        panels[2],
        Panel::Placeholder {
            section: Some(keybinds::MISSING_CONTROLS),
            owner: 6
        }
    );
    assert_eq!(panels.len(), 3);

    // Default shortcuts: the fixed table in the original's sections and order
    // (`DefaultKeybindsList.tsx`, `keybinds_tab/shared.ts`).
    let defaults = defaults(&app);
    let titles: Vec<&str> = defaults
        .sections
        .iter()
        .map(|section| section.title)
        .collect();
    assert_eq!(
        titles,
        ["Default shortcuts", "Navigation", "Chat", "Miscellaneous"]
    );
    let first = &defaults.sections[0].rows;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].label, "Show keyboard shortcuts list");
    assert_eq!(first[0].chords, [strings(&["Ctrl", "/"])]);
    let navigation = &defaults.sections[1].rows;
    assert_eq!(navigation[0].label, "Toggle quick switcher");
    assert_eq!(navigation[0].chords, [strings(&["Ctrl", "K"])]);
    // A pair is one row with both chords (`SHORTCUT_MERGE_PAIRS`).
    assert_eq!(navigation[1].label, "Switch between communities");
    assert_eq!(
        navigation[1].chords,
        [
            strings(&["Ctrl", "Alt", "▲"]),
            strings(&["Ctrl", "Alt", "▼"])
        ]
    );
    assert_eq!(navigation[2].label, "Switch between channels");
    assert_eq!(navigation[3].label, "Toggle between last community and DMs");
    let chat = &defaults.sections[2].rows;
    assert_eq!(chat[0].label, "Focus the text area");
    assert_eq!(chat[0].chords, [strings(&["Tab"])]);
    let scroll = chat
        .iter()
        .find(|row| row.label == "Scroll chat up")
        .expect("scroll row");
    assert_eq!(
        scroll.chords,
        [strings(&["Page up"])],
        "up and down have their own labels"
    );
    let misc: Vec<&str> = defaults.sections[3]
        .rows
        .iter()
        .map(|row| row.label)
        .collect();
    assert_eq!(misc, ["Search messages", "Open help"]);
    // "Open your settings" is `hideFromDefaults`.
    assert!(
        defaults
            .sections
            .iter()
            .flat_map(|section| &section.rows)
            .all(|row| row.label != "Open your settings")
    );
}

#[test]
fn recording_captures_and_cancels() {
    let mut app = keybinds_tab();

    // "Add shortcut" opens the recorder for the action.
    keybind(
        &mut app,
        keybinds::Message::Record(ShortcutAction::PushToTalk),
    );
    assert_eq!(
        app.machine.shell.recording,
        Some(ShortcutAction::PushToTalk)
    );
    let model = custom(&app);
    assert_eq!(model.recording, Some(ShortcutAction::PushToTalk));
    assert!(row(&model, ShortcutAction::PushToTalk).recording);
    assert!(!row(&model, ShortcutAction::ToggleMute).recording);

    // A key: committed at once, global.
    let f8 = combo(capture(&[press(
        named(key::Named::F8),
        key::Code::F8,
        Modifiers::empty(),
    )]));
    assert_eq!(f8.code.as_deref(), Some("F8"));
    assert!(f8.global);
    keybind(&mut app, keybinds::Message::Captured(f8));
    assert_eq!(app.machine.shell.recording, None);
    assert_eq!(caps(&app, ShortcutAction::PushToTalk), [strings(&["F8"])]);
    assert!(row(&custom(&app), ShortcutAction::PushToTalk).custom);
    // The Voice & video push-to-talk field shows the same binding.
    assert_eq!(app.machine.voice.settings.ptt_key.as_deref(), Some("F8"));

    // With modifiers held: the key and the modifiers.
    keybind(
        &mut app,
        keybinds::Message::Record(ShortcutAction::Disconnect),
    );
    let ctrl_alt_x = combo(capture(&[
        press(
            named(key::Named::Control),
            key::Code::ControlLeft,
            Modifiers::empty(),
        ),
        iced::Event::Keyboard(keyboard::Event::ModifiersChanged(Modifiers::CTRL)),
        press(named(key::Named::Alt), key::Code::AltLeft, Modifiers::CTRL),
        press(
            keyboard::Key::Character("x".into()),
            key::Code::KeyX,
            Modifiers::CTRL | Modifiers::ALT,
        ),
    ]));
    assert!(ctrl_alt_x.ctrl && ctrl_alt_x.alt && !ctrl_alt_x.shift);
    assert!(!ctrl_alt_x.modifier_only);
    keybind(&mut app, keybinds::Message::Captured(ctrl_alt_x));
    assert_eq!(
        caps(&app, ShortcutAction::Disconnect),
        [strings(&["Ctrl", "Alt", "X"])]
    );

    // A modifier alone is committed on release; both sides of one modifier make a
    // both-sides combo (`KeybindRecorder.tsx`).
    keybind(
        &mut app,
        keybinds::Message::Record(ShortcutAction::PushToMute),
    );
    let shift = Modifiers::SHIFT;
    let both = combo(capture(&[
        press(
            named(key::Named::Shift),
            key::Code::ShiftLeft,
            Modifiers::empty(),
        ),
        press(named(key::Named::Shift), key::Code::ShiftRight, shift),
        release(named(key::Named::Shift), key::Code::ShiftRight, shift),
        release(
            named(key::Named::Shift),
            key::Code::ShiftLeft,
            Modifiers::empty(),
        ),
    ]));
    assert!(both.modifier_only && both.both_sides && both.shift);
    keybind(&mut app, keybinds::Message::Captured(both));
    assert_eq!(
        caps(&app, ShortcutAction::PushToMute),
        [strings(&["Left Shift", "Right Shift"])]
    );
    let alone = combo(capture(&[
        press(
            named(key::Named::Control),
            key::Code::ControlRight,
            Modifiers::empty(),
        ),
        release(
            named(key::Named::Control),
            key::Code::ControlRight,
            Modifiers::empty(),
        ),
    ]));
    assert!(alone.modifier_only && !alone.both_sides && alone.ctrl);

    // A mouse button: 1, 3 and 4 are bound; the left and right buttons cancel.
    keybind(
        &mut app,
        keybinds::Message::Record(ShortcutAction::ToggleDeafen),
    );
    let back = combo(capture(&[mouse(iced::mouse::Button::Back)]));
    assert_eq!(back.mouse_button, Some(3));
    keybind(&mut app, keybinds::Message::Captured(back));
    assert_eq!(
        caps(&app, ShortcutAction::ToggleDeafen),
        [
            strings(&["Ctrl", "Shift", "D"]),
            strings(&["Mouse back button"])
        ]
    );
    assert_eq!(
        combo(capture(&[mouse(iced::mouse::Button::Middle)])).mouse_button,
        Some(1)
    );
    assert_eq!(
        combo(capture(&[mouse(iced::mouse::Button::Forward)])).mouse_button,
        Some(4)
    );
    assert_eq!(
        capture(&[mouse(iced::mouse::Button::Left)]),
        Captured::Cancel
    );

    // Escape cancels: nothing changes.
    keybind(
        &mut app,
        keybinds::Message::Record(ShortcutAction::ToggleVoiceActivity),
    );
    assert_eq!(
        capture(&[press(
            named(key::Named::Escape),
            key::Code::Escape,
            Modifiers::empty(),
        )]),
        Captured::Cancel
    );
    keybind(&mut app, keybinds::Message::CancelRecord);
    assert_eq!(app.machine.shell.recording, None);
    assert!(caps(&app, ShortcutAction::ToggleVoiceActivity).is_empty());

    // Leaving the tab while recording stops the recorder.
    keybind(
        &mut app,
        keybinds::Message::Record(ShortcutAction::ToggleVoiceActivity),
    );
    act(&mut app, Message::SelectTab(SettingsTab::Appearance));
    assert_eq!(app.machine.shell.recording, None);
    assert_eq!(app.ui.settings, Some(SettingsTab::Appearance));
    act(&mut app, Message::SelectTab(SettingsTab::Keybinds));

    // Clear removes a combo, "Reset to defaults" brings the defaults back.
    keybind(
        &mut app,
        keybinds::Message::Clear(ShortcutAction::ToggleMute, 0),
    );
    assert!(caps(&app, ShortcutAction::ToggleMute).is_empty());
    assert!(row(&custom(&app), ShortcutAction::ToggleMute).custom);
    keybind(
        &mut app,
        keybinds::Message::ResetDefaults(ShortcutAction::ToggleMute),
    );
    assert_eq!(
        caps(&app, ShortcutAction::ToggleMute),
        [strings(&["Ctrl", "Shift", "M"])]
    );
    assert!(!row(&custom(&app), ShortcutAction::ToggleMute).custom);

    // Keys are never logged (spec §12): the capture's `Debug` names no key.
    let mut capture = Capture::default();
    capture.feed(&press(
        keyboard::Key::Character("q".into()),
        key::Code::KeyQ,
        Modifiers::empty(),
    ));
    let debug = format!("{capture:?}");
    assert!(!debug.contains('q') && !debug.contains("KeyQ"), "{debug}");
}

#[test]
fn conflict_shown() {
    let mut app = keybinds_tab();
    let f9 = || {
        combo(capture(&[press(
            named(key::Named::F9),
            key::Code::F9,
            Modifiers::empty(),
        )]))
    };
    keybind(
        &mut app,
        keybinds::Message::Record(ShortcutAction::Disconnect),
    );
    keybind(&mut app, keybinds::Message::Captured(f9()));
    assert_eq!(
        row(&custom(&app), ShortcutAction::Disconnect).conflict,
        None
    );
    keybind(
        &mut app,
        keybinds::Message::Record(ShortcutAction::ToggleVoiceActivity),
    );
    keybind(&mut app, keybinds::Message::Captured(f9()));
    let model = custom(&app);
    assert_eq!(
        row(&model, ShortcutAction::Disconnect).conflict.as_deref(),
        Some("Conflicts with Toggle voice activity")
    );
    assert_eq!(
        row(&model, ShortcutAction::ToggleVoiceActivity)
            .conflict
            .as_deref(),
        Some("Conflicts with Disconnect from voice")
    );
    assert_eq!(row(&model, ShortcutAction::ToggleMute).conflict, None);
}

#[test]
fn global_switch_hidden_on_portal() {
    // On X11 the switch is there and flips the combo.
    let mut app = keybinds_tab();
    app.apply(CoreEvent::Shell(ShellEvent::Environment(Env::linux(
        SessionType::X11,
        Desktop::Other,
    ))));
    assert_eq!(
        row(&custom(&app), ShortcutAction::ToggleMute).combos[0].global,
        Some(true)
    );
    keybind(
        &mut app,
        keybinds::Message::SetGlobal(ShortcutAction::ToggleMute, 0, false),
    );
    assert_eq!(
        row(&custom(&app), ShortcutAction::ToggleMute).combos[0].global,
        Some(false)
    );

    // On the portal back end the desktop assigns the keys: no switch
    // (`CustomKeybindRow.tsx:77`, `GlobalShortcuts.isPortalBackend`).
    let mut app = keybinds_tab();
    app.apply(CoreEvent::Shell(ShellEvent::Environment(Env {
        portal: PortalSupport::V2,
        ..Env::linux(SessionType::Wayland, Desktop::Kde { major: 6 })
    })));
    app.apply(CoreEvent::Shell(ShellEvent::Portal(PortalUpdate::Opened {
        version: 2,
        registered: true,
        listed: Vec::new(),
    })));
    let model = custom(&app);
    assert!(
        model
            .rows
            .iter()
            .flat_map(|row| &row.combos)
            .all(|combo| combo.global.is_none()),
        "{model:?}"
    );
}

#[test]
fn shortcut_opens_page() {
    let ctrl_slash = Chord::new(Key::Char('/')).ctrl();
    let ctrl_shift_h = Chord::new(Key::Char('h')).ctrl().shift();
    let slash = lookup(ctrl_slash).expect("Ctrl+/ is in the table");
    assert_eq!(slash.command, Command::OpenKeybinds);
    assert_eq!(slash.label, "Show keyboard shortcuts list");
    let help = lookup(ctrl_shift_h).expect("Ctrl+Shift+H is in the table");
    assert_eq!(help.command, Command::OpenKeybinds);
    assert_eq!(help.label, "Open help");

    let main = Context {
        main: true,
        ..Context::default()
    };
    for chord in [ctrl_slash, ctrl_shift_h] {
        assert_eq!(resolve(chord, &main), Some(Command::OpenKeybinds));
        // From a text input too (a chord with Ctrl), and over the settings (to the tab).
        let typing = Context {
            focus: Focus::Input,
            ..main
        };
        assert_eq!(resolve(chord, &typing), Some(Command::OpenKeybinds));
        let settings = Context {
            settings_open: true,
            ..main
        };
        assert_eq!(resolve(chord, &settings), Some(Command::OpenKeybinds));
    }
    assert!(matches!(
        keybinds::open_page(),
        UserAction::OpenSettings(Some(SettingsTab::Keybinds))
    ));
}

fn query(text: &str) -> keybinds::Query {
    keybinds::Query::new(text.to_owned())
}

fn found(app: &App, text: &str) -> Vec<&'static str> {
    custom(app)
        .matching(&query(text))
        .rows
        .iter()
        .map(|row| row.label)
        .collect()
}

#[test]
fn disable_builtins_switch() {
    let mut app = keybinds_tab();
    let listed = defaults(&app);
    assert!(!custom(&app).builtins_disabled);
    keybind(
        &mut app,
        keybinds::Message::Record(ShortcutAction::PushToTalk),
    );
    let f8 = combo(capture(&[press(
        named(key::Named::F8),
        key::Code::F8,
        Modifiers::empty(),
    )]));
    keybind(&mut app, keybinds::Message::Captured(f8));

    keybind(&mut app, keybinds::Message::DisableBuiltins(true));
    assert!(custom(&app).builtins_disabled);
    assert!(caps(&app, ShortcutAction::ToggleMute).is_empty());
    assert_eq!(caps(&app, ShortcutAction::PushToTalk), [strings(&["F8"])]);
    assert_eq!(defaults(&app), listed, "the list of defaults stays");

    keybind(&mut app, keybinds::Message::DisableBuiltins(false));
    assert_eq!(
        caps(&app, ShortcutAction::ToggleMute),
        [strings(&["Ctrl", "Shift", "M"])]
    );
}

/// `keybinds_tab/shared.ts`: label, whole combo or key name for the custom list; label or one
/// cap for the defaults.
#[test]
fn search_filters_both_lists() {
    let app = keybinds_tab();
    assert_eq!(found(&app, " MUTE "), ["Toggle mute", "Push to mute"]);
    assert_eq!(found(&app, "ctrl + shift + m"), ["Toggle mute"]);
    assert_eq!(found(&app, "escape"), ["Decline the incoming call"]);
    assert!(found(&app, "no such keybind").is_empty());
    assert_eq!(custom(&app).matching(&query("  ")), custom(&app));

    let listed = defaults(&app);
    let up = listed.matching(&query("▲"));
    let communities = up
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .find(|row| row.label == "Switch between communities")
        .expect("its ▲ chord is found");
    assert_eq!(communities.chords, [strings(&["Ctrl", "Alt", "▲"])]);
    assert!(
        listed
            .matching(&query("ctrl + shift + m"))
            .sections
            .is_empty()
    );
    assert_eq!(listed.matching(&query("")), listed);
}

#[test]
fn search_lasts_while_the_tab_is_open() {
    let mut app = keybinds_tab();
    let mut state = settings::State::default();
    let typed = Message::KeybindSearch(query("zebra"));
    settings::apply_local(&mut state, &typed);
    assert_eq!(state.keybind_query, query("zebra"));
    assert!(!format!("{typed:?} {state:?}").contains("zebra"));
    let _ = settings::sync(&mut state, &app);
    assert_eq!(state.keybind_query, query("zebra"));
    app.apply(CoreEvent::User(UserAction::CloseSettings));
    let _ = settings::sync(&mut state, &app);
    assert_eq!(state.keybind_query, keybinds::Query::default());
}

//! The game activity ports (Game activity plan, Task 5; spec §7, §9.2, §10, §11, §13): the
//! `[games]` settings, read value by value; `GameKey`'s stored text form; the actions, events
//! and commands; `app.machine.games`; the "Stream the game I'm playing" shortcut, the tray entry and
//! the overlay's `GameRunning`. Everything here uses made-up games ("Example Quest", app id
//! 4242420); no real process is looked at.

use flaxative_core::MachineSettings;
use flaxative_core::games::{
    AddedGame, Candidate, GameKey, GamesAction, GamesAvailability, GamesCommand, GamesEvent,
    GamesSettingChange, GamesSettingKey, GamesSettings, QuickShareProfile, Reason, SeenGame,
    Source,
};
use flaxative_core::overlay::{OverlaySettingChange, ShowWhen, Verdict};
use flaxative_core::persist::PersistResult;
use flaxative_core::shell::keybinds::ShortcutKind;
use flaxative_core::shell::{ShellEvent, ShortcutAction, ShortcutEvent, TrayAction};
use flaxative_core::voice::StoredValue;
use flaxative_core::{
    App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, SettingsTab, UserAction,
};
use proptest::prelude::*;
use url::Url;
use uuid::Uuid;

const NAME: &str = "Example Quest";
const APP_ID: u32 = 4_242_420;

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn load(app: &mut App, settings: LocalSettings) -> Vec<Effect> {
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }))
}

fn fresh_settings() -> LocalSettings {
    LocalSettings::new(Uuid::nil(), "token".to_owned())
}

/// A store with the settings loaded and nobody logged in.
fn loaded() -> App {
    let mut app = new_app();
    load(&mut app, fresh_settings());
    app
}

fn games(app: &mut App, action: GamesAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Games(action)))
}

fn set(app: &mut App, change: GamesSettingChange) -> Vec<Effect> {
    games(app, GamesAction::Set(change))
}

fn settings(app: &App) -> &GamesSettings {
    &app.machine
        .settings
        .as_ref()
        .expect("settings loaded")
        .games
}

fn commands(effects: &[Effect]) -> Vec<GamesCommand> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Games(command) => Some(command.clone()),
            _ => None,
        })
        .collect()
}

fn saved(effects: &[Effect]) -> Option<&MachineSettings> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

fn steam_game(pids: Vec<u32>, started_ms: Option<u64>) -> SeenGame {
    SeenGame {
        key: GameKey::Steam(APP_ID),
        name: NAME.to_owned(),
        source: Source::Steam,
        pids,
        started_ms,
    }
}

// ---------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------

#[test]
fn defaults_are_the_specs() {
    let defaults = GamesSettings::default();
    assert!(!defaults.detect, "off by default (spec §19 Q4)");
    assert!(defaults.share);
    assert!(defaults.show_elapsed);
    assert!(defaults.hidden.is_empty());
    assert!(defaults.added.is_empty());
    assert!(defaults.quick_share);
    assert_eq!(defaults.quick_share_profile, QuickShareProfile::Gaming);
    assert!(!defaults.notice_seen);
    assert_eq!(*fresh_settings().games, defaults);
}

#[test]
fn stored_keys_are_listed_in_order() {
    let names: Vec<&str> = GamesSettingKey::ALL
        .iter()
        .map(|key| key.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "detect",
            "share",
            "show_elapsed",
            "quick_share",
            "quick_share_profile",
            "notice_seen",
        ]
    );
    for key in GamesSettingKey::ALL {
        assert_eq!(GamesSettingKey::parse(key.as_str()), Some(key));
    }
    for profile in QuickShareProfile::ALL {
        assert_eq!(QuickShareProfile::parse(profile.as_str()), Some(profile));
    }
    assert_eq!(QuickShareProfile::Gaming.as_str(), "gaming");
    assert_eq!(QuickShareProfile::Current.as_str(), "current");
    let stored: Vec<&str> = GamesSettings::default()
        .stored()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(stored, names);
}

fn changed() -> GamesSettings {
    let mut settings = GamesSettings {
        detect: true,
        share: false,
        show_elapsed: false,
        hidden: vec![
            GameKey::Steam(APP_ID),
            GameKey::Exe("examplequest.exe".to_owned()),
        ],
        added: vec![AddedGame::new("ExampleQuest.exe", NAME).expect("valid")],
        quick_share: false,
        quick_share_profile: QuickShareProfile::Current,
        notice_seen: true,
    };
    settings.normalize();
    settings
}

#[test]
fn round_trip_value_by_value() {
    let original = changed();
    let mut read = GamesSettings::default();
    read.apply_stored(
        original
            .stored()
            .iter()
            .map(|(name, value)| (*name, value.clone())),
    );
    read.apply_hidden_stored(original.hidden_stored().iter().map(String::as_str));
    read.apply_added_stored(
        original
            .added
            .iter()
            .map(|game| (game.exe.as_str(), game.name.as_str())),
    );
    assert_eq!(read, original);
}

#[test]
fn an_old_file_loads_the_defaults() {
    let mut read = GamesSettings::default();
    read.apply_stored(std::iter::empty());
    read.apply_hidden_stored(std::iter::empty());
    read.apply_added_stored(std::iter::empty());
    assert_eq!(read, GamesSettings::default());
}

#[test]
fn unknown_and_unusable_values_keep_the_setting() {
    let mut read = GamesSettings::default();
    read.apply_stored([
        ("detect", StoredValue::Text("yes".to_owned())),
        ("share", StoredValue::Bool(false)),
        ("quick_share_profile", StoredValue::Text("ultra".to_owned())),
        ("show_elapsed", StoredValue::Int(0)),
        ("a_newer_setting", StoredValue::Bool(true)),
    ]);
    assert!(!read.detect, "a wrong type keeps the default");
    assert!(!read.share, "the others are still read");
    assert_eq!(read.quick_share_profile, QuickShareProfile::Gaming);
    assert!(read.show_elapsed);

    read.apply_hidden_stored([
        "steam:0",
        "steam:x",
        "",
        "exe:",
        "nonsense",
        "steam:4242420",
    ]);
    assert_eq!(read.hidden, vec![GameKey::Steam(APP_ID)]);
    read.apply_added_stored([("", NAME), ("quest.exe", "  "), ("quest.exe", NAME)]);
    assert_eq!(read.added.len(), 1);
    assert_eq!(read.added[0].exe, "quest.exe");
}

#[test]
fn lists_are_deduplicated() {
    let mut read = GamesSettings::default();
    read.apply_hidden_stored([
        "steam:4242420",
        "steam:4242420",
        "exe:Quest.exe",
        "exe:quest.exe",
    ]);
    assert_eq!(
        read.hidden,
        vec![GameKey::Steam(APP_ID), GameKey::Exe("quest.exe".to_owned())]
    );
    read.apply_added_stored([("quest.exe", "One"), ("QUEST.EXE", "Two")]);
    assert_eq!(read.added.len(), 1);
    assert_eq!(read.added[0].name, "Two", "the later entry for an exe wins");
}

#[test]
fn added_game_is_normalised() {
    let game = AddedGame::new("  Dir/Example.EXE ", "  Example Quest  ").expect("valid");
    assert_eq!(game.exe, "dir/example.exe");
    assert_eq!(game.name, NAME);
    assert_eq!(game.key(), GameKey::Exe("dir/example.exe".to_owned()));
    assert!(AddedGame::new("", NAME).is_none());
    assert!(AddedGame::new("quest", " ").is_none());
    let long = "x".repeat(300);
    let game = AddedGame::new("quest", &long).expect("cut, not refused");
    assert_eq!(game.name.chars().count(), flaxative_core::games::NAME_LIMIT);
}

// ---------------------------------------------------------------------------------------
// GameKey
// ---------------------------------------------------------------------------------------

#[test]
fn game_key_text_form() {
    assert_eq!(GameKey::Steam(APP_ID).to_stored(), "steam:4242420");
    assert_eq!(
        GameKey::Exe("quest.exe".to_owned()).to_stored(),
        "exe:quest.exe"
    );
    assert_eq!(
        GameKey::parse("steam:4242420"),
        Some(GameKey::Steam(APP_ID))
    );
    assert_eq!(
        GameKey::parse("exe:Quest.EXE"),
        Some(GameKey::Exe("quest.exe".to_owned()))
    );
    assert_eq!(
        GameKey::parse("exe:a:b"),
        Some(GameKey::Exe("a:b".to_owned())),
        "only the first colon separates"
    );
    for bad in [
        "",
        "steam:",
        "steam:0",
        "steam:-1",
        "steam:99999999999",
        "exe:",
        "exe:  ",
        "x:y",
        "steam",
    ] {
        assert_eq!(GameKey::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn debug_names_nothing() {
    let key = GameKey::Steam(APP_ID);
    let exe = GameKey::Exe("examplequest.exe".to_owned());
    let seen = steam_game(vec![31_337], Some(1_000));
    let candidate = Candidate {
        exe: "examplequest.exe".to_owned(),
        started_ms: Some(1_000),
    };
    let added = AddedGame::new("examplequest.exe", NAME).expect("valid");
    let text = format!(
        "{key:?} {exe:?} {seen:?} {candidate:?} {added:?} {:?} {:?}",
        GamesAction::Hide(key.clone()),
        GamesEvent::Scan {
            at_ms: 5,
            games: vec![seen.clone()],
        }
    );
    for secret in ["Example", "examplequest", "4242420", "31337"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
    let mut app = loaded();
    set(&mut app, GamesSettingChange::Detect(true));
    app.apply(CoreEvent::Games(GamesEvent::Scan {
        at_ms: 5,
        games: vec![seen],
    }));
    let state = format!("{:?} {:?}", app.machine.games, app.machine.settings);
    for secret in ["Example", "examplequest", "4242420", "31337"] {
        assert!(!state.contains(secret), "{secret} in the store's Debug");
    }
}

proptest! {
    #[test]
    fn game_key_parse_never_panics_and_round_trips(text in ".{0,64}") {
        if let Some(key) = GameKey::parse(&text) {
            prop_assert_eq!(GameKey::parse(&key.to_stored()), Some(key));
        }
    }

    #[test]
    fn steam_keys_round_trip(id in 1u32..) {
        let key = GameKey::Steam(id);
        prop_assert_eq!(GameKey::parse(&key.to_stored()), Some(key));
    }
}

// ---------------------------------------------------------------------------------------
// Actions, persistence, commands
// ---------------------------------------------------------------------------------------

#[test]
fn nothing_is_emitted_at_start_while_off() {
    let mut app = new_app();
    let effects = load(&mut app, fresh_settings());
    assert!(commands(&effects).is_empty());
}

#[test]
fn watch_follows_the_switch() {
    let mut app = loaded();
    let effects = set(&mut app, GamesSettingChange::Detect(true));
    assert!(settings(&app).detect);
    assert_eq!(
        commands(&effects),
        vec![
            GamesCommand::SetAdded(Vec::new()),
            GamesCommand::Watch(true)
        ]
    );
    assert!(saved(&effects).is_some_and(|saved| saved.games.detect));

    // Unchanged: nothing.
    assert!(commands(&set(&mut app, GamesSettingChange::Detect(true))).is_empty());

    let effects = set(&mut app, GamesSettingChange::Detect(false));
    assert_eq!(commands(&effects), vec![GamesCommand::Watch(false)]);
}

#[test]
fn a_stored_switch_on_starts_watching_at_load() {
    let mut stored = fresh_settings();
    stored.games.detect = true;
    stored.games.added = vec![AddedGame::new("quest.exe", NAME).expect("valid")];
    let mut app = new_app();
    let effects = load(&mut app, stored.clone());
    assert_eq!(
        commands(&effects),
        vec![
            GamesCommand::SetAdded(stored.games.added.clone()),
            GamesCommand::Watch(true)
        ]
    );
}

#[test]
fn each_setting_is_written() {
    let mut app = loaded();
    for change in [
        GamesSettingChange::Share(false),
        GamesSettingChange::ShowElapsed(false),
        GamesSettingChange::QuickShare(false),
        GamesSettingChange::QuickShareProfile(QuickShareProfile::Current),
        GamesSettingChange::NoticeSeen(true),
    ] {
        let key = change.key();
        let effects = set(&mut app, change);
        let saved = saved(&effects).expect("written at once");
        assert_eq!(saved.games.get(key), settings(&app).get(key));
        assert!(
            commands(&effects).is_empty(),
            "only the switch commands the runtime"
        );
    }
    let games = settings(&app);
    assert!(!games.share && !games.show_elapsed && !games.quick_share && games.notice_seen);
}

#[test]
fn hide_unhide_add_remove() {
    let mut app = loaded();
    let key = GameKey::Steam(APP_ID);
    let effects = games(&mut app, GamesAction::Hide(key.clone()));
    assert!(saved(&effects).is_some());
    assert_eq!(settings(&app).hidden, vec![key.clone()]);
    assert!(settings(&app).is_hidden(&key));
    assert!(
        saved(&games(&mut app, GamesAction::Hide(key.clone()))).is_none(),
        "already hidden"
    );
    games(&mut app, GamesAction::Unhide(key.clone()));
    assert!(settings(&app).hidden.is_empty());

    // While off, the runtime is not told.
    let added = AddedGame::new("quest.exe", NAME).expect("valid");
    let effects = games(&mut app, GamesAction::Add(added.clone()));
    assert!(commands(&effects).is_empty());
    assert_eq!(settings(&app).added, vec![added.clone()]);

    // While on, it is.
    set(&mut app, GamesSettingChange::Detect(true));
    games(&mut app, GamesAction::Hide(added.key()));
    let renamed = AddedGame::new("quest.exe", "Quest Renamed").expect("valid");
    let effects = games(&mut app, GamesAction::Add(renamed.clone()));
    assert_eq!(
        settings(&app).added,
        vec![renamed.clone()],
        "same exe: replaced"
    );
    assert_eq!(
        commands(&effects),
        vec![GamesCommand::SetAdded(vec![renamed])]
    );
    let effects = games(&mut app, GamesAction::Remove(added.key()));
    assert!(settings(&app).added.is_empty());
    assert!(settings(&app).hidden.is_empty(), "its hide goes with it");
    assert_eq!(commands(&effects), vec![GamesCommand::SetAdded(Vec::new())]);
}

#[test]
fn dismiss_notice_is_remembered() {
    let mut app = loaded();
    let effects = games(&mut app, GamesAction::DismissNotice);
    assert!(settings(&app).notice_seen);
    assert!(saved(&effects).is_some_and(|saved| saved.games.notice_seen));
}

#[test]
fn add_dialog_lists_candidates_only_while_on() {
    let mut app = loaded();
    let effects = games(&mut app, GamesAction::OpenAddDialog);
    assert!(
        commands(&effects).is_empty(),
        "off means no candidates list"
    );
    let candidate = Candidate {
        exe: "quest.exe".to_owned(),
        started_ms: None,
    };
    app.apply(CoreEvent::Games(GamesEvent::Candidates(vec![
        candidate.clone(),
    ])));
    assert!(app.machine.games.candidates.is_empty());

    set(&mut app, GamesSettingChange::Detect(true));
    let effects = games(&mut app, GamesAction::OpenAddDialog);
    assert_eq!(commands(&effects), vec![GamesCommand::ListCandidates]);
    app.apply(CoreEvent::Games(GamesEvent::Candidates(vec![
        candidate.clone(),
    ])));
    assert_eq!(app.machine.games.candidates, vec![candidate.clone()]);
    games(&mut app, GamesAction::CloseAddDialog);
    assert!(
        app.machine.games.candidates.is_empty(),
        "not kept after the dialog"
    );

    games(&mut app, GamesAction::OpenAddDialog);
    app.apply(CoreEvent::Games(GamesEvent::Candidates(vec![candidate])));
    games(
        &mut app,
        GamesAction::Add(AddedGame::new("quest.exe", NAME).expect("valid")),
    );
    assert!(app.machine.games.candidates.is_empty());
}

#[test]
fn scans_go_through_the_tracker_while_on() {
    let mut app = loaded();
    app.apply(CoreEvent::Games(GamesEvent::Scan {
        at_ms: 1_000,
        games: vec![steam_game(vec![1], None)],
    }));
    assert!(
        app.machine.games.running.is_empty(),
        "a late scan while off is dropped"
    );

    set(&mut app, GamesSettingChange::Detect(true));
    // One scan is enough (#1549).
    app.apply(CoreEvent::Games(GamesEvent::Scan {
        at_ms: 1_000,
        games: vec![steam_game(vec![1], Some(500))],
    }));
    assert_eq!(app.machine.games.running.len(), 1);
    assert_eq!(
        app.machine.games.running[0].since_ms, 500,
        "the process start wins"
    );
    assert_eq!(app.machine.games.session_seen.len(), 1);
    assert_eq!(
        app.machine.games.session_seen[0].key,
        GameKey::Steam(APP_ID)
    );
    assert_eq!(app.machine.games.session_seen[0].source, Source::Steam);

    app.apply(CoreEvent::Games(GamesEvent::Scan {
        at_ms: 11_000,
        games: Vec::new(),
    }));
    assert!(app.machine.games.running.is_empty(), "out after one miss");
    assert_eq!(
        app.machine.games.session_seen.len(),
        1,
        "seen this session stays"
    );

    for at_ms in [61_000, 76_000] {
        app.apply(CoreEvent::Games(GamesEvent::Scan {
            at_ms,
            games: vec![steam_game(vec![1], None)],
        }));
    }
    assert_eq!(app.machine.games.running[0].since_ms, 61_000);
    set(&mut app, GamesSettingChange::Detect(false));
    assert!(
        app.machine.games.running.is_empty(),
        "off forgets what runs"
    );
    set(&mut app, GamesSettingChange::Detect(true));
    app.apply(CoreEvent::Games(GamesEvent::Scan {
        at_ms: 91_000,
        games: vec![steam_game(vec![1], None)],
    }));
    assert_eq!(
        app.machine.games.running[0].since_ms, 91_000,
        "on again: a new start"
    );
}

#[test]
fn availability_is_stored() {
    let mut app = loaded();
    assert_eq!(app.machine.games.availability, GamesAvailability::Unknown);
    app.apply(CoreEvent::Games(GamesEvent::Availability(
        GamesAvailability::Unavailable(Reason::Forbidden),
    )));
    assert_eq!(
        app.machine.games.availability,
        GamesAvailability::Unavailable(Reason::Forbidden)
    );
    for reason in Reason::ALL {
        assert!(!reason.sentence().is_empty());
    }
    assert_eq!(Source::ALL, [Source::Steam, Source::Added]);
    assert_eq!(Source::Steam.as_str(), "steam");
    assert_eq!(Source::Added.as_str(), "added");
}

#[test]
fn quick_share_game_does_nothing_yet() {
    let mut app = loaded();
    let effects = app.apply(CoreEvent::User(UserAction::QuickShareGame));
    assert!(effects.is_empty());
}

// ---------------------------------------------------------------------------------------
// The registries
// ---------------------------------------------------------------------------------------

#[test]
fn shortcut_is_appended() {
    let all = ShortcutAction::ALL;
    assert_eq!(all.len(), 13);
    assert_eq!(all[11], ShortcutAction::ToggleOverlay);
    assert_eq!(all[12], ShortcutAction::QuickShareGame);
    let action = ShortcutAction::QuickShareGame;
    assert_eq!(action.id(), "stream_game");
    assert_eq!(ShortcutAction::from_id("stream_game"), Some(action));
    assert_eq!(action.label(), "Stream the game I'm playing");
    assert_eq!(action.kind(), ShortcutKind::Press);
    assert!(action.global_capable());
    assert!(
        action.default_combos().is_empty(),
        "no default key (spec §19 Q11)"
    );
}

#[test]
fn shortcut_press_is_the_quick_share_action() {
    let mut app = loaded();
    let effects = app.apply(CoreEvent::Shell(ShellEvent::Shortcut(ShortcutEvent {
        action: ShortcutAction::QuickShareGame,
        pressed: true,
    })));
    assert!(
        effects
            .iter()
            .all(|effect| !matches!(effect, Effect::Games(_)))
    );
}

#[test]
fn tray_entry_is_appended() {
    let all = TrayAction::ALL;
    // Multi-instance plan Task 28 appended "Add an account" after it, #1545 "Hide Flaxative",
    // the CSS themes "Turn off custom theme".
    assert_eq!(all.len(), 20);
    assert_eq!(all[15], TrayAction::TurnOffCamera);
    assert_eq!(all[16], TrayAction::StreamGame);
    assert_eq!(all[17], TrayAction::AddAccount);
}

#[test]
fn show_when_game_running_is_appended() {
    assert_eq!(
        ShowWhen::ALL,
        [ShowWhen::Unfocused, ShowWhen::Always, ShowWhen::GameRunning]
    );
    assert_eq!(ShowWhen::GameRunning.as_str(), "game_running");
    assert_eq!(ShowWhen::parse("game_running"), Some(ShowWhen::GameRunning));
    assert_eq!(
        ShowWhen::default(),
        ShowWhen::Unfocused,
        "the default stays (Q12)"
    );
}

#[test]
fn game_running_behaves_as_unfocused_for_now() {
    let mut app = loaded();
    app.apply(CoreEvent::User(UserAction::Overlay(
        flaxative_core::overlay::OverlayAction::Set(OverlaySettingChange::Enabled(true)),
    )));
    let unfocused = flaxative_core::overlay::wanted(&app);
    app.apply(CoreEvent::User(UserAction::Overlay(
        flaxative_core::overlay::OverlayAction::Set(OverlaySettingChange::ShowWhen(
            ShowWhen::GameRunning,
        )),
    )));
    let running: Verdict = flaxative_core::overlay::wanted(&app);
    assert_eq!(running, unfocused);
}

#[test]
fn settings_section_is_listed() {
    let section = SettingsTab::PrivacySafety
        .sections()
        .iter()
        .position(|section| section.id == "game-activity")
        .expect("listed");
    let sections = SettingsTab::PrivacySafety.sections();
    assert_eq!(sections[section].label, "Game activity");
    assert_eq!(sections[section].owner, 12);
    assert_eq!(
        sections[section - 1].id,
        "active-now",
        "after Activity sharing"
    );
}

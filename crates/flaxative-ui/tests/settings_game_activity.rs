//! Settings → Privacy & safety → Game activity (Game activity plan, Task 13; spec §9.2,
//! §6.5, §7, §11): the section drawn from `[games]` and `app.machine.games`, every control sending
//! `UserAction::Games(..)`; the "Add a game" dialog; the one-time notice in the status
//! popout; the overlay's "Only while a game is running". The store is driven through
//! `App::apply` with the fixtures and made-up games ("Example Quest", app id 4242420).

use flaxative_core::games::{
    AddedGame, Candidate, GameKey, GamesAction, GamesAvailability, GamesEvent, GamesSettingChange,
    QuickShareProfile, Reason, SeenGame, Source,
};
use flaxative_core::overlay::{OverlayAction, OverlaySettingChange, ShowWhen};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, LocalSettings, PersistResult, SettingsTab, UserAction,
};
use flaxative_ui::screens::main::modals::add_game;
use flaxative_ui::screens::main::status_popout;
use flaxative_ui::screens::settings::game_activity::{
    self, GameActivityModel, Message as GamesMessage,
};
use flaxative_ui::screens::settings::voice_video::overlay;
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel};
use fluxer_proto::GatewayEvent;
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The made-up Steam game of the fixtures.
const QUEST_ID: u32 = 4_242_420;
const QUEST: &str = "Example Quest";

/// Logged in with the local settings loaded, Settings → Privacy & safety open, on a server
/// with the capability when `supported`.
fn privacy_tab(supported: bool) -> App {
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
    app.session.presence_activities = supported;
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::PrivacySafety,
    ))));
    app
}

fn games(app: &mut App, action: GamesAction) {
    app.apply(CoreEvent::User(UserAction::Games(action)));
}

fn set(app: &mut App, change: GamesSettingChange) {
    games(app, GamesAction::Set(change));
}

fn detect_on(app: &mut App) {
    set(app, GamesSettingChange::Detect(true));
    app.apply(CoreEvent::Games(GamesEvent::Availability(
        GamesAvailability::Ready,
    )));
}

fn quest(pid: u32) -> SeenGame {
    SeenGame {
        key: GameKey::Steam(QUEST_ID),
        name: QUEST.to_owned(),
        source: Source::Steam,
        pids: vec![pid],
        started_ms: None,
    }
}

/// Two scans 15 s apart that see `seen`: the tracker counts them as running.
fn running(app: &mut App, seen: &[SeenGame]) {
    for at_ms in [1_000_000, 1_015_000] {
        app.apply(CoreEvent::Games(GamesEvent::Scan {
            at_ms,
            games: seen.to_vec(),
        }));
    }
}

fn model(app: &App) -> GameActivityModel {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::GameActivity(model) => Some(*model),
            _ => None,
        })
        .expect("the Game activity section is built on Privacy & safety")
}

/// The games action a control of the section sends, if any.
fn action(app: &App, message: GamesMessage) -> Option<GamesAction> {
    match settings::update(Message::Games(message), app) {
        Outcome::Action(UserAction::Games(action)) => Some(action),
        Outcome::None => None,
        other => panic!("unexpected outcome {other:?}"),
    }
}

fn games_action(action: GamesAction) -> Option<GamesAction> {
    Some(action)
}

/// `UserAction` has no `PartialEq`: actions are compared by their `Debug`.
fn debug<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}")
}

#[test]
fn section_sits_on_privacy_and_safety() {
    let app = privacy_tab(true);
    let model = model(&app);
    assert!(!model.detect, "off by default");
    assert!(model.detect_enabled);
    assert!(model.notice.is_none());
    assert_eq!(model.title, game_activity::TITLE);
}

#[test]
fn controls_disabled_while_detect_off() {
    let mut app = privacy_tab(true);
    games(
        &mut app,
        GamesAction::Add(AddedGame::new("quest.exe", "Quest").expect("a game")),
    );
    let model = model(&app);
    assert!(!model.controls_enabled);
    assert!(!model.share_enabled);
    assert!(!model.elapsed_enabled);
    assert!(!model.add_enabled);
    assert!(!model.profile_enabled);
    assert!(model.now.is_none(), "no \"Now\" while nothing is detected");
    // Every control but the switch sends nothing.
    for message in [
        GamesMessage::Set(GamesSettingChange::Share(false)),
        GamesMessage::Set(GamesSettingChange::ShowElapsed(false)),
        GamesMessage::Set(GamesSettingChange::QuickShare(false)),
        GamesMessage::Set(GamesSettingChange::QuickShareProfile(
            QuickShareProfile::Current,
        )),
        GamesMessage::Show(GameKey::Exe("quest.exe".to_owned()), false),
        GamesMessage::Remove(GameKey::Exe("quest.exe".to_owned())),
        GamesMessage::AddGame,
    ] {
        assert_eq!(action(&app, message.clone()), None, "{message:?}");
    }
    assert_eq!(
        action(&app, GamesMessage::Set(GamesSettingChange::Detect(true))),
        games_action(GamesAction::Set(GamesSettingChange::Detect(true)))
    );
}

#[test]
fn each_control_emits_its_change() {
    let mut app = privacy_tab(true);
    detect_on(&mut app);
    games(
        &mut app,
        GamesAction::Add(AddedGame::new("quest.exe", "Quest").expect("a game")),
    );
    let model = model(&app);
    assert!(model.controls_enabled && model.share_enabled && model.elapsed_enabled);
    assert!(model.add_enabled && model.profile_enabled);
    for change in [
        GamesSettingChange::Detect(false),
        GamesSettingChange::Share(false),
        GamesSettingChange::ShowElapsed(false),
        GamesSettingChange::QuickShare(false),
        GamesSettingChange::QuickShareProfile(QuickShareProfile::Current),
    ] {
        assert_eq!(
            action(&app, GamesMessage::Set(change)),
            games_action(GamesAction::Set(change)),
            "{change:?}"
        );
    }
    let key = GameKey::Exe("quest.exe".to_owned());
    assert_eq!(
        action(&app, GamesMessage::Show(key.clone(), false)),
        games_action(GamesAction::Hide(key.clone()))
    );
    assert_eq!(
        action(&app, GamesMessage::Show(key.clone(), true)),
        games_action(GamesAction::Unhide(key.clone()))
    );
    assert_eq!(
        action(&app, GamesMessage::Remove(key.clone())),
        games_action(GamesAction::Remove(key))
    );
    assert_eq!(
        action(&app, GamesMessage::AddGame),
        games_action(GamesAction::OpenAddDialog)
    );
    // The notice's switch is not a control of the page.
    assert_eq!(
        action(
            &app,
            GamesMessage::Set(GamesSettingChange::NoticeSeen(true))
        ),
        None
    );
}

#[test]
fn stream_with_is_disabled_without_the_stream_button() {
    let mut app = privacy_tab(true);
    detect_on(&mut app);
    set(&mut app, GamesSettingChange::QuickShare(false));
    let model = model(&app);
    assert!(!model.quick_share);
    assert!(!model.profile_enabled);
    assert_eq!(
        model
            .profiles
            .iter()
            .map(|choice| choice.label.as_str())
            .collect::<Vec<_>>(),
        [
            game_activity::GAMING_PRESET,
            game_activity::CURRENT_SETTINGS
        ]
    );
    assert_eq!(
        action(
            &app,
            GamesMessage::Set(GamesSettingChange::QuickShareProfile(
                QuickShareProfile::Current
            ))
        ),
        None
    );
}

#[test]
fn unavailable_shows_reason_and_disables_the_switch() {
    let mut app = privacy_tab(true);
    detect_on(&mut app);
    app.apply(CoreEvent::Games(GamesEvent::Availability(
        GamesAvailability::Unavailable(Reason::Sandboxed),
    )));
    let model = self::model(&app);
    assert_eq!(model.notice, Some(Reason::Sandboxed.sentence()));
    assert!(!model.add_enabled, "nothing can list the candidates");
    // On, it can be turned off.
    assert!(model.detect_enabled);
    set(&mut app, GamesSettingChange::Detect(false));
    let model = self::model(&app);
    assert!(!model.detect_enabled, "it cannot be turned on again");
    assert_eq!(model.notice, Some(Reason::Sandboxed.sentence()));
    assert_eq!(
        action(&app, GamesMessage::Set(GamesSettingChange::Detect(true))),
        None
    );
    // A detector that failed is retried by turning the switch off and on.
    app.apply(CoreEvent::Games(GamesEvent::Availability(
        GamesAvailability::Unavailable(Reason::Failed),
    )));
    assert!(self::model(&app).detect_enabled);
}

#[test]
fn games_list_rows_and_switches() {
    let mut app = privacy_tab(true);
    detect_on(&mut app);
    games(
        &mut app,
        GamesAction::Add(AddedGame::new("Quest.exe", "My Quest").expect("a game")),
    );
    games(&mut app, GamesAction::Hide(GameKey::Steam(7)));
    let model = model(&app);
    assert!(model.now.as_ref().is_some_and(|now| now.name.is_none()));
    running(&mut app, &[quest(10)]);
    games(&mut app, GamesAction::Hide(GameKey::Steam(QUEST_ID)));
    let model = self::model(&app);
    let rows: Vec<(&str, &str, bool, bool)> = model
        .games
        .iter()
        .map(|row| (row.name.as_str(), row.source, row.shown, row.removable))
        .collect();
    assert_eq!(
        rows,
        [
            (QUEST, "Steam", false, false),
            ("My Quest", "Added", true, true),
            ("Steam app 7", "Steam", false, false),
        ]
    );
    // "Now": the game and how long it has been played.
    let now = model.now.expect("detection is on");
    assert_eq!(now.name.as_deref(), Some(QUEST));
    // A row's `Debug` names no game.
    let debug = format!("{:?}", model.games);
    assert!(!debug.contains("Quest"), "{debug}");
    assert!(!format!("{now:?}").contains("Quest"));
}

#[test]
fn add_dialog_filters_and_emits_add() {
    let mut app = privacy_tab(true);
    detect_on(&mut app);
    let mut state = settings::State::default();
    let message = Message::Games(GamesMessage::AddGame);
    settings::apply_local(&mut state, &message);
    let Outcome::Action(open) = settings::update_with(&mut state, message, &app) else {
        panic!("\"Add a game\" opens the dialog");
    };
    assert!(matches!(
        open,
        UserAction::Games(GamesAction::OpenAddDialog)
    ));
    app.apply(CoreEvent::User(open));
    assert!(add_game::model(&app, &state.add_game).is_some());
    let candidate = |exe: &str| Candidate {
        exe: exe.to_owned(),
        started_ms: None,
    };
    app.apply(CoreEvent::Games(GamesEvent::Candidates(vec![
        candidate("QuestLauncher.exe"),
        candidate("editor"),
        candidate("quest-game.x86_64"),
    ])));
    let dialog = |app: &App, state: &settings::State| {
        add_game::model(app, &state.add_game).expect("the dialog is open")
    };
    let send = |app: &mut App, state: &mut settings::State, message: add_game::Message| {
        let message = Message::AddGame(message);
        settings::apply_local(state, &message);
        match settings::update_with(state, message, app) {
            Outcome::Action(action) => {
                app.apply(CoreEvent::User(action.clone()));
                Some(action)
            }
            Outcome::None => None,
            other => panic!("unexpected outcome {other:?}"),
        }
    };
    let exes = |model: &add_game::AddGameModel| -> Vec<String> {
        model.rows.iter().map(|row| row.exe.clone()).collect()
    };
    assert_eq!(
        exes(&dialog(&app, &state)),
        ["QuestLauncher.exe", "editor", "quest-game.x86_64"]
    );
    assert!(!dialog(&app, &state).add_enabled, "nothing picked");
    send(
        &mut app,
        &mut state,
        add_game::Message::Filter(" QUEST ".to_owned()),
    );
    assert_eq!(
        exes(&dialog(&app, &state)),
        ["QuestLauncher.exe", "quest-game.x86_64"]
    );
    send(
        &mut app,
        &mut state,
        add_game::Message::Filter("nothing".to_owned()),
    );
    let empty = dialog(&app, &state);
    assert!(empty.rows.is_empty());
    assert_eq!(empty.empty, Some(add_game::NO_MATCH));
    send(
        &mut app,
        &mut state,
        add_game::Message::Filter(String::new()),
    );
    send(
        &mut app,
        &mut state,
        add_game::Message::Pick("quest-game.x86_64".to_owned()),
    );
    let picked = dialog(&app, &state);
    assert!(picked.rows.iter().any(|row| row.picked));
    assert!(picked.add_enabled);
    send(
        &mut app,
        &mut state,
        add_game::Message::Name("Example Quest".to_owned()),
    );
    let added = send(&mut app, &mut state, add_game::Message::Add);
    assert_eq!(
        debug(&added),
        debug(&Some(UserAction::Games(GamesAction::Add(
            AddedGame::new("quest-game.x86_64", "Example Quest").expect("a game")
        ))))
    );
    // The dialog is closed and the candidates are gone.
    assert!(add_game::model(&app, &state.add_game).is_none());
    assert!(app.machine.games.candidates.is_empty());
    assert_eq!(
        app.machine.settings.as_ref().expect("loaded").games.added,
        [AddedGame::new("quest-game.x86_64", "Example Quest").expect("a game")]
    );
}

#[test]
fn add_dialog_close_drops_the_candidates() {
    let mut app = privacy_tab(true);
    detect_on(&mut app);
    games(&mut app, GamesAction::OpenAddDialog);
    app.apply(CoreEvent::Games(GamesEvent::Candidates(vec![Candidate {
        exe: "quest.exe".to_owned(),
        started_ms: None,
    }])));
    let mut form = add_game::Form::default();
    let close = add_game::update(&mut form, add_game::Message::Close, &app);
    assert!(matches!(
        close,
        Some(UserAction::Games(GamesAction::CloseAddDialog))
    ));
    app.apply(CoreEvent::User(close.expect("an action")));
    assert!(app.machine.games.candidates.is_empty());
    assert!(add_game::model(&app, &form).is_none());
}

#[test]
fn add_dialog_prefills_name_without_extension() {
    assert_eq!(
        add_game::name_from_exe("QuestLauncher.exe"),
        "QuestLauncher"
    );
    assert_eq!(add_game::name_from_exe("quest-game.x86_64"), "quest-game");
    assert_eq!(add_game::name_from_exe("hades"), "hades");
    assert_eq!(add_game::name_from_exe(".hidden"), ".hidden");
    assert_eq!(add_game::name_from_exe("C:\\Games\\Quest.exe"), "Quest");
    let mut app = privacy_tab(true);
    detect_on(&mut app);
    games(&mut app, GamesAction::OpenAddDialog);
    app.apply(CoreEvent::Games(GamesEvent::Candidates(vec![Candidate {
        exe: "Quest.exe".to_owned(),
        started_ms: None,
    }])));
    let mut form = add_game::Form::default();
    assert!(
        add_game::update(
            &mut form,
            add_game::Message::Pick("Quest.exe".to_owned()),
            &app
        )
        .is_none()
    );
    let model = add_game::model(&app, &form).expect("open");
    assert_eq!(model.name, "Quest");
    // A blank name cannot be added.
    add_game::update(&mut form, add_game::Message::Name("   ".to_owned()), &app);
    assert!(!add_game::model(&app, &form).expect("open").add_enabled);
    assert!(add_game::update(&mut form, add_game::Message::Add, &app).is_none());
    // Its `Debug` names nothing.
    assert!(!format!("{form:?} {model:?}").contains("Quest"));
}

fn popout(app: &App) -> status_popout::PopoutModel {
    status_popout::model(app, &status_popout::State::default()).expect("the popout is open")
}

#[test]
fn notice_shown_once_and_dismissed() {
    let mut app = privacy_tab(true);
    app.apply(CoreEvent::User(UserAction::CloseSettings));
    app.apply(CoreEvent::User(UserAction::OpenStatusPopout));
    let notice = popout(&app).game_notice.expect("the notice is shown");
    assert_eq!(notice.title, status_popout::GAME_NOTICE_TITLE);
    let mut state = status_popout::State::default();
    // "Set up" answers it and opens the section.
    let set_up = status_popout::update(&mut state, status_popout::Message::GameNoticeSetUp, &app);
    assert_eq!(
        debug(&set_up),
        debug(&[
            UserAction::CloseStatusPopout,
            UserAction::Games(GamesAction::DismissNotice),
            UserAction::OpenSettings(Some(SettingsTab::PrivacySafety)),
        ])
    );
    // "No thanks" answers it and leaves the popout open.
    let no = status_popout::update(&mut state, status_popout::Message::GameNoticeDismiss, &app);
    assert_eq!(
        debug(&no),
        debug(&[UserAction::Games(GamesAction::DismissNotice)])
    );
    for action in no {
        app.apply(CoreEvent::User(action));
    }
    assert!(popout(&app).game_notice.is_none());
    assert!(
        app.machine
            .settings
            .as_ref()
            .expect("loaded")
            .games
            .notice_seen
    );
}

#[test]
fn notice_not_shown_while_detecting() {
    let mut app = privacy_tab(true);
    detect_on(&mut app);
    app.apply(CoreEvent::User(UserAction::OpenStatusPopout));
    assert!(popout(&app).game_notice.is_none());
}

#[test]
fn notice_not_shown_without_the_capability() {
    let mut app = privacy_tab(false);
    app.apply(CoreEvent::User(UserAction::OpenStatusPopout));
    assert!(popout(&app).game_notice.is_none());
}

#[test]
fn unsupported_server_disables_sharing_and_says_so() {
    let mut app = privacy_tab(false);
    detect_on(&mut app);
    let model = model(&app);
    assert!(!model.supported);
    assert!(!model.share_enabled && !model.elapsed_enabled);
    assert_eq!(
        model.unsupported_note,
        Some(game_activity::UNSUPPORTED_NOTE)
    );
    // Detection still serves the stream button and the overlay.
    assert!(model.controls_enabled && model.add_enabled && model.profile_enabled);
    assert_eq!(
        action(&app, GamesMessage::Set(GamesSettingChange::Share(false))),
        None
    );
    let supported = privacy_tab(true);
    assert_eq!(self::model(&supported).unsupported_note, None);
}

/// The spec's sentence (game icons spec §7.6), word for word.
const SHARE_HELP_ICONS: &str = "Others see 'Playing <game>' and since when. For Steam games, \
     Aurora also tells the server which Steam game it is, so its icon can be shown. Nothing \
     else is sent.";
const SHARE_HELP: &str = "Others see 'Playing <game>' and since when. Nothing else is sent.";

#[test]
fn share_help_names_steam_only_with_capability() {
    // Game icons client plan Task 8: on a server with game icons, the help of "Show what I'm
    // playing to others" says that Steam games also send which game they are; anywhere else
    // it is today's.
    let mut app = privacy_tab(true);
    detect_on(&mut app);
    assert_eq!(model(&app).share_description, SHARE_HELP);
    assert_eq!(game_activity::SHARE_DESCRIPTION, SHARE_HELP);
    app.session.game_icons = true;
    assert_eq!(model(&app).share_description, SHARE_HELP_ICONS);
    assert_eq!(game_activity::SHARE_DESCRIPTION_ICONS, SHARE_HELP_ICONS);
    // The settings search finds the row by what it says.
    let found = |app: &App, words: &str| {
        settings::search::index(app).iter().any(|item| {
            item.description
                .as_deref()
                .is_some_and(|d| d.contains(words))
        })
    };
    assert!(found(&app, "which Steam game it is"));
    app.session.game_icons = false;
    assert!(!found(&app, "which Steam game it is"));
    assert!(found(&app, "Nothing else is sent"));
}

#[test]
fn no_new_switch() {
    // The section's controls are the same with and without game icons: only the help's
    // words differ.
    let mut app = privacy_tab(true);
    detect_on(&mut app);
    let without = model(&app);
    app.session.game_icons = true;
    let mut with = model(&app);
    assert_ne!(with, without);
    with.share_description = without.share_description;
    assert_eq!(with, without);
}

#[test]
fn elapsed_switch_follows_the_share_switch() {
    let mut app = privacy_tab(true);
    detect_on(&mut app);
    set(&mut app, GamesSettingChange::Share(false));
    let model = model(&app);
    assert!(model.share_enabled && !model.elapsed_enabled);
}

#[test]
fn no_custom_status_choice_exists() {
    let mut app = privacy_tab(true);
    detect_on(&mut app);
    let model = model(&app);
    let texts = [
        game_activity::TITLE,
        game_activity::DETECT_LABEL,
        game_activity::DETECT_DESCRIPTION,
        game_activity::SHARE_LABEL,
        game_activity::SHARE_DESCRIPTION,
        game_activity::ELAPSED_LABEL,
        game_activity::NOW_LABEL,
        game_activity::GAMES_LABEL,
        game_activity::ADD_GAME,
        game_activity::STREAM_BUTTON_LABEL,
        game_activity::STREAM_BUTTON_DESCRIPTION,
        game_activity::STREAM_WITH_LABEL,
        game_activity::WEB_HELP,
    ];
    for text in texts
        .into_iter()
        .chain(model.profiles.iter().map(|choice| choice.label.as_str()))
    {
        assert!(
            !text.to_lowercase().contains("custom status"),
            "a choice of the custom status: {text}"
        );
    }
}

fn overlay_model(app: &App) -> overlay::OverlayModel {
    overlay::model(app)
}

#[test]
fn overlay_when_has_three_choices() {
    let app = privacy_tab(true);
    let model = overlay_model(&app);
    assert_eq!(
        model
            .whens
            .iter()
            .map(|choice| choice.label.as_str())
            .collect::<Vec<_>>(),
        [
            "Only while Aurora is not focused",
            "Whenever I am in a call",
            "Only while a game is running",
        ]
    );
    assert_eq!(model.when_note, None);
}

#[test]
fn overlay_note_when_detection_off() {
    let mut app = privacy_tab(true);
    app.apply(CoreEvent::User(UserAction::Overlay(OverlayAction::Set(
        OverlaySettingChange::ShowWhen(ShowWhen::GameRunning),
    ))));
    assert_eq!(
        overlay_model(&app).when_note,
        Some(overlay::NEEDS_DETECTION_NOTE)
    );
    detect_on(&mut app);
    assert_eq!(overlay_model(&app).when_note, None);
}

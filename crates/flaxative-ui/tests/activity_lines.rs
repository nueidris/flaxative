//! The game activity lines and cards (Game activity plan, Task 12; spec §9.1, §9.3), against
//! the basic scenario's READY with the activity fixtures of Task 1 and the made-up game
//! "Example Quest": the member, DM and friends rows (the custom status keeps the line, a
//! controller icon at the row's end names the game; without one the game takes the line),
//! the profile's "Playing" card, the voice rows' and call tiles' second line, the own line in
//! the user area with its states and its menu, and the one-second clock that runs only while
//! a counter is on screen.

use flaxative_core::games::{
    GameKey, GamesAction, GamesEvent, GamesSettingChange, SeenGame, Source,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::social::friends_page;
use flaxative_core::{
    ApiResult, App, CoreEvent, CustomStatusDraft, FriendsTab, ProfileAnchor, SettingsTab,
    UserAction,
};
use flaxative_ui::screens::main::call::{self, tile};
use flaxative_ui::screens::main::status_popout::{self, ActivityItem, RowLine};
use flaxative_ui::screens::main::{member_list, profile_popout, user_area, voice_participants};
use fluxer_proto::{GatewayEvent, Snowflake, Timestamp, UserStatus};
use serde_json::Value;

mod common;
mod headless;
use common::{ADA, BOB, CHARLIE, DM_ADA, GUILD, HANGOUT, app_with_history_in_zone, voice_state};
use common::{user, voice_update};
use headless::Harness;

const PRESENCE_ACTIVITY: &str =
    include_str!("../../../fixtures/gateway/presence_update_activity.json");
const PRESENCE_ACTIVITY_CUSTOM: &str =
    include_str!("../../../fixtures/gateway/presence_update_activity_and_custom_status.json");
const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");

const NAME: &str = "Example Quest";
const APP_ID: u32 = 4_242_420;
/// The store's clock: 2026-11-21T19:00:00Z, 30 minutes after the fixtures' start.
const T0: i64 = 1_795_287_600_000;
/// The scan period of the runtime.
const SCAN: i64 = 15_000;

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms).expect("a timestamp")
}

/// Logged in as charlie with the settings loaded, #general open, the clock at [`T0`].
fn base() -> App {
    let mut app = app_with_history_in_zone(0, Vec::new());
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    app
}

fn presence(app: &mut App, fixture: &str, edit: impl FnOnce(&mut Value)) {
    let mut frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    edit(&mut frame["d"]);
    let event =
        GatewayEvent::from_dispatch("PRESENCE_UPDATE", frame["d"].clone()).expect("a presence");
    app.apply(CoreEvent::Gateway(event));
}

/// Ada playing "Example Quest" since 18:30, with no custom status.
fn ada_playing() -> App {
    let mut app = base();
    presence(&mut app, PRESENCE_ACTIVITY, |_| {});
    app
}

/// Ada playing "Example Quest" (no start time) with the custom status "heads down".
fn ada_playing_with_status() -> App {
    let mut app = base();
    presence(&mut app, PRESENCE_ACTIVITY_CUSTOM, |_| {});
    app
}

/// Ada with the custom status "heads down" and no game.
fn ada_status_only() -> App {
    let mut app = base();
    presence(&mut app, PRESENCE_ACTIVITY_CUSTOM, |d| {
        d["activities"] = Value::Array(Vec::new());
    });
    app
}

fn quest() -> SeenGame {
    SeenGame {
        key: GameKey::Steam(APP_ID),
        name: NAME.to_owned(),
        source: Source::Steam,
        pids: vec![7],
        started_ms: None,
    }
}

fn now_ms(app: &App) -> u64 {
    u64::try_from(app.notif_settings.now().unix_millis()).expect("after 1970")
}

fn scan(app: &mut App) {
    let at_ms = now_ms(app);
    app.apply(CoreEvent::Games(GamesEvent::Scan {
        at_ms,
        games: vec![quest()],
    }));
}

/// The user plays "Example Quest": detection on, two scans 15 s apart (the tracker counts it
/// from the first). `supported`: the server takes `activities`.
fn playing_myself(supported: bool) -> App {
    let mut app = base();
    app.session.presence_activities = supported;
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Detect(true))),
    );
    scan(&mut app);
    app.notif_settings.set_clock(Clock::Fixed(ts(T0 + SCAN)));
    scan(&mut app);
    app
}

/// `user_id`'s profile popout open, the profile fixture answered.
fn with_profile(app: &mut App, user_id: u64) {
    let guild_id = Some(GUILD);
    user(
        app,
        UserAction::OpenProfile {
            user_id: Snowflake(user_id),
            guild_id,
            anchor: ProfileAnchor {
                x: 1024.0,
                y: 132.0,
                width: 248.0,
                height: 40.0,
            },
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(user_id),
        guild_id,
        profile: Box::new(serde_json::from_str(PROFILE).expect("user_profile.json")),
    }));
}

#[test]
fn member_row_game_only() {
    let app = ada_playing();
    let line = status_popout::row_line(&app, Snowflake(ADA)).expect("a line");
    assert_eq!(line, RowLine::Playing(NAME.to_owned()));
    assert_eq!(line.text().as_deref(), Some("Playing Example Quest"));
    assert_eq!(line.tooltip(), None, "the line says it");
}

#[test]
fn member_row_custom_status_keeps_the_line() {
    let app = ada_playing_with_status();
    let custom = status_popout::line(&app, Snowflake(ADA)).expect("ada's custom status");
    assert_eq!(custom.text.as_deref(), Some("heads down"));
    let line = status_popout::row_line(&app, Snowflake(ADA)).expect("a line");
    assert_eq!(
        line,
        RowLine::Custom {
            status: custom,
            game: Some(NAME.to_owned()),
        }
    );
    assert_eq!(line.text(), None, "the custom status is drawn as today");
}

#[test]
fn member_row_icon_tooltip_names_the_game() {
    let app = ada_playing_with_status();
    let line = status_popout::row_line(&app, Snowflake(ADA)).expect("a line");
    assert_eq!(line.tooltip().as_deref(), Some("Playing Example Quest"));
}

#[test]
fn row_without_activity_unchanged() {
    let app = base();
    assert_eq!(status_popout::row_line(&app, Snowflake(ADA)), None);
    let app = ada_status_only();
    let line = status_popout::row_line(&app, Snowflake(ADA)).expect("a line");
    assert_eq!(
        line,
        RowLine::Custom {
            status: status_popout::line(&app, Snowflake(ADA)).expect("the custom status"),
            game: None,
        }
    );
    assert_eq!(line.tooltip(), None);
    // Offline users show no game, whatever the store last heard.
    let mut app = ada_playing();
    presence(&mut app, PRESENCE_ACTIVITY, |d| {
        d["status"] = Value::from("offline");
    });
    assert_eq!(status_popout::row_line(&app, Snowflake(ADA)), None);
}

#[test]
fn dm_and_friends_rows_follow_the_same_rule() {
    for app in [ada_playing(), ada_playing_with_status(), ada_status_only()] {
        let member = status_popout::row_line(&app, Snowflake(ADA));
        assert_eq!(status_popout::dm_line(&app, DM_ADA), member);
        let mut friends = app.clone();
        user(&mut friends, UserAction::OpenFriends(FriendsTab::All));
        let row = friends_page(&friends)
            .sections
            .into_iter()
            .flat_map(|section| section.rows)
            .find(|row| row.user == Snowflake(ADA))
            .expect("ada's friend row");
        assert_eq!(status_popout::friend_line(&friends, &row), member);
    }
}

#[test]
fn profile_shows_both() {
    let mut app = ada_playing_with_status();
    with_profile(&mut app, ADA);
    let popout = flaxative_core::selectors::profile::popout(&app).expect("the popout");
    let sections = profile_popout::sections_in(&popout, &app);
    let custom = sections
        .iter()
        .position(|section| *section == profile_popout::Section::CustomStatus)
        .expect("the custom status");
    let card = sections
        .iter()
        .position(|section| *section == profile_popout::Section::Activity)
        .expect("the Playing card");
    assert!(custom < card, "{sections:?}");
    // Without a game, the sections are today's.
    let mut app = ada_status_only();
    with_profile(&mut app, ADA);
    let popout = flaxative_core::selectors::profile::popout(&app).expect("the popout");
    assert_eq!(
        profile_popout::sections_in(&popout, &app),
        profile_popout::sections(&popout)
    );
}

#[test]
fn card_without_time_shows_name_only() {
    let app = ada_playing_with_status();
    let card = profile_popout::activity_card(&app, Snowflake(ADA)).expect("the card");
    assert_eq!(card.title, "Playing");
    assert_eq!(card.name, NAME);
    assert_eq!(card.time, None);
    // With a start: the time played, counted from it.
    let app = ada_playing();
    let card = profile_popout::activity_card(&app, Snowflake(ADA)).expect("the card");
    assert_eq!(card.time.as_deref(), Some("30:00"));
}

/// Ada (playing) and bob (not) in #Hangout.
fn hangout(mut app: App) -> App {
    voice_update(&mut app, voice_state(ADA, "ada-desktop"));
    voice_update(&mut app, voice_state(BOB, "bob-desktop"));
    app
}

fn participant(app: &App, user_id: u64) -> voice_participants::ParticipantModel {
    voice_participants::channel(app, HANGOUT, &voice_participants::State::default())
        .participants
        .into_iter()
        .find(|participant| participant.user_id == Snowflake(user_id))
        .expect("the participant")
}

/// The model carries the game's name (now the tile's tooltip, game icons spec §7.9) and the
/// call tiles theirs.
#[test]
fn voice_row_shows_game_name_only() {
    let app = hangout(ada_playing_with_status());
    assert_eq!(participant(&app, ADA).activity.as_deref(), Some(NAME));
    assert_eq!(participant(&app, BOB).activity, None);
    // The call tiles carry it too.
    let Some(call::CallViewModel::Call(model)) = call::model(&{
        let mut app = app.clone();
        user(
            &mut app,
            UserAction::JoinVoice {
                guild_id: Some(GUILD),
                channel_id: HANGOUT,
            },
        );
        voice_update(&mut app, voice_state(CHARLIE, "charlie-desktop"));
        user(&mut app, UserAction::SelectChannel(HANGOUT));
        app
    }) else {
        panic!("the call view");
    };
    let ada = model
        .tiles
        .iter()
        .find(|tile| tile.user_id == Snowflake(ADA))
        .expect("ada's tile");
    assert_eq!(ada.activity.as_deref(), Some(NAME));
    // A tile too small for the plate's second line shows none.
    assert!(tile::shows_activity(320.0));
    assert!(!tile::shows_activity(200.0));
}

#[test]
fn voice_row_height_unchanged_without_activity() {
    let app = hangout(ada_playing());
    let local = flaxative_ui::Local::default();
    let mut harness = Harness::new();
    let mut height = |participant: voice_participants::ParticipantModel| {
        let frame = harness.frame(
            voice_participants::list(HANGOUT, Some(GUILD), &[participant], &local.media)
                .expect("a list"),
        );
        frame.node().bounds().height
    };
    let bob = participant(&app, BOB);
    assert_eq!(bob.activity, None);
    // Bob's row is the row the selector alone makes, which knows nothing of games.
    let today = voice_participants::participants(
        &flaxative_core::selectors::voice_channel_participants(&app, HANGOUT),
        Some(Snowflake(CHARLIE)),
    )
    .into_iter()
    .find(|participant| participant.user_id == Snowflake(BOB))
    .expect("bob");
    assert!((height(bob.clone()) - height(today)).abs() < 0.5);
    // Ada's row has no second line any more (game icons spec §7.9): the game is the tile at
    // the row's end, and the row is as tall as bob's.
    let ada = participant(&app, ADA);
    assert!((height(ada) - height(bob)).abs() < 0.5);
}

#[test]
fn voice_row_tile_follows_the_activity_settings() {
    // Whatever hides the game from others hides the voice row's tile: the own row in
    // #Hangout shows the tile while the game is broadcast, none once "Don't show" hides it or
    // "Show what I'm playing" is off.
    let mut app = playing_myself(true);
    voice_update(&mut app, voice_state(CHARLIE, "charlie-desktop"));
    let me = participant(&app, CHARLIE);
    assert_eq!(voice_participants::game_tooltip(&me), Some(NAME));
    let mut hidden = app.clone();
    user(
        &mut hidden,
        UserAction::Games(GamesAction::Hide(GameKey::Steam(APP_ID))),
    );
    assert_eq!(
        voice_participants::game_tooltip(&participant(&hidden, CHARLIE)),
        None
    );
    let mut off = app.clone();
    user(
        &mut off,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Share(false))),
    );
    assert_eq!(
        voice_participants::game_tooltip(&participant(&off, CHARLIE)),
        None
    );
    // Another user's game goes with their presence.
    let ada = participant(&hangout(ada_status_only()), ADA);
    assert_eq!(voice_participants::game_tooltip(&ada), None);
    assert_eq!(ada.game_icon, None);
    let local = flaxative_ui::Local::default();
    let mut harness = Harness::new();
    for model in [participant(&hidden, CHARLIE), ada] {
        let mut frame = harness.frame(
            voice_participants::list(HANGOUT, Some(GUILD), &[model], &local.media).expect("a list"),
        );
        assert!(
            harness
                .containers(&mut frame, voice_participants::GAME_TILE_ID)
                .is_empty()
        );
    }
}

#[test]
fn own_view_carries_the_looked_up_icon() {
    // Game icons client plan Task 3: the own view's icon is the own lookup's answer for the
    // app id the own broadcast carries; nothing before it, nothing without the capability.
    use flaxative_core::games::icons::{Lookup, SteamAppId};
    use fluxer_proto::models::{GameIcon, IconHash, IconSource};
    use std::num::NonZeroU32;

    let icon = GameIcon {
        source: IconSource::Steam,
        hash: IconHash::parse("3f9c0a7d12e4b8a6").expect("hash"),
        cover: None,
    };
    let app_id = NonZeroU32::new(APP_ID).expect("not zero");
    let mut app = base();
    app.session.presence_activities = true;
    app.session.game_icons = true;
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Detect(true))),
    );
    scan(&mut app);
    app.notif_settings.set_clock(Clock::Fixed(ts(T0 + SCAN)));
    scan(&mut app);
    let me = app.session.user().expect("signed in").id;
    let view = status_popout::activity(&app, me).expect("playing");
    assert_eq!(view.name, NAME);
    assert_eq!(view.icon, None, "before the answer");
    assert_eq!(app.own_game_icons.lookup(app_id), Some(Lookup::Pending));
    let request = app
        .own_game_icons
        .request_of(app_id)
        .expect("the lookup on its way");
    app.apply(CoreEvent::Api(ApiResult::OwnGameIcon {
        id: request,
        app_id: SteamAppId::new(app_id),
        icon: Some(icon),
    }));
    let view = status_popout::activity(&app, me).expect("playing");
    assert_eq!(view.icon, Some(icon), "after the answer");
    // The capability gone: the own view has no icon again.
    app.session.game_icons = false;
    let view = status_popout::activity(&app, me).expect("playing");
    assert_eq!(view.icon, None, "without the capability");
}

#[test]
fn own_line_replaces_custom_status_line_while_playing() {
    let mut app = playing_myself(true);
    user(
        &mut app,
        UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: "heads down".to_owned(),
            emoji: None,
            clear_after: None,
        })),
    );
    let controls = user_area::controls(&app);
    assert!(controls.custom_status.is_some(), "the custom status is set");
    let line = controls.own_line.clone().expect("the own line");
    assert_eq!(line.name, NAME);
    assert_eq!(user_area::shown_line(&controls), user_area::ShownLine::Game);
    // No game: the custom status line, as today.
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Detect(false))),
    );
    let controls = user_area::controls(&app);
    assert_eq!(controls.own_line, None);
    assert_eq!(
        user_area::shown_line(&controls),
        user_area::ShownLine::CustomStatus
    );
}

#[test]
fn own_line_states() {
    // Shown: the name and the counter, no note.
    let app = playing_myself(true);
    let line = user_area::own_line(&app).expect("the own line");
    assert_eq!(line.name, NAME);
    assert_eq!(line.counter, "0:15");
    assert_eq!(line.note, None);
    // A server without the capability.
    let app = playing_myself(false);
    let line = user_area::own_line(&app).expect("the own line");
    assert_eq!(line.note, Some(user_area::UNSUPPORTED_SERVER));
    assert_eq!(
        user_area::UNSUPPORTED_SERVER,
        "Only you can see this — this server does not support game activity"
    );
    // Sharing off, and a hidden game.
    let mut app = playing_myself(true);
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Share(false))),
    );
    let line = user_area::own_line(&app).expect("the own line");
    assert_eq!(line.note, Some(user_area::ONLY_YOU));
    assert_eq!(user_area::ONLY_YOU, "Only you can see this");
    let mut app = playing_myself(true);
    user(
        &mut app,
        UserAction::Games(GamesAction::Hide(GameKey::Steam(APP_ID))),
    );
    assert_eq!(
        user_area::own_line(&app).and_then(|line| line.note),
        Some(user_area::ONLY_YOU)
    );
    // Invisible.
    let mut app = playing_myself(true);
    user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Invisible,
            duration: None,
        },
    );
    assert_eq!(
        user_area::own_line(&app).and_then(|line| line.note),
        Some(user_area::NOT_WHILE_INVISIBLE)
    );
    assert_eq!(
        user_area::NOT_WHILE_INVISIBLE,
        "Not shown while you are invisible"
    );
    // No game: no line.
    assert_eq!(user_area::own_line(&base()), None);
    // The line's `Debug` names no game.
    let line = user_area::own_line(&playing_myself(true)).expect("the own line");
    assert!(!format!("{line:?}").contains(NAME));
}

#[test]
fn own_menu_emits_hide_and_stop() {
    let app = playing_myself(true);
    let labels: Vec<(ActivityItem, String)> = status_popout::activity_menu(&app);
    assert_eq!(
        labels,
        vec![
            (
                ActivityItem::DontShow,
                "Don't show Example Quest".to_owned()
            ),
            (ActivityItem::StopShowing, "Stop showing games".to_owned()),
            (ActivityItem::Settings, "Game activity settings".to_owned()),
        ],
        "no \"Stream\" until quick share says so"
    );
    let pick = |item: ActivityItem| {
        let mut state = status_popout::State::default();
        status_popout::update(
            &mut state,
            status_popout::Message::ActivityMenu(iced::Rectangle::default()),
            &app,
        );
        assert!(state.activity_menu.is_some(), "the menu opens");
        let actions =
            status_popout::update(&mut state, status_popout::Message::Activity(item), &app);
        assert!(state.activity_menu.is_none(), "a pick closes it");
        actions
    };
    assert_actions!(
        pick(ActivityItem::DontShow),
        vec![UserAction::Games(GamesAction::Hide(GameKey::Steam(APP_ID)))]
    );
    assert_actions!(
        pick(ActivityItem::StopShowing),
        vec![UserAction::Games(GamesAction::Set(
            GamesSettingChange::Share(false)
        ))]
    );
    assert_actions!(
        pick(ActivityItem::Settings),
        vec![UserAction::OpenSettings(Some(SettingsTab::PrivacySafety))]
    );
    // A hidden game is not offered again, and with sharing off there is nothing to stop.
    let mut app = playing_myself(true);
    user(
        &mut app,
        UserAction::Games(GamesAction::Hide(GameKey::Steam(APP_ID))),
    );
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Share(false))),
    );
    assert_eq!(
        status_popout::activity_menu(&app),
        vec![(ActivityItem::Settings, "Game activity settings".to_owned())]
    );
}

/// The own activity menu and the status popout are never open together (Game activity
/// plan Task 18): opening one closes the other.
#[test]
fn activity_menu_and_status_popout_close_each_other() {
    let mut app = playing_myself(true);
    let mut state = status_popout::State::default();
    let bounds = iced::Rectangle::default();
    // The menu is open; opening the popout folds it away.
    status_popout::update(
        &mut state,
        status_popout::Message::ActivityMenu(bounds),
        &app,
    );
    assert!(state.activity_menu.is_some());
    let actions = status_popout::update(&mut state, status_popout::Message::Open(bounds), &app);
    assert_actions!(actions, vec![UserAction::OpenStatusPopout]);
    assert!(state.activity_menu.is_none(), "the popout closed the menu");
    user(&mut app, UserAction::OpenStatusPopout);
    // The popout is open; opening the menu closes it.
    let actions = status_popout::update(
        &mut state,
        status_popout::Message::ActivityMenu(bounds),
        &app,
    );
    assert!(state.activity_menu.is_some(), "the menu opens");
    assert_actions!(actions, vec![UserAction::CloseStatusPopout]);
}

/// In #Hangout (charlie owns "Forked", so he may stream) with "Example Quest" running and
/// "Stream button" on: the menu offers "Stream Example Quest" (`rules::quick_share`, Task 14),
/// which asks for the quick share.
#[test]
fn own_menu_offers_stream_when_quick_share_does() {
    let mut app = playing_myself(true);
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::QuickShare(true))),
    );
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    voice_update(&mut app, voice_state(CHARLIE, "mine"));
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    let event = GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", frame["d"].clone())
        .expect("a voice server update");
    app.apply(CoreEvent::Gateway(event));
    app.apply(CoreEvent::Voice(
        flaxative_core::voice::VoiceEvent::Connected,
    ));
    assert!(flaxative_core::games::rules::quick_share(&app).is_some());
    let items = status_popout::activity_menu(&app);
    assert_eq!(
        items.get(2),
        Some(&(ActivityItem::Stream, format!("Stream {NAME}")))
    );
    let mut state = status_popout::State::default();
    let actions = status_popout::update(
        &mut state,
        status_popout::Message::Activity(ActivityItem::Stream),
        &app,
    );
    assert_actions!(actions, vec![UserAction::QuickShareGame]);
}

#[test]
fn no_tick_without_a_visible_counter() {
    // Nothing: no clock.
    assert!(!user_area::counter_shown(&base()));
    // Other people's games alone run no per-second clock (the member list's times are to
    // the minute, #1257).
    assert!(!user_area::counter_shown(&ada_playing()));
    // The own line counts.
    assert!(user_area::counter_shown(&playing_myself(true)));
    // A profile card with a start counts; one without shows no time.
    let mut app = ada_playing();
    with_profile(&mut app, ADA);
    assert!(user_area::counter_shown(&app));
    let mut app = ada_playing_with_status();
    with_profile(&mut app, ADA);
    assert!(!user_area::counter_shown(&app));
    // The settings screen hides the user area.
    let mut app = playing_myself(true);
    user(&mut app, UserAction::OpenSettings(None));
    assert!(!user_area::counter_shown(&app));
}

// --- The member list's game block (#1413) ---------------------------------------------------

/// The window at 1280 × 800, the member list included.
const WINDOW: iced::Size = iced::Size::new(1280.0, 800.0);

/// The texts of the whole window, the member list included.
fn window_texts(app: &App) -> Vec<String> {
    window_placed(app)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

/// The texts of the whole window with their bounds.
fn window_placed(app: &App) -> Vec<(String, iced::Rectangle)> {
    let local = flaxative_ui::Local::default();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(flaxative_ui::view(app, &local));
    harness.placed(&mut frame)
}

/// The bounds of the first text `text` of the window.
fn placed_at(placed: &[(String, iced::Rectangle)], text: &str) -> iced::Rectangle {
    placed
        .iter()
        .find(|(shown, _)| shown == text)
        .unwrap_or_else(|| panic!("no {text:?} in {placed:?}"))
        .1
}

fn block(app: &App, user_id: u64) -> Option<member_list::GameBlock> {
    member_list::game_block(app, Snowflake(user_id), app.notif_settings.now())
}

/// Ada's start moved to `ms`, or taken away (`None`).
fn ada_started(app: &mut App, ms: Option<i64>) {
    presence(app, PRESENCE_ACTIVITY, |d| {
        let entry = d["activities"][0].as_object_mut().expect("an entry");
        match ms {
            Some(ms) => {
                entry.insert("started_at".to_owned(), Value::from(ms));
            }
            None => {
                entry.remove("started_at");
            }
        }
    });
}

#[test]
fn member_row_shows_the_game_block() {
    // Ada since 18:30, the clock at 19:00: the game's name on its own line, no "Playing",
    // and the clock under it.
    let app = ada_playing();
    let shown = block(&app, ADA).expect("a block");
    assert_eq!(shown.name, NAME);
    assert_eq!(shown.clock.as_deref(), Some("30:00"));
    assert!(!format!("{shown:?}").contains("Example"), "{shown:?}");
    let texts = window_texts(&app);
    assert!(texts.iter().any(|text| text == NAME), "{texts:?}");
    assert!(texts.iter().any(|text| text == "30:00"), "{texts:?}");
    assert!(
        !texts.iter().any(|text| text.starts_with("Playing")),
        "{texts:?}"
    );
    // No start shared: the name alone, no clock.
    let mut app = ada_playing();
    ada_started(&mut app, None);
    assert_eq!(block(&app, ADA).expect("a block").clock, None);
    let texts = window_texts(&app);
    assert!(texts.iter().any(|text| text == NAME), "{texts:?}");
    assert!(!texts.iter().any(|text| text.contains(':')), "{texts:?}");
    // A start in the future (clocks differ): it counts from now.
    let mut app = ada_playing();
    ada_started(&mut app, Some(T0 + 90_000));
    assert_eq!(
        block(&app, ADA).expect("a block").clock.as_deref(),
        Some("0:00")
    );
    // Nobody playing: no block.
    assert_eq!(block(&base(), ADA), None);
}

#[test]
fn member_row_clock_counts_at_draw_time() {
    // The clock is the store's clock as the row is drawn: nothing in the store changes.
    let mut app = ada_playing();
    for (now, clock) in [
        (T0 + 59_000, "30:59"),
        (T0 + 29 * 60_000 + 59_000, "59:59"),
        (T0 + 30 * 60_000, "1:00:00"),
        (T0 + 30 * 60_000 + 47 * 60_000 + 31_000, "1:47:31"),
        // Past 99 hours, the hours count on.
        (
            T0 - 30 * 60_000 + (123 * 3_600 + 4 * 60 + 5) * 1_000,
            "123:04:05",
        ),
    ] {
        app.notif_settings.set_clock(Clock::Fixed(ts(now)));
        assert_eq!(
            block(&app, ADA).and_then(|shown| shown.clock).as_deref(),
            Some(clock)
        );
        let texts = window_texts(&app);
        assert!(texts.iter().any(|text| text == clock), "{clock}: {texts:?}");
    }
}

#[test]
fn custom_status_keeps_the_line_and_the_game_is_a_glyph() {
    // A custom status and a game with a start (spec §9.1, game icons §7.8, member list ranges
    // spec §5.2): in a community's row, the name and the status under it, no game's line (the
    // controller glyph at the row's end, its tooltip "Playing <game>") and no clock; the game
    // and its clock are on the Activity card above the groups.
    let mut app = ada_playing_with_status();
    presence(&mut app, PRESENCE_ACTIVITY_CUSTOM, |d| {
        d["activities"][0]["started_at"] = Value::from(T0 - 3_600_000 - 23 * 60_000);
    });
    let placed = window_placed(&app);
    let status = placed_at(&placed, "heads down");
    let games: Vec<iced::Rectangle> = placed
        .iter()
        .filter(|(text, _)| text == NAME)
        .map(|(_, bounds)| *bounds)
        .collect();
    assert_eq!(games.len(), 1, "the card's only: {placed:?}");
    let clock = placed_at(&placed, "1:23:00");
    // The card first (the clock under its game), then the row.
    assert!(games[0].y < clock.y && clock.y < status.y, "{placed:?}");
    // The DM and friends rows keep theirs: the icon's tooltip names the game.
    let line = status_popout::row_line(&app, Snowflake(ADA)).expect("a line");
    assert_eq!(line.tooltip().as_deref(), Some("Playing Example Quest"));
}

#[test]
fn member_row_heights() {
    let row_in = |kind, custom_status: bool, game: Option<member_list::GameBlock>| {
        member_list::row_height(
            &flaxative_ui::screens::main::MemberModel {
                user_id: Snowflake(ADA),
                name: "ada".to_owned(),
                status: fluxer_proto::UserStatus::Online,
                owner: false,
                role_color: None,
                bot: false,
                avatar: flaxative_core::Avatar::Default(0),
                custom_status: custom_status.then(|| flaxative_core::presence::CustomStatusView {
                    text: Some("away".to_owned()),
                    emoji: None,
                    expires_at: None,
                }),
                game,
                cosmetics: None,
            },
            kind,
        )
    };
    let row = |custom_status, game| row_in(member_list::ListKind::GroupDm, custom_status, game);
    let game = |clock: Option<&str>| member_list::GameBlock {
        name: NAME.to_owned(),
        clock: clock.map(str::to_owned),
        since: None,
        icon: None,
        key: flaxative_core::games::groups::PlayKey::of(NAME, None),
    };
    // 4 px padding above and below; the name 20 (the avatar 32 beside it), a custom status
    // 14, the game's line 14 (§7.8), clock or not.
    assert_eq!(row(false, None), 40.0);
    assert_eq!(row(true, None), 42.0);
    assert_eq!(row(false, Some(game(Some("1:47:31")))), 42.0);
    assert_eq!(row(false, Some(game(None))), 42.0);
    assert_eq!(row(true, Some(game(Some("1:47:31")))), 56.0);
    assert_eq!(row(true, Some(game(None))), 56.0);
    // A community's row: one line under the name, the status's when there are both.
    let community = member_list::ListKind::Community;
    assert_eq!(row_in(community, true, Some(game(Some("1:47:31")))), 42.0);
    assert_eq!(row_in(community, false, Some(game(None))), 42.0);
    // In the list: the game's line under the name, and the next row after it.
    let placed = window_placed(&ada_playing());
    let list: Vec<&(String, iced::Rectangle)> = placed
        .iter()
        .filter(|(_, bounds)| bounds.x > 1280.0 - 260.0)
        .collect();
    let row_game = list
        .iter()
        .rev()
        .find(|(text, _)| text == NAME)
        .map(|(_, bounds)| *bounds)
        .expect("the row's game");
    let after = list
        .iter()
        .map(|(_, bounds)| bounds.y)
        .filter(|y| *y > row_game.y + 0.5)
        .fold(f32::INFINITY, f32::min);
    assert!(
        after >= row_game.y + status_popout::LINE_HEIGHT,
        "the next row overlaps the game's line: {list:?}"
    );
}

#[test]
fn long_game_name_holds_one_line_with_a_tooltip() {
    use iced::advanced::mouse;
    use iced::{Event, Point};
    let long = "Example Quest: The Extraordinarily Long Anniversary Edition";
    let mut app = ada_playing();
    presence(&mut app, PRESENCE_ACTIVITY, |d| {
        d["activities"][0]["name"] = Value::from(long);
    });
    let local = flaxative_ui::Local::default();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(flaxative_ui::view(&app, &local));
    let placed = harness.placed(&mut frame);
    let (cut, bounds) = placed
        .iter()
        .find(|(text, _)| text.starts_with("Example Quest") && text.ends_with('…'))
        .unwrap_or_else(|| panic!("no cut game name in {placed:?}"))
        .clone();
    assert!(!cut.contains("Anniversary"), "{cut}");
    assert!(
        bounds.height <= member_list::GAME_LINE_HEIGHT + 0.5,
        "{bounds:?}"
    );
    // Inside the list (the window's right edge less the list's 8 px padding and the row's).
    assert!(
        bounds.x + bounds.width <= WINDOW.width - 16.0 + 0.5,
        "{bounds:?}"
    );
    // The clock still shows under it.
    assert!(placed.iter().any(|(text, _)| text == "30:00"), "{placed:?}");
    // On the pointer, the tooltip has the whole name.
    let at = Point::new(bounds.center_x(), bounds.center_y());
    let _ = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(flaxative_ui::view(&app, &local), tree);
    // (iced's tooltip overlay does not list its text to an operation: the card is there.)
    assert!(harness.overlay(&mut frame).is_some(), "the tooltip is open");
    // A name that fits has no tooltip.
    let app = ada_playing();
    let mut frame = harness.frame(flaxative_ui::view(&app, &local));
    let game = placed_at(&harness.placed(&mut frame), NAME);
    let at = Point::new(game.center_x(), game.center_y());
    let _ = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    let tree = frame.into_tree();
    let mut frame = harness.frame_after(flaxative_ui::view(&app, &local), tree);
    assert!(harness.overlay(&mut frame).is_none(), "no tooltip");
}

#[test]
fn clock_ticks_only_while_a_member_row_shows_one() {
    use flaxative_ui::screens::main;
    // Nobody playing, or playing without a start: no timer.
    assert!(!main::ticks_every_second(&base()));
    assert!(!main::ticks_every_second(&ada_playing_with_status()));
    let mut app = ada_playing();
    ada_started(&mut app, None);
    assert!(!main::ticks_every_second(&app));
    // Ada's row has a clock: once a second, and the clock is in the window.
    let app = ada_playing();
    assert!(main::member_list::clock_shown(&app));
    assert!(main::ticks_every_second(&app));
    assert!(window_texts(&app).iter().any(|text| text == "30:00"));
    // The member list closed, or the settings over it: no timer.
    let mut closed = ada_playing();
    closed.ui.member_list_open = false;
    assert!(!main::ticks_every_second(&closed));
    assert!(!window_texts(&closed).iter().any(|text| text == "30:00"));
    let mut settings = ada_playing();
    user(&mut settings, UserAction::OpenSettings(None));
    assert!(!main::ticks_every_second(&settings));
    // Someone with a start who is not in the list shown: no timer.
    let mut app = base();
    presence(&mut app, PRESENCE_ACTIVITY, |d| {
        d["user"]["id"] = Value::from("1554240000000099999");
        d["user"]["username"] = Value::from("stranger");
    });
    assert!(
        app.presence
            .activity_by_user
            .contains_key(&Snowflake(1_554_240_000_000_099_999)),
        "the store has the stranger's game"
    );
    assert!(!main::ticks_every_second(&app));
}

/// The full-window screens and panes that take the member list's place: no timer under them
/// (#1415 review, finding 1), and the window indeed shows no clock.
#[test]
fn no_tick_while_something_takes_the_member_lists_place() {
    use flaxative_core::admin::AdminAction;
    use flaxative_core::admin::members::MembersPageAction;
    use flaxative_ui::screens::main;
    let covered = |name: &str, app: &App| {
        assert!(!main::ticks_every_second(app), "{name}: the clock ticks");
        assert!(
            !window_texts(app).iter().any(|text| text == "30:00"),
            "{name}: a clock is drawn"
        );
    };
    // Search results.
    let mut app = ada_playing();
    app.chat.search.open = true;
    covered("search", &app);
    // Community settings.
    let mut app = ada_playing();
    user(
        &mut app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None,
        }),
    );
    assert!(flaxative_ui::screens::entity_settings::guild::model(&app).is_some());
    covered("community settings", &app);
    // Channel settings.
    let mut app = ada_playing();
    user(
        &mut app,
        UserAction::Admin(AdminAction::OpenChannelSettings {
            channel_id: common::GENERAL,
            tab: None,
        }),
    );
    assert!(flaxative_ui::screens::entity_settings::channel::model(&app).is_some());
    covered("channel settings", &app);
    // The members page.
    let mut app = ada_playing();
    user(
        &mut app,
        UserAction::Admin(AdminAction::MembersPage(MembersPageAction::Open {
            guild_id: GUILD,
        })),
    );
    assert!(main::members_page::shown(&app));
    covered("members page", &app);
    // A forum, and a thread's panel (the `textchat` scenario).
    let mut app = common::forum_app(common::IDEAS);
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    presence(&mut app, PRESENCE_ACTIVITY, |_| {});
    covered("forum", &app);
    let mut app = common::textchat_app(None);
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(common::GENERAL));
    presence(&mut app, PRESENCE_ACTIVITY, |_| {});
    assert!(
        main::ticks_every_second(&app),
        "the textchat scenario's list shows ada's clock"
    );
    user(
        &mut app,
        UserAction::OpenThread(Snowflake(1_554_256_794_769_948_672)),
    );
    assert!(main::threads::panel::model(&app).is_some());
    covered("thread panel", &app);
}

/// The gate asks the shown list whether a player is in it without building the list's model
/// (#1415 review, note 4); it agrees with the model for every member and a stranger.
#[test]
fn clock_gate_membership_agrees_with_the_list() {
    use flaxative_ui::screens::main;
    let app = ada_playing();
    let model = main::model(&app);
    let groups = &model.members.as_ref().expect("the list is open").groups();
    for member in groups.iter().flat_map(|group| &group.members) {
        assert_eq!(
            main::member_list::in_shown_list(&app, member.user_id),
            Some(true),
            "{:?}",
            member.user_id
        );
    }
    assert_eq!(
        main::member_list::in_shown_list(&app, Snowflake(1_554_240_000_000_099_999)),
        Some(false)
    );
    let mut closed = ada_playing();
    closed.ui.member_list_open = false;
    assert_eq!(
        main::member_list::in_shown_list(&closed, Snowflake(ADA)),
        None
    );
}

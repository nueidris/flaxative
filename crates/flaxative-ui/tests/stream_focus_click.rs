//! Choosing which watched stream is large (Charles, 2026-11-27): a left click on a watched
//! stream in the focus layout's mini grid, or in the fullscreen members row, makes it the
//! large one, keeps every stream watched, and wins over a pinned participant; the stream
//! menu has the same row. View state only: the store hears nothing. When the large stream
//! is no longer watched, the most recently watched of the others takes its place.
//!
//! The store is driven through `App::apply` with the fixtures; the widgets run through
//! iced's widget protocol with the software renderer.

use flaxative_core::voice::camera::{CameraAction, ConnectionRef};
use flaxative_core::voice::{CallLayout, TrackSource, VoiceEvent, VoiceSettingChange};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::call::focus::{self, Target};
use flaxative_ui::screens::main::call::grid::Entry;
use flaxative_ui::screens::main::call::{self, CallViewModel, stream_tile};
use flaxative_ui::screens::main::{self, stream_menu};
use fluxer_proto::stream::StreamKey;
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::{Point, Size, mouse};
use serde_json::Value;

mod common;
mod headless;
use common::{
    ADA, BOB, CHARLIE, GRACE, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update,
};
use headless::Harness;

/// The connection id of `fixtures/gateway/voice_server_update.json`.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "brisk-marten";
const BOBS: &str = "quiet-otter";
/// grace, a third streamer.
const GRACES: &str = "tawny-heron";
/// Tall enough that the whole mini grid is on screen.
const VIEW: Size = Size::new(1280.0, 2000.0);

fn key(connection: &str) -> StreamKey {
    StreamKey::new(Some(GUILD), Some(HANGOUT), connection)
}

/// In #Hangout and looking at it.
fn in_call() -> App {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    let event = GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", frame["d"].clone())
        .expect("a voice server update");
    app.apply(CoreEvent::Gateway(event));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    app
}

/// `user` enters #Hangout as `connection`, sharing a screen.
fn streamer(app: &mut App, user_id: u64, connection: &str) {
    let mut state = voice_state(user_id, connection);
    state["self_stream"] = true.into();
    voice_update(app, state);
    let identity = format!("user_{user_id}_{connection}");
    app.apply(CoreEvent::Voice(VoiceEvent::ParticipantJoined {
        identity: identity.clone(),
    }));
    app.apply(CoreEvent::Voice(VoiceEvent::TrackPublished {
        identity,
        sid: format!("TR_{connection}_screen"),
        source: TrackSource::ScreenShare,
    }));
}

fn call_model(app: &App) -> call::CallModel {
    match call::model(app) {
        Some(CallViewModel::Call(model)) => model,
        other => panic!("expected the call view, got {other:?}"),
    }
}

/// The key of the stream drawn large.
fn large(app: &App, state: &call::State) -> Option<StreamKey> {
    call::large(&call_model(app), state).map(|tile| tile.key.clone())
}

/// The streams drawn small besides the large tile.
fn small_streams(app: &App, state: &call::State) -> Vec<StreamKey> {
    let call = call_model(app);
    let target = call::main_target(&call, state).expect("something large");
    focus::others(&call, &target)
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Stream(index) => Some(call.streams[index].key.clone()),
            Entry::Participant(_) => None,
        })
        .collect()
}

/// ada and bob share; ada is watched, then bob added: bob is large.
fn two_watched() -> (App, Local) {
    let mut app = in_call();
    streamer(&mut app, ADA, ADAS);
    streamer(&mut app, BOB, BOBS);
    let mut local = Local::default();
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    user(&mut app, UserAction::AddStream(key(BOBS)));
    local.call.sync(&app);
    (app, local)
}

/// What a left click on the body of each stream tile of the call view publishes, with the
/// pointer's look there: one entry per tile, found by its LIVE badge.
fn tile_clicks(app: &App, state: &call::State) -> Vec<(Vec<call::Message>, mouse::Interaction)> {
    let media = main::media::State::default();
    let call = call_model(app);
    let mut harness = Harness::sized(VIEW);
    let mut frame = harness.frame(call::view(&call, &media, state));
    let badges: Vec<Point> = harness
        .placed_texts(&mut frame)
        .into_iter()
        .filter(|(text, _)| text == "LIVE")
        .map(|(_, bounds)| bounds.center())
        .collect();
    assert!(!badges.is_empty(), "no stream tile drawn");
    badges
        .into_iter()
        .map(|badge| {
            // Left of and under the badge: the tile's body, clear of its pill and buttons.
            let at = Point::new(badge.x - 100.0, badge.y + 50.0);
            let mut frame = harness.frame(call::view(&call, &media, state));
            let look = harness.interaction(&frame, at);
            (harness.click(&mut frame, at, mouse::Button::Left), look)
        })
        .collect()
}

/// The `FocusStream` keys published by clicks on the call view's stream tiles.
fn focus_clicks(app: &App, state: &call::State) -> Vec<StreamKey> {
    tile_clicks(app, state)
        .into_iter()
        .flat_map(|(messages, _)| messages)
        .filter_map(|message| match message {
            call::Message::FocusStream(key) => Some(key),
            _ => None,
        })
        .collect()
}

/// Sends `message` as the call view does and returns what the store was told.
fn send(local: &mut Local, app: &App, message: call::Message) -> Vec<UserAction> {
    main::update(local, main::Message::Call(message), app)
}

#[test]
fn clicking_the_second_of_two_watched_streams_makes_it_large() {
    let (app, mut local) = two_watched();
    // The one watched last is large, the other small.
    assert_eq!(large(&app, &local.call), Some(key(BOBS)));
    assert_eq!(small_streams(&app, &local.call), [key(ADAS)]);

    // The small one asks to be large; the large one asks nothing; both show the pointer
    // only where a click does something.
    let clicks = tile_clicks(&app, &local.call);
    let small: Vec<_> = clicks
        .iter()
        .filter(|(messages, _)| messages.contains(&call::Message::FocusStream(key(ADAS))))
        .collect();
    assert_eq!(small.len(), 1, "{clicks:?}");
    assert_eq!(small[0].1, mouse::Interaction::Pointer);
    assert_eq!(focus_clicks(&app, &local.call), [key(ADAS)]);

    // The store hears nothing; ada is large, bob small, both still watched.
    let told = send(&mut local, &app, call::Message::FocusStream(key(ADAS)));
    assert!(told.is_empty(), "{told:?}");
    local.call.sync(&app);
    assert_eq!(large(&app, &local.call), Some(key(ADAS)));
    assert_eq!(small_streams(&app, &local.call), [key(BOBS)]);
    assert_eq!(app.voice.streams.watching, [key(ADAS), key(BOBS)]);
    // And now bob's tile is the one to click.
    assert_eq!(focus_clicks(&app, &local.call), [key(BOBS)]);
    // Clicking the large one again changes nothing.
    send(&mut local, &app, call::Message::FocusStream(key(ADAS)));
    assert_eq!(large(&app, &local.call), Some(key(ADAS)));
}

#[test]
fn clicking_one_of_three_watched_streams_keeps_the_others_listed() {
    let (mut app, mut local) = two_watched();
    streamer(&mut app, GRACE, GRACES);
    user(&mut app, UserAction::AddStream(key(GRACES)));
    local.call.sync(&app);
    // The newest is large.
    assert_eq!(large(&app, &local.call), Some(key(GRACES)));
    let mut clickable = focus_clicks(&app, &local.call);
    clickable.sort_by_key(|key| key.connection_id.clone());
    assert_eq!(clickable, [key(ADAS), key(BOBS)]);

    assert!(send(&mut local, &app, call::Message::FocusStream(key(BOBS))).is_empty());
    local.call.sync(&app);
    assert_eq!(large(&app, &local.call), Some(key(BOBS)));
    let mut small = small_streams(&app, &local.call);
    small.sort_by_key(|key| key.connection_id.clone());
    assert_eq!(small, [key(ADAS), key(GRACES)]);
    assert_eq!(app.voice.streams.watching.len(), 3);
}

#[test]
fn the_choice_lasts_until_its_stream_goes_then_the_next_takes_over() {
    let (mut app, mut local) = two_watched();
    streamer(&mut app, GRACE, GRACES);
    user(&mut app, UserAction::AddStream(key(GRACES)));
    local.call.sync(&app);
    send(&mut local, &app, call::Message::FocusStream(key(ADAS)));
    // Syncing again (nothing changed) keeps the choice.
    local.call.sync(&app);
    local.call.sync(&app);
    assert_eq!(large(&app, &local.call), Some(key(ADAS)));

    // A stream no longer watched that was not large: the choice stays.
    user(&mut app, UserAction::StopWatching(key(BOBS)));
    local.call.sync(&app);
    assert_eq!(large(&app, &local.call), Some(key(ADAS)));

    // The large one is no longer watched: the most recently watched of the others is
    // large, not the grid.
    user(&mut app, UserAction::AddStream(key(BOBS)));
    local.call.sync(&app);
    // bob was watched again later: he took the focus, as a newly watched stream does.
    assert_eq!(large(&app, &local.call), Some(key(BOBS)));
    send(&mut local, &app, call::Message::FocusStream(key(ADAS)));
    user(&mut app, UserAction::StopWatching(key(ADAS)));
    local.call.sync(&app);
    assert_eq!(large(&app, &local.call), Some(key(BOBS)));
    // grace still watched and small; ada small too, no longer watched ("Watch stream").
    let mut small = small_streams(&app, &local.call);
    small.sort_by_key(|key| key.connection_id.clone());
    assert_eq!(small, [key(ADAS), key(GRACES)]);
    assert_eq!(focus_clicks(&app, &local.call), [key(GRACES)]);

    // The last one alone: it is large.
    user(&mut app, UserAction::StopWatching(key(BOBS)));
    local.call.sync(&app);
    assert_eq!(large(&app, &local.call), Some(key(GRACES)));
    // None left: nothing is large.
    user(&mut app, UserAction::StopWatching(key(GRACES)));
    local.call.sync(&app);
    assert_eq!(local.call.focus, None);
}

#[test]
fn a_clicked_stream_wins_over_a_pinned_participant() {
    let (mut app, mut local) = two_watched();
    // "Focus this person" on charlie after the streams: charlie is large.
    user(
        &mut app,
        UserAction::Camera(CameraAction::Focus(ConnectionRef {
            user_id: Snowflake(CHARLIE),
            connection_id: MINE.to_owned(),
        })),
    );
    local.call.sync(&app);
    let call = call_model(&app);
    assert!(matches!(
        call::main_target(&call, &local.call),
        Some(Target::Participant(tile)) if tile.connection_id == MINE
    ));
    // Both streams are small and either can be clicked.
    let mut clickable = focus_clicks(&app, &local.call);
    clickable.sort_by_key(|key| key.connection_id.clone());
    assert_eq!(clickable, [key(ADAS), key(BOBS)]);

    // ada clicked: her stream is large, the pin stays in the store.
    assert!(send(&mut local, &app, call::Message::FocusStream(key(ADAS))).is_empty());
    local.call.sync(&app);
    assert_eq!(large(&app, &local.call), Some(key(ADAS)));
    assert!(app.voice.camera.remote.pinned().is_some());
    // Even the stream that was the focus under the pin: bob clicked, bob large.
    send(&mut local, &app, call::Message::FocusStream(key(BOBS)));
    assert_eq!(large(&app, &local.call), Some(key(BOBS)));
}

#[test]
fn fullscreen_members_row_streams_click_the_same_way() {
    let (app, mut local) = two_watched();
    local.call.fullscreen = true;
    assert_eq!(focus_clicks(&app, &local.call), [key(ADAS)]);
    send(&mut local, &app, call::Message::FocusStream(key(ADAS)));
    assert_eq!(large(&app, &local.call), Some(key(ADAS)));
    assert!(local.call.fullscreen);
    assert_eq!(focus_clicks(&app, &local.call), [key(BOBS)]);
}

#[test]
fn an_unwatched_stream_tile_keeps_its_buttons_and_its_body_does_nothing() {
    let mut app = in_call();
    streamer(&mut app, ADA, ADAS);
    streamer(&mut app, BOB, BOBS);
    let mut local = Local::default();
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    local.call.sync(&app);
    assert_eq!(large(&app, &local.call), Some(key(ADAS)));
    // bob's tile is small and not watched: a click on its body asks for nothing; it is
    // not "Show large" (nor watching: that is its buttons').
    assert!(focus_clicks(&app, &local.call).is_empty());
    // Asked anyway (a stale message), an unwatched stream does not become large.
    send(&mut local, &app, call::Message::FocusStream(key(BOBS)));
    assert_eq!(large(&app, &local.call), Some(key(ADAS)));
    // Its buttons still say what they did.
    assert!(matches!(
        call::Message::WatchStream(key(BOBS)).into_action(),
        Some(UserAction::WatchStream(watched)) if watched == key(BOBS)
    ));
    assert!(matches!(
        call::Message::AddStream(key(BOBS)).into_action(),
        Some(UserAction::AddStream(added)) if added == key(BOBS)
    ));
}

#[test]
fn the_stream_menu_has_show_large_for_a_small_watched_stream() {
    let (mut app, mut local) = two_watched();
    assert_eq!(stream_tile::SHOW_LARGE, "Show large");
    assert_eq!(stream_menu::SHOW_LARGE, stream_tile::SHOW_LARGE);
    let labels = |app: &App, local: &Local, connection: &str| {
        stream_menu::model_in_call(app, &key(connection), &local.call)
            .expect("a menu")
            .labels()
    };
    // ada is small: the row, first; bob is large: no row.
    assert_eq!(
        labels(&app, &local, ADAS),
        [stream_menu::SHOW_LARGE, stream_menu::STOP_WATCHING]
    );
    assert_eq!(labels(&app, &local, BOBS), [stream_menu::STOP_WATCHING]);

    // The row: the menu closes, ada is large, the store hears nothing.
    main::update(
        &mut local,
        main::Message::Call(call::Message::OpenStreamMenu {
            key: key(ADAS),
            position: Point::new(100.0, 100.0),
        }),
        &app,
    );
    let told = main::update(
        &mut local,
        main::Message::StreamMenu(stream_menu::Message::ShowLarge),
        &app,
    );
    assert!(told.is_empty(), "{told:?}");
    assert_eq!(local.stream_menu, None);
    assert_eq!(large(&app, &local.call), Some(key(ADAS)));
    assert_eq!(labels(&app, &local, BOBS)[0], stream_menu::SHOW_LARGE);
    assert_eq!(labels(&app, &local, ADAS), [stream_menu::STOP_WATCHING]);

    // An unwatched stream has "Watch stream" only.
    streamer(&mut app, GRACE, GRACES);
    assert_eq!(labels(&app, &local, GRACES), [stream_menu::WATCH_STREAM]);
    // In the grid nothing is large: no row.
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::CallLayout(CallLayout::Grid)),
    );
    assert_eq!(labels(&app, &local, BOBS), [stream_menu::STOP_WATCHING]);
    // The plain menu model (the participant menu's stream section) is unchanged.
    assert_eq!(
        stream_menu::model(&app, &key(BOBS))
            .expect("a menu")
            .labels(),
        [stream_menu::STOP_WATCHING]
    );
}

#[test]
fn server_voice_chat_keeps_the_watchable_live_stage_in_the_same_call() {
    let mut app = in_call();
    streamer(&mut app, ADA, ADAS);
    let mut local = Local::default();
    local.call.server_voice_chat_open = true;
    local.call.on_screen = true;
    assert!(call::on_screen(&app, &local.call));
    let mut harness = Harness::sized(Size::new(1280.0, 900.0));
    let model = main::model(&app);
    let rail = main::RailModel::solo(&app);
    let mut frame = harness.frame(main::view(&model, &rail, &local, &app));
    let (_, bounds) = harness.placed(&mut frame).into_iter()
        .find(|(label, _)| label == stream_tile::WATCH_STREAM)
        .expect("the real server stage still renders its watchable stream with chat open");
    let messages = harness.click(&mut frame, Point::new(bounds.center_x(), bounds.center_y()), mouse::Button::Left);
    drop(frame);
    let wanted = key(ADAS);
    assert!(messages.contains(&main::Message::Call(call::Message::WatchStream(wanted.clone()))));
    let actions = main::update(&mut local, main::Message::Call(call::Message::WatchStream(wanted.clone())), &app);
    assert!(matches!(actions.as_slice(), [UserAction::WatchStream(watched)] if *watched == wanted));
    for action in actions { user(&mut app, action); }
    local.call.sync(&app);
    assert_eq!(large(&app, &local.call), Some(wanted));
    assert!(call::on_screen(&app, &local.call));
    assert!(local.call.server_voice_chat_open, "chat stays open");
}

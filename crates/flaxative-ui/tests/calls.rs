//! DM calls (Voice plan, Task 22): the incoming-call prompt over any screen, the call
//! button of a DM's header, and the row of call participants above the DM's chat. The store
//! is driven through `App::apply` with the fixtures; the widgets run through iced's widget
//! protocol with the software renderer.

use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_ui::screens::main::calls::{self, dm_header, incoming};
use flaxative_ui::screens::main::{self, Message};
use flaxative_ui::{Local, UiMessage};
use fluxer_proto::Snowflake;
use iced::widget::container;
use iced::{Fill, Point, mouse};

mod common;
mod headless;
use common::{ADA, CHARLIE, DM_ADA, app_with_history, call_create, user};
use headless::Harness;

/// Where the cursor rests while a frame is drawn: on nothing.
const AWAY: Point = Point::new(899.0, 599.0);

/// Logged in as charlie, the DM with ada open.
fn in_dm() -> App {
    let mut app = app_with_history(Vec::new());
    user(&mut app, UserAction::SelectGuild(None));
    user(&mut app, UserAction::SelectChannel(DM_ADA));
    app
}

/// Every message `view` publishes for a left click anywhere on a grid over `area`.
fn clicks<'a, M: std::fmt::Debug>(
    harness: &mut Harness,
    view: impl Fn() -> flaxative_ui::Element<'a, M>,
    (x0, y0, x1, y1): (u16, u16, u16, u16),
    step: usize,
) -> Vec<M> {
    let mut hits: Vec<M> = Vec::new();
    let points = headless::grid((x0..x1).step_by(step), (y0..y1).step_by(step));
    for (_, published) in harness.click_each(view, points, mouse::Button::Left) {
        for message in published {
            let seen = format!("{message:?}");
            if !hits.iter().any(|hit| format!("{hit:?}") == seen) {
                hits.push(message);
            }
        }
    }
    hits
}

/// What the store is told for these messages, through `Debug` (`UserAction` has no
/// `PartialEq`).
fn told(app: &App, messages: Vec<calls::Message>) -> Vec<String> {
    let mut local = Local::default();
    messages
        .into_iter()
        .flat_map(|message| main::update(&mut local, Message::Calls(message), app))
        .map(|action| format!("{action:?}"))
        .collect()
}

#[test]
fn incoming_prompt_emits_accept_and_decline() {
    // Nothing rings: no prompt.
    let mut app = app_with_history(Vec::new());
    assert_eq!(incoming::model(&app), None);

    // Ada calls: the prompt names her, while #general stays open behind it.
    call_create(&mut app, &[ADA], &[CHARLIE]);
    let model = incoming::model(&app).expect("the incoming call");
    assert_eq!(model.channel_id, DM_ADA);
    assert_eq!(model.caller, "Ada L.");
    assert_eq!(model.caller_id, Some(Snowflake(ADA)));
    assert_eq!(incoming::INCOMING_CALL, "Incoming call");
    assert_eq!((incoming::ACCEPT, incoming::REJECT), ("Accept", "Reject"));

    // The card's two buttons.
    let mut harness = Harness::new();
    let hits = clicks(
        &mut harness,
        || {
            container(incoming::view(&model, &Default::default()))
                .center(Fill)
                .into()
        },
        (250, 50, 650, 550),
        4,
    );
    assert_eq!(
        hits,
        [
            calls::Message::Decline(DM_ADA),
            calls::Message::Accept(DM_ADA)
        ]
    );
    assert_eq!(
        told(&app, hits),
        [
            format!("{:?}", UserAction::DeclineCall(DM_ADA)),
            format!("{:?}", UserAction::AcceptCall(DM_ADA)),
        ]
    );

    // Over any screen: the settings too. Settings -> Voice & Video has selects and other
    // widgets that keep state of their own; every fifth click is also made on a new frame
    // (`Harness::click_each`'s cross-check, which the CI runs here).
    harness.check_click_each(5);
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)),
    );
    let local = Local::default();
    let hits = clicks(
        &mut harness,
        || flaxative_ui::view(&app, &local),
        (250, 50, 650, 550),
        4,
    );
    let from_prompt: Vec<String> = hits
        .iter()
        .filter_map(|message| match message {
            UiMessage::Main(Message::Calls(message)) => Some(format!("{message:?}")),
            _ => None,
        })
        .collect();
    assert_eq!(
        from_prompt,
        [
            format!("{:?}", calls::Message::Decline(DM_ADA)),
            format!("{:?}", calls::Message::Accept(DM_ADA)),
        ]
    );

    // Declined: gone.
    user(&mut app, UserAction::DeclineCall(DM_ADA));
    assert_eq!(incoming::model(&app), None);
}

#[test]
fn dm_header_button_starts_call() {
    // A guild channel has no call button.
    let guild = app_with_history(Vec::new());
    assert_eq!(dm_header::button_model(&guild), None);

    // A DM without a call: "Start voice call".
    let mut app = in_dm();
    let button = dm_header::button_model(&app).expect("the call button");
    assert_eq!(button.label, dm_header::START_VOICE_CALL);
    assert_eq!(button.label, "Start voice call");
    assert!(!button.in_call);
    assert_eq!(button.message, calls::Message::Start(DM_ADA));

    // Drawn in the header, top right of the window (left of the DM buttons, the search bar
    // and the inbox).
    let local = Local::default();
    let mut harness = Harness::new();
    let hits = clicks(
        &mut harness,
        || {
            main::view(
                &main::model(&app),
                &main::RailModel::solo(&app),
                &local,
                &app,
            )
        },
        (250, 0, 900, 48),
        4,
    );
    let from_header: Vec<calls::Message> = hits
        .into_iter()
        .filter_map(|message| match message {
            Message::Calls(message) => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(from_header, [calls::Message::Start(DM_ADA)]);
    // "Confirm before starting calls" is on by default: the button asks first (Settings
    // plan Task 19), and its "Start voice call" starts the call.
    assert!(told(&app, from_header).is_empty());
    assert_eq!(
        told(&app, vec![calls::Message::ConfirmStart(DM_ADA)]),
        [format!("{:?}", UserAction::StartCall(DM_ADA))]
    );

    // Ada is in a call there: "Join voice call" joins it.
    call_create(&mut app, &[ADA], &[]);
    let button = dm_header::button_model(&app).expect("the call button");
    assert_eq!(button.label, "Join voice call");
    assert_eq!(button.message, calls::Message::Accept(DM_ADA));

    // In it: "Leave voice call" hangs up.
    user(&mut app, UserAction::AcceptCall(DM_ADA));
    let button = dm_header::button_model(&app).expect("the call button");
    assert_eq!(button.label, "Leave voice call");
    assert!(button.in_call);
    assert_eq!(button.message, calls::Message::HangUp(DM_ADA));
    assert_eq!(
        told(&app, vec![button.message]),
        [format!("{:?}", UserAction::EndCall(DM_ADA))]
    );
}

#[test]
fn ringing_participants_are_dimmed() {
    // Charlie called ada: he is in the call, she is being rung.
    let mut app = in_dm();
    assert_eq!(dm_header::row_model(&app), None);
    call_create(&mut app, &[CHARLIE], &[ADA]);
    user(&mut app, UserAction::AcceptCall(DM_ADA));
    let row = dm_header::row_model(&app).expect("the call row");
    let shown: Vec<(Snowflake, bool)> = row
        .participants
        .iter()
        .map(|participant| (participant.user_id, participant.ringing))
        .collect();
    assert_eq!(
        shown,
        [(Snowflake(CHARLIE), false), (Snowflake(ADA), true)],
        "self first, then whoever is rung"
    );
    assert_eq!(row.participants[1].name, "Ada L.");
    assert!(row.controls.is_some(), "in the call: the control bar");

    // Drawn: ada's avatar is darker while she is rung than once she is in.
    let ada = row.participants[1].clone();
    let answered = dm_header::CallParticipantModel {
        ringing: false,
        ..ada.clone()
    };
    let mut harness = Harness::new();
    let mut centre = |participant: &dm_header::CallParticipantModel, name: &str| {
        let frame = harness.frame(
            container(dm_header::participant_view::<()>(
                participant,
                &Default::default(),
            ))
            .padding(40),
        );
        let pixels = harness.draw(&frame, AWAY, name);
        // The avatar is 64 px at (40, 40): its centre.
        let [r, g, b, _] = headless::pixel(&pixels, 72, 72);
        u32::from(r) + u32::from(g) + u32::from(b)
    };
    let rung = centre(&ada, "participant_ringing");
    let there = centre(&answered, "participant_answered");
    assert!(rung * 10 < there * 7, "ringing {rung}, in the call {there}");

    // The hang-up button of the row's control bar ends the call.
    let controls = row.controls.clone().expect("the control bar");
    let hits = clicks(
        &mut harness,
        || {
            container(dm_header::controls_view(DM_ADA, &controls))
                .center(Fill)
                .into()
        },
        (250, 260, 650, 340),
        4,
    );
    assert!(hits.contains(&calls::Message::HangUp(DM_ADA)), "{hits:?}");
    assert_eq!(
        told(&app, vec![calls::Message::HangUp(DM_ADA)]),
        [format!("{:?}", UserAction::EndCall(DM_ADA))]
    );
}

/// #998 (row 41): a DM call's control bar has "More options", which opens the menu's DM
/// shape: "Show my own camera" and "Show non-video participants", no "Grid view".
#[test]
fn dm_call_bar_opens_more_options() {
    use flaxative_ui::screens::main::call;
    let mut app = in_dm();
    call_create(&mut app, &[CHARLIE], &[ADA]);
    user(&mut app, UserAction::AcceptCall(DM_ADA));
    let row = dm_header::row_model(&app).expect("the call row");
    let controls = row.controls.expect("the control bar");
    assert!(controls.grid_view.is_some(), "the bar has More options");
    let mut local = Local::default();
    let at = Point::new(300.0, 120.0);
    let told = main::update(
        &mut local,
        Message::Calls(calls::Message::Controls(call::Message::OpenMoreOptions(at))),
        &app,
    );
    assert!(told.is_empty(), "{told:?}");
    assert_eq!(local.call.more_options, Some(at));
    let menu = call::more_options::model(&app);
    assert!(menu.dm, "the DM shape of the menu");
    // Drawn over the screen: its rows.
    let model = main::model(&app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let texts = harness.texts(&mut frame);
    assert!(
        texts
            .iter()
            .any(|text| text == call::more_options::SHOW_MY_OWN_CAMERA),
        "{texts:?}"
    );
    assert!(
        !texts
            .iter()
            .any(|text| text == call::more_options::GRID_VIEW),
        "{texts:?}"
    );
}

#[test]
fn joined_dm_banner_renders_the_watchable_share_and_routes_watch() {
    use flaxative_core::voice::{TrackSource, VoiceEvent};
    use flaxative_core::CoreEvent;
    use flaxative_ui::screens::main::call::{self, stream_tile};
    use fluxer_proto::{GatewayEvent, stream::StreamKey};
    use serde_json::json;

    let mut app = in_dm();
    call_create(&mut app, &[ADA], &[]);
    let mut sharing = common::voice_state(ADA, "remote-dm");
    sharing["guild_id"] = serde_json::Value::Null;
    sharing["channel_id"] = json!(DM_ADA.to_string());
    sharing["self_stream"] = json!(true);
    common::voice_update(&mut app, sharing);
    assert!(dm_header::row_model(&app).expect("call row").streams.is_empty(),
        "an unjoined call does not expose the stream stage");

    user(&mut app, UserAction::AcceptCall(DM_ADA));
    let server = GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", json!({
        "token": "fixture-token",
        "endpoint": "wss://fluxer.example/livekit",
        "channel_id": DM_ADA.to_string(),
        "connection_id": "own-dm",
    })).expect("synthetic DM server");
    app.apply(CoreEvent::Gateway(server));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    let identity = format!("user_{ADA}_remote-dm");
    app.apply(CoreEvent::Voice(VoiceEvent::ParticipantJoined { identity: identity.clone() }));
    app.apply(CoreEvent::Voice(VoiceEvent::TrackPublished {
        identity: identity.clone(), sid: "TR_dm_screen".into(), source: TrackSource::ScreenShare,
    }));

    let key = StreamKey::new(None, Some(DM_ADA), "remote-dm");
    let row = dm_header::row_model(&app).expect("joined call");
    assert_eq!(row.streams.len(), 1);
    assert_eq!(row.streams[0].key, key);
    assert!(matches!(row.streams[0].overlay, stream_tile::Overlay::Watch { .. }));
    let mut local = Local::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(dm_header::row_view(&row, &local.media));
    let (_, bounds) = harness.placed(&mut frame).into_iter()
        .find(|(label, _)| label == stream_tile::WATCH_STREAM)
        .expect("Watch button is in the actual DM banner");
    let messages = harness.click(&mut frame, Point::new(bounds.center_x(), bounds.center_y()), mouse::Button::Left);
    drop(frame);
    assert!(messages.contains(&calls::Message::Controls(call::Message::WatchStream(key.clone()))));
    let actions = main::update(&mut local, Message::Calls(calls::Message::Controls(call::Message::WatchStream(key.clone()))), &app);
    assert!(matches!(actions.as_slice(), [UserAction::WatchStream(watched)] if *watched == key));
    for action in actions { user(&mut app, action); }
    assert!(app.voice.streams.watching.contains(&key));

    // A synthetic first frame changes the same tile to live remote video identity.
    app.apply(CoreEvent::Voice(VoiceEvent::VideoFrameInfo {
        identity, sid: "TR_dm_screen".into(), width: 1280, height: 720,
    }));
    let row = dm_header::row_model(&app).expect("still in the same call");
    assert!(matches!(&row.streams[0].video,
        Some(flaxative_video::VideoKey::Remote { sid }) if sid == "TR_dm_screen"));
    assert_eq!(row.streams[0].overlay, stream_tile::Overlay::None);
    assert!(row.streams[0].info.is_some(), "first-frame state, not a preview");
}

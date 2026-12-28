//! The call view of a selected voice channel: the grid of tiles, the compact view above
//! the channel's chat, the control bar, and the "Join voice" state (Voice plan, Task 18).
//! The store is driven through `App::apply` with the fixtures; the widgets run through
//! iced's widget protocol with the software renderer.
//!
//! The grid sizing rules are also unit tests of `call::grid`, which run everywhere.

use flaxative_core::voice::{TrackSource, VoiceEvent};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::call::{
    self, CallViewModel, camera_menu, control_bar, grid, tile,
};
use flaxative_ui::screens::main::{self, Message, screenshare};
use flaxative_ui::theme::Theme;
use flaxative_ui::widgets::voice_state_icons::{StateIcon, Tone};
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::widget::container;
use iced::{Point, Size, mouse};
use serde_json::Value;

mod common;
mod headless;
use common::{
    ADA, BOB, CHARLIE, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update,
};
use headless::Harness;

/// The connection id of `fixtures/gateway/voice_server_update.json`.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "brisk-marten";
const BOBS: &str = "quiet-otter";
/// Where the cursor rests while a frame is drawn: on nothing.
const AWAY: Point = Point::new(899.0, 599.0);

/// Logged in as charlie, "Forked" selected, #general open; not in voice.
fn app() -> App {
    app_with_history(Vec::new())
}

fn room(app: &mut App, event: VoiceEvent) {
    app.apply(CoreEvent::Voice(event));
}

fn identity(user: u64, connection: &str) -> String {
    format!("user_{user}_{connection}")
}

/// `user` enters #Hangout as `connection` and publishes a microphone.
fn enter_with_mic(app: &mut App, user: u64, connection: &str, state: Value) {
    voice_update(app, state);
    room(
        app,
        VoiceEvent::ParticipantJoined {
            identity: identity(user, connection),
        },
    );
    room(
        app,
        VoiceEvent::TrackPublished {
            identity: identity(user, connection),
            sid: format!("TR_{connection}"),
            source: TrackSource::Microphone,
        },
    );
}

/// In #Hangout and looking at it: joined, the server answered, the room is up and the
/// gateway reported the own voice state.
fn in_call() -> App {
    let mut app = app();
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
    room(&mut app, VoiceEvent::Connected);
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    app
}

fn call_model(app: &App) -> call::CallModel {
    match call::model(app) {
        Some(CallViewModel::Call(model)) => model,
        other => panic!("expected the call view, got {other:?}"),
    }
}

#[test]
fn grid_dimensions_for_1_2_4_9_participants() {
    // The call view of the 1280×720 screenshots, as `VoiceGridLayoutMetrics.ts` packs it:
    // 12 px side and 14 px vertical padding, 12 px gaps (10 from six tiles on).
    let size = Size::new(1280.0, 720.0);
    let shape = |count| {
        let metrics = grid::metrics(count, size, false);
        (metrics.columns, metrics.rows, metrics.visible)
    };
    assert_eq!(shape(1), (1, 1, 1));
    assert_eq!(shape(2), (2, 1, 2));
    assert_eq!(shape(4), (2, 2, 4));
    assert_eq!(shape(9), (3, 3, 9));

    // One tile fills the height at 16:9: 692 px high, 1230.2 wide.
    let one = grid::metrics(1, size, false);
    assert!((one.tile_height - 692.0).abs() < 1e-3, "{one:?}");
    assert!(
        (one.tile_width - 692.0 * 16.0 / 9.0).abs() < 1e-3,
        "{one:?}"
    );
    assert!((one.gap - 12.0).abs() < f32::EPSILON);
    assert!((grid::metrics(9, size, false).gap - 10.0).abs() < f32::EPSILON);

    // Nobody, and a viewport too small for more than one tile of at least 220×123.75.
    assert_eq!(grid::metrics(0, size, false).visible, 0);
    let small = grid::metrics(9, Size::new(400.0, 200.0), false);
    assert_eq!(small.visible, 1, "{small:?}");
    // The compact view's smaller minimum (148 px wide) fits more.
    assert!(grid::metrics(9, Size::new(400.0, 200.0), true).visible > 1);
}

#[test]
fn tile_shows_speaking_and_muted() {
    let mut app = in_call();
    enter_with_mic(&mut app, ADA, ADAS, voice_state(ADA, ADAS));
    let mut muted = voice_state(BOB, BOBS);
    muted["self_mute"] = true.into();
    enter_with_mic(&mut app, BOB, BOBS, muted);
    room(
        &mut app,
        VoiceEvent::ActiveSpeakers(vec![identity(ADA, ADAS), identity(BOB, BOBS)]),
    );

    let model = call_model(&app);
    assert_eq!(model.tiles.len(), 3, "{:?}", model.tiles);
    let tile_of = |user: u64| {
        model
            .tiles
            .iter()
            .find(|tile| tile.user_id == Snowflake(user))
            .expect("a tile")
    };
    let ada = tile_of(ADA);
    assert!(ada.speaking);
    assert!(ada.icons.shown().is_empty());
    // Muted: no ring even though LiveKit hears something, and the struck microphone.
    let bob = tile_of(BOB);
    assert!(!bob.speaking);
    assert_eq!(bob.icons.shown(), [StateIcon::Microphone(Tone::Muted)]);
    assert!(tile_of(CHARLIE).current_user);
    assert!(!ada.current_user);

    // Drawn: a 320×180 tile at (40, 40); the speaking border is on its edge.
    let mut harness = Harness::new();
    let bus = flaxative_video::FrameBus::new();
    let mut edge = |tile: &tile::TileModel, name: &str| {
        let frame = harness.frame(
            container(tile::view(
                tile,
                tile::Face {
                    avatar: flaxative_ui::widgets::avatar::Source::Default(0),
                    effect: None,
                },
                &bus,
                320.0,
                180.0,
            ))
            .padding(40),
        );
        let pixels = harness.draw(&frame, AWAY, name);
        headless::pixel(&pixels, 41, 130)
    };
    let green = Theme::DARK.colors().status_online;
    let ring = edge(ada, "tile_speaking");
    let quiet = edge(bob, "tile_muted");
    let close = |pixel: [u8; 4]| {
        let [r, g, b, _] = pixel;
        (f32::from(r) / 255.0 - green.r).abs() < 0.08
            && (f32::from(g) / 255.0 - green.g).abs() < 0.08
            && (f32::from(b) / 255.0 - green.b).abs() < 0.08
    };
    assert!(close(ring), "speaking edge {ring:?}");
    assert!(!close(quiet), "quiet edge {quiet:?}");
}

#[test]
fn control_bar_actions_emit_events() {
    let app = in_call();
    let bar = control_bar::model(&app);
    assert!(!bar.mute.active && !bar.deafen.active);
    // The camera button is the camera's (Camera plan, Task 14; `camera_controls.rs`).
    assert_eq!(bar.camera.tooltip, "Turn on camera");

    // Click everywhere over the bar, centred in the window.
    let mut harness = Harness::new();
    let mut hits: Vec<call::Message> = Vec::new();
    let clicks = harness.click_each(
        || container(control_bar::view(&bar)).center(iced::Fill).into(),
        headless::grid((250u16..650).step_by(4), (260u16..340).step_by(4)),
        mouse::Button::Left,
    );
    for (_, published) in clicks {
        for message in published {
            // Where the screen-share and camera menus open is `screenshare_controls.rs`'s
            // and `camera_controls.rs`'s business.
            let message = match message {
                call::Message::ScreenShare(screenshare::Message::OpenMenu { origin, .. }) => {
                    call::Message::ScreenShare(screenshare::Message::OpenMenu {
                        origin,
                        anchor: Point::ORIGIN,
                    })
                }
                call::Message::Camera(camera_menu::Message::OpenMenu { origin, .. }) => {
                    call::Message::Camera(camera_menu::Message::OpenMenu {
                        origin,
                        anchor: Point::ORIGIN,
                    })
                }
                other => other,
            };
            if !hits.contains(&message) {
                hits.push(message);
            }
        }
    }
    // Soundboard, mute, deafen, the camera and screen share (each button and its caret)
    // and disconnect.
    assert_eq!(
        hits,
        [
            call::Message::OpenSoundboard,
            call::Message::ToggleSelfMute,
            call::Message::ToggleSelfDeaf,
            call::Message::Camera(camera_menu::Message::OpenPreview),
            call::Message::Camera(camera_menu::Message::OpenMenu {
                origin: camera_menu::MenuOrigin::ControlBar,
                anchor: Point::ORIGIN,
            }),
            call::Message::ScreenShare(screenshare::Message::OpenPicker),
            call::Message::ScreenShare(screenshare::Message::OpenMenu {
                origin: screenshare::MenuOrigin::ControlBar,
                anchor: Point::ORIGIN,
            }),
            call::Message::Disconnect,
        ]
    );

    // What the store is told.
    let mut local = Local::default();
    // `UserAction` has no `PartialEq`: compared through `Debug`.
    let actions: Vec<String> = hits
        .into_iter()
        .flat_map(|message| main::update(&mut local, Message::Call(message), &app))
        .map(|action| format!("{action:?}"))
        .collect();
    assert_eq!(
        actions,
        [
            "OpenSoundboard",
            "ToggleSelfMute",
            "ToggleSelfDeaf",
            "Camera(OpenPreview)",
            "OpenScreenSharePicker { switch: false }",
            // The caret's menu asks for the sound server's nodes (Text chat 53).
            "RefreshAudioSources",
            "LeaveVoice"
        ]
    );

    // The header's chat button only changes the server call-local view.
    assert!(!local.call.server_voice_chat_open);
    let told = main::update(&mut local, Message::Call(call::Message::ToggleChat), &app);
    assert!(told.is_empty());
    assert!(local.call.server_voice_chat_open);
    assert!(!local.call.chat_open, "DM chat stays independent");

    // Muted: the bar shows it as the user area does.
    let mut muted = in_call();
    user(&mut muted, UserAction::ToggleSelfMute);
    assert!(control_bar::model(&muted).mute.active);
}

#[test]
fn server_chat_replaces_members_without_changing_their_preference() {
    let mut app = in_call();
    for pref in [true, false] {
        app.ui.member_list_open = pref;
        let mut local = Local::default();
        let told = main::update(&mut local, Message::Call(call::Message::ToggleChat), &app);
        assert!(told.is_empty());
        assert!(local.call.server_voice_chat_open);
        assert_eq!(app.ui.member_list_open, pref);
        assert!(!local.call.chat_open);

        let told = main::update(&mut local, Message::ToggleMembers, &app);
        assert!(!local.call.server_voice_chat_open);
        if pref {
            assert!(told.is_empty());
        } else {
            assert!(matches!(told.as_slice(), [UserAction::ToggleMemberList]));
        }
        assert_eq!(app.ui.member_list_open, pref, "only an explicit member action writes preference");
    }
}

#[test]
fn server_voice_chat_divider_drags_without_resizing_normal_sidebar() {
    use iced::Event;
    let app = in_call();
    let mut local = Local::default();
    let model = main::model(&app);
    let rail = main::RailModel::solo(&app);
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));
    assert!(main::update(&mut local, Message::VoiceChatResized(500), &app).is_empty());
    assert_eq!(local.call.voice_chat_width, None);
    let _ = main::update(&mut local, Message::Call(call::Message::ToggleChat), &app);
    let mut frame = harness.frame(main::view(&model, &rail, &local, &app));
    // Right sidebar starts at 1280 - native membership panel width (264). Drag it left.
    let at = Point::new(1016.0, 300.0);
    let moved = Point::new(850.0, 300.0);
    let _ = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
    );
    let messages = harness.event(
        &mut frame,
        moved,
        &Event::Mouse(mouse::Event::CursorMoved { position: moved }),
    );
    let resize = messages
        .into_iter()
        .find(|message| matches!(message, Message::VoiceChatResized(_)))
        .expect("real divider emits resize");
    assert!(matches!(resize, Message::VoiceChatResized(width) if width > 400));
    drop(frame);
    let _ = main::update(&mut local, resize, &app);
    assert!(local.call.voice_chat_width.is_some_and(|width| width > 400));
    assert_eq!(app.machine.ui.sidebar_width, model.sidebar.width);
    let _ = main::update(&mut local, Message::VoiceChatResized(u16::MAX), &app);
    assert_eq!(local.call.voice_chat_width, Some(900));
    let _ = main::update(&mut local, Message::Call(call::Message::ToggleChat), &app);
    let _ = main::update(&mut local, Message::VoiceChatResized(230), &app);
    assert_eq!(
        local.call.voice_chat_width,
        Some(900),
        "closed server chat ignores drag messages"
    );
    assert!(!local.call.chat_open, "DM remains independent");
}

#[test]
fn unjoined_voice_chat_shows_gateway_participants_and_resizable_chat_until_join() {
    use flaxative_core::Effect;
    use iced::Event;

    let mut app = app();
    voice_update(&mut app, voice_state(ADA, ADAS));
    let mut bob = voice_state(BOB, BOBS);
    bob["self_video"] = true.into();
    bob["self_stream"] = true.into();
    voice_update(&mut app, bob);
    // Opening from another rail context first selects the owning guild, not voice transport.
    user(&mut app, UserAction::SelectGuild(None));
    let mut local = Local::default();
    let open = Message::VoiceChannelAction {
        channel_id: HANGOUT,
        action: main::VoiceChannelAction::OpenChat,
    };
    let actions = main::update(&mut local, open.clone(), &app);
    assert!(matches!(
        actions.as_slice(),
        [UserAction::SelectGuild(Some(guild)), UserAction::SelectChannel(channel)]
            if *guild == GUILD && *channel == HANGOUT
    ));
    for action in actions {
        let effects = app.apply(CoreEvent::User(action));
        assert!(!effects.iter().any(|effect| matches!(
            effect, Effect::Voice(_) | Effect::Camera(_) | Effect::Capture(_)
        )), "opening text chat has no voice/camera/capture effects");
    }
    assert!(app.voice.connection.target().is_none());
    assert!(matches!(
        call::model(&app),
        Some(CallViewModel::Join(join)) if join.channel_id == HANGOUT && join.participants == 2
    ));
    assert_eq!(local.account.voice_chat_preview, Some(HANGOUT));
    assert!(local.call.server_voice_chat_open);
    local.account.messages.sync(&app);
    let model = main::model(&app);
    let rail = main::RailModel::solo(&app);
    // A wide, short stage chooses a two-column pack; a tall stage can favor stacked cards.
    let mut harness = Harness::sized(Size::new(1440.0, 540.0));
    let mut frame = harness.frame(main::view(&model, &rail, &local, &app));
    let placed = harness.placed(&mut frame);
    let join_at = placed.iter()
        .find(|(label, _)| label == call::JOIN_VOICE)
        .expect("Join voice")
        .1.center();
    let names: Vec<_> = flaxative_core::selectors::voice_channel_participants(&app, HANGOUT)
        .into_iter()
        .map(|participant| participant.display_name)
        .collect();
    let card_plates = |placed: &[(String, iced::Rectangle)], right: f32| {
        names.iter()
            .map(|name| {
                placed.iter()
                    .find(|(label, bounds)| label == name && bounds.x > 392.0 && bounds.x < right)
                    .unwrap_or_else(|| panic!("missing stage nameplate for {name}"))
                    .1
            })
            .collect::<Vec<_>>()
    };
    let cards = card_plates(&placed, 1176.0);
    assert_eq!(cards.len(), 2);
    assert!(
        (cards[0].x - cards[1].x).abs() >= 220.0 && (cards[0].y - cards[1].y).abs() < 2.0,
        "normal-width cards pack side by side, not a small avatar strip: {cards:?}"
    );
    assert!(
        cards[0].x < join_at.x
            && cards[1].x >= join_at.x
            && cards.iter().all(|bounds| bounds.y + bounds.height < join_at.y),
        "cards flank the centered Join affordance: {cards:?}, {join_at:?}"
    );
    assert!(!placed.iter().any(|(label, _)| matches!(
        label.as_str(), "Camera loading" | "Watch stream" | "Disconnect"
    )), "gateway flags do not show connected-media controls");
    for button in [mouse::Button::Left, mouse::Button::Right] {
        let actions = harness.click(&mut frame, cards[1].center(), button);
        assert!(!actions.iter().any(|action| matches!(action, Message::Call(_))),
            "observer card is read-only: {actions:?}");
    }
    assert!(harness.has_focusable(&mut frame, flaxative_ui::widgets::composer::EDITOR_ID));

    // The existing trailing divider behaves exactly like the joined server call's chat.
    let at = Point::new(1176.0, 300.0);
    let moved = Point::new(850.0, 300.0);
    let _ = harness.event(
        &mut frame, at, &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
    );
    let resize = harness.event(
        &mut frame, moved, &Event::Mouse(mouse::Event::CursorMoved { position: moved }),
    ).into_iter()
        .find(|message| matches!(message, Message::VoiceChatResized(_)))
        .expect("unjoined chat has a real draggable divider");
    drop(frame);
    let _ = main::update(&mut local, resize, &app);
    assert!(local.call.voice_chat_width.is_some_and(|width| width > 400));
    assert_eq!(app.machine.ui.sidebar_width, model.sidebar.width);
    let mut frame = harness.frame(main::view(&model, &rail, &local, &app));
    let placed = harness.placed(&mut frame);
    let narrower = card_plates(&placed, 850.0);
    assert!(
        (narrower[0].x - narrower[1].x).abs() < 2.0
            && (narrower[0].y - narrower[1].y).abs() > 120.0,
        "resizing side chat repacks cards into centered rows: {narrower:?}"
    );
    assert!(harness.has_focusable(&mut frame, flaxative_ui::widgets::composer::EDITOR_ID));
    drop(frame);
    let _ = main::update(&mut local, Message::VoiceChatResized(u16::MAX), &app);
    assert_eq!(local.call.voice_chat_width, Some(900));
    let _ = main::update(&mut local, Message::Call(call::Message::ToggleChat), &app);
    assert_eq!(local.account.voice_chat_preview, None);
    assert!(!local.call.server_voice_chat_open);
    let _ = main::update(&mut local, Message::VoiceChatResized(250), &app);
    assert_eq!(local.call.voice_chat_width, Some(900), "closed preview cannot resize");
    assert!(app.voice.connection.target().is_none());

    // Ordinary channel navigation also removes an open disconnected preview.
    assert!(matches!(main::update(&mut local, open.clone(), &app).as_slice(),
        [UserAction::SelectChannel(channel)] if *channel == HANGOUT));
    let _ = main::update(&mut local, Message::SelectChannel(common::GENERAL), &app);
    assert_eq!(local.account.voice_chat_preview, None);
    assert!(!local.call.server_voice_chat_open);

    // Reopen without joining, choose a moderate width, then click the real Join button.
    assert!(matches!(main::update(&mut local, open, &app).as_slice(),
        [UserAction::SelectChannel(channel)] if *channel == HANGOUT));
    let _ = main::update(&mut local, Message::VoiceChatResized(350), &app);
    let mut frame = harness.frame(main::view(&model, &rail, &local, &app));
    let join_at = harness.placed(&mut frame).into_iter()
        .find(|(label, _)| label == call::JOIN_VOICE)
        .expect("Join still visible")
        .1.center();
    let join = harness.click(&mut frame, join_at, mouse::Button::Left)
        .into_iter()
        .find(|message| matches!(message, Message::Call(call::Message::Join { .. })))
        .expect("actual Join button");
    drop(frame);
    let actions = main::update(&mut local, join, &app);
    assert!(matches!(
        actions.as_slice(),
        [UserAction::JoinVoice { guild_id: Some(guild), channel_id }] if *guild == GUILD && *channel_id == HANGOUT
    ));
    assert_eq!(local.account.voice_chat_preview, None);
    assert!(local.call.server_voice_chat_open);
    assert_eq!(local.call.voice_chat_width, Some(350));
    for action in actions {
        user(&mut app, action);
    }
    assert!(matches!(call::model(&app), Some(CallViewModel::Call(_))));
}


#[test]
fn unjoined_voice_preview_handles_empty_and_single_participant() {
    let mut app = app();
    let mut local = Local::default();
    let mut ada = voice_state(ADA, ADAS);
    ada["self_mute"] = true.into();
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));
    let actions = main::update(&mut local, Message::VoiceChannelAction {
        channel_id: HANGOUT,
        action: main::VoiceChannelAction::OpenChat,
    }, &app);
    for action in actions {
        user(&mut app, action);
    }
    local.account.messages.sync(&app);
    let model = main::model(&app);
    let rail = main::RailModel::solo(&app);
    let mut frame = harness.frame(main::view(&model, &rail, &local, &app));
    let placed = harness.placed(&mut frame);
    assert!(placed.iter().any(|(label, _)| label == "No one is in voice"));
    assert!(placed.iter().any(|(label, _)| label == call::JOIN_VOICE));
    assert!(harness.has_focusable(&mut frame, flaxative_ui::widgets::composer::EDITOR_ID));
    drop(frame);

    voice_update(&mut app, ada);
    let model = main::model(&app);
    let rail = main::RailModel::solo(&app);
    let mut frame = harness.frame(main::view(&model, &rail, &local, &app));
    let placed = harness.placed(&mut frame);
    let participant = flaxative_core::selectors::voice_channel_participants(&app, HANGOUT)
        .pop().expect("one participant");
    assert!(placed.iter().any(|(label, bounds)| {
        label == &participant.display_name && (392.0..1016.0).contains(&bounds.x)
    }), "single participant has a stage nameplate");
    assert!(!placed.iter().any(|(label, _)| label == "No one is in voice"));
    let join = placed.iter()
        .find(|(label, _)| label == call::JOIN_VOICE)
        .expect("Join voice remains visible")
        .1;
    assert!((join.center().x - 704.0).abs() < 16.0, "Join stays centered: {join:?}");
    assert!(app.voice.connection.target().is_none());
}

#[test]
fn not_connected_shows_join() {
    // A text channel has no call view.
    let mut app = app();
    assert_eq!(call::model(&app), None);

    // #Hangout, while not in voice: "Join voice", even with somebody in there.
    voice_update(&mut app, voice_state(ADA, ADAS));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    let Some(CallViewModel::Join(join)) = call::model(&app) else {
        panic!("expected the join state, got {:?}", call::model(&app));
    };
    assert_eq!(join.channel_id, HANGOUT);
    assert_eq!(join.guild_id, Some(GUILD));
    assert_eq!(join.channel_name, "Hangout");
    assert_eq!(join.participants, 1);
    assert_eq!(call::JOIN_VOICE, "Join voice");

    // The button joins.
    let local = Local::default();
    let mut harness = Harness::new();
    let mut hits = Vec::new();
    let model = main::model(&app);
    let clicks = harness.click_each(
        || main::view(&model, &main::RailModel::solo(&app), &local, &app),
        headless::grid((300u16..900).step_by(8), (200u16..420).step_by(4)),
        mouse::Button::Left,
    );
    for (_, published) in clicks {
        for message in published {
            if !hits.contains(&message) {
                hits.push(message);
            }
        }
    }
    // Only the call view's own button (the sidebar's row of #Hangout joins too).
    let joins: Vec<String> = hits
        .into_iter()
        .filter(|message| matches!(message, Message::Call(_)))
        .filter_map(Message::into_action)
        .filter(|action| matches!(action, UserAction::JoinVoice { .. }))
        .map(|action| format!("{action:?}"))
        .collect();
    let expected = UserAction::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    };
    assert_eq!(joins, [format!("{expected:?}")]);

    // Once in the channel, the call.
    let app = in_call();
    assert!(matches!(call::model(&app), Some(CallViewModel::Call(_))));
}

const EFFECT_SEND: &str = include_str!("../../../fixtures/gateway/voice_channel_effect_send.json");
const EFFECT_SEND_CUSTOM: &str =
    include_str!("../../../fixtures/gateway/voice_channel_effect_send_custom_emoji.json");
/// The custom emoji of `EFFECT_SEND_CUSTOM` (Forked's `blobwave`).
const BLOBWAVE: Snowflake = Snowflake(1_554_250_000_000_000_777);

fn endpoints(app: &App) -> fluxer_proto::Endpoints {
    match &app.session.auth {
        flaxative_core::Auth::LoggedIn { endpoints, .. } => endpoints.clone(),
        _ => panic!("logged in"),
    }
}

/// The timers `effects` start, by delay.
fn timers(
    effects: &[flaxative_core::Effect],
) -> Vec<(flaxative_core::TimerId, std::time::Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            flaxative_core::Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

/// `SoundboardEffectEmoji variant="tile"` (`VoiceParticipantTile.tsx`): the emoji of the
/// sound a participant just played over their tile, as the server sends it (Unicode by
/// name, custom by id), its image asked for at 48 px, gone with the effect's timer.
#[test]
fn tile_shows_the_emoji_of_a_sound_just_played() {
    use flaxative_core::media_urls::{CUSTOM_EMOJI_ENLARGED_IMAGE_RUNG, custom_emoji, twemoji};
    use flaxative_ui::widgets::emoji::EmojiRef;

    let mut app = in_call();
    enter_with_mic(&mut app, ADA, ADAS, voice_state(ADA, ADAS));
    enter_with_mic(&mut app, BOB, BOBS, voice_state(BOB, BOBS));
    let endpoints = endpoints(&app);
    let ada_effect = app.apply(CoreEvent::Gateway(common::dispatch(EFFECT_SEND)));
    app.apply(CoreEvent::Gateway(common::dispatch(EFFECT_SEND_CUSTOM)));

    let call = call_model(&app);
    let effect_of = |user: u64| {
        call.tiles
            .iter()
            .find(|tile| tile.user_id == Snowflake(user))
            .expect("a tile")
            .effect
            .clone()
    };
    let ada = effect_of(ADA).expect("ada's airhorn");
    let ada_emoji = ada.emoji.expect("an emoji");
    assert_eq!(ada_emoji.emoji, EmojiRef::Unicode("📯".to_owned()));
    assert_eq!(ada_emoji.url, twemoji(&endpoints, "📯"));
    let bob = effect_of(BOB).expect("relay's fanfare");
    let bob_emoji = bob.emoji.expect("an emoji");
    assert!(
        matches!(bob_emoji.emoji, EmojiRef::Custom { id, animated: false, .. } if id == BLOBWAVE),
        "{bob_emoji:?}"
    );
    assert_eq!(
        bob_emoji.url,
        custom_emoji(
            &endpoints,
            BLOBWAVE,
            false,
            CUSTOM_EMOJI_ENLARGED_IMAGE_RUNG
        )
    );
    assert_eq!(effect_of(CHARLIE), None);

    // Its image is asked for while it shows.
    let local = Local::default();
    let (still, _) = main::media::wanted(&main::model(&app), &app, &local);
    assert!(
        still.contains(ada_emoji.url.as_ref().expect("a url")),
        "{still:?}"
    );
    assert!(
        still.contains(bob_emoji.url.as_ref().expect("a url")),
        "{still:?}"
    );

    // Drawn: the badge in the tile's top-right corner shows the loaded image.
    let mut local = local;
    common::load_emoji_images(&app, &mut local);
    let ada_tile = call
        .tiles
        .iter()
        .find(|tile| tile.user_id == Snowflake(ADA))
        .expect("a tile")
        .clone();
    let mut harness = Harness::new();
    let bus = flaxative_video::FrameBus::new();
    let frame = harness.frame(
        container(tile::view(
            &ada_tile,
            tile::Face {
                avatar: flaxative_ui::widgets::avatar::Source::Default(0),
                effect: tile::effect_glyph(&ada_tile, &local.media.images, local.media.elapsed),
            },
            &bus,
            320.0,
            180.0,
        ))
        .padding(40),
    );
    let with = harness.draw(&frame, AWAY, "tile_effect");
    // The same badge before the image has loaded.
    let frame = harness.frame(
        container(tile::view(
            &ada_tile,
            tile::Face {
                avatar: flaxative_ui::widgets::avatar::Source::Default(0),
                effect: tile::effect_glyph(
                    &ada_tile,
                    &flaxative_ui::images::Images::default(),
                    std::time::Duration::ZERO,
                ),
            },
            &bus,
            320.0,
            180.0,
        ))
        .padding(40),
    );
    let without = harness.draw(&frame, AWAY, "tile_effect_loading");
    // The badge's centre: 8 px in from the top-right corner, 4 px of padding, 24 px in.
    let (x, y) = (40 + 320 - 8 - 4 - 24, 40 + 8 + 4 + 24);
    assert_ne!(
        headless::pixel(&with, x, y),
        headless::pixel(&without, x, y),
        "the emoji's image is drawn over the tile"
    );

    // Gone with its timer: 1840 ms of clip and the 400 ms tail.
    let (id, _) = timers(&ada_effect)
        .into_iter()
        .find(|(_, after)| *after == std::time::Duration::from_millis(2240))
        .expect("the effect's timer");
    app.apply(CoreEvent::Timer(id));
    let call = call_model(&app);
    assert!(
        call.tiles
            .iter()
            .find(|tile| tile.user_id == Snowflake(ADA))
            .expect("a tile")
            .effect
            .is_none()
    );
}

/// The bounds of the first laid out node of `size` under `node`, in window coordinates.
fn find_node(
    node: &iced::advanced::layout::Node,
    origin: iced::Vector,
    size: Size,
) -> Option<iced::Rectangle> {
    let bounds = node.bounds() + origin;
    if (bounds.width - size.width).abs() < 0.5 && (bounds.height - size.height).abs() < 0.5 {
        return Some(bounds);
    }
    let origin = iced::Vector::new(bounds.x, bounds.y);
    node.children()
        .iter()
        .find_map(|child| find_node(child, origin, size))
}

#[test]
fn single_tile_centred_and_sized() {
    // `[data-tile-count='1']` (`VoiceGridLayout.module.css:81-97`): 16:9, as wide as
    // `min(available width, available height × 16/9)`, centred both ways, no maximum.
    let app = in_call();
    let model = call_model(&app);
    assert_eq!(model.tiles.len(), 1, "{model:?}");

    // A tall stage: the width is the limit, the tile is centred vertically.
    let stage = Size::new(500.0, 600.0);
    let one = grid::metrics(1, stage, false);
    assert_eq!(one.visible, 1);
    // 500 px wide: 8 px sides (≤ 759 px).
    let width = 500.0 - 2.0 * 8.0;
    assert!((one.tile_width - width).abs() < 1e-3, "{one:?}");
    assert!(
        (one.tile_height - width * 9.0 / 16.0).abs() < 1e-3,
        "{one:?}"
    );

    let media = flaxative_ui::screens::main::media::State::default();
    let faces = call::faces(&model, &media);
    let element: flaxative_ui::Element<'_, call::Message> =
        container(grid::view(&model, faces, &media.frames, false, None))
            .width(stage.width)
            .height(stage.height)
            .into();
    let mut harness = Harness::new();
    let frame = harness.frame(element);
    let tile = find_node(
        frame.node(),
        iced::Vector::ZERO,
        Size::new(one.tile_width, one.tile_height),
    )
    .expect("the tile");
    assert!((tile.x - 8.0).abs() < 0.5, "{tile:?}");
    let top = (stage.height - one.tile_height) / 2.0;
    assert!((tile.y - top).abs() < 0.5, "{tile:?}");

    // A wide stage: the height is the limit, the tile is centred horizontally.
    let wide = grid::metrics(1, Size::new(1800.0, 400.0), false);
    assert!(
        (wide.tile_height - (400.0 - 2.0 * 10.0)).abs() < 1e-3,
        "{wide:?}"
    );
    assert!((wide.tile_width - wide.tile_height * 16.0 / 9.0).abs() < 1e-3);

    // No minimum either: one tile shows in a stage smaller than the 220 px minimum.
    let tiny = grid::metrics(1, Size::new(200.0, 100.0), false);
    assert_eq!(tiny.visible, 1, "{tiny:?}");
    assert!(
        (tiny.tile_height - (100.0 - 2.0 * 8.0)).abs() < 1e-3,
        "{tiny:?}"
    );
    assert!(
        (tiny.tile_width - tiny.tile_height * 16.0 / 9.0).abs() < 1e-3,
        "{tiny:?}"
    );

    // In the call view of the main screen the tile is centred in the space above the
    // control bar (#428).
    let local = Local::default();
    let main_model = main::model(&app);
    let frame = harness.frame(main::view(
        &main_model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let full = call_stage(frame.node()).expect("the call stage");
    let metrics = grid::metrics(1, Size::new(full.width, full.height), false);
    let tile = find_node(
        frame.node(),
        iced::Vector::ZERO,
        Size::new(metrics.tile_width, metrics.tile_height),
    )
    .expect("the tile on the main screen");
    let middle = full.y + full.height / 2.0;
    assert!(
        (tile.center_y() - middle).abs() < 0.5,
        "tile {tile:?} in stage {full:?}"
    );
}

/// The grid's stage on the main screen: the node the grid's `responsive` fills, found as
/// the parent of the one tile's row.
fn call_stage(node: &iced::advanced::layout::Node) -> Option<iced::Rectangle> {
    // The stage is the right of the window less the sidebar: find it by the call's
    // tile size, which `grid::metrics` derives from it.
    fn walk(
        node: &iced::advanced::layout::Node,
        origin: iced::Vector,
        found: &mut Option<iced::Rectangle>,
    ) {
        let bounds = node.bounds() + origin;
        let metrics = grid::metrics(1, bounds.size(), false);
        if metrics.tile_width > 1.0
            && node.children().len() == 1
            && find_node(
                node,
                origin,
                Size::new(metrics.tile_width, metrics.tile_height),
            )
            .is_some_and(|tile| tile != bounds)
        {
            *found = Some(bounds);
        }
        let origin = iced::Vector::new(bounds.x, bounds.y);
        for child in node.children() {
            walk(child, origin, found);
        }
    }
    let mut found = None;
    walk(node, iced::Vector::ZERO, &mut found);
    found
}

#[test]
fn padding_breakpoints() {
    // Sides 12 px, 8 at ≤ 759 px, 6 at ≤ 419 px; top and bottom 14 px, 10 at ≤ 519 px,
    // 8 at ≤ 359 px (`VoiceGridLayout.module.css`, the `voice-grid` container queries).
    let padding = |width: f32, height: f32| {
        let metrics = grid::metrics(1, Size::new(width, height), false);
        (metrics.side_padding, metrics.vertical_padding)
    };
    assert_eq!(padding(760.0, 520.0), (12.0, 14.0));
    assert_eq!(padding(759.0, 519.0), (8.0, 10.0));
    assert_eq!(padding(420.0, 360.0), (8.0, 10.0));
    assert_eq!(padding(419.0, 359.0), (6.0, 8.0));
}

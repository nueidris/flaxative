//! The focused stream (Screen share plan, Task 24; spec §10 "Focus layout" and "In-window
//! picture-in-picture"): watching a stream pins it in a 16:9 area over the others, the
//! window's fullscreen moves the others to a row at the bottom, the control bar gets "Stop
//! watching stream" while a stream is focused, and a floating picture-in-picture overlay
//! keeps the stream on screen while another channel is open.
//!
//! The store is driven through `App::apply` with the fixtures; the widgets run through
//! iced's widget protocol with the software renderer.

use flaxative_core::voice::{CallLayout, PipCorner, TrackSource, VoiceEvent, VoiceSettingChange};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main;
use flaxative_ui::screens::main::call::focus::{self, Members};
use flaxative_ui::screens::main::call::{self, CallViewModel, control_bar, pip};
use flaxative_video::FrameBus;
use fluxer_proto::GatewayEvent;
use fluxer_proto::stream::StreamKey;
use iced::widget::container;
use iced::{Point, Size, mouse};
use serde_json::Value;

mod common;
mod headless;
use common::{
    ADA, BOB, CHARLIE, GENERAL, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update,
};
use headless::Harness;

/// The connection id of `fixtures/gateway/voice_server_update.json`.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "brisk-marten";
const BOBS: &str = "quiet-otter";

fn key(connection: &str) -> StreamKey {
    StreamKey::new(Some(GUILD), Some(HANGOUT), connection)
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

/// In #Hangout and looking at it, with bob there too.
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
    voice_update(&mut app, voice_state(BOB, BOBS));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    app
}

/// ada enters #Hangout sharing a screen with its sound.
fn ada_streams(app: &mut App) {
    let mut state = voice_state(ADA, ADAS);
    state["self_stream"] = true.into();
    voice_update(app, state);
    let identity = format!("user_{ADA}_{ADAS}");
    app.apply(CoreEvent::Voice(VoiceEvent::ParticipantJoined {
        identity: identity.clone(),
    }));
    for (sid, source) in [
        ("TR_ada_screen", TrackSource::ScreenShare),
        ("TR_ada_screen_audio", TrackSource::ScreenShareAudio),
    ] {
        app.apply(CoreEvent::Voice(VoiceEvent::TrackPublished {
            identity: identity.clone(),
            sid: sid.to_owned(),
            source,
        }));
    }
}

fn call_model(app: &App) -> call::CallModel {
    match call::model(app) {
        Some(CallViewModel::Call(model)) => model,
        other => panic!("expected the call view, got {other:?}"),
    }
}

/// Every message `element` publishes when clicked with `button` anywhere in `area`.
fn click_over<'a, M: Clone + PartialEq + 'a>(
    view: impl Fn() -> flaxative_ui::Element<'a, M>,
    area: (std::ops::Range<u16>, std::ops::Range<u16>),
    step: usize,
    button: mouse::Button,
) -> Vec<M> {
    let mut harness = Harness::new();
    let mut hits = Vec::new();
    for y in area.1.clone().step_by(step) {
        for x in area.0.clone().step_by(step) {
            let mut frame = harness.frame(view());
            let at = Point::new(f32::from(x), f32::from(y));
            for message in harness.click(&mut frame, at, button) {
                if !hits.contains(&message) {
                    hits.push(message);
                }
            }
        }
    }
    hits
}

#[test]
fn focus_area_max_height_rule() {
    // `max-height: min(76dvh, calc(100cqh - 3rem))`, 16:9: in a tall area, 76 % of the
    // window decides.
    let main = focus::main_size(Size::new(1600.0, 900.0), 1000.0);
    assert!(close(main.height, 760.0), "{main:?}");
    assert!(close(main.width, 760.0 * 16.0 / 9.0), "{main:?}");
    // In a short area, the area less 3 rem.
    let main = focus::main_size(Size::new(1600.0, 500.0), 1000.0);
    assert!(close(main.height, 452.0), "{main:?}");
    assert!(close(main.width, 452.0 * 16.0 / 9.0), "{main:?}");
    // In a narrow one, the width, at 16:9.
    let main = focus::main_size(Size::new(600.0, 900.0), 1000.0);
    assert!(close(main.width, 600.0), "{main:?}");
    assert!(close(main.height, 337.5), "{main:?}");
    // Nonsense sizes do not panic and draw nothing.
    let main = focus::main_size(Size::new(f32::NAN, -5.0), 0.0);
    assert_eq!(main, Size::ZERO);

    // Watching pins the stream: the call view focuses it.
    let mut app = in_call();
    ada_streams(&mut app);
    let mut state = call::State::default();
    state.sync(&app);
    assert_eq!(focus::focused(&call_model(&app), &state), None);
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    state.sync(&app);
    assert_eq!(state.focus, Some(key(ADAS)));
    let model = call_model(&app);
    let focused = focus::focused(&model, &state).expect("the focused stream");
    assert_eq!(focused.key, key(ADAS));
    assert_eq!(
        focus::screen_title(&focused.name),
        format!("{}'s screen", focused.name)
    );
}

#[test]
fn fullscreen_moves_members_to_bottom_row() {
    // In the window: the others in a mini grid under the stream, tiles at most 23.75 rem.
    let windowed = focus::layout(Size::new(1280.0, 600.0), 720.0, false, 3, true);
    match windowed.members {
        Members::MiniGrid { columns, tile } => {
            assert!((1..=3).contains(&columns), "{columns}");
            assert!(tile.width <= 380.0 + 0.01, "{tile:?}");
            assert!(close(tile.height, tile.width * 9.0 / 16.0), "{tile:?}");
        }
        other => panic!("expected the mini grid, got {other:?}"),
    }
    // The stream leaves room for the toggle and one row of the mini grid
    // (`resolveFocusExpandedMainMetrics`): 600 − (44 + 40 + 213.75) high (#612).
    assert!(
        close(windowed.main.height, 600.0 - (44.0 + 40.0 + 213.75)),
        "{:?}",
        windowed.main
    );
    assert!(
        close(windowed.main.width, windowed.main.height * 16.0 / 9.0),
        "{:?}",
        windowed.main
    );
    // At least 180 px high however short the area.
    let short = focus::layout(Size::new(1280.0, 300.0), 400.0, false, 3, true);
    assert!(close(short.main.height, 180.0), "{:?}", short.main);
    // Without the participants, the 76 % rule.
    let alone = focus::layout(Size::new(1280.0, 600.0), 720.0, false, 3, false);
    assert_eq!(
        alone.main,
        focus::main_size(Size::new(1280.0, 600.0), 720.0)
    );

    // Fullscreen: a row at the bottom, above the control bar's clearance.
    let full = focus::layout(Size::new(1280.0, 720.0), 720.0, true, 3, true);
    let row = focus::members_row_height(720.0);
    // `clamp(4rem, clamp(5.375rem, 13cqh, 7rem), 40cqh)`.
    assert!(close(row, 93.6), "{row}");
    assert!(close(focus::members_row_height(300.0), 86.0));
    assert!(close(focus::members_row_height(2000.0), 112.0));
    match full.members {
        Members::BottomRow { height, tile } => {
            assert!(close(height, row), "{height}");
            assert!(close(tile.width, (row - 12.0) * 16.0 / 9.0), "{tile:?}");
            assert!(close(tile.height, row - 12.0), "{tile:?}");
        }
        other => panic!("expected the bottom row, got {other:?}"),
    }
    // The stream takes the height above the row: 72 px of clearance, the row, 8 px.
    let above = 720.0 - (72.0 + row + 8.0);
    assert!(close(full.main.height, above), "{:?}", full.main);
    assert!(
        close(full.main.width, above * 16.0 / 9.0),
        "{:?}",
        full.main
    );

    // "Hide participants": none of them, and the stream gets the whole height.
    let hidden = focus::layout(Size::new(1280.0, 720.0), 720.0, true, 3, false);
    assert_eq!(hidden.members, Members::Hidden);
    assert!(close(hidden.main.height, 720.0), "{:?}", hidden.main);
    // Nobody else: nothing to show or hide.
    let alone = focus::layout(Size::new(1280.0, 600.0), 720.0, false, 0, true);
    assert_eq!(alone.members, Members::Hidden);

    // The corner button toggles the view-local fullscreen; Escape leaves it.
    let app = in_call();
    let mut local = Local::default();
    let actions = main::update(
        &mut local,
        main::Message::Call(call::Message::ToggleFullscreen),
        &app,
    );
    assert!(actions.is_empty());
    assert!(local.call.fullscreen);
    assert!(local.call.escape());
    assert!(!local.call.fullscreen);
    assert!(!local.call.escape(), "nothing left to leave");
    let actions = main::update(
        &mut local,
        main::Message::Call(call::Message::ToggleParticipants),
        &app,
    );
    assert!(actions.is_empty());
    assert!(local.call.participants_hidden);
    assert_eq!(
        focus::participants_label(false, local.call.participants_hidden),
        focus::SHOW_PARTICIPANTS
    );
    assert_eq!(focus::participants_label(false, false), "Hide participants");
    assert_eq!(focus::participants_label(true, true), "Show members");
}

#[test]
fn stop_watching_button_only_when_focused() {
    let mut app = in_call();
    ada_streams(&mut app);
    let mut state = call::State::default();
    state.sync(&app);
    assert_eq!(
        call::controls(&call_model(&app), &state).stop_watching,
        None
    );

    user(&mut app, UserAction::WatchStream(key(ADAS)));
    state.sync(&app);
    let bar = call::controls(&call_model(&app), &state);
    assert_eq!(bar.stop_watching, Some(key(ADAS)));
    let hits = click_over(
        || container(control_bar::view(&bar)).center(iced::Fill).into(),
        (230..680, 270..330),
        4,
        mouse::Button::Left,
    );
    assert!(
        hits.contains(&call::Message::StopWatching(key(ADAS))),
        "{hits:?}"
    );
    assert_eq!(
        format!("{:?}", call::Message::StopWatching(key(ADAS)).into_action()),
        format!("{:?}", Some(UserAction::StopWatching(key(ADAS))))
    );

    // Not focused (the grid), no button, though the stream is still watched.
    let mut unpinned = state.clone();
    unpinned.focus = None;
    assert_eq!(
        call::controls(&call_model(&app), &unpinned).stop_watching,
        None
    );
    let bar = call::controls(&call_model(&app), &unpinned);
    let hits = click_over(
        || container(control_bar::view(&bar)).center(iced::Fill).into(),
        (230..680, 270..330),
        4,
        mouse::Button::Left,
    );
    assert!(
        !hits
            .iter()
            .any(|hit| matches!(hit, call::Message::StopWatching(_))),
        "{hits:?}"
    );

    // Stopped watching: no longer focused.
    user(&mut app, UserAction::StopWatching(key(ADAS)));
    state.sync(&app);
    assert_eq!(state.focus, None);
    assert_eq!(
        call::controls(&call_model(&app), &state).stop_watching,
        None
    );
}

#[test]
fn pip_shows_away_from_call_and_back_to_call_returns() {
    let mut app = in_call();
    ada_streams(&mut app);
    let mut state = call::State::default();
    // Not watching: nothing to show anywhere.
    user(&mut app, UserAction::SelectChannel(GENERAL));
    state.sync(&app);
    assert_eq!(pip::model(&app, &state), None);

    user(&mut app, UserAction::SelectChannel(HANGOUT));
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    state.sync(&app);
    // On the call itself: no overlay.
    assert_eq!(pip::model(&app, &state), None);

    // Away from the call: the overlay with the watched stream.
    user(&mut app, UserAction::SelectChannel(GENERAL));
    state.sync(&app);
    let overlay = pip::model(&app, &state).expect("the picture-in-picture overlay");
    assert_eq!(overlay.channel_id, HANGOUT);
    assert_eq!(overlay.stream.key, key(ADAS));
    assert!(!overlay.channel_name.is_empty());
    assert_eq!(pip::size(Size::new(1280.0, 720.0)), Size::new(320.0, 180.0));
    // At least 240 px, at most 70 % of the window.
    assert!(close(pip::size(Size::new(300.0, 600.0)).width, 240.0));
    assert!(close(pip::size(Size::new(400.0, 600.0)).width, 280.0));

    let bus = FrameBus::new();
    let hits = click_over(
        || pip::card(&overlay, &bus, Size::new(320.0, 180.0)),
        (0..320, 0..180),
        5,
        mouse::Button::Left,
    );
    assert!(
        hits.contains(&pip::Message::BackToCall(HANGOUT)),
        "{hits:?}"
    );
    let mut local = Local::default();
    let actions = main::update(
        &mut local,
        main::Message::Pip(pip::Message::BackToCall(HANGOUT)),
        &app,
    );
    assert_eq!(
        format!("{actions:?}"),
        format!("{:?}", [UserAction::SelectChannel(HANGOUT)])
    );
    for action in actions {
        user(&mut app, action);
    }
    state.sync(&app);
    assert_eq!(pip::model(&app, &state), None);
}

#[test]
fn pip_disabled_by_setting() {
    let mut app = in_call();
    ada_streams(&mut app);
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut local = Local::default();
    local.call.sync(&app);
    let overlay = pip::model(&app, &local.call).expect("the overlay");

    // A right-click opens its menu, with the one item.
    let bus = FrameBus::new();
    let hits = click_over(
        || pip::card(&overlay, &bus, Size::new(320.0, 180.0)),
        (100..220, 60..120),
        10,
        mouse::Button::Right,
    );
    assert!(
        hits.iter()
            .any(|hit| matches!(hit, pip::Message::OpenMenu(_))),
        "{hits:?}"
    );
    main::update(
        &mut local,
        main::Message::Pip(pip::Message::OpenMenu(Point::new(10.0, 10.0))),
        &app,
    );
    assert_eq!(local.call.pip_menu, Some(Point::new(10.0, 10.0)));
    assert_eq!(
        pip::DISABLE_POPOUTS,
        "Disable screen share picture-in-picture popouts"
    );
    let actions = main::update(
        &mut local,
        main::Message::Pip(pip::Message::DisablePopouts),
        &app,
    );
    assert_eq!(local.call.pip_menu, None);
    assert_eq!(
        format!("{actions:?}"),
        format!(
            "{:?}",
            [UserAction::SetVoiceSetting(
                VoiceSettingChange::DisablePipPopout(true)
            )]
        )
    );
    for action in actions {
        user(&mut app, action);
    }
    assert_eq!(pip::model(&app, &local.call), None);
    // Back on: the overlay again.
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::DisablePipPopout(false)),
    );
    assert!(pip::model(&app, &local.call).is_some());
}

/// `call` with its participant tiles replaced by `count` participants named `P1`…, each its
/// own connection.
fn with_participants(mut call: call::CallModel, count: usize) -> call::CallModel {
    let template = call.tiles[0].clone();
    call.tiles = (1..=count)
        .map(|n| call::tile::TileModel {
            name: format!("P{n}"),
            connection_id: format!("conn-{n}"),
            current_user: false,
            ..template.clone()
        })
        .collect();
    call
}

/// The name plates of the participant tiles of the call view of `call` in a view of
/// `size`, with their bounds.
fn plates(
    call: &call::CallModel,
    state: &call::State,
    size: Size,
) -> Vec<(String, iced::Rectangle)> {
    let media = flaxative_ui::screens::main::media::State::default();
    let mut harness = Harness::sized(size);
    let mut frame = harness.frame(call::view(call, &media, state));
    harness
        .placed_texts(&mut frame)
        .into_iter()
        .filter(|(text, _)| text.starts_with('P') && text[1..].parse::<u32>().is_ok())
        .collect()
}

/// Where the control bar's room starts in a call view `height` high.
fn bar_top(height: f32) -> f32 {
    height - call::BAR_ROOM
}

/// #612: the control bar never covers a tile's name plate (nor, above it, its avatar). The
/// grid packs its tiles into the height above the bar; with a stream focused and the
/// participants shown, the stream gives up the room of the toggle and one row of the mini
/// grid (`resolveFocusExpandedMainMetrics`), so that the first row of tiles is on screen
/// above the bar (the others scroll, as in the original). Several call view sizes,
/// including the reporter's wide and short one, and 1, 2, 4 and 9 participants.
#[test]
fn control_bar_leaves_room_for_the_tiles() {
    let mut app = in_call();
    ada_streams(&mut app);
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    let mut focused = call::State::default();
    focused.sync(&app);
    let base = call_model(&app);
    let above_bar = |plates: &[(String, iced::Rectangle)], size: Size, what: &str| {
        for (name, rect) in plates {
            assert!(
                rect.y >= 0.0 && rect.y + rect.height <= bar_top(size.height),
                "{what} {size:?}: {name}'s plate {rect:?} reaches the control bar at {}",
                bar_top(size.height)
            );
        }
    };
    for size in [
        Size::new(1861.0, 700.0),
        Size::new(1280.0, 720.0),
        Size::new(1000.0, 640.0),
        Size::new(624.0, 664.0),
        Size::new(1500.0, 1240.0),
    ] {
        for count in [1usize, 2, 4, 9] {
            let mut grid = with_participants(base.clone(), count);
            grid.streams.clear();
            let shown = plates(&grid, &call::State::default(), size);
            // The tiles that fit at the minimum size; the original leaves the rest out.
            assert!(
                (1..=count).contains(&shown.len()),
                "grid {size:?}: {} of {count} tiles",
                shown.len()
            );
            above_bar(&shown, size, &format!("grid of {count}"));

            // The focus layout: the first row of the mini grid is above the bar.
            let others = with_participants(base.clone(), count);
            let Members::MiniGrid { columns, .. } =
                focus::layout(size, size.height, false, count, true).members
            else {
                panic!("a mini grid");
            };
            let all = plates(&others, &focused, size);
            let first_row: Vec<_> = all
                .into_iter()
                .filter(|(name, _)| name[1..].parse::<usize>().is_ok_and(|n| n <= columns))
                .collect();
            assert_eq!(first_row.len(), count.min(columns), "focus {size:?}");
            above_bar(&first_row, size, &format!("focus with {count}"));
        }
    }
    // #428: a single tile is centred in the height above the bar, not pushed down. Its
    // plate sits 6 px inside the tile's bottom edge, the text 3 px inside the plate.
    for size in [Size::new(1500.0, 1240.0), Size::new(1160.0, 1303.0)] {
        let mut one = with_participants(base.clone(), 1);
        one.streams.clear();
        let stage = Size::new(size.width, bar_top(size.height));
        let tile = flaxative_ui::screens::main::call::grid::metrics(1, stage, false).tile_height;
        let bottom = (stage.height - tile) / 2.0 + tile;
        let shown = plates(&one, &call::State::default(), size);
        let (_, plate) = &shown[0];
        assert!(
            (plate.y + plate.height - (bottom - 9.0)).abs() < 1.0,
            "{size:?}: the tile ends at {}, centred it would end at {bottom}",
            plate.y + plate.height + 9.0
        );
    }

    // The grid also in short call views.
    for size in [Size::new(1280.0, 400.0), Size::new(900.0, 360.0)] {
        for count in [1usize, 2, 4, 9] {
            let mut grid = with_participants(base.clone(), count);
            grid.streams.clear();
            above_bar(
                &plates(&grid, &call::State::default(), size),
                size,
                &format!("grid of {count}"),
            );
        }
    }
}

/// The texts the call view of `app` shows in a 1280 × 720 view.
fn call_texts(app: &App, state: &call::State) -> Vec<String> {
    let media = flaxative_ui::screens::main::media::State::default();
    let call = call_model(app);
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));
    let mut frame = harness.frame(call::view(&call, &media, state));
    harness
        .placed_texts(&mut frame)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

/// ada's share goes: the room unpublishes it; the effects.
fn ada_unpublishes(app: &mut App) -> Vec<flaxative_core::Effect> {
    app.apply(CoreEvent::Voice(VoiceEvent::TrackUnpublished {
        identity: format!("user_{ADA}_{ADAS}"),
        sid: "TR_ada_screen".to_owned(),
    }))
}

/// #867: when the watched stream ends, the viewer stops watching by itself: the focus view
/// gives way to the grid, the "Stop watching stream" button goes, and away from the call
/// the picture-in-picture card goes, as in the original.
#[test]
fn stream_ending_closes_the_focus_view_and_the_pip_card() {
    let mut app = in_call();
    ada_streams(&mut app);
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    let mut state = call::State::default();
    state.sync(&app);
    let title = focus::screen_title(&call_model(&app).streams[0].name);
    let texts = call_texts(&app, &state);
    assert!(texts.contains(&title), "the focus view: {texts:?}");
    assert!(texts.iter().any(|text| text == "LIVE"), "{texts:?}");

    // ada stops sharing: her voice state says so, and the room unpublishes the share.
    let mut stopped = voice_state(ADA, ADAS);
    stopped["self_stream"] = false.into();
    voice_update(&mut app, stopped);
    ada_unpublishes(&mut app);
    state.sync(&app);
    assert!(app.voice.streams.watching.is_empty());
    assert_eq!(state.focus, None);
    assert_eq!(focus::focused(&call_model(&app), &state), None);
    assert_eq!(
        call::controls(&call_model(&app), &state).stop_watching,
        None
    );
    let texts = call_texts(&app, &state);
    assert!(!texts.contains(&title), "the grid: {texts:?}");
    assert!(!texts.iter().any(|text| text == "LIVE"), "{texts:?}");

    // Away from the call, the picture-in-picture card goes when the stream ends: here the
    // share is gone from the room and not back within the grace.
    let mut app = in_call();
    ada_streams(&mut app);
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut state = call::State::default();
    state.sync(&app);
    assert!(pip::model(&app, &state).is_some());
    let effects = ada_unpublishes(&mut app);
    state.sync(&app);
    let grace = effects
        .iter()
        .find_map(|effect| match effect {
            flaxative_core::Effect::Schedule { id, after }
                if *after == flaxative_core::voice::stream::REPUBLISH_GRACE =>
            {
                Some(*id)
            }
            _ => None,
        })
        .expect("the republish grace");
    // Within the grace the card stays, as the original's does.
    assert!(pip::model(&app, &state).is_some());
    app.apply(CoreEvent::Timer(grace));
    state.sync(&app);
    assert_eq!(pip::model(&app, &state), None);
    assert_eq!(state.focus, None);
}

/// The picture-in-picture card over an empty 900 × 600 window, as the main screen puts it.
fn pip_over<'a>(
    overlay: &pip::PipModel,
    bus: &'a FrameBus,
) -> flaxative_ui::Element<'a, pip::Message> {
    pip::over(
        iced::widget::Space::new()
            .width(iced::Fill)
            .height(iced::Fill)
            .into(),
        overlay,
        None,
        bus,
        None,
        |message| message,
    )
}

/// Where the card's streamer name is drawn: the card's place.
fn streamer_at(harness: &mut Harness, frame: &mut headless::Frame<'_, pip::Message>) -> Point {
    let placed = harness.placed(frame);
    let (_, bounds) = placed
        .iter()
        .find(|(text, _)| text == "ada")
        .unwrap_or_else(|| panic!("the streamer's name: {placed:?}"));
    bounds.position()
}

fn press_move_release(
    harness: &mut Harness,
    frame: &mut headless::Frame<'_, pip::Message>,
    from: Point,
    path: &[Point],
) -> Vec<pip::Message> {
    let mut hits = harness.event(
        frame,
        from,
        &iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
    );
    let mut last = from;
    for at in path {
        hits.extend(harness.event(
            frame,
            *at,
            &iced::Event::Mouse(mouse::Event::CursorMoved { position: *at }),
        ));
        last = *at;
    }
    hits.extend(harness.event(
        frame,
        last,
        &iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ));
    hits
}

#[test]
fn pip_drags_to_the_nearest_corner_and_remembers_it() {
    let mut app = in_call();
    ada_streams(&mut app);
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut local = Local::default();
    local.call.sync(&app);
    let overlay = pip::model(&app, &local.call).expect("the overlay");
    // Bottom right by default: a 320 × 180 card 20 px from the edges of 900 × 600.
    assert_eq!(overlay.corner, PipCorner::BottomRight);
    let bus = FrameBus::new();
    let mut harness = Harness::new();
    let mut frame = harness.frame(pip_over(&overlay, &bus));
    let at = streamer_at(&mut harness, &mut frame);
    assert!(at.x > 560.0 && at.y > 400.0, "bottom right: {at:?}");
    let middle = Point::new(560.0 + 160.0, 400.0 + 90.0);

    // A click without a drag (and a twitch under 3 px) moves nothing.
    let hits = press_move_release(
        &mut harness,
        &mut frame,
        middle,
        &[Point::new(721.0, 491.0)],
    );
    assert!(hits.is_empty(), "{hits:?}");

    // Dragged up and left past the middle of the window: the top-left corner.
    let path = [
        Point::new(700.0, 470.0),
        Point::new(300.0, 200.0),
        Point::new(200.0, 150.0),
    ];
    let mut frame = harness.frame(pip_over(&overlay, &bus));
    let hits = press_move_release(&mut harness, &mut frame, middle, &path);
    assert_eq!(hits, [pip::Message::Moved(PipCorner::TopLeft)]);
    // The card stays where it was dropped until the store has the new corner.
    let mut frame = harness.frame_after(pip_over(&overlay, &bus), frame.into_tree());
    let at = streamer_at(&mut harness, &mut frame);
    assert!(at.x < 340.0 && at.y < 200.0, "top left: {at:?}");

    // The drop is the store's: the corner is a stored voice setting.
    let actions = main::update(
        &mut local,
        main::Message::Pip(pip::Message::Moved(PipCorner::TopLeft)),
        &app,
    );
    assert_eq!(
        format!("{actions:?}"),
        format!(
            "{:?}",
            [UserAction::SetVoiceSetting(VoiceSettingChange::PipCorner(
                PipCorner::TopLeft
            ))]
        )
    );
    for action in actions {
        user(&mut app, action);
    }
    let overlay = pip::model(&app, &local.call).expect("the overlay");
    assert_eq!(overlay.corner, PipCorner::TopLeft);
    let mut frame = harness.frame(pip_over(&overlay, &bus));
    let at = streamer_at(&mut harness, &mut frame);
    assert!(at.x < 340.0 && at.y < 200.0, "top left: {at:?}");

    // Only the right half: top right; the pointer outside the window is held at the edge.
    let middle = Point::new(20.0 + 160.0, 20.0 + 90.0);
    let hits = press_move_release(
        &mut harness,
        &mut frame,
        middle,
        &[Point::new(500.0, 100.0), Point::new(2000.0, -300.0)],
    );
    assert_eq!(hits, [pip::Message::Moved(PipCorner::TopRight)]);

    // A press on "Back to call" is the button's, not a drag.
    let mut frame = harness.frame(pip_over(&overlay, &bus));
    let back = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| *text == overlay.channel_name)
        .map(|(_, bounds)| bounds.center())
        .expect("the back button");
    let hits = harness.click(&mut frame, back, mouse::Button::Left);
    assert_eq!(hits, [pip::Message::BackToCall(HANGOUT)]);
}

#[test]
fn pip_expand_opens_the_stream_in_fullscreen() {
    let mut app = in_call();
    ada_streams(&mut app);
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut local = Local::default();
    local.call.sync(&app);
    let overlay = pip::model(&app, &local.call).expect("the overlay");

    // The expand button sits in the card's header, with the call's fullscreen wording.
    let bus = FrameBus::new();
    let hits = click_over(
        || pip::card(&overlay, &bus, Size::new(320.0, 180.0)),
        (0..320, 0..48),
        4,
        mouse::Button::Left,
    );
    let expand = pip::Message::Expand {
        channel_id: HANGOUT,
        key: key(ADAS),
    };
    assert!(hits.contains(&expand), "{hits:?}");
    assert!(
        hits.contains(&pip::Message::BackToCall(HANGOUT)),
        "back stays: {hits:?}"
    );
    assert_eq!(call::corner_controls::ENTER_FULLSCREEN, "Enter fullscreen");

    let actions = main::update(&mut local, main::Message::Pip(expand), &app);
    assert_eq!(
        format!("{actions:?}"),
        format!("{:?}", [UserAction::SelectChannel(HANGOUT)])
    );
    assert!(local.call.fullscreen);
    assert_eq!(local.call.focus, Some(key(ADAS)));
    // A snapshot from before the store selected the call does not undo it.
    local.call.sync(&app);
    assert!(local.call.fullscreen);
    for action in actions {
        user(&mut app, action);
    }
    local.call.sync(&app);
    assert!(local.call.fullscreen);
    assert!(flaxative_ui::app::window_fullscreen(&app, &local));
    assert_eq!(pip::model(&app, &local.call), None);
    assert_eq!(
        focus::focused(&call_model(&app), &local.call).map(|tile| tile.key.clone()),
        Some(key(ADAS))
    );
    // Leaving the call afterwards ends the fullscreen as before.
    user(&mut app, UserAction::SelectChannel(GENERAL));
    local.call.sync(&app);
    assert!(!local.call.fullscreen);
}

/// bob shares a screen too, in the same call.
fn bob_streams(app: &mut App) {
    let mut state = voice_state(BOB, BOBS);
    state["self_stream"] = true.into();
    voice_update(app, state);
    let identity = format!("user_{BOB}_{BOBS}");
    app.apply(CoreEvent::Voice(VoiceEvent::ParticipantJoined {
        identity: identity.clone(),
    }));
    app.apply(CoreEvent::Voice(VoiceEvent::TrackPublished {
        identity,
        sid: "TR_bob_screen".to_owned(),
        source: TrackSource::ScreenShare,
    }));
}

/// How many stream tiles (their LIVE badges) and focus titles the call view draws.
fn live_badges(texts: &[String]) -> usize {
    texts.iter().filter(|text| *text == "LIVE").count()
}

#[test]
fn grid_view_shows_every_watched_stream_as_a_tile() {
    let mut app = in_call();
    ada_streams(&mut app);
    bob_streams(&mut app);
    let mut local = Local::default();
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    user(&mut app, UserAction::AddStream(key(BOBS)));
    local.call.sync(&app);
    let call = call_model(&app);
    assert_eq!(call.layout, CallLayout::Focus);
    // Focus: one stream large, "Stop watching stream" in the bar.
    let pinned = call::large(&call, &local.call).map(|tile| tile.key.clone());
    assert!(pinned.is_some());
    let title = focus::screen_title(&call.streams[0].name);
    let other_title = focus::screen_title(&call.streams[1].name);
    let texts = call_texts(&app, &local.call);
    assert!(
        texts.contains(&title) || texts.contains(&other_title),
        "{texts:?}"
    );
    assert!(call::controls(&call, &local.call).stop_watching.is_some());

    // "Grid view" from the bar's More options menu.
    let actions = main::update(
        &mut local,
        main::Message::Call(call::Message::SetGridView(true)),
        &app,
    );
    assert_eq!(
        format!("{actions:?}"),
        format!(
            "{:?}",
            [UserAction::SetVoiceSetting(VoiceSettingChange::CallLayout(
                CallLayout::Grid
            ))]
        )
    );
    for action in actions {
        user(&mut app, action);
    }
    local.call.sync(&app);
    let call = call_model(&app);
    assert_eq!(call.layout, CallLayout::Grid);
    // Still pinned (for the picture-in-picture card), but nothing is drawn large.
    assert_eq!(local.call.focus, pinned);
    assert_eq!(call::large(&call, &local.call), None);
    assert_eq!(call::controls(&call, &local.call).stop_watching, None);
    let texts = call_texts(&app, &local.call);
    assert!(
        !texts.contains(&title) && !texts.contains(&other_title),
        "{texts:?}"
    );
    // Both streams are tiles of the grid, all tiles alike: three people and two shares.
    assert_eq!(live_badges(&texts), 2, "{texts:?}");
    let entries = call::grid::arrange(&call);
    assert_eq!(entries.len(), 5);
    let metrics = call::grid::metrics(
        entries.len(),
        Size::new(1280.0, 720.0 - 48.0 - call::BAR_ROOM),
        false,
    );
    assert_eq!(metrics.visible, 5, "{metrics:?}");

    // Fullscreen works from the grid: the grid over the whole window.
    local.call.fullscreen = true;
    let texts = call_texts(&app, &local.call);
    assert_eq!(live_badges(&texts), 2, "{texts:?}");
    local.call.fullscreen = false;

    // Adding a stream keeps the grid; watching one alone pins it, back in focus.
    user(&mut app, UserAction::StopWatching(key(BOBS)));
    user(&mut app, UserAction::AddStream(key(BOBS)));
    local.call.sync(&app);
    assert_eq!(call_model(&app).layout, CallLayout::Grid);
    user(&mut app, UserAction::WatchStream(key(BOBS)));
    local.call.sync(&app);
    let call = call_model(&app);
    assert_eq!(call.layout, CallLayout::Focus);
    assert_eq!(
        call::large(&call, &local.call).map(|tile| tile.key.clone()),
        Some(key(BOBS))
    );
}

#[test]
fn more_options_opens_the_grid_view_toggle() {
    let mut app = in_call();
    ada_streams(&mut app);
    let call = call_model(&app);
    // The guild call's bar has "More options"; a DM call's does not.
    assert_eq!(call.controls.grid_view, Some(false));
    assert_eq!(control_bar::model(&app).grid_view, None);
    assert!(control_bar::width(&call.controls) > control_bar::width(&control_bar::model(&app)));
    assert_eq!(control_bar::MORE_OPTIONS, "More options");

    // Its button opens the menu.
    let hits = click_over(
        || control_bar::view(&call.controls),
        (0..500, 0..60),
        6,
        mouse::Button::Left,
    );
    let anchor = hits
        .iter()
        .find_map(|hit| match hit {
            call::Message::OpenMoreOptions(at) => Some(*at),
            _ => None,
        })
        .unwrap_or_else(|| panic!("More options: {hits:?}"));
    let mut local = Local::default();
    local.call.sync(&app);
    main::update(
        &mut local,
        main::Message::Call(call::Message::OpenMoreOptions(anchor)),
        &app,
    );
    assert_eq!(local.call.more_options, Some(anchor));

    // The menu has the one row, "Grid view", unchecked; a click turns it on and closes it.
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));
    let at = Point::new(100.0, 100.0);
    let menu = || {
        call::more_options::over(
            iced::widget::Space::new()
                .width(iced::Fill)
                .height(iced::Fill)
                .into(),
            at,
            &call::more_options::MoreOptions {
                dm: false,
                grid: false,
                own_camera: true,
                non_video: true,
            },
            |message| message,
        )
    };
    let mut frame = harness.frame(menu());
    let row = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == call::more_options::GRID_VIEW)
        .map(|(_, bounds)| bounds.center())
        .expect("the Grid view row");
    let hits = harness.click(&mut frame, row, mouse::Button::Left);
    assert_eq!(hits, [call::Message::SetGridView(true)]);
    let actions = main::update(
        &mut local,
        main::Message::Call(call::Message::SetGridView(true)),
        &app,
    );
    assert_eq!(local.call.more_options, None);
    for action in actions {
        user(&mut app, action);
    }
    assert_eq!(call_model(&app).controls.grid_view, Some(true));
    // Leaving the call closes an open menu.
    local.call.more_options = Some(anchor);
    user(&mut app, UserAction::SelectChannel(GENERAL));
    local.call.sync(&app);
    assert_eq!(local.call.more_options, None);
}

#[test]
fn grid_geometry_for_watched_streams() {
    // Streams alone in the call area of a 1280 × 720 window: two side by side, three and
    // four as 2 × 2, every tile 16:9 and the same size (the original's packing).
    let area = Size::new(1280.0, 720.0 - 48.0 - call::BAR_ROOM);
    let shape = |count| {
        let metrics = call::grid::metrics(count, area, false);
        (metrics.columns, metrics.rows, metrics.visible)
    };
    assert_eq!(shape(2), (2, 1, 2));
    assert_eq!(shape(3), (2, 2, 3));
    assert_eq!(shape(4), (2, 2, 4));
    let two = call::grid::metrics(2, area, false);
    assert!(
        close(two.tile_width / two.tile_height, 16.0 / 9.0),
        "{two:?}"
    );
    assert!(two.tile_width > 600.0, "large tiles: {two:?}");
}

#[test]
fn pip_expand_from_the_grid_goes_back_to_focus() {
    let mut app = in_call();
    ada_streams(&mut app);
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::CallLayout(CallLayout::Grid)),
    );
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let mut local = Local::default();
    local.call.sync(&app);
    // The card shows the stream it showed in focus.
    let overlay = pip::model(&app, &local.call).expect("the overlay");
    assert_eq!(overlay.stream.key, key(ADAS));
    let actions = main::update(
        &mut local,
        main::Message::Pip(pip::Message::Expand {
            channel_id: HANGOUT,
            key: key(ADAS),
        }),
        &app,
    );
    assert_eq!(
        format!("{actions:?}"),
        format!(
            "{:?}",
            [
                UserAction::SelectChannel(HANGOUT),
                UserAction::SetVoiceSetting(VoiceSettingChange::CallLayout(CallLayout::Focus)),
            ]
        )
    );
    for action in actions {
        user(&mut app, action);
    }
    local.call.sync(&app);
    let call = call_model(&app);
    assert!(local.call.fullscreen);
    assert_eq!(
        call::large(&call, &local.call).map(|tile| tile.key.clone()),
        Some(key(ADAS))
    );
}

#[test]
fn grid_view_without_non_video_participants_shows_the_streams_alone() {
    // ada and bob share, charlie only talks: three voice-only people, two streams.
    let mut app = in_call();
    ada_streams(&mut app);
    bob_streams(&mut app);
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    user(&mut app, UserAction::AddStream(key(BOBS)));
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::CallLayout(CallLayout::Grid)),
    );
    let mut local = Local::default();
    local.call.sync(&app);
    let call = call_model(&app);
    assert!(call.show_non_video, "on by default, as the original");
    assert_eq!(call::grid::shown(&call).len(), 5);

    // The menu's second row, checked; a click turns it off.
    let mut harness = Harness::sized(Size::new(1280.0, 720.0));
    let mut frame = harness.frame(call::more_options::over(
        iced::widget::Space::new()
            .width(iced::Fill)
            .height(iced::Fill)
            .into(),
        Point::new(100.0, 100.0),
        &call::more_options::MoreOptions {
            dm: false,
            grid: true,
            own_camera: true,
            non_video: true,
        },
        |message| message,
    ));
    let row = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == call::more_options::SHOW_NON_VIDEO)
        .map(|(_, bounds)| bounds.center())
        .expect("the Show non-video participants row");
    let hits = harness.click(&mut frame, row, mouse::Button::Left);
    assert_eq!(hits, [call::Message::SetShowNonVideo(false)]);
    local.call.more_options = Some(Point::new(100.0, 100.0));
    let actions = main::update(
        &mut local,
        main::Message::Call(call::Message::SetShowNonVideo(false)),
        &app,
    );
    assert_eq!(local.call.more_options, None);
    assert_eq!(
        format!("{actions:?}"),
        format!(
            "{:?}",
            [UserAction::SetVoiceSetting(
                VoiceSettingChange::ShowNonVideoParticipants(false)
            )]
        )
    );
    for action in actions {
        user(&mut app, action);
    }

    // Two tiles: the streams, side by side, large.
    let call = call_model(&app);
    let shown = call::grid::shown(&call);
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert!(
        shown
            .iter()
            .all(|entry| matches!(entry, call::grid::Entry::Stream(_)))
    );
    let texts = call_texts(&app, &local.call);
    assert_eq!(live_badges(&texts), 2, "{texts:?}");
    assert!(!texts.iter().any(|text| text == "Charlie"), "{texts:?}");
    let area = Size::new(1280.0, 720.0 - 48.0 - call::BAR_ROOM);
    let metrics = call::grid::metrics(shown.len(), area, false);
    assert_eq!((metrics.columns, metrics.rows), (2, 1));
    assert!(metrics.tile_width > 600.0, "{metrics:?}");

    // In focus the others' mini grid keeps everyone (nobody has a camera), as the
    // original's falls back to all cameras.
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    local.call.sync(&app);
    local.call.focus = Some(key(ADAS));
    assert_eq!(call_model(&app).layout, CallLayout::Focus);
    let texts = call_texts(&app, &local.call);
    assert!(texts.iter().any(|text| text == "Charlie"), "{texts:?}");
    // With no stream pinned, focus shows the grid, filtered like Grid view's
    // (`focusFallbackGrid` draws `visibleCameraTracks`).
    local.call.focus = None;
    let texts = call_texts(&app, &local.call);
    assert!(!texts.iter().any(|text| text == "Charlie"), "{texts:?}");

    // Without any stream, the grid shows everyone rather than nothing.
    user(&mut app, UserAction::StopWatching(key(ADAS)));
    user(&mut app, UserAction::StopWatching(key(BOBS)));
    let mut call = call_model(&app);
    call.streams.clear();
    assert_eq!(call::grid::shown(&call).len(), call.tiles.len());
}

#[test]
fn stage_join_opens_only_the_new_guild_chat_once() {
    let mut app = in_call();
    let mut local = Local::default();
    local.call.voice_chat_width = Some(480);
    user(&mut app, UserAction::SelectChannel(GENERAL));
    assert!(matches!(
        main::joined_voice_chat(&mut local, &app, None),
        Some(UserAction::SelectChannel(HANGOUT))
    ));
    assert!(local.call.server_voice_chat_open);
    assert!(!local.call.chat_open);
    local.call.toggle_chat(true);
    assert!(main::joined_voice_chat(&mut local, &app, Some(HANGOUT)).is_none());
    assert!(!local.call.server_voice_chat_open);
    assert_eq!(local.call.voice_chat_width, Some(480));
    user(&mut app, UserAction::SelectGuild(None));
    assert!(main::joined_voice_chat(&mut local, &app, None).is_none());
    assert!(!local.call.server_voice_chat_open);
}

fn stage_click(model: &call::CallModel, at: Point) -> Vec<call::Message> {
    let media = main::media::State::default();
    let mut harness = Harness::sized(Size::new(640.0, 360.0));
    let mut frame = harness.frame(call::grid::view(
        model,
        call::faces(model, &media),
        &media.frames,
        false,
        None,
    ));
    harness.click(&mut frame, at, mouse::Button::Left)
}

#[test]
fn stage_participant_click_is_local_and_expires_on_departure_or_navigation() {
    let mut app = in_call();
    let mut local = Local::default();
    local.call.sync(&app);
    let mut grid = call_model(&app);
    grid.tiles.retain(|tile| tile.connection_id == BOBS);
    let hits = stage_click(&grid, Point::new(320.0, 180.0));
    let [message @ call::Message::FocusParticipant { .. }] = hits.as_slice() else {
        panic!("unexpected participant click {hits:?}");
    };
    let click = main::Message::Call(message.clone());
    assert!(main::update(&mut local, click.clone(), &app).is_empty());
    assert!(matches!(call::main_target(&call_model(&app), &local.call),
        Some(focus::Target::Participant(tile)) if tile.connection_id == BOBS));
    assert!(
        call_texts(&app, &local.call)
            .iter()
            .any(|text| text == "Back to grid")
    );
    user(&mut app, UserAction::SelectChannel(GENERAL));
    local.call.sync(&app);
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    assert!(call::main_target(&call_model(&app), &local.call).is_none());
    main::update(&mut local, click.clone(), &app);
    let mut left = voice_state(BOB, BOBS);
    left["channel_id"] = Value::Null;
    voice_update(&mut app, left);
    local.call.sync(&app);
    main::update(&mut local, click, &app);
    voice_update(&mut app, voice_state(BOB, BOBS));
    assert!(call::main_target(&call_model(&app), &local.call).is_none());
}

#[test]
fn stage_stream_focus_grid_and_stop_keep_other_subscriptions() {
    let mut app = in_call();
    ada_streams(&mut app);
    bob_streams(&mut app);
    user(&mut app, UserAction::WatchStream(key(ADAS)));
    user(&mut app, UserAction::AddStream(key(BOBS)));
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::CallLayout(CallLayout::Grid)),
    );
    let mut local = Local::default();
    local.call.sync(&app);
    let mut grid = call_model(&app);
    grid.tiles.clear();
    grid.streams.retain(|tile| tile.key == key(ADAS));
    let hits = stage_click(&grid, Point::new(320.0, 180.0));
    assert_eq!(hits, [call::Message::FocusStream(key(ADAS))]);
    assert!(main::update(&mut local, main::Message::Call(hits[0].clone()), &app).is_empty());
    assert_eq!(
        call::controls(&call_model(&app), &local.call).stop_watching,
        Some(key(ADAS))
    );
    assert!(
        main::update(
            &mut local,
            main::Message::Call(call::Message::BackToGrid(HANGOUT)),
            &app
        )
        .is_empty()
    );
    assert!(call::main_target(&grid, &local.call).is_none());
    assert_eq!(app.voice.streams.watching.len(), 2);
    let metrics = call::grid::metrics(1, Size::new(640.0, 360.0), false);
    let stop = Point::new(
        320.0 + metrics.tile_width / 2.0 - 42.0,
        180.0 + metrics.tile_height / 2.0 - 16.0,
    );
    let hits = stage_click(&grid, stop);
    assert_eq!(hits, [call::Message::StopWatching(key(ADAS))]);
    user(
        &mut app,
        hits[0].clone().into_action().expect("viewer action"),
    );
    local.call.sync(&app);
    assert_eq!(app.voice.streams.watching, [key(BOBS)]);
    assert_eq!(call::pip::call_channel(&app), Some(HANGOUT));
    assert_eq!(call_model(&app).layout, CallLayout::Grid);
}

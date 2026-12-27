//! Message list polish (Text chat plan, Task 33; spec §9.9): the new-messages divider, the
//! new-messages bar and its "Mark as read", the "Jump to present" pill while the loaded
//! messages do not reach the newest one, the list's report of whether it is at its end
//! (#60), and the avatars of who is typing (#211). The store is driven through `App::apply`
//! with the fixtures; the widgets run through iced's widget protocol with the software
//! renderer.

use flaxative_core::{ApiResult, App, CoreEvent, UserAction};
use flaxative_ui::screens::main::composer::{self, ComposerOptions, status_rail};
use flaxative_ui::screens::main::messages;
use flaxative_ui::widgets::message_list::{AtBottom, dividers};
use fluxer_proto::{Message, Snowflake};
use iced::advanced::layout;
use iced::{Event, Point, Rectangle, mouse};
use serde_json::Value;

mod common;
mod headless;
use common::{ADA, BOB, GENERAL, NEW, TYPING_START, app_with_history, message};
use headless::Harness;

/// The message READY's read state says was read last in #general.
const READ: u64 = 1_554_250_000_000_000_001;
/// #general's `last_message_id` in READY.
const NEWEST: u64 = 1_554_250_000_000_000_002;

/// #general with `count` messages up to and including the newest one: everything up to
/// [`READ`] read, [`NEWEST`] the one unread message.
fn unread_general(count: u64) -> App {
    let history = (NEWEST + 1 - count..=NEWEST)
        .map(|id| {
            let minute = id - (NEWEST + 1 - count);
            message(
                id,
                if id % 2 == 0 { ADA } else { BOB },
                &format!("2026-11-09T{:02}:{:02}:00Z", 10 + minute / 60, minute % 60),
                &format!("message {id}"),
            )
        })
        .collect();
    app_with_history(history)
}

/// The bounds of the `index`-th child of the chat column (0 the list, 1 the composer, then
/// the overlays), in window coordinates.
fn column_child(node: &layout::Node, index: usize) -> Option<Rectangle> {
    // The surface, then the chat column.
    let surface = node.bounds();
    let column = node.children().first()?;
    let origin = Point::new(surface.x + column.bounds().x, surface.y + column.bounds().y);
    let child = column.children().get(index)?.bounds();
    Some(Rectangle {
        x: origin.x + child.x,
        y: origin.y + child.y,
        ..child
    })
}

/// What a click at `at` published, but the list's request for older messages (these
/// channels are short, so their top is always near).
fn click(
    ui: &mut Harness,
    frame: &mut headless::Frame<'_, messages::Message>,
    at: Point,
) -> Vec<messages::Message> {
    let mut published = ui.click(frame, at, mouse::Button::Left);
    published.retain(|message| *message != messages::Message::ReachedTop);
    published
}

fn redraw() -> Event {
    Event::Window(iced::window::Event::RedrawRequested(
        std::time::Instant::now(),
    ))
}

#[test]
fn divider_at_marker() {
    let app = unread_general(10);
    let mut state = messages::State::default();
    state.sync(&app);
    let model = messages::model(&app, &state);
    assert_eq!(
        model.divider_before,
        Some(Snowflake(NEWEST)),
        "the divider sits before the first message after the read one"
    );
    assert_eq!(dividers::NEW, "NEW");

    // The list builds it as a row of its own, 1rem high, right above the unread message.
    let mut ui = Harness::new();
    let frame = ui.frame(messages::view(&app, &state));
    let list = column_child(frame.node(), 0).expect("the list");
    let rows: Vec<Rectangle> = frame.node().children()[0].children()[0].children()[1..]
        .iter()
        .map(|row| row.bounds())
        .collect();
    let divider = rows
        .iter()
        .position(|row| (row.height - dividers::DIVIDER_HEIGHT).abs() < 0.01)
        .expect("a 16 px row for the divider");
    assert_eq!(divider, rows.len() - 2, "{rows:?}");
    assert!(rows[divider].y + rows[divider].height <= list.height + 0.5);

    // A channel that is read has no divider.
    let read = app_with_history(
        (READ - 3..=READ)
            .map(|id| message(id, ADA, "2026-11-09T10:00:00Z", "read"))
            .collect(),
    );
    let mut state = messages::State::default();
    state.sync(&read);
    assert_eq!(messages::model(&read, &state).divider_before, None);
}

#[test]
fn bar_mark_read_emits() {
    let mut app = unread_general(10);
    let mut state = messages::State::default();
    state.sync(&app);
    let bar = messages::model(&app, &state)
        .new_messages
        .expect("the bar of an unread channel");
    assert_eq!(bar.text, "1 new message since 11/9/26, 10:09 AM");
    assert_eq!(bar.first_unread, Some(Snowflake(NEWEST)));

    // The bar is across the top of the list; "Mark as read" is at its right end.
    let mut ui = Harness::new();
    let mut frame = ui.frame(messages::view(&app, &state));
    let banner = column_child(frame.node(), 2).expect("the bar over the list");
    assert!(banner.y.abs() < 0.5 && (banner.height - dividers::BANNER_HEIGHT).abs() < 0.5);
    let published = click(
        &mut ui,
        &mut frame,
        Point::new(banner.x + banner.width - 30.0, banner.center_y()),
    );
    assert_eq!(published, [messages::Message::MarkRead]);
    // The text jumps to the first unread message.
    let published = click(
        &mut ui,
        &mut frame,
        Point::new(banner.x + 60.0, banner.center_y()),
    );
    assert_eq!(published, [messages::Message::JumpToFirstUnread]);
    drop(frame);
    let actions = messages::update(&mut state, messages::Message::JumpToFirstUnread, &app);
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::JumpToMessage {
                channel_id: GENERAL,
                message_id: Snowflake(NEWEST),
            }]
        ),
        "{actions:?}"
    );

    // "Mark as read" acks the channel: the bar goes.
    let actions = messages::update(&mut state, messages::Message::MarkRead, &app);
    assert!(
        matches!(actions.as_slice(), [UserAction::MarkRead(GENERAL)]),
        "{actions:?}"
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    assert_eq!(messages::model(&app, &state).new_messages, None);
}

#[test]
fn jump_to_present_shown_when_not_at_newest() {
    let mut app = unread_general(10);
    let mut state = messages::State::default();
    state.sync(&app);
    assert!(!messages::model(&app, &state).jump_to_present);

    // A jump to an old message loads the messages around it, which do not reach the newest.
    let old = Snowflake(NEWEST - 1000);
    app.apply(CoreEvent::User(UserAction::JumpToMessage {
        channel_id: GENERAL,
        message_id: old,
    }));
    let around: Vec<Message> = (old.0 - 5..=old.0 + 5)
        .rev()
        .map(|id| message(id, ADA, "2026-11-08T10:00:00Z", "older"))
        .collect();
    app.apply(CoreEvent::Api(ApiResult::MessagesAround {
        channel_id: GENERAL,
        around: old,
        items: around,
    }));
    state.sync(&app);
    assert!(messages::model(&app, &state).jump_to_present);

    // The pill is at the bottom of the list, in the middle; its button jumps.
    let mut ui = Harness::new();
    let mut frame = ui.frame(messages::view(&app, &state));
    let list = column_child(frame.node(), 0).expect("the list");
    let pill = (2..5)
        .filter_map(|index| column_child(frame.node(), index))
        .find(|bounds| bounds.y > list.height / 2.0)
        .expect("the pill over the bottom of the list");
    assert!(
        (pill.center_x() - list.center_x()).abs() < 1.0,
        "{pill:?} in {list:?}"
    );
    assert!(
        (list.y + list.height - (pill.y + pill.height) - dividers::PILL_MARGIN).abs() < 0.5,
        "{pill:?} in {list:?}"
    );
    let published = click(
        &mut ui,
        &mut frame,
        Point::new(pill.x + pill.width - 50.0, pill.center_y()),
    );
    assert_eq!(published, [messages::Message::JumpToPresent]);
    drop(frame);
    let actions = messages::update(&mut state, messages::Message::JumpToPresent, &app);
    assert!(
        matches!(actions.as_slice(), [UserAction::JumpToPresent(GENERAL)]),
        "{actions:?}"
    );
    // "Mark as read" there goes back to the present first, as the original's
    // `onScrollToPresentAndAck`.
    let actions = messages::update(&mut state, messages::Message::MarkRead, &app);
    assert!(
        matches!(
            actions.as_slice(),
            [
                UserAction::JumpToPresent(GENERAL),
                UserAction::MarkRead(GENERAL)
            ]
        ),
        "{actions:?}"
    );
}

#[test]
fn reports_viewport_at_bottom_once_per_change() {
    // The rule: a value is reported when it differs from the last report.
    let mut rule = AtBottom::default();
    assert_eq!(rule.check(true), Some(true));
    assert_eq!(rule.check(true), None);
    assert_eq!(rule.check(false), Some(false));
    assert_eq!(rule.check(false), None);
    assert_eq!(rule.check(true), Some(true));

    // The list: it starts at its end and says so on the first frame drawn, once.
    let history: Vec<Message> = (NEW..NEW + 60)
        .map(|id| message(id, ADA, "2026-11-10T10:00:00Z", "a line of chat"))
        .collect();
    let app = app_with_history(history);
    let mut state = messages::State::default();
    state.sync(&app);
    let mut ui = Harness::new();
    let mut frame = ui.frame(messages::view(&app, &state));
    let inside = Point::new(300.0, 300.0);
    let bottom = |published: Vec<messages::Message>| -> Vec<bool> {
        published
            .into_iter()
            .filter_map(|message| match message {
                messages::Message::AtBottom(at_bottom) => Some(at_bottom),
                _ => None,
            })
            .collect()
    };
    assert_eq!(bottom(ui.event(&mut frame, inside, &redraw())), [true]);
    assert_eq!(
        bottom(ui.event(&mut frame, inside, &redraw())),
        Vec::<bool>::new()
    );

    // Scrolled up: not with the wheel event, on the next frame, once.
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: 180.0 },
    });
    assert_eq!(
        bottom(ui.event(&mut frame, inside, &wheel)),
        Vec::<bool>::new()
    );
    assert_eq!(bottom(ui.event(&mut frame, inside, &redraw())), [false]);
    assert_eq!(
        bottom(ui.event(&mut frame, inside, &redraw())),
        Vec::<bool>::new()
    );
    let wheel_down = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -600.0 },
    });
    ui.event(&mut frame, inside, &wheel_down);
    assert_eq!(bottom(ui.event(&mut frame, inside, &redraw())), [true]);

    drop(frame);

    // The store hears it for the open channel.
    let actions = messages::update(&mut state, messages::Message::AtBottom(false), &app);
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::ViewportAtBottom {
                channel_id: GENERAL,
                at_bottom: false,
            }]
        ),
        "{actions:?}"
    );
}

#[test]
fn typing_avatars_max_5() {
    let mut app = unread_general(3);
    let options = ComposerOptions::default();
    assert_eq!(
        composer::model(&app, GENERAL, &options).typing_avatars,
        status_rail::TypingAvatars::default()
    );

    // Seven people type: five avatars, "+2".
    let frame: Value = serde_json::from_str(TYPING_START).expect("fixture frame");
    for n in 0..7_u64 {
        let mut data = frame["d"].clone();
        let id = (ADA + 100 + n).to_string();
        data["user_id"] = Value::String(id.clone());
        data["member"]["user"]["id"] = Value::String(id);
        let event = fluxer_proto::GatewayEvent::from_dispatch("TYPING_START", data)
            .expect("typed dispatch");
        app.apply(CoreEvent::Gateway(event));
    }
    let model = composer::model(&app, GENERAL, &options);
    assert_eq!(
        model.typing_avatars.shown.len(),
        status_rail::TYPING_MAX_AVATARS
    );
    assert_eq!(status_rail::TYPING_MAX_AVATARS, 5);
    assert_eq!(model.typing_avatars.more, 2);
    assert_eq!(status_rail::TYPING_AVATAR_SIZE, 12.0);
    assert_eq!(
        model.typing.as_deref(),
        Some(status_rail::SEVERAL_PEOPLE_ARE_TYPING)
    );

    // One typing: one avatar, nothing more; the message view asks for its image.
    let mut one = unread_general(3);
    one.apply(CoreEvent::Gateway(common::dispatch(TYPING_START)));
    let avatars = composer::model(&one, GENERAL, &options).typing_avatars;
    assert_eq!((avatars.shown.len(), avatars.more), (1, 0));
    let (wanted, _) = messages::content_images(&one);
    assert!(wanted.contains(&avatars.shown[0]));

    // The rail draws them before the line.
    let mut state = messages::State::default();
    state.sync(&one);
    let mut ui = Harness::new();
    let frame = ui.frame(messages::view(&one, &state));
    ui.draw(&frame, Point::new(0.0, 0.0), "typing_avatars");
}

#[test]
fn double_click_edits_own_message_or_replies() {
    use flaxative_core::chat::settings::ChatSettingChange;

    let own = NEWEST + 1;
    let mut history: Vec<Message> = (NEWEST - 1..=NEWEST)
        .map(|id| message(id, ADA, "2026-11-09T10:00:00Z", "from ada"))
        .collect();
    history.push(message(
        own,
        common::CHARLIE,
        "2026-11-09T10:01:00Z",
        "mine",
    ));
    let mut app = app_with_history(history);
    let mut state = messages::State::default();
    state.sync(&app);

    // Off by default: nothing.
    let actions = messages::update(
        &mut state,
        messages::Message::DoubleClicked(Snowflake(own)),
        &app,
    );
    assert!(actions.is_empty(), "{actions:?}");

    app.apply(CoreEvent::User(UserAction::SetChatSetting(
        ChatSettingChange::MessageDoubleClickActions(true),
    )));
    let actions = messages::update(
        &mut state,
        messages::Message::DoubleClicked(Snowflake(own)),
        &app,
    );
    assert!(
        matches!(actions.as_slice(), [UserAction::StartEdit { channel_id, message_id }]
            if *channel_id == GENERAL && *message_id == Snowflake(own)),
        "{actions:?}"
    );
    let actions = messages::update(
        &mut state,
        messages::Message::DoubleClicked(Snowflake(NEWEST)),
        &app,
    );
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::StartReply { channel_id, message_id, mention: true }]
                if *channel_id == GENERAL && *message_id == Snowflake(NEWEST)
        ),
        "{actions:?}"
    );
    // Already replying to it: nothing more.
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    let actions = messages::update(
        &mut state,
        messages::Message::DoubleClicked(Snowflake(NEWEST)),
        &app,
    );
    assert!(actions.is_empty(), "{actions:?}");
}

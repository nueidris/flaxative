//! The expression picker leaves the message list where it is (#1515: "opening the emoji
//! picker to react scrolls the message list to the bottom"). Scrolled up to an older
//! message, opening the picker to react to it (the reaction row's add button, #1514, or the
//! composer's emoji / GIF / sticker buttons) keeps the list's scroll offset and the messages
//! in view: while it is open, after the pick, after the reaction's echo from the gateway, and
//! after closing it without a pick. The widgets run through iced's widget protocol with the
//! software renderer and keep their widget tree from frame to frame, as iced does: no window,
//! no GPU.

use flaxative_core::{ApiRequest, App, CoreEvent, Effect};
use flaxative_ui::Local;
use flaxative_ui::screens::main::composer::{self, InputButton};
use flaxative_ui::screens::main::expressions::{self, emoji_grid};
use flaxative_ui::screens::main::{self, Message, messages};
use flaxative_ui::widgets::message_content::reactions;
use flaxative_ui::widgets::message_list;
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::advanced::widget::operation::{Outcome, Scrollable};
use iced::advanced::widget::{Operation, Tree};
use iced::{Event, Point, Rectangle, Size, Vector, mouse};
use serde_json::json;

mod common;
use common::{ADA, BOB, CHARLIE, GENERAL, NEW, app_with_history, message};

mod headless;
use headless::Harness;

const MESSAGES: u64 = 60;

/// A point over the message list.
const LIST: Point = Point::new(560.0, 300.0);

/// #general with sixty messages, "message 0" the oldest.
fn app() -> App {
    let history = (0..MESSAGES)
        .map(|index| {
            let author = if index % 2 == 0 { ADA } else { BOB };
            message(
                NEW + index,
                author,
                &format!("2026-11-11T14:{index:02}:00.000Z"),
                &format!("message {index}"),
            )
        })
        .collect();
    app_with_history(history)
}

/// Where the message list is.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    /// Its scroll offset, down from its top.
    scroll: f32,
    /// Its largest scroll offset: at its end.
    max: f32,
    /// The messages it reported in view, oldest first.
    visible: Vec<Snowflake>,
}

/// Finds the message list's scroll offset and largest offset.
#[derive(Default)]
struct ListScroll(Option<(f32, f32)>);

impl Operation<(f32, f32)> for ListScroll {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<(f32, f32)>)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&iced::widget::Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&iced::widget::Id::new(message_list::ID)) {
            self.0 = Some((translation.y, content.height - bounds.height));
        }
    }

    fn finish(&self) -> Outcome<(f32, f32)> {
        match self.0 {
            Some(found) => Outcome::Some(found),
            None => Outcome::None,
        }
    }
}

/// The screen's widgets, kept from frame to frame.
struct Screen {
    harness: Harness,
    tree: Option<Tree>,
    /// The rows the list last reported in view (it reports them once per change).
    visible: Vec<Snowflake>,
}

impl Screen {
    fn new() -> Self {
        Self {
            harness: Harness::sized(Size::new(1200.0, 700.0)),
            tree: None,
            visible: Vec::new(),
        }
    }

    /// Lays out a frame of the screen and delivers `event` (a redraw when `None`) at
    /// [`LIST`]; returns where the list is.
    fn frame(&mut self, app: &App, local: &Local, event: Option<Event>) -> Place {
        let model = main::model(app);
        let view = main::view(&model, &main::RailModel::solo(app), local, app);
        let mut frame = match self.tree.take() {
            Some(tree) => self.harness.frame_after(view, tree),
            None => self.harness.frame(view),
        };
        let event = event.unwrap_or(Event::Window(iced::window::Event::RedrawRequested(
            std::time::Instant::now(),
        )));
        for published in self.harness.event(&mut frame, LIST, &event) {
            if let Message::Messages(messages::Message::VisibleRows(ids)) = published {
                self.visible = ids;
            }
        }
        let (scroll, max) = self
            .harness
            .run(&mut frame, ListScroll::default())
            .expect("the message list is on screen");
        self.tree = Some(frame.into_tree());
        Place {
            scroll,
            max,
            visible: self.visible.clone(),
        }
    }

    /// Where the list is once it settled (a few frames: a frame reports what the one
    /// before changed).
    fn settled(&mut self, app: &App, local: &Local) -> Place {
        for _ in 0..3 {
            let _ = self.frame(app, local, None);
        }
        self.frame(app, local, None)
    }
}

/// Runs `message` through `main::update` and the store.
fn send(app: &mut App, local: &mut Local, message: Message) {
    for action in main::update(local, message, app) {
        let _ = app.apply(CoreEvent::User(action));
    }
}

/// The screen scrolled well up from the newest messages: where the list is.
fn scrolled_up(screen: &mut Screen, app: &App, local: &Local) -> Place {
    let bottom = screen.settled(app, local);
    assert!(
        bottom.max > 1000.0 && (bottom.max - bottom.scroll).abs() < 1.0,
        "the list starts at its end, with history to scroll: {bottom:?}"
    );
    for _ in 0..3 {
        let wheel = Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y: 240.0 },
        });
        let _ = screen.frame(app, local, Some(wheel));
    }
    let up = screen.settled(app, local);
    assert!(
        up.max - up.scroll > 500.0,
        "scrolled up, far from the end: {up:?}"
    );
    assert!(
        !up.visible.is_empty() && !up.visible.contains(&Snowflake(NEW + MESSAGES - 1)),
        "older messages in view, not the newest: {up:?}"
    );
    up
}

/// `place` is `before`: the same offset (within a pixel) and the same rows in view.
fn assert_in_place(place: &Place, before: &Place, when: &str) {
    assert!(
        (place.scroll - before.scroll).abs() < 1.0 && place.visible == before.visible,
        "{when}: the list stays where it was: {place:?}, was {before:?}"
    );
}

/// The message in the middle of the view, and a rectangle to anchor a picker to.
fn middle(before: &Place) -> (Snowflake, Rectangle) {
    let id = before.visible[before.visible.len() / 2];
    (
        id,
        Rectangle::new(Point::new(700.0, 300.0), Size::new(24.0, 24.0)),
    )
}

#[test]
fn reacting_from_the_add_button_keeps_the_list_in_place() {
    let mut app = app();
    let mut local = Local::default();
    let mut screen = Screen::new();
    let before = scrolled_up(&mut screen, &app, &local);
    let (id, anchor) = middle(&before);

    // The add-reaction button of its reaction row opens the picker on it.
    send(
        &mut app,
        &mut local,
        Message::Messages(messages::Message::Reactions {
            message: id,
            event: reactions::Message::AddReaction(anchor),
        }),
    );
    assert!(local.expressions.open.is_some(), "the picker is open");
    assert_in_place(&screen.settled(&app, &local), &before, "the picker open");

    // An emoji picked: the reaction shows under the message, below the first row in view,
    // which stays where it was.
    let model = expressions::emoji_model(&app, &local.expressions);
    let section = model
        .sections
        .iter()
        .position(|section| !section.items.is_empty())
        .expect("a section of emoji");
    let pick = Message::Expressions(expressions::Message::Emoji(emoji_grid::Message::Pick(
        section, 0,
    )));
    let mut added = None;
    for action in main::update(&mut local, pick, &app) {
        for effect in app.apply(CoreEvent::User(action)) {
            if let Effect::Api {
                req: ApiRequest::AddReaction { emoji, .. },
                ..
            } = effect
            {
                added = Some(emoji);
            }
        }
    }
    let emoji = added.expect("the picked emoji is added");
    assert!(
        local.expressions.open.is_none(),
        "the pick closes the picker"
    );
    let picked = screen.settled(&app, &local);
    assert!(
        (picked.scroll - before.scroll).abs() < 1.0 && picked.visible.contains(&id),
        "after the pick, the list stays where it was, with the reacted message in view: \
         {picked:?}, was {before:?}"
    );

    // The server's echo of the reaction.
    let echo = GatewayEvent::from_dispatch(
        "MESSAGE_REACTION_ADD",
        json!({
            "channel_id": GENERAL.to_string(),
            "message_id": id.to_string(),
            "user_id": CHARLIE.to_string(),
            "emoji": emoji,
        }),
    )
    .expect("a reaction add");
    let _ = app.apply(CoreEvent::Gateway(echo));
    assert_in_place(&screen.settled(&app, &local), &picked, "after the echo");
}

#[test]
fn closing_the_reaction_picker_keeps_the_list_in_place() {
    let mut app = app();
    let mut local = Local::default();
    let mut screen = Screen::new();
    let before = scrolled_up(&mut screen, &app, &local);
    let (id, anchor) = middle(&before);
    send(
        &mut app,
        &mut local,
        Message::Messages(messages::Message::Reactions {
            message: id,
            event: reactions::Message::AddReaction(anchor),
        }),
    );
    assert_in_place(&screen.settled(&app, &local), &before, "open");
    send(
        &mut app,
        &mut local,
        Message::Expressions(expressions::Message::Close),
    );
    assert!(local.expressions.open.is_none(), "the picker is closed");
    assert_in_place(&screen.settled(&app, &local), &before, "closed");
}

#[test]
fn the_composer_pickers_keep_the_list_in_place() {
    for button in [
        InputButton::Emojis,
        InputButton::Gifs,
        InputButton::Stickers,
    ] {
        let mut app = app();
        let mut local = Local::default();
        // The composer is #general's, as the app syncs it on selecting the channel.
        local.account.messages.sync(&app);
        let mut screen = Screen::new();
        let before = scrolled_up(&mut screen, &app, &local);
        let anchor = Rectangle::new(Point::new(1100.0, 650.0), Size::new(24.0, 24.0));
        send(
            &mut app,
            &mut local,
            Message::Messages(messages::Message::Composer(
                composer::Message::OpenExpressions { button, anchor },
            )),
        );
        assert!(
            local.expressions.open.is_some(),
            "{button:?}: the picker is open"
        );
        let open = screen.settled(&app, &local);
        assert_in_place(&open, &before, &format!("{button:?} open"));
        send(
            &mut app,
            &mut local,
            Message::Expressions(expressions::Message::Close),
        );
        assert_in_place(
            &screen.settled(&app, &local),
            &before,
            &format!("{button:?} closed"),
        );
    }
}

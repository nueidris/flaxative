//! The channel header's search bar keeps its focus while its suggestions popout opens
//! under it (#485: "it only allows me to type one letter"): the popout must not rebuild the
//! state of the screen it floats over. The widgets run through iced's widget protocol with
//! the software renderer: no window, no GPU.

use flaxative_core::{App, CoreEvent};
use flaxative_ui::Local;
use flaxative_ui::screens::main::{self, Message, search};
use flaxative_ui::theme::DARK;
use iced::keyboard::{self, key};
use iced::{Event, Point, mouse};

mod common;
use common::app_with_history;

mod headless;
use headless::{Harness, SIZE};

/// A key press that types `character`.
fn type_char(character: char) -> Event {
    let text = character.to_string();
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Character(text.as_str().into()),
        modified_key: keyboard::Key::Character(text.as_str().into()),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: Some(text.as_str().into()),
        repeat: false,
    })
}

/// The messages the main screen published, handed to it as the shell does.
fn update_all(local: &mut Local, app: &mut App, published: Vec<Message>) {
    for message in published {
        for action in main::update(local, message, app) {
            app.apply(CoreEvent::User(action));
        }
    }
}

#[test]
fn search_bar_keeps_focus_while_suggestions_open() {
    check_focus(iced::Size::new(1280.0,720.0), 16.0, search::bar::WIDTH);
}

#[test]
fn collapsed_search_bar_keeps_focus_while_suggestions_open() {
    check_focus(SIZE, 12.0, search::bar::WIDTH_COLLAPSED);
}

fn check_focus(size: iced::Size, gap: f32, width: f32) {
    let mut app = app_with_history(Vec::new());
    let mut local = Local::default();
    let mut harness = Harness::sized(size);

    // The bar, right of the member list toggle: the header's edge, the inbox button and a
    // gap from the window's right edge (no update button in the fixture).
    let bar = Point::new(
        size.width - (16.0 + 32.0 + gap) - width / 2.0,
        DARK.layout.header_height / 2.0,
    );
    let model = main::model(&app);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let clicked = harness.click(&mut frame, bar, mouse::Button::Left);
    let mut tree = frame.into_tree();
    update_all(&mut local, &mut app, clicked);

    for (typed, expected) in "from".chars().zip(["f", "fr", "fro", "from"]) {
        let model = main::model(&app);
        let mut frame = harness.frame_after(
            main::view(&model, &main::RailModel::solo(&app), &local, &app),
            tree,
        );
        let published = harness.event(&mut frame, bar, &type_char(typed));
        assert!(
            published.iter().any(|message| matches!(
                message,
                Message::Search(search::Message::Edit(text)) if text == expected
            )),
            "typing {typed:?} edits the query to {expected:?}: {published:?}"
        );
        tree = frame.into_tree();
        update_all(&mut local, &mut app, published);
    }
    assert_eq!(app.chat.search.text, "from");
    assert!(local.account.search.suggesting);

    // The popout is open under the bar and offers the "from:" filter.
    let model = main::model(&app);
    let mut frame = harness.frame_after(
        main::view(&model, &main::RailModel::solo(&app), &local, &app),
        tree,
    );
    let texts = harness.texts(&mut frame);
    assert!(
        texts.iter().any(|text| text == "from:"),
        "the suggestions offer from: {texts:?}"
    );
}

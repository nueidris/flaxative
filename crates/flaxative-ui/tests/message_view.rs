//! The message view's real widgets, without a window (Foundation plan, Task 20). The list
//! builds its rows during layout, so the pure rules tested in `message_list.rs` are only half
//! of it. These tests run the message view through iced's widget protocol (layout, events,
//! draw) with the software renderer: no window, no GPU.

use flaxative_core::{ApiResult, CoreEvent};
use flaxative_ui::screens::main::composer;
use flaxative_ui::screens::main::messages;
use flaxative_ui::widgets::composer as text_area;
use fluxer_proto::{GatewayEvent, Message, Snowflake};
use iced::widget::text_editor;

mod common;
use common::{ADA, BOB, GENERAL, NEW, TYPING_START, app_with_history, dispatch, message, user};

mod headless {
    use flaxative_core::App;
    use flaxative_ui::screens::main::messages::{self, Message};
    use flaxative_ui::theme::Theme;
    use flaxative_ui::theme::fonts::{self, FONT_SANS};
    use iced::advanced::renderer::{self, Headless};
    use iced::advanced::widget::Tree;
    use iced::advanced::{Layout, Renderer as _, Shell, clipboard, layout};
    use iced::{Color, Event, Pixels, Point, Rectangle, Size, mouse};

    pub const SIZE: Size = Size::new(900.0, 600.0);

    /// One frame of the message view: the element, laid out.
    pub struct Frame<'a> {
        element: flaxative_ui::Element<'a, Message>,
        node: layout::Node,
    }

    pub struct Harness {
        renderer: iced::Renderer,
        tree: Option<Tree>,
        pub cursor: mouse::Cursor,
    }

    impl Harness {
        /// With motion reduced: a wheel notch moves the list at once (`message_list_glide.rs`
        /// has the tests of its glide).
        pub fn new() -> Self {
            flaxative_ui::screens::main::media::set_system_reduced_motion(Some(true));
            {
                let mut font_system = iced::advanced::graphics::text::font_system()
                    .write()
                    .expect("font system");
                for font in fonts::load() {
                    font_system.load_font(font);
                }
            }
            let renderer = iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
                FONT_SANS,
                Pixels(16.0),
                Some("tiny-skia"),
            ))
            .expect("the software renderer");
            Self {
                renderer,
                tree: None,
                cursor: mouse::Cursor::Available(Point::new(300.0, 300.0)),
            }
        }

        fn layout(&mut self, element: &mut flaxative_ui::Element<'_, Message>) -> layout::Node {
            let tree = self.tree.as_mut().expect("a tree");
            element.as_widget_mut().layout(
                tree,
                &self.renderer,
                &layout::Limits::new(Size::ZERO, SIZE),
            )
        }

        /// What iced does when the view is rebuilt: diff the tree, lay out.
        pub fn frame<'a>(&mut self, app: &'a App, state: &'a messages::State) -> Frame<'a> {
            let mut element = messages::view(app, state);
            match &mut self.tree {
                Some(tree) => tree.diff(&element),
                None => self.tree = Some(Tree::new(&element)),
            }
            let node = self.layout(&mut element);
            Frame { element, node }
        }

        /// A frame of some other view in the message view's place: the tree iced keeps
        /// when the window shows something else there (the compact call over the chat, the
        /// DM call header) and then the chat alone again.
        pub fn other_view(&mut self, element: flaxative_ui::Element<'_, Message>) {
            match &mut self.tree {
                Some(tree) => tree.diff(&element),
                None => self.tree = Some(Tree::new(&element)),
            }
        }

        /// Delivers `event`, lays out again if the widgets asked for it, and returns what
        /// they published.
        pub fn event(&mut self, frame: &mut Frame<'_>, event: Event) -> Vec<Message> {
            let mut published = Vec::new();
            let mut shell = Shell::new(&mut published);
            frame.element.as_widget_mut().update(
                self.tree.as_mut().expect("a tree"),
                &event,
                Layout::new(&frame.node),
                self.cursor,
                &self.renderer,
                &mut clipboard::Null,
                &mut shell,
                &Rectangle::with_size(SIZE),
            );
            if shell.is_layout_invalid() {
                frame.node = self.layout(&mut frame.element);
            }
            // Rows report the pointer entering and leaving them (their author's avatar plays
            // meanwhile); these tests are about scrolling and clicking.
            published.retain(|message| !matches!(message, Message::Hovered { .. }));
            published
        }

        pub fn wheel(&mut self, frame: &mut Frame<'_>, lines: f32) -> Vec<Message> {
            self.event(
                frame,
                Event::Mouse(mouse::Event::WheelScrolled {
                    delta: mouse::ScrollDelta::Lines { x: 0.0, y: lines },
                }),
            )
        }

        pub fn click(&mut self, frame: &mut Frame<'_>, at: Point) -> Vec<Message> {
            self.cursor = mouse::Cursor::Available(at);
            let mut published = self.event(
                frame,
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            );
            published.extend(self.event(
                frame,
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            ));
            published
        }

        pub fn interaction(&self, frame: &Frame<'_>, at: Point) -> mouse::Interaction {
            frame.element.as_widget().mouse_interaction(
                self.tree.as_ref().expect("a tree"),
                Layout::new(&frame.node),
                mouse::Cursor::Available(at),
                &Rectangle::with_size(SIZE),
                &self.renderer,
            )
        }

        /// Draws the frame; with `FLUXER_UI_DUMP_DIR` set, also writes it there as a PNG.
        pub fn draw(&mut self, frame: &Frame<'_>, name: &str) {
            let viewport = Rectangle::with_size(SIZE);
            self.renderer.reset(viewport);
            frame.element.as_widget().draw(
                self.tree.as_ref().expect("a tree"),
                &mut self.renderer,
                &Theme::DARK,
                &renderer::Style {
                    text_color: Theme::DARK.colors().text_chat,
                },
                Layout::new(&frame.node),
                self.cursor,
                &viewport,
            );
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the frame size is a small positive integer"
            )]
            let (width, height) = (SIZE.width as u32, SIZE.height as u32);
            let pixels = self
                .renderer
                .screenshot(Size::new(width, height), 1.0, Color::BLACK);
            assert_eq!(pixels.len(), (width * height * 4) as usize);
            if let Some(dir) = std::env::var_os("FLUXER_UI_DUMP_DIR") {
                let path = std::path::Path::new(&dir).join(format!("{name}.png"));
                image::RgbaImage::from_raw(width, height, pixels)
                    .expect("a frame of pixels")
                    .save(path)
                    .expect("write the frame");
            }
        }
    }

    impl Frame<'_> {
        /// The list's node: the surface holds the chat column, whose first pane it is.
        fn list(&self) -> &layout::Node {
            &self.node.children()[0].children()[0]
        }

        pub fn list_height(&self) -> f32 {
            self.list().bounds().height
        }

        /// Top and height of every row the list built, top to bottom (the first child of
        /// the list is the "Jump to present" pill).
        pub fn rows(&self) -> Vec<(f32, f32)> {
            self.list().children()[1..]
                .iter()
                .map(|row| (row.bounds().y, row.bounds().height))
                .collect()
        }

        /// The middle of the "Jump to present" pill, in window coordinates.
        pub fn pill(&self) -> Point {
            let list = self.list().bounds();
            let pill = self.list().children()[0].bounds();
            Point::new(list.x + pill.center_x(), list.y + pill.center_y())
        }

        pub fn bottom_of_last_row(&self) -> f32 {
            self.rows().last().map_or(0.0, |(top, height)| top + height)
        }
    }
}

/// `count` messages from `first` on, three minutes apart from 22:00 on 9 November 2026 (so
/// they cross midnight), by ada and bob in turns of three, some of them long or formatted.
fn history(first: u64, count: u64) -> Vec<Message> {
    (first..first + count)
        .map(|n| {
            let minutes = 22 * 60 + (n - NEW) * 3;
            let timestamp = format!(
                "2026-11-{:02}T{:02}:{:02}:00Z",
                9 + minutes / 1440,
                (minutes % 1440) / 60,
                minutes % 60
            );
            let author = if (n / 3) % 2 == 0 { ADA } else { BOB };
            let content = match n % 7 {
                0 => format!(
                    "message {n}: {}",
                    "a long line that has to wrap ".repeat(12)
                ),
                1 => format!("**bold** and `code` in message {n}"),
                2 => format!("```rust\nfn message_{n}() {{}}\n```"),
                3 => format!("first line of {n}\nsecond line\nthird line"),
                _ => format!("message {n}"),
            };
            message(n, author, &timestamp, &content)
        })
        .collect()
}

#[test]
fn list_builds_only_the_rows_that_show_and_starts_at_the_end() {
    let app = app_with_history(history(NEW + 500, 50));
    let mut state = messages::State::default();
    state.sync(&app);
    let mut ui = headless::Harness::new();
    let frame = ui.frame(&app, &state);
    ui.draw(&frame, "bottom");

    let rows = frame.rows();
    assert!(
        !rows.is_empty() && rows.len() < 30,
        "50 messages and their separators, but only what shows is built: {}",
        rows.len()
    );
    // Rows follow each other without gaps, and the last one ends where the list ends.
    for pair in rows.windows(2) {
        assert!((pair[0].0 + pair[0].1 - pair[1].0).abs() < 0.01, "{rows:?}");
    }
    assert!(
        (frame.bottom_of_last_row() - frame.list_height()).abs() < 0.5,
        "{rows:?} in {}",
        frame.list_height()
    );
    assert!(rows[0].0 <= 0.0, "the viewport is full: {rows:?}");
    // The composer is under the list, one line high.
    assert!(frame.list_height() > headless::SIZE.height - 100.0);
}

#[test]
fn list_scrolls_asks_for_history_once_and_keeps_its_place_when_it_arrives() {
    let mut app = app_with_history(history(NEW + 500, 50));
    let mut state = messages::State::default();
    state.sync(&app);
    let mut ui = headless::Harness::new();
    let mut frame = ui.frame(&app, &state);
    // A full page is more than `REACH_TOP_DISTANCE` high: nothing is asked for yet.
    assert_eq!(ui.wheel(&mut frame, 0.0), []);

    // One notch up moves every row down by 60 px.
    let before = frame.rows();
    assert_eq!(ui.wheel(&mut frame, 1.0), []);
    let after = frame.rows();
    assert!(
        (frame.bottom_of_last_row() - (frame.list_height() + 60.0)).abs() < 0.5
            || after.len() != before.len(),
        "{before:?} -> {after:?}"
    );

    // All the way up: the list asks for the older page, once.
    let published = ui.wheel(&mut frame, 1000.0);
    assert_eq!(published, [messages::Message::ReachedTop]);
    assert!(
        frame.rows()[0].0.abs() < 0.5,
        "the oldest row is at the top: {:?}",
        frame.rows()
    );
    assert_eq!(ui.wheel(&mut frame, 1.0), []);
    // Half a notch down again, still close to the top: no second request.
    assert_eq!(ui.wheel(&mut frame, -0.5), []);
    let top = frame.rows();
    assert!((top[0].0 + 30.0).abs() < 0.5, "{top:?}");
    ui.draw(&frame, "top");
    drop(frame);

    // The page arrives. What was on screen stays where it was, now with other rows above.
    for action in messages::update(&mut state, messages::Message::ReachedTop, &app) {
        user(&mut app, action);
    }
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: Some(Snowflake(NEW + 500)),
        items: history(NEW + 450, 50).into_iter().rev().collect(),
    }));
    state.sync(&app);
    let mut frame = ui.frame(&app, &state);
    let moved = frame.rows();
    // The anchor is the first message that showed, under its day's separator. Its top is
    // where it was; it lost its header (it now continues a group of the older page), so
    // it is shorter.
    let anchor = top[1];
    assert!(
        moved
            .iter()
            .any(|row| (row.0 - anchor.0).abs() < 0.5 && row.1 < anchor.1),
        "{anchor:?} is still in place: {top:?} -> {moved:?}"
    );
    assert!(moved[0].0 < -1.0, "older rows are above: {moved:?}");
    ui.draw(&frame, "prepended");

    // The new page is above: the top is far again. Scrolling up to it asks for the next.
    assert_eq!(ui.wheel(&mut frame, 0.0), []);
    assert_eq!(
        ui.wheel(&mut frame, 1000.0),
        [messages::Message::ReachedTop]
    );
}

/// #97 (Foundation spec §9, criterion 4): scrolling back through 6,000 messages, a page at a
/// time as the store loads them, the list builds a screenful of rows in every frame however
/// much is loaded, what was on screen stays where it was when each older page arrives (also
/// once the store starts dropping the newest messages, past `MAX_LOADED_MESSAGES`), and the
/// top of the history is reached. Frame times (the wheel's layout and a draw, software
/// renderer) are printed; `cargo test --release -p flaxative-ui --test message_view --
/// --nocapture scrolling_back` gives the release build's numbers.
#[test]
fn scrolling_back_through_6000_messages_keeps_its_place_and_builds_a_screenful() {
    use flaxative_core::messages::{MAX_LOADED_MESSAGES, PAGE_SIZE};
    use std::time::{Duration, Instant};

    const TOTAL: u64 = 6000;
    let page = u64::from(PAGE_SIZE);
    let mut oldest = NEW + TOTAL - page;
    let mut app = app_with_history(history(oldest, page));
    let mut state = messages::State::default();
    state.sync(&app);
    let mut ui = headless::Harness::new();
    let mut most_rows = 0;
    let mut frame_times = Vec::new();
    while oldest > NEW {
        let mut frame = ui.frame(&app, &state);
        let started = Instant::now();
        let published = ui.wheel(&mut frame, 1000.0);
        ui.draw(&frame, "scrolling_back");
        frame_times.push(started.elapsed());
        assert_eq!(
            published,
            [messages::Message::ReachedTop],
            "the page before {oldest}"
        );
        assert_eq!(ui.wheel(&mut frame, -0.5), []);
        let top = frame.rows();
        drop(frame);

        for action in messages::update(&mut state, messages::Message::ReachedTop, &app) {
            user(&mut app, action);
        }
        app.apply(CoreEvent::Api(ApiResult::Messages {
            channel_id: GENERAL,
            before: Some(Snowflake(oldest)),
            items: history(oldest - page, page).into_iter().rev().collect(),
        }));
        oldest -= page;
        state.sync(&app);
        let started = Instant::now();
        let frame = ui.frame(&app, &state);
        frame_times.push(started.elapsed());
        let moved = frame.rows();
        most_rows = most_rows.max(moved.len());
        assert!(
            moved.len() < 30,
            "only what shows is built, at {oldest}: {} rows",
            moved.len()
        );
        // The anchor is the first message that showed: the first row, or the second under
        // a day separator. Its top did not move (its height may: it can lose its header).
        assert!(
            moved
                .iter()
                .any(|row| (row.0 - top[0].0).abs() < 0.5 || (row.0 - top[1].0).abs() < 0.5),
            "what showed stays in place at {oldest}: {top:?} -> {moved:?}"
        );
        assert!(moved[0].0 < -1.0, "older rows are above: {moved:?}");
    }
    let loaded = &app.messages.by_channel[&GENERAL].items;
    assert!(loaded.len() <= MAX_LOADED_MESSAGES, "{}", loaded.len());
    assert_eq!(loaded.keys().next(), Some(&Snowflake(NEW)));

    frame_times.sort_unstable();
    let median = frame_times[frame_times.len() / 2];
    let slowest = frame_times.last().copied().unwrap_or(Duration::ZERO);
    eprintln!(
        "#97: {} frames while scrolling back through {TOTAL} messages: median {median:?}, \
         slowest {slowest:?}; at most {most_rows} rows built",
        frame_times.len()
    );
}

#[test]
fn new_message_while_scrolled_up_shows_the_pill_and_a_click_jumps_to_present() {
    let mut app = app_with_history(history(NEW + 500, 50));
    let mut state = messages::State::default();
    state.sync(&app);
    let mut ui = headless::Harness::new();
    let mut frame = ui.frame(&app, &state);
    ui.wheel(&mut frame, 5.0);
    let scrolled_up = frame.rows();
    let pill = frame.pill();
    assert_ne!(
        ui.interaction(&frame, pill),
        iced::mouse::Interaction::Pointer,
        "no pill before anything arrived"
    );
    drop(frame);

    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message(NEW + 600, BOB, "2026-11-10T03:00:00Z", "are you there?"),
    ))));
    state.sync(&app);
    let mut frame = ui.frame(&app, &state);
    assert_eq!(
        frame.rows()[..scrolled_up.len().min(4)],
        scrolled_up[..scrolled_up.len().min(4)],
        "what is being read does not move"
    );
    assert_eq!(
        ui.interaction(&frame, pill),
        iced::mouse::Interaction::Pointer
    );
    ui.draw(&frame, "pill");

    assert_eq!(ui.click(&mut frame, pill), []);
    assert!(
        (frame.bottom_of_last_row() - frame.list_height()).abs() < 0.5,
        "at the end again: {:?}",
        frame.rows()
    );
    assert_ne!(
        ui.interaction(&frame, pill),
        iced::mouse::Interaction::Pointer,
        "the pill is gone"
    );
    drop(frame);

    // At the end, a new message keeps the list at the end and shows no pill.
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message(NEW + 601, BOB, "2026-11-10T03:01:00Z", "hello?"),
    ))));
    state.sync(&app);
    let frame = ui.frame(&app, &state);
    assert!((frame.bottom_of_last_row() - frame.list_height()).abs() < 0.5);
    assert_ne!(
        ui.interaction(&frame, pill),
        iced::mouse::Interaction::Pointer
    );
}

#[test]
fn composer_grows_with_its_text_up_to_half_of_the_view() {
    let app = app_with_history(history(NEW + 500, 50));
    let mut state = messages::State::default();
    state.sync(&app);
    let mut ui = headless::Harness::new();
    let one_line = ui.frame(&app, &state).list_height();

    let type_lines = |state: &mut messages::State, lines: usize| {
        messages::update(
            state,
            messages::Message::Composer(composer::Message::TextArea(text_area::Message::Edit(
                text_editor::Action::Edit(text_editor::Edit::Paste(std::sync::Arc::new(
                    "line\n".repeat(lines),
                ))),
            ))),
            &app,
        );
    };
    type_lines(&mut state, 3);
    let four_lines = ui.frame(&app, &state).list_height();
    assert!(
        (one_line - four_lines - 3.0 * 22.0).abs() < 1.0,
        "three more lines of 22 px: {one_line} -> {four_lines}"
    );

    type_lines(&mut state, 100);
    let frame = ui.frame(&app, &state);
    assert!(
        (frame.list_height() - headless::SIZE.height * messages::COMPOSER_MAX_SHARE).abs() < 1.0,
        "{}",
        frame.list_height()
    );
    ui.draw(&frame, "composer-full");
}

#[test]
fn sending_while_scrolled_up_goes_to_the_end_and_draws_pending_then_failed() {
    let mut app = app_with_history(history(NEW + 500, 50));
    let mut state = messages::State::default();
    state.sync(&app);
    let mut ui = headless::Harness::new();
    let mut frame = ui.frame(&app, &state);
    ui.wheel(&mut frame, 5.0);
    assert!(frame.bottom_of_last_row() > frame.list_height() + 100.0);
    drop(frame);

    // Someone is typing, and the user sends a message of their own.
    app.apply(CoreEvent::Gateway(dispatch(TYPING_START)));
    let mut effects = Vec::new();
    for message in [
        composer::Message::TextArea(text_area::Message::Edit(text_editor::Action::Edit(
            text_editor::Edit::Paste(std::sync::Arc::new(
                "||secret|| and https://example.com".to_owned(),
            )),
        ))),
        composer::Message::TextArea(text_area::Message::Key(text_area::Key::Send)),
    ] {
        for action in messages::update(&mut state, messages::Message::Composer(message), &app) {
            effects.extend(app.apply(CoreEvent::User(action)));
        }
    }
    state.sync(&app);
    let frame = ui.frame(&app, &state);
    assert!(
        (frame.bottom_of_last_row() - frame.list_height()).abs() < 0.5,
        "the user's own message shows: {:?}",
        frame.rows()
    );
    ui.draw(&frame, "pending");
    let pending_height = frame.rows().last().expect("a row").1;
    drop(frame);

    let send = effects
        .iter()
        .find_map(|effect| match effect {
            flaxative_core::Effect::Api {
                id,
                req: flaxative_core::ApiRequest::SendRichMessage { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the send request");
    app.apply(CoreEvent::EffectFailed {
        id: send,
        error: flaxative_core::CoreError::Network("offline".to_owned()),
    });
    state.sync(&app);
    let frame = ui.frame(&app, &state);
    let failed_height = frame.rows().last().expect("a row").1;
    assert!(
        (failed_height - pending_height - 18.0).abs() < 0.5,
        "the failed footer is one line of 18 px: {pending_height} -> {failed_height}"
    );
    assert!((frame.bottom_of_last_row() - frame.list_height()).abs() < 0.5);
    ui.draw(&frame, "failed");
}

/// The message view's tree can be one a different view left in its place: the main view
/// swaps `column![call, chat]` and the chat alone as the call's chat button is toggled or
/// a call starts and ends. Both are stateless containers, so iced hands the chat column the
/// other view's tree to diff; the column must rebuild what does not match (a stateless tree
/// where the message list wants its state) instead of handing it on, or the list panics
/// with "Downcast on stateless state" in layout.
#[test]
fn chat_column_rebuilds_trees_another_view_left_in_its_place() {
    use iced::widget::{column, container, space};

    let app = app_with_history(history(NEW + 500, 20));
    let mut state = messages::State::default();
    state.sync(&app);
    let mut ui = headless::Harness::new();
    let first = ui.frame(&app, &state);
    assert!(!first.rows().is_empty());
    drop(first);

    // The call view in its place: a stateless container of stateless widgets.
    ui.other_view(container(column![space(), space(), space()]).into());
    let frame = ui.frame(&app, &state);
    assert!(!frame.rows().is_empty(), "the list lays out its rows again");
    ui.draw(&frame, "after_other_view");
}

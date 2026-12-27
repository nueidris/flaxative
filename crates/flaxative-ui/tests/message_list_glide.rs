//! Smooth wheel scrolling of the message list (#19): a notch of the wheel moves the list over
//! the frames after it, not at once. The frames are given their times, as iced's
//! `RedrawRequested` does, so nothing here waits or measures; the widgets run through iced's
//! widget protocol with the software renderer.

use std::ops::Range;
use std::time::{Duration, Instant};

use flaxative_core::selectors::MessageListItem;
use flaxative_core::{MessageRecord, MessageState};
use flaxative_ui::screens::main::{media, messages};
use flaxative_ui::theme::fonts::{self, FONT_SANS};
use flaxative_ui::widgets::message_list::{self, Glide, MessageList, reveal_offset};
use fluxer_proto::Snowflake;
use iced::advanced::renderer::Headless;
use iced::advanced::widget::operation::Scrollable;
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Layout, Shell, clipboard, layout};
use iced::window::RedrawRequest;
use iced::{Event, Pixels, Point, Rectangle, Size, Vector, mouse};

mod common;
mod headless;
use common::{ADA, GENERAL, NEW, app_with_history, message};

const ROW: f32 = 40.0;
const SIZE: Size = Size::new(400.0, 600.0);
/// The largest offset of [`hundred`] rows in [`SIZE`].
const END: f32 = 100.0 * ROW - SIZE.height;
const FRAME: Duration = Duration::from_micros(16_667);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Out {
    ReachedTop,
    AtBottom(bool),
}

type Element<'a> = flaxative_ui::Element<'a, Out>;

#[derive(Clone, Copy, Default)]
struct Setup {
    instant: bool,
    to_end: u64,
    reveal: Option<(Snowflake, u64)>,
}

fn records(ids: Range<u64>) -> Vec<MessageRecord> {
    ids.map(|id| MessageRecord {
        message: message(NEW + id, ADA, "2026-11-10T10:00:00Z", "a line of chat"),
        state: MessageState::Sent,
    })
    .collect()
}

fn hundred() -> Vec<MessageRecord> {
    records(1000..1100)
}

fn list(records: &[MessageRecord], setup: Setup) -> Element<'_> {
    let items = records
        .iter()
        .map(|record| MessageListItem::Message {
            record,
            grouped_with_previous: false,
            highlighted: false,
        })
        .collect();
    MessageList::new(
        items,
        |_, _| ROW,
        |_| iced::widget::space().height(ROW).width(iced::Fill).into(),
    )
    .key(Some(GENERAL))
    .reveal(setup.reveal)
    .to_end(setup.to_end)
    .smooth_wheel(!setup.instant)
    .on_reach_top(Out::ReachedTop)
    .on_at_bottom(Out::AtBottom)
    .into()
}

/// Finds the message list's scroll offset.
#[derive(Default)]
struct Offset(Option<f32>, f32);

impl Operation for Offset {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&iced::widget::Id>,
        _bounds: Rectangle,
        content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&iced::widget::Id::new(message_list::ID)) {
            self.0 = Some(translation.y);
            self.1 = content_bounds.height;
        }
    }
}

/// What an event did.
struct Outcome {
    published: Vec<Out>,
    relayout: bool,
    /// Another frame was asked for.
    redraw: bool,
}

/// What the frames did until none was asked for.
struct Settled {
    /// The offset after each frame.
    offsets: Vec<f32>,
    published: Vec<Out>,
}

/// The list alone, laid out again when it asks for it, as iced's runtime does.
struct Screen<'a> {
    renderer: iced::Renderer,
    element: Element<'a>,
    tree: Tree,
    node: layout::Node,
}

fn lay_out(element: &mut Element<'_>, tree: &mut Tree, renderer: &iced::Renderer) -> layout::Node {
    element
        .as_widget_mut()
        .layout(tree, renderer, &layout::Limits::new(Size::ZERO, SIZE))
}

impl<'a> Screen<'a> {
    fn new(records: &'a [MessageRecord], setup: Setup) -> Self {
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
        let mut element = list(records, setup);
        let mut tree = Tree::new(&element);
        let node = lay_out(&mut element, &mut tree, &renderer);
        Self {
            renderer,
            element,
            tree,
            node,
        }
    }

    /// The view built again, with the widget tree kept.
    fn show<'b>(self, records: &'b [MessageRecord], setup: Setup) -> Screen<'b> {
        let Self {
            renderer, mut tree, ..
        } = self;
        let mut element = list(records, setup);
        tree.diff(&element);
        let node = lay_out(&mut element, &mut tree, &renderer);
        Screen {
            renderer,
            element,
            tree,
            node,
        }
    }

    fn send(&mut self, event: &Event) -> Outcome {
        let mut published = Vec::new();
        let mut shell = Shell::new(&mut published);
        self.element.as_widget_mut().update(
            &mut self.tree,
            event,
            Layout::new(&self.node),
            mouse::Cursor::Available(Point::new(100.0, 100.0)),
            &self.renderer,
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::with_size(SIZE),
        );
        let relayout = shell.is_layout_invalid();
        let redraw = !matches!(shell.redraw_request(), RedrawRequest::Wait);
        if relayout {
            self.node = lay_out(&mut self.element, &mut self.tree, &self.renderer);
        }
        Outcome {
            published,
            relayout,
            redraw,
        }
    }

    fn wheel(&mut self, lines: f32) -> Outcome {
        self.send(&wheel(lines))
    }

    fn frame(&mut self, now: Instant) -> Outcome {
        self.send(&Event::Window(iced::window::Event::RedrawRequested(now)))
    }

    fn offset(&mut self) -> f32 {
        let mut offset = Offset::default();
        self.element.as_widget_mut().operate(
            &mut self.tree,
            Layout::new(&self.node),
            &self.renderer,
            &mut offset,
        );
        offset.0.expect("the message list")
    }

    /// Moves the list to `offset` at once, as a touchpad that reports pixels does.
    fn jump(&mut self, offset: f32) {
        let y = self.offset() - offset;
        self.send(&Event::Mouse(mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Pixels { x: 0.0, y },
        }));
    }

    /// Draws frames, from the one after `now` on, for as long as the list asks for them.
    fn settle(&mut self, now: &mut Instant) -> Settled {
        let mut settled = Settled {
            offsets: Vec::new(),
            published: Vec::new(),
        };
        for _ in 0..200 {
            *now += FRAME;
            let outcome = self.frame(*now);
            settled.offsets.push(self.offset());
            settled.published.extend(outcome.published);
            if !outcome.redraw {
                return settled;
            }
        }
        panic!("the list never came to rest: {:?}", settled.offsets);
    }
}

fn wheel(lines: f32) -> Event {
    Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: lines },
    })
}

#[track_caller]
fn assert_at(offset: f32, expected: f32) {
    assert!((offset - expected).abs() < 0.05, "{offset}, not {expected}");
}

#[test]
fn a_notch_moves_the_list_over_several_frames() {
    let records = hundred();
    let mut screen = Screen::new(&records, Setup::default());
    let mut now = Instant::now();
    assert_at(screen.offset(), END);

    let outcome = screen.wheel(1.0);
    assert!(outcome.redraw && !outcome.relayout);
    assert_at(screen.offset(), END);

    // The frame that moves the list last asks for one more, which finds it at rest.
    let mut offsets = screen.settle(&mut now).offsets;
    let rest = offsets.pop().expect("a frame");
    assert!(offsets.len() >= 5, "{offsets:?}");
    let mut before = END;
    for &offset in &offsets {
        let step = before - offset;
        assert!(step > 0.0 && step < 30.0, "{step} in {offsets:?}");
        before = offset;
    }
    assert_at(before, END - 60.0);
    assert_at(rest, before);
}

#[test]
fn without_smooth_wheel_a_notch_moves_the_list_at_once() {
    let records = hundred();
    let mut screen = Screen::new(
        &records,
        Setup {
            instant: true,
            ..Setup::default()
        },
    );
    assert!(screen.wheel(1.0).relayout);
    assert_at(screen.offset(), END - 60.0);
    assert!(!screen.frame(Instant::now()).redraw);
    assert_at(screen.offset(), END - 60.0);
}

#[test]
fn a_glide_covers_the_same_distance_at_any_frame_rate() {
    let start = Instant::now();
    let after_100_ms = |frames: u32| {
        let mut glide = Glide::default();
        glide.push(60.0);
        (0..=frames)
            .map(|frame| glide.step(start + Duration::from_millis(100) * frame / frames))
            .sum::<f32>()
    };
    let (slow, fast) = (after_100_ms(5), after_100_ms(40));
    assert!((slow - fast).abs() < 0.01, "{slow} {fast}");
    assert!(slow > 50.0 && slow < 60.0, "{slow}");
}

/// iced sends a frame's `RedrawRequested` again, with the same time, after a layout change or a
/// message, and keeps only the redraw request of the last one.
#[test]
fn the_same_frame_again_does_not_move_the_list_but_keeps_it_going() {
    let records = hundred();
    let mut screen = Screen::new(&records, Setup::default());
    let now = Instant::now();
    screen.wheel(1.0);
    assert!(screen.frame(now).relayout);
    let offset = screen.offset();
    let again = screen.frame(now);
    assert!(again.redraw && !again.relayout);
    assert_at(screen.offset(), offset);
}

#[test]
fn notches_add_up_and_opposite_ones_cancel_out() {
    let records = hundred();
    let mut screen = Screen::new(&records, Setup::default());
    let mut now = Instant::now();
    screen.jump(2000.0);
    for _ in 0..3 {
        screen.wheel(1.0);
        now += FRAME;
        screen.frame(now);
    }
    screen.settle(&mut now);
    assert_at(screen.offset(), 1820.0);

    screen.wheel(1.0);
    now += FRAME;
    screen.frame(now);
    screen.wheel(-1.0);
    screen.settle(&mut now);
    assert_at(screen.offset(), 1820.0);
}

#[test]
fn a_glide_stops_at_either_end() {
    let records = hundred();
    let mut screen = Screen::new(&records, Setup::default());
    let mut now = Instant::now();
    screen.wheel(100.0);
    let settled = screen.settle(&mut now);
    assert_at(screen.offset(), 0.0);
    let asked = settled
        .published
        .iter()
        .filter(|out| **out == Out::ReachedTop)
        .count();
    assert_eq!(asked, 1, "{:?}", settled.published);

    screen.wheel(-100.0);
    let settled = screen.settle(&mut now);
    assert_at(screen.offset(), END);
    assert_eq!(settled.published.last(), Some(&Out::AtBottom(true)));
    // Nothing is left over of the distance past the end.
    screen.wheel(1.0);
    screen.settle(&mut now);
    assert_at(screen.offset(), END - 60.0);
}

/// Its first step is shorter than the distance within which a list counts as at its end.
#[test]
fn a_small_turn_of_the_wheel_leaves_the_end() {
    let records = hundred();
    let mut screen = Screen::new(&records, Setup::default());
    let mut now = Instant::now();
    screen.frame(now);
    screen.wheel(0.04);
    now += FRAME;
    let first = screen.frame(now);
    assert_eq!(first.published, [Out::AtBottom(false)]);
    screen.frame(now);
    screen.settle(&mut now);
    assert_at(screen.offset(), END - 2.4);
}

#[test]
fn older_messages_arriving_do_not_disturb_a_glide() {
    let records_before = hundred();
    let records_after = records(950..1100);
    let mut screen = Screen::new(&records_before, Setup::default());
    let mut now = Instant::now();
    screen.jump(1000.0);
    screen.wheel(1.0);
    now += FRAME;
    screen.frame(now);
    let before = screen.offset();
    assert!(before < 1000.0 && before > 940.0, "{before}");

    let mut screen = screen.show(&records_after, Setup::default());
    let added = 50.0 * ROW;
    assert_at(screen.offset(), before + added);
    screen.settle(&mut now);
    assert_at(screen.offset(), 940.0 + added);
}

/// Whatever else puts the list somewhere ends the glide: it stays where it was put.
#[test]
fn a_glide_ends_when_the_list_is_put_somewhere() {
    let sent = hundred();
    let mut sending = records(1000..1101);
    sending.last_mut().expect("a message").state = MessageState::Pending;
    let target = sent[50].message.id;
    let cases = [
        (
            "to the end",
            &sent,
            Setup {
                to_end: 1,
                ..Setup::default()
            },
            END,
        ),
        (
            "a jump",
            &sent,
            Setup {
                reveal: Some((target, 1)),
                ..Setup::default()
            },
            50.0 * ROW - reveal_offset(ROW, SIZE.height),
        ),
        ("a message sent", &sending, Setup::default(), END + ROW),
    ];
    for (name, after, setup, expected) in cases {
        let mut screen = Screen::new(&sent, Setup::default());
        let mut now = Instant::now();
        screen.jump(1000.0);
        screen.wheel(3.0);
        now += FRAME;
        screen.frame(now);
        let mut screen = screen.show(after, setup);
        let settled = screen.settle(&mut now);
        assert_eq!(settled.offsets.len(), 1, "{name}: {:?}", settled.offsets);
        assert_at(screen.offset(), expected);
    }

    // As does a move of the user's that is not a notch.
    let mut screen = Screen::new(&sent, Setup::default());
    let mut now = Instant::now();
    screen.jump(1000.0);
    screen.wheel(3.0);
    now += FRAME;
    screen.frame(now);
    screen.jump(2000.0);
    screen.settle(&mut now);
    assert_at(screen.offset(), 2000.0);
}

#[test]
fn the_message_view_glides_only_when_the_device_policy_allows_it() {
    let history = (NEW..NEW + 60)
        .map(|id| message(id, ADA, "2026-11-10T10:00:00Z", "a line of chat"))
        .collect();
    let mut app = common::app_with_history_in_zone(0, history);
    let mut state = messages::State::default();
    state.sync(&app);
    let at = Point::new(300.0, 300.0);
    let mut harness = headless::Harness::new();
    let mut moved = |app: &flaxative_core::App, reduced: bool| {
        media::set_system_reduced_motion(Some(reduced));
        let mut frame = harness.frame(messages::view(app, &state));
        let mut offset = |frame: &mut headless::Frame<'_, messages::Message>,
                          event: Option<Event>| {
            if let Some(event) = event {
                harness.event(frame, at, &event);
            }
            let mut offset = Offset::default();
            harness.operate_with(frame, &mut offset);
            (offset.0.expect("the message list"), offset.1)
        };
        let start = offset(&mut frame, None).0;
        let notch = offset(&mut frame, Some(wheel(1.0))).0;
        let redraw = Event::Window(iced::window::Event::RedrawRequested(Instant::now()));
        let drawn = offset(&mut frame, Some(redraw));
        let pixel = offset(
            &mut frame,
            Some(Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Pixels { x: 0.0, y: 3.25 },
            })),
        );
        assert_at((pixel.1 - pixel.0) - (drawn.1 - drawn.0), 3.25);
        (start - notch, start - drawn.0)
    };
    let (notch, drawn) = moved(&app, false);
    assert_at(notch, 0.0);
    assert!(drawn > 0.0 && drawn < 30.0, "{drawn}");
    let (notch, drawn) = moved(&app, true);
    assert_at(notch, 60.0);
    assert_at(drawn, 60.0);
    use flaxative_core::UserAction;
    use flaxative_core::settings::{LocalChange, SettingsAction};
    common::user(
        &mut app,
        UserAction::Settings(SettingsAction::Local(LocalChange::SmoothScrolling(false))),
    );
    let (notch, drawn) = moved(&app, false);
    assert_at(notch, 60.0);
    assert_at(drawn, 60.0);
    common::user(
        &mut app,
        UserAction::Settings(SettingsAction::Local(LocalChange::SmoothScrolling(true))),
    );
    let (notch, drawn) = moved(&app, false);
    assert_at(notch, 0.0);
    assert!(drawn > 0.0 && drawn < 30.0, "{drawn}");
    media::set_system_reduced_motion(None);
}

#[test]
fn a_delayed_redraw_still_places_the_last_row_between_the_endpoints() {
    let records = hundred();
    let mut screen = Screen::new(&records, Setup::default());
    let last_top = |screen: &Screen<'_>| {
        Layout::new(&screen.node).children().last().expect("row").bounds().y
    };
    let start = last_top(&screen);
    let now = Instant::now();
    screen.wheel(1.0);
    assert!(screen.frame(now).redraw);
    let first = last_top(&screen) - start;
    assert_at(first, 10.60);
    let mut late = now + Duration::from_millis(250);
    assert!(screen.frame(late).redraw);
    assert_at(last_top(&screen) - start, 28.06);
    screen.settle(&mut late);
    assert_at(last_top(&screen) - start, 60.0);
}

#[test]
fn message_view_keeps_the_pixel_notch_across_rebuilds() {
    let history = (NEW..NEW + 60)
        .map(|id| message(id, ADA, "2026-11-10T10:00:00Z", "a line of chat"))
        .collect();
    let app = app_with_history(history);
    let mut state = messages::State::default();
    state.sync(&app);
    let mut harness = headless::Harness::new();
    let at = Point::new(300.0, 300.0);
    let pixels = |y| Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: 0.0, y },
    });
    media::set_system_reduced_motion(Some(false));
    let mut frame = harness.frame(messages::view(&app, &state));
    let mut offset = Offset::default();
    harness.operate_with(&mut frame, &mut offset);
    // Measuring rows above the anchor changes content height and translation equally.
    let start = offset.1 - offset.0.expect("message list");
    harness.event(&mut frame, at, &pixels(120.0));
    let now = Instant::now();
    let mut before = 0.0;
    for tick in 0..11 {
        let event = Event::Window(iced::window::Event::RedrawRequested(now + FRAME * tick));
        harness.event(&mut frame, at, &event);
        frame = harness.frame_after(messages::view(&app, &state), frame.into_tree());
        let mut current = Offset::default();
        harness.operate_with(&mut frame, &mut current);
        let distance = current.1 - current.0.expect("message list") - start;
        assert!(distance > before && distance - before < 24.0, "{tick}: {distance}");
        before = distance;
    }
    assert_at(before, 120.0);
    harness.event(&mut frame, at, &pixels(3.25));
    harness.operate_with(&mut frame, &mut offset);
    assert_at(offset.1 - offset.0.expect("message list") - start, 123.25);
    media::set_system_reduced_motion(None);
}

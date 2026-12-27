//! Exact native ordinary scrollable and production settings entry point; synthetic data only.
use flaxative_core::{SettingsTab, UserAction};
use flaxative_ui::{Element, Local};
use iced::advanced::widget::Operation;
use iced::advanced::widget::operation::Scrollable;
use iced::widget::{self, scrollable, space};
use iced::{Event, Point, Rectangle, Size, Vector, mouse, window};
use std::time::{Duration, Instant};
mod common;
mod headless;
use headless::{Frame, Harness};

const DT: Duration = Duration::from_micros(16_667);
const AT: Point = Point::new(30.0, 30.0);

struct Read {
    id: &'static str,
    found: Option<(Rectangle, Rectangle, Vector)>,
    jump: Option<f32>,
}
impl Operation for Read {
    fn traverse(&mut self, f: &mut dyn FnMut(&mut dyn Operation)) {
        f(self);
    }
    fn scrollable(
        &mut self,
        id: Option<&widget::Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        if id == Some(&widget::Id::new(self.id)) {
            self.found = Some((bounds, content, translation));
            if let Some(y) = self.jump {
                state.scroll_to(scrollable::AbsoluteOffset {
                    x: None,
                    y: Some(y),
                });
            }
        }
    }
}
fn read<M>(
    h: &mut Harness,
    f: &mut Frame<'_, M>,
    id: &'static str,
) -> (Rectangle, Rectangle, Vector) {
    let mut op = Read {
        id,
        found: None,
        jump: None,
    };
    h.operate_with(f, &mut op);
    op.found.expect("real scrollable")
}
fn near(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < 0.05, "{actual} vs {expected}");
}
fn lines(x: f32, y: f32) -> Event {
    Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x, y },
    })
}
fn pixels(x: f32, y: f32) -> Event {
    Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x, y },
    })
}
fn redraw(now: Instant) -> Event {
    Event::Window(window::Event::RedrawRequested(now))
}
fn pane() -> Element<'static, scrollable::Viewport> {
    scrollable(space().width(300).height(1200))
        .id("ordinary")
        .height(180)
        .width(300)
        .on_scroll(|v| v)
        .into()
}
fn settle<M>(h: &mut Harness, f: &mut Frame<'_, M>, at: Point, start: Instant) {
    for tick in 1..50 {
        let (_, redraw_next, _) = h.event_status(f, at, &redraw(start + DT * tick));
        if !redraw_next {
            return;
        }
    }
    panic!("idle redraw loop");
}

#[test]
fn ordinary_wheel_has_the_chat_curve_and_stops_redrawing() {
    scrollable::wheel::set_smooth_wheel(true);
    let mut h = Harness::new();
    let mut f = h.frame(pane());
    let start = Instant::now();
    h.event(&mut f, AT, &redraw(start));
    let (_, requested, captured) = h.event_status(&mut f, AT, &lines(0.0, -1.0));
    assert!(requested && captured);
    near(read(&mut h, &mut f, "ordinary").2.y, 0.0);
    let (published, requested, _) = h.event_status(&mut f, AT, &redraw(start + DT));
    let first = read(&mut h, &mut f, "ordinary").2.y;
    assert!(first > 0.0 && first < 60.0 && requested);
    let logical = published.last().unwrap().absolute_offset().y;
    let mut chat_curve = scrollable::wheel::Glide::default();
    chat_curve.push(60.0);
    near(logical, chat_curve.step(start + DT));
    near(first, logical.round());
    let (duplicate, requested, _) = h.event_status(&mut f, AT, &redraw(start + DT));
    assert!(requested && duplicate.is_empty());
    near(read(&mut h, &mut f, "ordinary").2.y, first);
    settle(&mut h, &mut f, AT, start + DT);
    near(read(&mut h, &mut f, "ordinary").2.y, 60.0);
    let (_, idle, _) = h.event_status(&mut f, AT, &redraw(start + DT * 60));
    assert!(!idle);
}

#[test]
fn precise_pixels_cancel_glide_and_reduced_motion_is_immediate() {
    scrollable::wheel::set_smooth_wheel(true);
    let mut h = Harness::new();
    let mut f = h.frame(pane());
    let start = Instant::now();
    h.event(&mut f, AT, &lines(0.0, -1.0));
    h.event(&mut f, AT, &lines(0.0, 1.0));
    h.event(&mut f, AT, &redraw(start));
    near(read(&mut h, &mut f, "ordinary").2.y, 0.0);
    h.event(&mut f, AT, &lines(0.0, -3.0));
    let exact = h.event(&mut f, AT, &pixels(0.0, -7.25));
    near(exact.last().unwrap().absolute_offset().y, 7.25);
    near(read(&mut h, &mut f, "ordinary").2.y, 7.0);
    settle(&mut h, &mut f, AT, start);
    near(read(&mut h, &mut f, "ordinary").2.y, 7.0);
    h.event(&mut f, AT, &lines(0.0, -1.0));
    let mut op = Read {
        id: "ordinary",
        found: None,
        jump: Some(320.0),
    };
    h.operate_with(&mut f, &mut op);
    settle(&mut h, &mut f, AT, start + DT * 60);
    near(read(&mut h, &mut f, "ordinary").2.y, 320.0);
    scrollable::wheel::set_smooth_wheel(false);
    let mut f = h.frame(pane());
    h.event(&mut f, AT, &lines(0.0, -1.0));
    near(read(&mut h, &mut f, "ordinary").2.y, 60.0);
    scrollable::wheel::set_smooth_wheel(true);
}

#[test]
fn nested_wheel_reaches_inner_edge_then_propagates_and_horizontal_glides() {
    scrollable::wheel::set_smooth_wheel(true);
    let mut h = Harness::new();
    let inner = scrollable(space().width(240).height(400))
        .id("inner")
        .height(100)
        .width(240);
    let outer: Element<'_, ()> = scrollable(widget::column![inner, space().height(800)])
        .id("outer")
        .width(280)
        .height(200)
        .into();
    let mut f = h.frame(outer);
    let start = Instant::now();
    h.event(&mut f, AT, &lines(0.0, -20.0));
    settle(&mut h, &mut f, AT, start);
    near(read(&mut h, &mut f, "inner").2.y, 300.0);
    near(read(&mut h, &mut f, "outer").2.y, 0.0);
    h.event(&mut f, AT, &lines(0.0, -1.0));
    settle(&mut h, &mut f, AT, start + DT * 60);
    near(read(&mut h, &mut f, "outer").2.y, 60.0);
    near(read(&mut h, &mut f, "inner").2.y, 300.0);
    let horizontal: Element<'_, ()> = scrollable(space().width(800).height(120))
        .id("horizontal")
        .direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::default(),
        ))
        .width(200)
        .height(140)
        .into();
    let mut f = h.frame(horizontal);
    h.event(&mut f, AT, &lines(-1.0, 0.0));
    h.event(&mut f, AT, &redraw(start));
    let first = read(&mut h, &mut f, "horizontal").2.x;
    assert!(first > 0.0 && first < 60.0);
    settle(&mut h, &mut f, AT, start);
    near(read(&mut h, &mut f, "horizontal").2.x, 60.0);
}

#[test]
fn real_settings_page_uses_the_shared_policy_and_moves_over_frames() {
    let mut app = common::app_with_history_in_zone(0, Vec::new());
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::PrivacySafety)),
    );
    flaxative_ui::screens::main::media::set_system_reduced_motion(Some(false));
    let local = Local::default();
    let mut h = Harness::sized(Size::new(900.0, 500.0));
    let mut f = h.frame(flaxative_ui::view(&app, &local));
    let id = flaxative_ui::screens::settings::search::PAGE_ID;
    let (bounds, content, origin) = read(&mut h, &mut f, id);
    assert!(content.height - bounds.height > 60.0);
    let at = bounds.center();
    let start = Instant::now();
    h.event(&mut f, at, &lines(0.0, -1.0));
    near(read(&mut h, &mut f, id).2.y, origin.y);
    h.event(&mut f, at, &redraw(start));
    let first = read(&mut h, &mut f, id).2.y - origin.y;
    assert!(first > 0.0 && first < 60.0, "{first}");
    settle(&mut h, &mut f, at, start);
    near(read(&mut h, &mut f, id).2.y, origin.y + 60.0);
    drop(f);

    // Actual screen entrypoint rebuilt from the local preference. Reduced motion takes
    // precedence without rewriting the stored setting. Fine pixels remain immediate.
    use flaxative_core::settings::{LocalChange, SettingsAction};
    for (enabled, reduced, smooth) in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        common::user(
            &mut app,
            UserAction::Settings(SettingsAction::Local(LocalChange::SmoothScrolling(enabled))),
        );
        flaxative_ui::screens::main::media::set_system_reduced_motion(Some(reduced));
        let mut frame = h.frame(flaxative_ui::view(&app, &local));
        let (bounds, _, origin) = read(&mut h, &mut frame, id);
        let at = bounds.center();
        h.event(&mut frame, at, &lines(0.0, -1.0));
        near(
            read(&mut h, &mut frame, id).2.y,
            origin.y + if smooth { 0.0 } else { 60.0 },
        );
        let now = Instant::now();
        h.event(&mut frame, at, &redraw(now));
        let step = read(&mut h, &mut frame, id).2.y - origin.y;
        if smooth {
            assert!(step > 0.0 && step < 60.0);
        } else {
            near(step, 60.0);
        }
        settle(&mut h, &mut frame, at, now);
        near(read(&mut h, &mut frame, id).2.y, origin.y + 60.0);
        h.event(&mut frame, at, &pixels(0.0, -3.25));
        near(read(&mut h, &mut frame, id).2.y, origin.y + 63.0);
    }
    flaxative_ui::screens::main::media::set_system_reduced_motion(None);
}

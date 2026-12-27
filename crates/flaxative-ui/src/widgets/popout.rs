//! Popouts anchored to what opened them, as the web app's `Popout` places them
//! (`fork:fluxer_app/src/features/ui/popover/PopoverPopouts.tsx`, Floating UI middleware in
//! `app/hooks/useAntiShiftFloating.ts:305-311`): `right-start` 8 px beside the target
//! (`offsetMainAxis = 8`), flipped to `left-start` when it does not fit, then shifted on both
//! axes to stay inside the window with the adaptive padding (`ui/utils/Positioning.ts:3-11`,
//! at least 6 px).
//!
//! [`trigger`] wraps what opens a popout: a left click on it reports its bounds in window
//! coordinates, also inside a scrolled list. [`view`] draws a popout over the screen at
//! those bounds, with a backdrop that closes it on a click anywhere else (left or right),
//! as `PopoverPopouts.tsx:337-367,497-523` do. [`view_at`] does the same for another
//! [`Placement`], such as the soundboard's `top-start` above the voice panel's button.

use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, overlay, renderer};
use iced::widget::{mouse_area, space, stack};
use iced::{Element as IcedElement, Event, Fill, Length, Point, Rectangle, Size, Vector, mouse};

use crate::Element;
use crate::theme::Theme;

/// `offsetMainAxis` of `PopoverPopouts.tsx:170`.
pub const OFFSET: f32 = 8.0;

/// `max(6, getAdaptivePadding(window))`.
#[must_use]
pub fn padding(window: Size) -> f32 {
    let min = window.width.min(window.height);
    let adaptive: f32 = if min < 400.0 {
        4.0
    } else if min < 768.0 {
        8.0
    } else if min < 1024.0 {
        12.0
    } else {
        16.0
    };
    adaptive.max(6.0)
}

/// Where a popout of `size` goes for a target at `anchor` in a window of `window`:
/// `right-start`, flipped to `left-start` when the right side overflows and the left does
/// not overflow as much, then shifted inside the window's padding.
#[must_use]
pub fn place(anchor: Rectangle, size: Size, window: Size) -> Point {
    let pad = padding(window);
    let right = anchor.x + anchor.width + OFFSET;
    let left = anchor.x - OFFSET - size.width;
    let right_overflow = (right + size.width - (window.width - pad)).max(0.0);
    let left_overflow = (pad - left).max(0.0);
    let x = if right_overflow > 0.0 && left_overflow < right_overflow {
        left
    } else {
        right
    };
    let clamp = |value: f32, low: f32, high: f32| value.min(high).max(low);
    Point::new(
        clamp(x, pad, window.width - pad - size.width),
        clamp(anchor.y, pad, window.height - pad - size.height),
    )
}

/// Where a popout opens around its target (the `position` of `Popout`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Placement {
    /// `right-start`: beside the target, top edges aligned ([`place`]).
    #[default]
    RightStart,
    /// `top-start`: above the target, left edges aligned ([`place_top_start`]).
    TopStart,
    /// `bottom-start`: under the target, left edges aligned ([`place_bottom_start`]).
    BottomStart,
}

/// Where a popout of `size` goes for a target at `anchor` in a window of `window`:
/// `top-start`, flipped to `bottom-start` when the top overflows and the bottom does not
/// overflow as much, then shifted inside the window's padding.
#[must_use]
pub fn place_top_start(anchor: Rectangle, size: Size, window: Size) -> Point {
    let pad = padding(window);
    let top = anchor.y - OFFSET - size.height;
    let bottom = anchor.y + anchor.height + OFFSET;
    let top_overflow = (pad - top).max(0.0);
    let bottom_overflow = (bottom + size.height - (window.height - pad)).max(0.0);
    let y = if top_overflow > 0.0 && bottom_overflow < top_overflow {
        bottom
    } else {
        top
    };
    let clamp = |value: f32, low: f32, high: f32| value.min(high).max(low);
    Point::new(
        clamp(anchor.x, pad, window.width - pad - size.width),
        clamp(y, pad, window.height - pad - size.height),
    )
}

/// Where a popout of `size` goes for a target at `anchor` in a window of `window`:
/// `bottom-start`, flipped to `top-start` when the bottom overflows and the top does not
/// overflow as much, then shifted inside the window's padding.
#[must_use]
pub fn place_bottom_start(anchor: Rectangle, size: Size, window: Size) -> Point {
    let pad = padding(window);
    let top = anchor.y - OFFSET - size.height;
    let bottom = anchor.y + anchor.height + OFFSET;
    let top_overflow = (pad - top).max(0.0);
    let bottom_overflow = (bottom + size.height - (window.height - pad)).max(0.0);
    let y = if bottom_overflow > 0.0 && top_overflow < bottom_overflow {
        top
    } else {
        bottom
    };
    let clamp = |value: f32, low: f32, high: f32| value.min(high).max(low);
    Point::new(
        clamp(anchor.x, pad, window.width - pad - size.width),
        clamp(y, pad, window.height - pad - size.height),
    )
}

/// `base` with `popout` open beside `anchor` (window coordinates). A click outside the
/// popout sends `on_close` and goes no further.
pub fn view<'a, Message: Clone + 'a>(
    base: impl Into<Element<'a, Message>>,
    popout: impl Into<Element<'a, Message>>,
    anchor: Rectangle,
    on_close: Message,
) -> Element<'a, Message> {
    view_at(base, popout, anchor, Placement::RightStart, on_close)
}

/// [`view`] with the popout at `placement` around `anchor`.
pub fn view_at<'a, Message: Clone + 'a>(
    base: impl Into<Element<'a, Message>>,
    popout: impl Into<Element<'a, Message>>,
    anchor: Rectangle,
    placement: Placement,
    on_close: Message,
) -> Element<'a, Message> {
    let backdrop = mouse_area(space().width(Fill).height(Fill))
        .on_press(on_close.clone())
        .on_right_press(on_close)
        .interaction(mouse::Interaction::Idle);
    layers(
        crate::widgets::covered::covered(base.into()),
        backdrop.into(),
        popout.into(),
        anchor,
        placement,
        None,
    )
}

pub(crate) fn profile<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    card: Element<'a, M>,
    anchor: Rectangle,
    close: M,
    switch: impl Fn(fluxer_proto::Snowflake, Rectangle) -> M + 'a,
    slide: Option<fluxer_proto::Snowflake>,
) -> Element<'a, M> {
    let backdrop = mouse_area(space().width(Fill).height(Fill)).on_right_press(close.clone());
    let base = crate::widgets::covered::under_profile(
        base,
        Box::new(move |hit| hit.map_or_else(|| close.clone(), |(id, bounds)| switch(id, bounds))),
    );
    layers(
        base,
        backdrop.into(),
        card,
        anchor,
        Placement::RightStart,
        slide,
    )
}

fn layers<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    backdrop: Element<'a, M>,
    popout: Element<'a, M>,
    anchor: Rectangle,
    placement: Placement,
    slide: Option<fluxer_proto::Snowflake>,
) -> Element<'a, M> {
    // The cursor over the popout must not reach the backdrop.
    let popout = mouse_area(popout).interaction(mouse::Interaction::Idle);
    stack![
        // Nothing of the screen under the popout floats over it (#660).
        base,
        backdrop,
        IcedElement::new(Placed {
            content: popout.into(),
            anchor,
            placement,
            slide,
        })
    ]
    .width(Fill)
    .height(Fill)
    .into()
}

/// Lays its content out at its [`Placement`] within the bounds it is given.
struct Placed<'a, Message> {
    content: Element<'a, Message>,
    anchor: Rectangle,
    placement: Placement,
    slide: Option<fluxer_proto::Snowflake>,
}

// PopoverPopouts.tsx: 10px over 140ms ease-out. Key by user so
// replacing a skeleton with its loaded card never replays the slide.
#[derive(Default)]
struct Entrance {
    user: Option<fluxer_proto::Snowflake>,
    start: Option<iced::time::Instant>,
    remaining: f32,
}

impl Entrance {
    fn advance(&mut self, now: iced::time::Instant) {
        let start = *self.start.get_or_insert(now);
        let progress = now.saturating_duration_since(start).as_secs_f32() / 0.14;
        self.remaining = if progress >= 1.0 {
            0.0
        } else {
            1.0 - flaxative_core::theme_css::Easing::EaseOut.at(progress)
        };
    }

    fn shift(&self, child: Layout<'_>, anchor: Rectangle) -> Vector {
        let direction = if child.bounds().x < anchor.x {
            -1.0
        } else {
            1.0
        };
        Vector::new(direction * 10.0 * self.remaining, 0.0)
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Placed<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Entrance>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Entrance {
            user: self.slide,
            ..Entrance::default()
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        if tree.state.downcast_ref::<Entrance>().user != self.slide {
            tree.state = self.state();
            tree.children = self.children();
        } else {
            tree.diff_children(std::slice::from_ref(&self.content));
        }
    }

    fn size(&self) -> Size<Length> {
        Size::new(Fill, Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let bounds = limits.width(Fill).height(Fill).max();
        let node = self.content.as_widget_mut().layout(
            &mut tree.children[0],
            renderer,
            &layout::Limits::new(Size::ZERO, bounds),
        );
        let position = match self.placement {
            Placement::RightStart => place(self.anchor, node.size(), bounds),
            Placement::TopStart => place_top_start(self.anchor, node.size(), bounds),
            Placement::BottomStart => place_bottom_start(self.anchor, node.size(), bounds),
        };
        layout::Node::with_children(bounds, vec![node.move_to(position)])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(child) = layout.children().next() {
            self.content
                .as_widget_mut()
                .operate(&mut tree.children[0], child, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Some(child) = layout.children().next() {
            let entrance = tree.state.downcast_mut::<Entrance>();
            if entrance.user.is_some()
                && (entrance.start.is_none() || entrance.remaining > 0.0)
                && let Event::Window(iced::window::Event::RedrawRequested(now)) = event
            {
                entrance.advance(*now);
                if entrance.remaining > 0.0 {
                    shell.request_redraw();
                }
            }
            let shift = entrance.shift(child, self.anchor);
            self.content.as_widget_mut().update(
                &mut tree.children[0],
                event,
                child,
                cursor - shift,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        layout
            .children()
            .next()
            .map_or(mouse::Interaction::None, |child| {
                self.content.as_widget().mouse_interaction(
                    &tree.children[0],
                    child,
                    cursor
                        - tree
                            .state
                            .downcast_ref::<Entrance>()
                            .shift(child, self.anchor),
                    viewport,
                    renderer,
                )
            })
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if let Some(child) = layout.children().next() {
            let shift = tree
                .state
                .downcast_ref::<Entrance>()
                .shift(child, self.anchor);
            let draw = |renderer: &mut iced::Renderer| {
                self.content.as_widget().draw(
                    &tree.children[0],
                    renderer,
                    theme,
                    style,
                    child,
                    cursor - shift,
                    viewport,
                )
            };
            if shift == Vector::ZERO {
                draw(renderer);
            } else {
                renderer.with_translation(shift, draw);
            }
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        let child = layout.children().next()?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            child,
            renderer,
            viewport,
            translation
                + tree
                    .state
                    .downcast_ref::<Entrance>()
                    .shift(child, self.anchor),
        )
    }
}

/// `content` that reports its bounds in window coordinates when it is left-clicked, with a
/// pointer cursor over it. Inside a scrollable the layout is in the content's coordinates
/// and so is the cursor iced hands down; the pointer's window position comes with every
/// move, so the difference between the two is the scroll offset to add back.
pub fn trigger<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    on_press: impl Fn(Rectangle) -> Message + 'a,
) -> Element<'a, Message> {
    profile_trigger(None, content, on_press)
}

pub(crate) fn profile_trigger<'a, Message: 'a>(
    user: Option<fluxer_proto::Snowflake>,
    content: impl Into<Element<'a, Message>>,
    on_press: impl Fn(Rectangle) -> Message + 'a,
) -> Element<'a, Message> {
    IcedElement::new(Trigger {
        user: user.map(ProfileTarget),
        content: content.into(),
        on_press: Box::new(on_press),
        on_release: false,
    })
}

/// [`trigger`] that reports on the release of a left press made over it, released over it:
/// for content that can also be dragged (a voice participant of the sidebar, #1555), where
/// the press may start a drag instead of a click.
pub fn trigger_on_click<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    on_click: impl Fn(Rectangle) -> Message + 'a,
) -> Element<'a, Message> {
    IcedElement::new(Trigger {
        content: content.into(),
        user: None,
        on_press: Box::new(on_click),
        on_release: true,
    })
}

struct ProfileTarget(fluxer_proto::Snowflake);

/// Hit-test only explicit profile anchors in the existing layout. Iced scrollables
/// translate children at draw time. MessageList positions its rows during layout.
pub(super) struct ProfileHit {
    point: Point,
    offset: Vector,
    scroll: Option<(Rectangle, Vector)>,
    pub(super) target: Option<(fluxer_proto::Snowflake, Rectangle)>,
}

impl ProfileHit {
    pub(super) fn new(point: Point) -> Self {
        Self {
            point,
            offset: Vector::ZERO,
            scroll: None,
            target: None,
        }
    }
}

impl Operation for ProfileHit {
    fn scrollable(
        &mut self,
        id: Option<&iced::advanced::widget::Id>,
        bounds: Rectangle,
        _: Rectangle,
        translation: Vector,
        _: &mut dyn iced::advanced::widget::operation::scrollable::Scrollable,
    ) {
        let positioned = id == Some(&iced::advanced::widget::Id::new(super::message_list::ID));
        self.scroll = Some((
            bounds,
            if positioned {
                Vector::ZERO
            } else {
                translation
            },
        ));
    }

    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
        let old = self.offset;
        if let Some((bounds, shift)) = self.scroll.take() {
            if !bounds.contains(self.point + old) {
                return;
            }
            self.offset += shift;
        }
        visit(self);
        self.offset = old;
    }

    fn custom(
        &mut self,
        _: Option<&iced::advanced::widget::Id>,
        bounds: Rectangle,
        state: &mut dyn std::any::Any,
    ) {
        if bounds.contains(self.point + self.offset)
            && let Some(user) = state.downcast_ref::<ProfileTarget>()
        {
            self.target = Some((user.0, bounds + (Vector::ZERO - self.offset)));
        }
    }
}

struct Trigger<'a, Message> {
    user: Option<ProfileTarget>,
    content: Element<'a, Message>,
    on_press: Box<dyn Fn(Rectangle) -> Message + 'a>,
    /// Report on the release ([`trigger_on_click`]), not the press.
    on_release: bool,
}

/// Window position minus the position iced reports, from the last pointer move; and, for
/// [`trigger_on_click`], whether a left press began over the content.
#[derive(Default)]
struct Offset(Vector, bool);

impl<Message> Widget<Message, Theme, iced::Renderer> for Trigger<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Offset>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Offset::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(user) = &mut self.user {
            operation.custom(None, layout.bounds(), user);
        }
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        let bounds = layout.bounds();
        if let Event::Mouse(mouse::Event::CursorMoved { position }) = event
            && let Some(local) = cursor.position()
        {
            let offset: &mut Offset = tree.state.downcast_mut();
            offset.0 = *position - local;
        }
        if self.on_release {
            let offset: &mut Offset = tree.state.downcast_mut();
            match event {
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                    offset.1 = !shell.is_event_captured() && cursor.is_over(bounds);
                    if offset.1 {
                        shell.capture_event();
                    }
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    let pressed = std::mem::take(&mut offset.1);
                    if pressed && !shell.is_event_captured() && cursor.is_over(bounds) {
                        shell.publish((self.on_press)(bounds + offset.0));
                        shell.capture_event();
                    }
                }
                _ => {}
            }
            return;
        }
        if shell.is_event_captured() {
            return;
        }
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event
            && cursor.is_over(bounds)
        {
            let offset: &Offset = tree.state.downcast_ref();
            shell.publish((self.on_press)(bounds + offset.0));
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let inner = self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        );
        if inner == mouse::Interaction::None && cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            inner
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_entrance_settles_after_140ms() {
        let mut entrance = Entrance::default();
        let now = iced::time::Instant::now();
        entrance.advance(now);
        assert!(entrance.remaining > 0.99);
        entrance.advance(now + std::time::Duration::from_millis(70));
        assert!((0.0..0.5).contains(&entrance.remaining));
        entrance.advance(now + std::time::Duration::from_millis(140));
        assert!(entrance.remaining.abs() < f32::EPSILON);
    }

    #[test]
    fn profile_backdrop_retargets_only_profile_triggers() {
        use crate::offscreen::Offscreen;
        use fluxer_proto::Snowflake;
        let mut renderer = Offscreen::tiny_skia();
        let view = || {
            let target = profile_trigger(Some(Snowflake(42)), space().width(70).height(40), |_| 99);
            let other = mouse_area(space().width(70).height(40)).on_press(88);
            let base = iced::widget::column![target, other]
                .width(Fill)
                .height(Fill);
            profile(
                base.into(),
                space().width(80).height(80).into(),
                Rectangle::new(Point::ORIGIN, Size::new(80.0, 40.0)),
                0,
                |id, _| id.0,
                None,
            )
        };
        let click = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let mut at = |x, y| renderer.event(view(), (400, 300), Point::new(x, y), &click);
        assert_eq!(at(20.0, 20.0), [42]);
        assert_eq!(at(20.0, 60.0), [0]);
        assert!(at(110.0, 30.0).is_empty());
    }

    #[test]
    fn top_start_opens_above_and_flips_below_when_the_top_is_short() {
        let window = Size::new(1280.0, 720.0);
        let size = Size::new(528.0, 420.0);
        // Above a sidebar button near the bottom: bottom edge 8 px over it, left edges aligned.
        let button = Rectangle::new(Point::new(84.0, 600.0), Size::new(100.0, 32.0));
        assert_eq!(
            place_top_start(button, size, window),
            Point::new(84.0, 600.0 - OFFSET - 420.0)
        );
        // Too close to the top: below it instead.
        let high = Rectangle::new(Point::new(84.0, 40.0), Size::new(100.0, 32.0));
        assert_eq!(
            place_top_start(high, size, window),
            Point::new(84.0, 40.0 + 32.0 + OFFSET)
        );
        // Shifted inside the window's padding on the right.
        let right = Rectangle::new(Point::new(1000.0, 600.0), Size::new(100.0, 32.0));
        assert_eq!(
            place_top_start(right, size, window).x,
            1280.0 - padding(window) - 528.0
        );
    }
}

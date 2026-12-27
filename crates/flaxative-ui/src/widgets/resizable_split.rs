//! Two panes side by side with a draggable boundary: the first has a width the user can
//! change by dragging its right edge, the second takes the rest; or, [`trailing`], the
//! second has the width and is dragged by its left edge (the thread side panel).
//!
//! [`trailing`]: ResizableSplit::trailing
//!
//! The widget does not own the width. While the edge is dragged it reports the width the
//! pointer asks for (clamped to the allowed range) through `on_resize`, and draws whatever
//! width it is built with next. Only the drag itself (which button is down, and where the
//! edge was grabbed) lives in the widget tree.

use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, overlay, renderer};
use iced::{Event, Length, Point, Rectangle, Size, Vector, mouse};

use crate::Element;
use crate::theme::Theme;

/// How far to either side of the boundary the pointer grabs it.
pub const GRAB_MARGIN: f32 = 4.0;

/// See the module documentation.
pub struct ResizableSplit<'a, Message> {
    /// The resizable pane, then the one that fills the rest.
    panes: [Element<'a, Message>; 2],
    width: f32,
    min: f32,
    max: f32,
    /// The second pane has the width, not the first.
    trailing: bool,
    /// Pane displayed alone when the actual layout cannot fit both pane minima.
    narrow_fallback: Option<usize>,
    /// Window width at construction, used only to translate resize deltas to this pane.
    window_width: f32,
    on_narrow_change: Option<Box<dyn Fn(bool) -> Message + 'a>>,
    /// Whether the application takes the split for narrow.
    known_narrow: Option<bool>,
    /// How much wider the resizable pane is than the width it is dragged to.
    fixed: f32,
    /// The space between the panes.
    gap: f32,
    on_resize: Box<dyn Fn(u16) -> Message + 'a>,
}

/// A split whose `first` pane is `width` logical pixels wide and can be dragged between
/// `min` and `max`; `on_resize` gets the width asked for while the edge is dragged.
pub fn resizable_split<'a, Message>(
    first: impl Into<Element<'a, Message>>,
    second: impl Into<Element<'a, Message>>,
    width: u16,
    (min, max): (u16, u16),
    on_resize: impl Fn(u16) -> Message + 'a,
) -> ResizableSplit<'a, Message> {
    ResizableSplit {
        panes: [first.into(), second.into()],
        width: f32::from(width),
        min: f32::from(min),
        max: f32::from(max.max(min)),
        trailing: false,
        narrow_fallback: None,
        window_width: 1280.0,
        on_narrow_change: None,
        known_narrow: None,
        fixed: 0.0,
        gap: 0.0,
        on_resize: Box::new(on_resize),
    }
}

/// The width a pointer at `pointer_x` asks for from a [trailing](ResizableSplit::trailing)
/// split that ends at `end_x`, when its edge was grabbed `grab_offset` pixels right of where
/// it was.
#[must_use]
pub fn requested_trailing_width(
    pointer_x: f32,
    end_x: f32,
    grab_offset: f32,
    min: u16,
    max: u16,
) -> u16 {
    requested_width(-pointer_x, -end_x, -grab_offset, min, max)
}

/// The width a pointer at `pointer_x` asks for, when the split starts at `origin_x` and the
/// edge was grabbed `grab_offset` pixels right of where it was.
#[must_use]
pub fn requested_width(pointer_x: f32, origin_x: f32, grab_offset: f32, min: u16, max: u16) -> u16 {
    clamped_width(pointer_x - origin_x - grab_offset, min, max)
}

pub(crate) fn clamped_width(width: f32, min: u16, max: u16) -> u16 {
    let width = width.round().clamp(f32::from(min), f32::from(max.max(min)));
    // Clamped to the range of two `u16`s (NaN clamps to NaN and casts to 0, then `max`).
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value was just clamped between two u16s"
    )]
    let width = width as u16;
    width.clamp(min, max.max(min))
}

#[derive(Clone, Copy, Debug, Default)]
struct State {
    /// The drag in progress: how far right of the boundary the pointer grabbed it.
    grab_offset: Option<f32>,
    /// The only pane the last layout gave a size, if it showed one alone.
    narrow_side: Option<usize>,
    reported_narrow: Option<bool>,
    known_narrow: Option<bool>,
    window_width: Option<f32>,
    container_width: Option<f32>,
}

impl<'a, Message> ResizableSplit<'a, Message> {
    /// The second pane has the width (between `min` and `max`) and the first takes the
    /// rest; the second pane's left edge is dragged.
    #[must_use]
    pub fn trailing(mut self) -> Self {
        self.trailing = true;
        self
    }

    /// When actual available width cannot fit both minimums, show only `second` when true,
    /// or `first` when false. The hidden pane is excluded from events and operations.
    #[must_use]
    pub fn narrow_fallback(mut self, second: bool) -> Self {
        self.narrow_fallback = Some(usize::from(second));
        self
    }

    /// Sets the window's last known logical width for live resize threshold tracking.
    #[must_use]
    pub fn window_width(mut self, width: u16) -> Self {
        self.window_width = f32::from(width);
        self
    }

    /// Reports whether the split crosses into the one-pane narrow fallback layout.
    #[must_use]
    pub fn on_narrow_change(mut self, on_change: impl Fn(bool) -> Message + 'a) -> Self {
        self.on_narrow_change = Some(Box::new(on_change));
        self
    }

    /// What the application holds for the split being narrow; a change of it that the layout
    /// contradicts is reported again.
    #[must_use]
    pub const fn known_narrow(mut self, narrow: bool) -> Self {
        self.known_narrow = Some(narrow);
        self
    }

    /// The resizable pane also holds a part `fixed` pixels wide, which is in neither the width
    /// nor its range.
    #[must_use]
    pub const fn beside(mut self, fixed: f32) -> Self {
        self.fixed = fixed;
        self
    }

    /// Leaves `gap` pixels between the panes.
    #[must_use]
    pub const fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }

    /// Where the first pane ends and where the second starts, from the split's left edge.
    fn edges(&self, available: f32) -> (f32, f32) {
        // A split that can show one pane alone keeps the minimum of both while it shows two.
        let widest = if self.narrow_fallback.is_some() {
            available.min((available - self.gap - self.min).max(self.min))
        } else {
            available
        };
        let width = (self.width.clamp(self.min, self.max) + self.fixed).min(widest);
        if self.trailing {
            let second = available - width;
            ((second - self.gap).max(0.0), second)
        } else {
            (width, (width + self.gap).min(available))
        }
    }

    /// The edge that is dragged, from the split's left edge.
    fn dragged_edge(&self, available: f32) -> f32 {
        let (first, second) = self.edges(available);
        if self.trailing { second } else { first }
    }

    /// The strip around the boundary that starts a drag.
    fn handle(&self, bounds: Rectangle) -> Rectangle {
        let (first, second) = self.edges(bounds.width);
        let half = GRAB_MARGIN.max((second - first) / 2.0);
        Rectangle {
            x: bounds.x + f32::midpoint(first, second) - half,
            y: bounds.y,
            width: half * 2.0,
            height: bounds.height,
        }
    }

    fn narrow_side(&self, available: f32) -> Option<usize> {
        narrow_side(
            available - self.gap - self.fixed,
            self.min,
            self.narrow_fallback,
        )
    }
}

fn narrow_side(available: f32, minimum: f32, fallback: Option<usize>) -> Option<usize> {
    (available < minimum * 2.0).then_some(fallback).flatten()
}

impl<Message> Widget<Message, Theme, iced::Renderer> for ResizableSplit<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            reported_narrow: self.known_narrow,
            known_narrow: self.known_narrow,
            ..State::default()
        })
    }

    fn children(&self) -> Vec<Tree> {
        self.panes.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<State>();
        if state.known_narrow != self.known_narrow {
            state.known_narrow = self.known_narrow;
            state.reported_narrow = self.known_narrow;
        }
        tree.diff_children(&self.panes);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.max();
        let narrow_side = self.narrow_side(size.width);
        let state = tree.state.downcast_mut::<State>();
        state.narrow_side = narrow_side;
        state.window_width.get_or_insert(self.window_width);
        state.container_width = Some(size.width);
        if let Some(side) = narrow_side {
            state.grab_offset = None;
            let [first, second] = self.panes.as_mut_slice() else {
                return layout::Node::new(size);
            };
            let [first_tree, second_tree] = tree.children.as_mut_slice() else {
                return layout::Node::new(size);
            };
            let empty = || layout::Node::new(Size::ZERO);
            let (first_node, second_node) = if side == 0 {
                (
                    first.as_widget_mut().layout(
                        first_tree,
                        renderer,
                        &layout::Limits::new(Size::ZERO, size),
                    ),
                    empty(),
                )
            } else {
                (
                    empty(),
                    second.as_widget_mut().layout(
                        second_tree,
                        renderer,
                        &layout::Limits::new(Size::ZERO, size),
                    ),
                )
            };
            return layout::Node::with_children(size, vec![first_node, second_node]);
        }
        let (first_width, second_start) = self.edges(size.width);
        let [first, second] = &mut self.panes;
        let [first_tree, second_tree] = tree.children.as_mut_slice() else {
            return layout::Node::new(size);
        };

        let first_size = Size::new(first_width, size.height);
        let first_node = first.as_widget_mut().layout(
            first_tree,
            renderer,
            &layout::Limits::new(Size::ZERO, first_size),
        );
        let second_size = Size::new((size.width - second_start).max(0.0), size.height);
        let second_node = second
            .as_widget_mut()
            .layout(
                second_tree,
                renderer,
                &layout::Limits::new(Size::ZERO, second_size),
            )
            .move_to(Point::new(second_start, 0.0));

        layout::Node::with_children(size, vec![first_node, second_node])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        if let Some(side) = tree.state.downcast_ref::<State>().narrow_side {
            if let (Some(pane), Some(child), Some(child_layout)) = (
                self.panes.get_mut(side),
                tree.children.get_mut(side),
                layout.children().nth(side),
            ) {
                pane.as_widget_mut()
                    .operate(child, child_layout, renderer, operation);
            }
            return;
        }
        operation.traverse(&mut |operation| {
            self.panes
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
                .for_each(|((pane, state), layout)| {
                    pane.as_widget_mut()
                        .operate(state, layout, renderer, operation);
                });
        });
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
        let bounds = layout.bounds();
        let handle = self.handle(bounds);
        let state = tree.state.downcast_mut::<State>();

        if let Some(on_change) = &self.on_narrow_change {
            let narrow = match event {
                Event::Window(iced::window::Event::Resized(size)) => {
                    let old_window_width = state.window_width.unwrap_or(self.window_width);
                    let old_container_width = state.container_width.unwrap_or(bounds.width);
                    // Window-resize events arrive before the next layout pass. Apply the window
                    // delta to the last measured split bounds; batched resize events accumulate.
                    let available = (old_container_width + size.width - old_window_width).max(0.0);
                    state.window_width = Some(size.width);
                    state.container_width = Some(available);
                    Some(self.narrow_side(available).is_some())
                }
                // What was laid out settles it: a theme or a dragged sidebar resizes the split
                // without the window.
                Event::Window(iced::window::Event::RedrawRequested(_)) => {
                    Some(state.narrow_side.is_some())
                }
                _ => None,
            };
            if let Some(narrow) = narrow.filter(|narrow| state.reported_narrow != Some(*narrow)) {
                state.reported_narrow = Some(narrow);
                shell.publish((on_change)(narrow));
            }
        }

        if let Some(side) = state.narrow_side {
            if let (Some(pane), Some(child), Some(child_layout)) = (
                self.panes.get_mut(side),
                tree.children.get_mut(side),
                layout.children().nth(side),
            ) {
                pane.as_widget_mut().update(
                    child, event, child_layout, cursor, renderer, clipboard, shell, viewport,
                );
            }
            return;
        }

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(position) = cursor.position_over(handle) {
                    let edge = bounds.x + self.dragged_edge(bounds.width);
                    state.grab_offset = Some(position.x - edge);
                    shell.capture_event();
                    // The press belongs to the edge, not to what is under it.
                    return;
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.grab_offset = None;
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(grab_offset) = state.grab_offset {
                    // Both bounds were built from `u16`s in `resizable_split`.
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "min and max are u16 values stored as f32"
                    )]
                    let (min, max) = (self.min as u16, self.max as u16);
                    let width = if self.trailing {
                        requested_trailing_width(
                            position.x,
                            bounds.x + bounds.width - self.fixed,
                            grab_offset,
                            min,
                            max,
                        )
                    } else {
                        requested_width(position.x, bounds.x + self.fixed, grab_offset, min, max)
                    };
                    if (f32::from(width) - self.width).abs() >= 1.0 {
                        shell.publish((self.on_resize)(width));
                    }
                    shell.capture_event();
                    // The panes do not see the pointer while the edge is dragged.
                    return;
                }
            }
            _ => {}
        }

        for ((pane, tree), layout) in self
            .panes
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            pane.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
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
        let dragging = tree.state.downcast_ref::<State>().grab_offset.is_some();
        if let Some(side) = tree.state.downcast_ref::<State>().narrow_side {
            return self
                .panes
                .get(side)
                .zip(tree.children.get(side))
                .zip(layout.children().nth(side))
                .map_or(mouse::Interaction::None, |((pane, child), child_layout)| {
                    pane.as_widget()
                        .mouse_interaction(child, child_layout, cursor, viewport, renderer)
                });
        }
        if dragging || cursor.is_over(self.handle(layout.bounds())) {
            return mouse::Interaction::ResizingHorizontally;
        }
        self.panes
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((pane, tree), layout)| {
                pane.as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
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
        if let Some(side) = tree.state.downcast_ref::<State>().narrow_side {
            if let (Some(pane), Some(child), Some(child_layout)) = (
                self.panes.get(side),
                tree.children.get(side),
                layout.children().nth(side),
            ) && let Some(visible) = child_layout.bounds().intersection(viewport)
            {
                pane.as_widget()
                    .draw(child, renderer, theme, style, child_layout, cursor, &visible);
            }
            return;
        }
        for ((pane, tree), layout) in self.panes.iter().zip(&tree.children).zip(layout.children()) {
            // A CSS theme can write over the top of a pane, where the screen has room for it.
            let column = Rectangle {
                y: viewport.y,
                height: viewport.height,
                ..layout.bounds()
            };
            if let Some(visible) = column.intersection(viewport) {
                pane.as_widget()
                    .draw(tree, renderer, theme, style, layout, cursor, &visible);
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
        if let Some(side) = tree.state.downcast_ref::<State>().narrow_side {
            return self
                .panes
                .get_mut(side)
                .zip(tree.children.get_mut(side))
                .zip(layout.children().nth(side))
                .and_then(|((pane, child), child_layout)| {
                    pane.as_widget_mut()
                        .overlay(child, child_layout, renderer, viewport, translation)
                });
        }
        overlay::from_children(
            &mut self.panes,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<ResizableSplit<'a, Message>> for Element<'a, Message> {
    fn from(split: ResizableSplit<'a, Message>) -> Self {
        Element::new(split)
    }
}

#[cfg(test)]
mod tests {
    use super::{narrow_side, requested_trailing_width, requested_width, resizable_split};
    use iced::Rectangle;
    use iced::widget::space;

    #[test]
    fn narrow_fallback_tracks_actual_available_width() {
        assert_eq!(narrow_side(719.0, 360.0, Some(1)), Some(1));
        assert_eq!(narrow_side(720.0, 360.0, Some(1)), None);
        assert_eq!(narrow_side(719.0, 360.0, Some(0)), Some(0));
        assert_eq!(narrow_side(719.0, 360.0, None), None);
    }

    #[test]
    fn a_split_that_can_fall_back_keeps_both_minimums_beside_its_gap() {
        let split = resizable_split(space(), space(), 900, (280, 2000), |_| ())
            .trailing()
            .gap(12.0)
            .narrow_fallback(true);
        assert_eq!(split.edges(800.0), (280.0, 292.0));
        assert_eq!(split.narrow_side(572.0), None);
        assert_eq!(split.edges(572.0), (280.0, 292.0));
        assert_eq!(split.narrow_side(571.0), Some(1));
    }

    #[test]
    fn a_gap_and_a_fixed_part_move_the_edges_and_not_the_width() {
        let split = || resizable_split(space(), space(), 300, (200, 480), |_| ());
        let bounds = Rectangle {
            x: 10.0,
            y: 0.0,
            width: 1000.0,
            height: 50.0,
        };
        let plain = split();
        assert_eq!(plain.edges(1000.0), (300.0, 300.0));
        assert_eq!(
            (plain.handle(bounds).x, plain.handle(bounds).width),
            (306.0, 8.0)
        );

        let spaced = split().beside(82.0).gap(12.0);
        assert_eq!(spaced.edges(1000.0), (382.0, 394.0));
        assert_eq!(spaced.dragged_edge(1000.0), 382.0);
        assert_eq!(
            (spaced.handle(bounds).x, spaced.handle(bounds).width),
            (392.0, 12.0)
        );

        let trailing = split().trailing().gap(12.0);
        assert_eq!(trailing.edges(1000.0), (688.0, 700.0));
        assert_eq!(trailing.dragged_edge(1000.0), 700.0);
    }

    #[test]
    fn requested_trailing_width_follows_the_pointer_from_the_right() {
        // The split ends at x = 1280; the edge was grabbed 2 px right of the boundary.
        assert_eq!(
            requested_trailing_width(1280.0 - 450.0 + 2.0, 1280.0, 2.0, 360, 900),
            450
        );
        assert_eq!(requested_trailing_width(1280.0, 1280.0, 0.0, 360, 900), 360);
        assert_eq!(requested_trailing_width(0.0, 1280.0, 0.0, 360, 900), 900);
    }

    #[test]
    fn requested_width_follows_the_pointer_within_the_range() {
        // The split starts at x = 72 (after the guild rail); the edge was grabbed 2 px
        // right of the boundary.
        assert_eq!(
            requested_width(72.0 + 300.0 + 2.0, 72.0, 2.0, 200, 480),
            300
        );
        assert_eq!(requested_width(72.0 + 250.4, 72.0, 0.0, 200, 480), 250);
        assert_eq!(requested_width(0.0, 72.0, 0.0, 200, 480), 200);
        assert_eq!(requested_width(5_000.0, 72.0, 0.0, 200, 480), 480);
        assert_eq!(requested_width(f32::NAN, 72.0, 0.0, 200, 480), 200);
        // A range given the wrong way round collapses to its lower bound.
        assert_eq!(requested_width(300.0, 0.0, 0.0, 200, 100), 200);
    }
}

//! Drag a row of a vertical list to another place in it: the channel list of the sidebar and
//! the roles list of community settings (Server administration spec §8, §17 Q6).
//!
//! [`list`] draws its rows one under the other in a `scrollable`. A left press on a
//! [draggable](Row::draggable) row that moves more than [`DRAG_THRESHOLD`] pixels starts a
//! drag; a press released before that is the row's own click (its content sees the press and
//! the release as usual). While a row is dragged:
//!
//! - a ghost of the row follows the pointer, grabbed where it was pressed: the row drawn again
//!   on `--background-tertiary` with the row's radius (the original shows no preview,
//!   `getEmptyImage()`; the plan asks for one);
//! - the row under the pointer says what it takes ([`Row::accepts`]): a 2 px line marks the
//!   gap before or after a row that takes [`Accepts::Gap`], a highlight a row that takes
//!   [`Accepts::Onto`], and a row that takes [`Accepts::Both`] is split into quarters (top:
//!   before, bottom: after, middle: onto). Below the last row is [`DropTarget::End`]. A row
//!   that takes nothing ([`Accepts::None`]), the dragged row itself and whatever
//!   [`List::can_drop`] refuses show nothing and refuse the drop. What a row takes can
//!   depend on the row dragged ([`List::accepts_while`]: a voice channel takes a voice
//!   participant onto it, a channel between rows);
//! - the list scrolls while the pointer is within [`EDGE_ZONE`] pixels of its top or bottom;
//! - the release publishes `on_drop(`[`Drop`]`)` when the pointer is over a target that takes
//!   it; Escape, or a release outside the list or over a refused target, ends the drag and
//!   publishes nothing.
//!
//! The widget moves nothing: the caller decides what a drop means and builds the rows in
//! their new order (or not) on the next frame.
//!
//! Dimensions and colours are the original's channel drag styles: the line is
//! `app/…/features/app/components/layout/DropIndicator.module.css` (`.dropIndicator`:
//! 0.125 rem high, fully rounded, 0.125 rem outside the row's top or bottom edge,
//! `--brand-primary-light`), the highlight is `ChannelItem.module.css`'s `.channelItemOver`
//! (`--background-modifier-hover` on the row's 0.375 rem radius), the halves and quarters of
//! a row are `features/ui/dnd/DropGeometry.ts`, and the scroll speed is
//! `features/ui/hooks/useDragAutoScroll.ts` (120 to 960 px/s, quadratic in how deep the
//! pointer is in the zone, at most 32 ms of scroll per frame), with the plan's 32 px zone.

use std::time::Duration;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, Scrollable};
use iced::advanced::widget::{Id as WidgetId, Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, overlay};
use iced::keyboard::{self, key};
use iced::time::Instant;
use iced::widget::scrollable;
use iced::{
    Alignment, Border, Event, Length, Padding, Point, Rectangle, Size, Vector, mouse, window,
};

use crate::Element;
use crate::theme::Theme;

/// How far (logical pixels) a pressed pointer moves before the press becomes a drag.
pub const DRAG_THRESHOLD: f32 = 5.0;
/// How close to the list's top or bottom edge the pointer scrolls the list.
pub const EDGE_ZONE: f32 = 32.0;
/// How far outside the list the pointer still scrolls it (`OUTSIDE_TOLERANCE_PX`).
pub const EDGE_OUTSIDE_TOLERANCE: f32 = 24.0;
/// The slowest edge scroll, in pixels per second (`MIN_SPEED_PX_PER_SECOND`).
pub const MIN_SCROLL_SPEED: f32 = 120.0;
/// The fastest edge scroll, in pixels per second (`MAX_SPEED_PX_PER_SECOND`).
pub const MAX_SCROLL_SPEED: f32 = 960.0;
/// The longest frame the edge scroll accounts for (`MAX_FRAME_DELTA_MS`).
const MAX_FRAME_DELTA: Duration = Duration::from_millis(32);
/// The first frame of an edge scroll, before there is a previous frame to measure from.
const FIRST_FRAME: Duration = Duration::from_millis(16);
/// The height of the gap line (`.dropIndicator`: 0.125 rem).
pub const INDICATOR_HEIGHT: f32 = 2.0;
/// The corner radius of the highlight and the ghost (`.channelItem`: 0.375 rem).
pub const ROW_RADIUS: f32 = 6.0;
/// How far the gap line of a row is indented per [`Row::depth`] (0.5 rem, the inset of the
/// original's `NullSpaceDropIndicator`).
pub const DEPTH_INSET: f32 = 8.0;
/// The width of the scrollable's scrollbar (iced's default): a press on it is the
/// scrollbar's, not a row's.
const SCROLLBAR_WIDTH: f32 = 10.0;

/// Where a row takes a dragged row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Accepts {
    /// Before it (the upper half) or after it (the lower half).
    Gap,
    /// Onto it, anywhere on the row.
    Onto,
    /// Before it (the top quarter), after it (the bottom quarter) or onto it (the middle).
    Both,
    /// Nowhere: the row shows nothing and refuses the drop.
    #[default]
    None,
}

/// One row of a [`list`].
pub struct Row<'a, Id, M> {
    /// What the row stands for: what a [`Drop`] names.
    pub id: Id,
    /// What the row draws. It sees the pointer as usual, except while a row is dragged.
    pub content: Element<'a, M>,
    /// Whether a press on the row can start a drag.
    pub draggable: bool,
    /// Where the row takes a dragged row.
    pub accepts: Accepts,
    /// How deep the row is nested (a channel in a category: 1): its gap line is indented
    /// [`DEPTH_INSET`] per level.
    pub depth: u8,
}

impl<'a, Id, M> Row<'a, Id, M> {
    /// A row that is not draggable, takes nothing and is not nested.
    pub fn new(id: Id, content: impl Into<Element<'a, M>>) -> Self {
        Self {
            id,
            content: content.into(),
            draggable: false,
            accepts: Accepts::None,
            depth: 0,
        }
    }

    /// The row with [`Row::draggable`] set.
    #[must_use]
    pub fn draggable(mut self, draggable: bool) -> Self {
        self.draggable = draggable;
        self
    }

    /// The row with [`Row::accepts`] set.
    #[must_use]
    pub fn accepts(mut self, accepts: Accepts) -> Self {
        self.accepts = accepts;
        self
    }

    /// The row with [`Row::depth`] set.
    #[must_use]
    pub fn depth(mut self, depth: u8) -> Self {
        self.depth = depth;
        self
    }
}

/// Where a dragged row was dropped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropTarget<Id> {
    /// In the gap above the row.
    Before(Id),
    /// In the gap below the row.
    After(Id),
    /// On the row.
    Onto(Id),
    /// Below the last row.
    End,
}

/// A row dropped somewhere: what `on_drop` gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drop<Id> {
    /// The dragged row's id.
    pub dragged: Id,
    /// Where it was dropped.
    pub target: DropTarget<Id>,
}

/// What [`List::can_drop`] keeps: `(dragged, target) -> allowed`.
type Filter<'a, Id> = Box<dyn Fn(&Id, &DropTarget<Id>) -> bool + 'a>;

/// What [`List::accepts_while`] keeps: `(dragged, row, its own) -> what the row takes`.
type AcceptsWhile<'a, Id> = Box<dyn Fn(&Id, &Id, Accepts) -> Accepts + 'a>;

/// Rows with drag and drop between them, before it becomes an [`Element`]: [`list`] with
/// its defaults, or [`List::new`] and the builder methods.
pub struct List<'a, Id, M> {
    rows: Vec<Row<'a, Id, M>>,
    on_drop: Box<dyn Fn(Drop<Id>) -> M + 'a>,
    can_drop: Option<Filter<'a, Id>>,
    accepts_while: Option<AcceptsWhile<'a, Id>>,
    spacing: f32,
    padding: Padding,
    width: Length,
    height: Length,
    on_scroll: Option<Box<dyn Fn(scrollable::Viewport) -> M + 'a>>,
    fade_idle_scrollbar: bool,
}

/// The rows in a scrollable that fills its space; a row dropped somewhere publishes
/// `on_drop`. See the module documentation.
pub fn list<'a, Id, M>(
    rows: Vec<Row<'a, Id, M>>,
    on_drop: impl Fn(Drop<Id>) -> M + 'a,
) -> Element<'a, M>
where
    Id: Clone + PartialEq + 'static,
    M: 'a,
{
    List::new(rows, on_drop).into()
}

impl<'a, Id, M> List<'a, Id, M> {
    /// [`list`] before it becomes an element: no spacing, no padding, filling its space.
    pub fn new(rows: Vec<Row<'a, Id, M>>, on_drop: impl Fn(Drop<Id>) -> M + 'a) -> Self {
        Self {
            rows,
            on_drop: Box::new(on_drop),
            can_drop: None,
            accepts_while: None,
            spacing: 0.0,
            padding: Padding::ZERO,
            width: Length::Fill,
            height: Length::Fill,
            on_scroll: None,
            fade_idle_scrollbar: false,
        }
    }

    /// What the scrollable publishes when it scrolls.
    #[must_use]
    pub fn on_scroll(mut self, on_scroll: impl Fn(scrollable::Viewport) -> M + 'a) -> Self {
        self.on_scroll = Some(Box::new(on_scroll));
        self
    }

    /// Use the shared fading list scrollbar, without changing scroll or drag behavior.
    #[must_use]
    pub fn fade_idle_scrollbar(mut self) -> Self {
        self.fade_idle_scrollbar = true;
        self
    }

    /// Refuses a target the rows would take when `filter(dragged, target)` is false (a
    /// category among channels): it shows nothing and the release there publishes nothing.
    #[must_use]
    pub fn can_drop(mut self, filter: impl Fn(&Id, &DropTarget<Id>) -> bool + 'a) -> Self {
        self.can_drop = Some(Box::new(filter));
        self
    }

    /// What a row takes while another is dragged: `accepts(dragged, row, own)`, where `own`
    /// is the row's [`Row::accepts`] (what it takes from any row, without this).
    #[must_use]
    pub fn accepts_while(mut self, accepts: impl Fn(&Id, &Id, Accepts) -> Accepts + 'a) -> Self {
        self.accepts_while = Some(Box::new(accepts));
        self
    }

    /// The space between two rows (half of it belongs to each).
    #[must_use]
    pub fn spacing(mut self, spacing: f32) -> Self {
        self.spacing = spacing;
        self
    }

    /// The space around the rows, inside the scrollable.
    #[must_use]
    pub fn padding(mut self, padding: impl Into<Padding>) -> Self {
        self.padding = padding.into();
        self
    }

    /// The width of the list.
    #[must_use]
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    /// The height of the list (the scrollable's).
    #[must_use]
    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = height.into();
        self
    }
}

impl<'a, Id, M> From<List<'a, Id, M>> for Element<'a, M>
where
    Id: Clone + PartialEq + 'static,
    M: 'a,
{
    fn from(list: List<'a, Id, M>) -> Self {
        let meta: Vec<Meta<Id>> = list
            .rows
            .iter()
            .map(|row| Meta {
                id: row.id.clone(),
                draggable: row.draggable,
                accepts: row.accepts,
                depth: row.depth,
            })
            .collect();
        let rows = Rows {
            meta: meta.clone(),
            contents: list.rows.into_iter().map(|row| row.content).collect(),
            spacing: list.spacing,
            padding: list.padding,
        };
        let mut content = scrollable(Element::new(rows))
            .width(list.width)
            .height(list.height);
        if list.fade_idle_scrollbar {
            content = content.style(crate::theme::palette::scrollable::fade_idle);
        }
        if let Some(on_scroll) = list.on_scroll {
            content = content.on_scroll(on_scroll);
        }
        let content = content.into();
        Element::new(Reorder {
            meta,
            content,
            on_drop: list.on_drop,
            can_drop: list.can_drop,
            accepts_while: list.accepts_while,
            spacing: list.spacing,
        })
    }
}

/// What the widget needs of a row besides its content.
#[derive(Clone, Debug)]
struct Meta<Id> {
    id: Id,
    draggable: bool,
    accepts: Accepts,
    depth: u8,
}

/// A left press on a draggable row that has not moved past the threshold yet.
#[derive(Clone, Debug)]
struct Press<Id> {
    id: Id,
    origin: Point,
    /// Where the row was grabbed, from its top-left corner.
    grab: Vector,
}

/// A row being dragged.
#[derive(Clone, Debug)]
struct Drag<Id> {
    id: Id,
    grab: Vector,
    /// The pointer, in window coordinates.
    pointer: Point,
    /// What a release here would drop on.
    target: Option<DropTarget<Id>>,
}

/// The drag, in the tree of the rows (they draw it); the list's widget handles the events
/// and writes it.
#[derive(Clone, Debug)]
struct State<Id> {
    press: Option<Press<Id>>,
    drag: Option<Drag<Id>>,
    /// How far the scrollable is scrolled, as of the last event.
    translation: Vector,
    /// The last frame of an edge scroll.
    last_frame: Option<Instant>,
}

impl<Id> Default for State<Id> {
    fn default() -> Self {
        Self {
            press: None,
            drag: None,
            translation: Vector::ZERO,
            last_frame: None,
        }
    }
}

/// The edge-scroll speed (pixels per second, negative upwards) of a pointer at `pointer`
/// along a list that spans `start..end` (`useDragAutoScroll.ts`'s `getScrollVelocity`, with
/// the [`EDGE_ZONE`] for its 72 px).
#[must_use]
pub fn edge_scroll_speed(pointer: f32, start: f32, end: f32) -> f32 {
    if pointer < start - EDGE_OUTSIDE_TOLERANCE || pointer > end + EDGE_OUTSIDE_TOLERANCE {
        return 0.0;
    }
    let edge = EDGE_ZONE.min((end - start) / 3.0);
    if edge <= 0.0 {
        return 0.0;
    }
    if pointer < start + edge {
        let intensity = ((start + edge - pointer) / edge).min(1.0);
        return -MIN_SCROLL_SPEED.max(MAX_SCROLL_SPEED * intensity * intensity);
    }
    if pointer > end - edge {
        let intensity = ((pointer - (end - edge)) / edge).min(1.0);
        return MIN_SCROLL_SPEED.max(MAX_SCROLL_SPEED * intensity * intensity);
    }
    0.0
}

/// The state of the rows under the list's tree (the scrollable's content).
fn rows_state<Id: 'static>(tree: &mut Tree) -> Option<&mut State<Id>> {
    let rows = tree.children.get_mut(0)?.children.get_mut(0)?;
    if rows.tag != tree::Tag::of::<State<Id>>() {
        return None;
    }
    Some(rows.state.downcast_mut::<State<Id>>())
}

/// [`rows_state`], to read.
fn rows_state_ref<Id: 'static>(tree: &Tree) -> Option<&State<Id>> {
    let rows = tree.children.first()?.children.first()?;
    if rows.tag != tree::Tag::of::<State<Id>>() {
        return None;
    }
    Some(rows.state.downcast_ref::<State<Id>>())
}

/// Reads the translation of the first scrollable it meets, without going into its content.
struct ReadTranslation(Option<Vector>);

impl Operation for ReadTranslation {
    fn traverse(&mut self, _operate: &mut dyn FnMut(&mut dyn Operation)) {}

    fn scrollable(
        &mut self,
        _id: Option<&WidgetId>,
        _bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        self.0.get_or_insert(translation);
    }
}

/// Scrolls the first scrollable it meets by `.0` pixels down, without going into its content.
struct ScrollBy(f32);

impl Operation for ScrollBy {
    fn traverse(&mut self, _operate: &mut dyn FnMut(&mut dyn Operation)) {}

    fn scrollable(
        &mut self,
        _id: Option<&WidgetId>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        _translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        let y = std::mem::take(&mut self.0);
        if y != 0.0 {
            state.scroll_by(AbsoluteOffset { x: 0.0, y }, bounds, content_bounds);
        }
    }
}

/// The list: a scrollable of [`Rows`]; it handles the pointer and keyboard for the drag.
struct Reorder<'a, Id, M> {
    meta: Vec<Meta<Id>>,
    /// The scrollable around the rows.
    content: Element<'a, M>,
    on_drop: Box<dyn Fn(Drop<Id>) -> M + 'a>,
    can_drop: Option<Filter<'a, Id>>,
    accepts_while: Option<AcceptsWhile<'a, Id>>,
    spacing: f32,
}

impl<Id, M> Reorder<'_, Id, M>
where
    Id: Clone + PartialEq + 'static,
{
    /// Each row's bounds as they are seen in the window (scrolled by `translation`).
    fn row_rects(layout: Layout<'_>, translation: Vector) -> Vec<Rectangle> {
        layout
            .child(0)
            .child(0)
            .children()
            .map(|row| {
                let bounds = row.bounds();
                Rectangle::new(bounds.position() - translation, bounds.size())
            })
            .collect()
    }

    /// Whether `point` is on the scrollbar (only there when the rows overflow).
    fn over_scrollbar(layout: Layout<'_>, point: Point) -> bool {
        let scroll = layout.child(0).bounds();
        let content = layout.child(0).child(0).bounds();
        content.height > scroll.height && point.x >= scroll.x + scroll.width - SCROLLBAR_WIDTH
    }

    /// What a release at `point` would drop `dragged` on, if anything.
    fn target_at(
        &self,
        rects: &[Rectangle],
        list: Rectangle,
        point: Point,
        dragged: &Id,
    ) -> Option<DropTarget<Id>> {
        if !list.contains(point) {
            return None;
        }
        let half = self.spacing / 2.0;
        let last = rects.len().checked_sub(1);
        let found = self
            .meta
            .iter()
            .zip(rects)
            .enumerate()
            .find(|(index, (_, rect))| {
                let below = if Some(*index) == last { 0.0 } else { half };
                point.y < rect.y + rect.height + below
            })
            .map(|(_, found)| found);
        let target = match found {
            None => DropTarget::End,
            Some((meta, rect)) => {
                let offset = (point.y - rect.y).clamp(0.0, rect.height);
                let id = meta.id.clone();
                let accepts = self
                    .accepts_while
                    .as_ref()
                    .map_or(meta.accepts, |accepts| accepts(dragged, &id, meta.accepts));
                match accepts {
                    Accepts::None => return None,
                    Accepts::Onto => DropTarget::Onto(id),
                    Accepts::Gap if offset < rect.height / 2.0 => DropTarget::Before(id),
                    Accepts::Gap => DropTarget::After(id),
                    Accepts::Both if offset < rect.height / 4.0 => DropTarget::Before(id),
                    Accepts::Both if offset > rect.height * 3.0 / 4.0 => DropTarget::After(id),
                    Accepts::Both => DropTarget::Onto(id),
                }
            }
        };
        if let DropTarget::Before(id) | DropTarget::After(id) | DropTarget::Onto(id) = &target
            && id == dragged
        {
            return None;
        }
        if let Some(filter) = &self.can_drop
            && !filter(dragged, &target)
        {
            return None;
        }
        Some(target)
    }

    /// Reads how far the scrollable is scrolled into the rows' state.
    fn refresh_translation(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
    ) {
        let mut read = ReadTranslation(None);
        if let Some(child) = tree.children.get_mut(0) {
            self.content
                .as_widget_mut()
                .operate(child, layout.child(0), renderer, &mut read);
        }
        if let (Some(translation), Some(state)) = (read.0, rows_state::<Id>(tree)) {
            state.translation = translation;
        }
    }

    /// Recomputes the drag's target for its pointer; ends the drag when its row is gone.
    fn retarget(&self, tree: &mut Tree, layout: Layout<'_>) {
        let Some(state) = rows_state::<Id>(tree) else {
            return;
        };
        let rects = Self::row_rects(layout, state.translation);
        let Some(drag) = &state.drag else {
            return;
        };
        if !self.meta.iter().any(|meta| meta.id == drag.id) {
            state.drag = None;
            return;
        }
        let target = self.target_at(&rects, layout.bounds(), drag.pointer, &drag.id);
        if let Some(drag) = &mut state.drag {
            drag.target = target;
        }
    }

    /// Tells the rows the press is over without a click (their buttons stop being pressed).
    fn release_children(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        viewport: &Rectangle,
    ) {
        let mut ignored = Vec::new();
        let mut shell = Shell::new(&mut ignored);
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            layout.child(0),
            mouse::Cursor::Unavailable,
            renderer,
            clipboard,
            &mut shell,
            viewport,
        );
    }

    /// One edge-scroll frame at `now`.
    fn edge_scroll(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        shell: &mut Shell<'_, M>,
        now: Instant,
    ) {
        let list = layout.bounds();
        let Some(state) = rows_state::<Id>(tree) else {
            return;
        };
        let Some(pointer) = state.drag.as_ref().map(|drag| drag.pointer) else {
            return;
        };
        let across = pointer.x >= list.x - EDGE_OUTSIDE_TOLERANCE
            && pointer.x <= list.x + list.width + EDGE_OUTSIDE_TOLERANCE;
        let speed = if across {
            edge_scroll_speed(pointer.y, list.y, list.y + list.height)
        } else {
            0.0
        };
        if speed == 0.0 {
            state.last_frame = None;
            return;
        }
        let elapsed = state.last_frame.map_or(FIRST_FRAME, |last| {
            now.saturating_duration_since(last).min(MAX_FRAME_DELTA)
        });
        state.last_frame = Some(now);
        let mut scroll = ScrollBy(speed * elapsed.as_secs_f32());
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout.child(0),
            renderer,
            &mut scroll,
        );
        shell.request_redraw();
    }

    /// An event while a row is dragged: the rows see none of the pointer.
    #[expect(clippy::too_many_arguments, reason = "the arguments of Widget::update")]
    fn update_drag(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(drag) = rows_state::<Id>(tree).and_then(|state| state.drag.as_mut()) {
                    drag.pointer = *position;
                }
                self.retarget(tree, layout);
                shell.request_redraw();
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let (Some(position), Some(drag)) = (
                    cursor.position(),
                    rows_state::<Id>(tree).and_then(|state| state.drag.as_mut()),
                ) {
                    drag.pointer = position;
                }
                self.retarget(tree, layout);
                let drag = rows_state::<Id>(tree).and_then(|state| state.drag.take());
                if let Some(Drag {
                    id,
                    target: Some(target),
                    ..
                }) = drag
                {
                    shell.publish((self.on_drop)(Drop {
                        dragged: id,
                        target,
                    }));
                }
                self.release_children(tree, layout, renderer, clipboard, viewport);
                shell.request_redraw();
                shell.capture_event();
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key::Named::Escape),
                ..
            }) => {
                if let Some(state) = rows_state::<Id>(tree) {
                    state.drag = None;
                }
                self.release_children(tree, layout, renderer, clipboard, viewport);
                shell.request_redraw();
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonPressed(_)) => shell.capture_event(),
            Event::Mouse(mouse::Event::WheelScrolled { .. }) => {
                // The wheel still scrolls the list under the dragged row.
                let pointer = rows_state::<Id>(tree)
                    .and_then(|state| state.drag.as_ref())
                    .map(|drag| drag.pointer);
                let cursor = pointer.map_or(cursor, mouse::Cursor::Available);
                self.content.as_widget_mut().update(
                    &mut tree.children[0],
                    event,
                    layout.child(0),
                    cursor,
                    renderer,
                    clipboard,
                    shell,
                    viewport,
                );
                self.refresh_translation(tree, layout, renderer);
                self.retarget(tree, layout);
                shell.request_redraw();
            }
            _ => {
                if let Event::Window(window::Event::RedrawRequested(now)) = event {
                    self.edge_scroll(tree, layout, renderer, shell, *now);
                }
                self.content.as_widget_mut().update(
                    &mut tree.children[0],
                    event,
                    layout.child(0),
                    mouse::Cursor::Unavailable,
                    renderer,
                    clipboard,
                    shell,
                    viewport,
                );
                self.refresh_translation(tree, layout, renderer);
                self.retarget(tree, layout);
            }
        }
    }
}

impl<Id, M> Widget<M, Theme, iced::Renderer> for Reorder<'_, Id, M>
where
    Id: Clone + PartialEq + 'static,
{
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let node = self
            .content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits);
        layout::Node::with_children(node.size(), vec![node])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.traverse(&mut |operation| {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                layout.child(0),
                renderer,
                operation,
            );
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
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let dragging = rows_state::<Id>(tree).is_some_and(|state| state.drag.is_some());
        if dragging {
            self.update_drag(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
            return;
        }

        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout.child(0),
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        self.refresh_translation(tree, layout, renderer);
        let list = layout.bounds();
        let Some(state) = rows_state::<Id>(tree) else {
            return;
        };
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let rects = Self::row_rects(layout, state.translation);
                state.press = cursor
                    .position_over(list)
                    .filter(|point| !Self::over_scrollbar(layout, *point))
                    .and_then(|point| {
                        self.meta
                            .iter()
                            .zip(&rects)
                            .find(|(_, rect)| rect.contains(point))
                            .filter(|(meta, _)| meta.draggable)
                            .map(|(meta, rect)| Press {
                                id: meta.id.clone(),
                                origin: point,
                                grab: point - rect.position(),
                            })
                    });
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let Some(press) = &state.press else {
                    return;
                };
                if press.origin.distance(*position) <= DRAG_THRESHOLD {
                    return;
                }
                state.drag = Some(Drag {
                    id: press.id.clone(),
                    grab: press.grab,
                    pointer: *position,
                    target: None,
                });
                state.press = None;
                state.last_frame = None;
                self.retarget(tree, layout);
                shell.request_redraw();
                shell.capture_event();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.press = None;
            }
            _ => {}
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
        if rows_state_ref::<Id>(tree).is_some_and(|state| state.drag.is_some()) {
            return mouse::Interaction::Grabbing;
        }
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout.child(0),
            cursor,
            viewport,
            renderer,
        )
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
        // While a row is dragged, nothing under the pointer is hovered.
        let dragging = rows_state_ref::<Id>(tree).is_some_and(|state| state.drag.is_some());
        let cursor = if dragging {
            mouse::Cursor::Unavailable
        } else {
            cursor
        };
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout.child(0),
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
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.child(0),
            renderer,
            viewport,
            translation,
        )
    }
}

/// The rows inside the scrollable, one under the other; they draw the drag (in the
/// scrollable's coordinates, so the line and the highlight scroll with the rows).
struct Rows<'a, Id, M> {
    meta: Vec<Meta<Id>>,
    contents: Vec<Element<'a, M>>,
    spacing: f32,
    padding: Padding,
}

impl<Id, M> Rows<'_, Id, M>
where
    Id: PartialEq,
{
    fn index_of(&self, id: &Id) -> Option<usize> {
        self.meta.iter().position(|meta| meta.id == *id)
    }

    /// Where the line of a gap target is drawn, or the row a target onto it highlights.
    fn indicator(&self, layout: Layout<'_>, target: &DropTarget<Id>) -> Option<Indicator> {
        let row = |id: &Id| {
            self.index_of(id)
                .map(|index| (index, layout.child(index).bounds()))
        };
        let line = |index: usize, bounds: Rectangle, y: f32| {
            let inset = f32::from(self.meta[index].depth) * DEPTH_INSET;
            Indicator::Line(Rectangle {
                x: bounds.x + inset,
                y,
                width: (bounds.width - inset).max(0.0),
                height: INDICATOR_HEIGHT,
            })
        };
        match target {
            DropTarget::Before(id) => {
                row(id).map(|(index, bounds)| line(index, bounds, bounds.y - INDICATOR_HEIGHT))
            }
            DropTarget::After(id) => {
                row(id).map(|(index, bounds)| line(index, bounds, bounds.y + bounds.height))
            }
            DropTarget::End => {
                let index = self.meta.len().checked_sub(1)?;
                let bounds = layout.child(index).bounds();
                Some(line(index, bounds, bounds.y + bounds.height))
            }
            DropTarget::Onto(id) => row(id).map(|(_, bounds)| Indicator::Highlight(bounds)),
        }
    }
}

/// What marks the target of a drag.
enum Indicator {
    /// The gap line.
    Line(Rectangle),
    /// The row a drop onto it goes to.
    Highlight(Rectangle),
}

impl<Id, M> Widget<M, Theme, iced::Renderer> for Rows<'_, Id, M>
where
    Id: Clone + PartialEq + 'static,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State<Id>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::<Id>::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.contents.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.contents);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::flex::resolve(
            layout::flex::Axis::Vertical,
            renderer,
            limits,
            Length::Fill,
            Length::Shrink,
            self.padding,
            self.spacing,
            Alignment::Start,
            &mut self.contents,
            &mut tree.children,
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            self.contents
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
                .for_each(|((content, state), layout)| {
                    content
                        .as_widget_mut()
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
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        for ((content, state), layout) in self
            .contents
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            content.as_widget_mut().update(
                state, event, layout, cursor, renderer, clipboard, shell, viewport,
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
        self.contents
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((content, state), layout)| {
                content
                    .as_widget()
                    .mouse_interaction(state, layout, cursor, viewport, renderer)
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
        let colors = theme.colors();
        let state = tree.state.downcast_ref::<State<Id>>();
        let drag = state.drag.as_ref();
        let indicator = drag
            .and_then(|drag| drag.target.as_ref())
            .and_then(|target| self.indicator(layout, target));

        // The highlight is the row's background: under its content.
        if let Some(Indicator::Highlight(bounds)) = &indicator {
            renderer.fill_quad(
                Quad {
                    bounds: *bounds,
                    border: Border::default().rounded(theme.corner(ROW_RADIUS)),
                    ..Quad::default()
                },
                colors.background_modifier_hover,
            );
        }

        for ((content, state), layout) in self
            .contents
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            if layout.bounds().intersects(viewport) {
                content
                    .as_widget()
                    .draw(state, renderer, theme, style, layout, cursor, viewport);
            }
        }

        if let Some(Indicator::Line(bounds)) = &indicator {
            renderer.with_layer(*viewport, |renderer| {
                renderer.fill_quad(
                    Quad {
                        bounds: *bounds,
                        border: Border::default().rounded(INDICATOR_HEIGHT / 2.0),
                        ..Quad::default()
                    },
                    // `--brand-primary-foreground` in the light theme
                    // (`DropIndicator.module.css:29`, `GuildsLayout.module.css:800-804`).
                    crate::theme::palette::brand_accent(theme),
                );
            });
        }

        // The ghost: the dragged row drawn again where the pointer holds it, above the rows.
        let Some((drag, index)) =
            drag.and_then(|drag| self.index_of(&drag.id).map(|index| (drag, index)))
        else {
            return;
        };
        let (Some(content), Some(content_tree)) =
            (self.contents.get(index), tree.children.get(index))
        else {
            return;
        };
        let row = layout.child(index);
        let row_bounds = row.bounds();
        // The pointer is in window coordinates; the rows are drawn scrolled.
        let top_left = drag.pointer - drag.grab + state.translation;
        let ghost = Rectangle::new(top_left, row_bounds.size());
        renderer.with_layer(*viewport, |renderer| {
            renderer.fill_quad(
                Quad {
                    bounds: ghost,
                    border: Border::default().rounded(theme.corner(ROW_RADIUS)),
                    ..Quad::default()
                },
                colors.background_tertiary,
            );
            renderer.with_translation(top_left - row_bounds.position(), |renderer| {
                content.as_widget().draw(
                    content_tree,
                    renderer,
                    theme,
                    style,
                    row,
                    mouse::Cursor::Unavailable,
                    &row_bounds,
                );
            });
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, iced::Renderer>> {
        overlay::from_children(
            &mut self.contents,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{EDGE_ZONE, MAX_SCROLL_SPEED, MIN_SCROLL_SPEED, edge_scroll_speed};

    #[test]
    fn edge_scroll_speed_ramps_up_towards_the_edges() {
        // A list from 100 to 700.
        assert_eq!(edge_scroll_speed(400.0, 100.0, 700.0), 0.0);
        assert_eq!(
            edge_scroll_speed(100.0 + EDGE_ZONE + 1.0, 100.0, 700.0),
            0.0
        );
        // At the very edge (and past it, within the tolerance): full speed.
        assert_eq!(edge_scroll_speed(700.0, 100.0, 700.0), MAX_SCROLL_SPEED);
        assert_eq!(edge_scroll_speed(710.0, 100.0, 700.0), MAX_SCROLL_SPEED);
        assert_eq!(edge_scroll_speed(100.0, 100.0, 700.0), -MAX_SCROLL_SPEED);
        // Just inside the zone: the minimum speed.
        assert_eq!(
            edge_scroll_speed(700.0 - EDGE_ZONE + 1.0, 100.0, 700.0),
            MIN_SCROLL_SPEED
        );
        // Halfway into it: a quarter of the maximum.
        assert_eq!(
            edge_scroll_speed(700.0 - EDGE_ZONE / 2.0, 100.0, 700.0),
            MAX_SCROLL_SPEED / 4.0
        );
        // Far outside: nothing.
        assert_eq!(edge_scroll_speed(800.0, 100.0, 700.0), 0.0);
        assert_eq!(edge_scroll_speed(0.0, 100.0, 700.0), 0.0);
        // A list too short for two zones: a third of it each.
        assert_eq!(edge_scroll_speed(115.0, 100.0, 130.0), 0.0);
        assert!(edge_scroll_speed(105.0, 100.0, 130.0) < 0.0);
        assert_eq!(edge_scroll_speed(5.0, 10.0, 10.0), 0.0);
    }
}

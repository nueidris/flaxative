//! The message list: a vertical list that builds and lays out only the rows that show.
//!
//! A channel can hold thousands of messages; building an element for each on every frame is
//! what a virtualised list avoids. [`MessageList`] knows the height of every row (an
//! estimate from `measure` until the row has been laid out once, the real height after) and
//! asks `render` only for the rows inside the viewport, plus a couple either side.
//!
//! The rules are pure functions, which is what the tests assert on:
//!
//! - [`layout`]: which rows show for a scroll offset, and where the first one starts. A
//!   list shorter than the viewport sits at its bottom, like a chat.
//! - [`anchor_at`] / [`scroll_for_anchor`]: the list remembers the first message that shows
//!   and how far its top is from the top of the viewport. When rows above it are added (an
//!   older page) or change height (an estimate replaced by the real height), the scroll
//!   offset is recomputed from the anchor, so what the user reads does not move.
//! - [`ReachTop`]: `on_reach_top` is published once when the top comes within
//!   [`REACH_TOP_DISTANCE`], and again only for another oldest row or after scrolling away.
//!
//! A list scrolled to the end stays at the end when messages arrive. One scrolled up stays
//! where it is and shows the "Jump to present" pill instead; clicking it scrolls to the end.
//!
//! The scroll position lives in the widget tree, per [`MessageList::key`] (the channel):
//! another key starts at the end again. A list given a [`ScrollMemory`]
//! ([`MessageList::memory`]) also starts afresh when it is given another memory (another
//! account's: two accounts can have the same channel ids), and comes back where it was when
//! its memory was parked ([`ScrollMemory::park`]: its account left the screen) and it shows
//! the same key again (multi-instance plan Task 19).
//!
//! - [`AtBottom`]: `on_at_bottom` reports whether the list is at its end, once per change
//!   (and once for every new key), on the frame after it changed: what the store needs to
//!   ack the channel being read (#60).
//! - [`VisibleRows`]: `on_visible` reports the messages that show, once per change, on the
//!   frame after it changed: what the store needs to play the GIFVs in view (Text chat 67).
//! - [`reveal_offset`]: a message jumped to ([`MessageList::reveal`]) is brought to the middle
//!   of the list once, when its row is in the list, as the original's `jumpFixTarget`
//!   (#848); the list then stays there until the user scrolls.
//! - [`MessageList::to_end`]: a request from the view to go to the end, by ticket (#418).
//! - [`Glide`]: with [`MessageList::smooth_wheel`], the notches of a mouse wheel move the list
//!   over the next frames, as Chromium's smooth scrolling does for the original.
//!
//! The rows besides messages and day separators, and the bars over the list, are
//! [`dividers`]; the row of a group of messages from blocked users is [`blocked_group`].

pub mod blocked_group;
pub mod dividers;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use flaxative_core::MessageState;
use flaxative_core::selectors::MessageListItem;
use fluxer_proto::Snowflake;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, overlay, renderer};
use iced::time::Instant;
use iced::widget::{container, text};
use iced::{Event, Length, Pixels, Point, Rectangle, Size, Vector, border, mouse};
use time::Date;

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;

/// The list's widget id: PageUp and PageDown scroll it through it (Daily use 35,
/// `crate::keybinds::scroll_page`).
pub const ID: &str = "message-list";
/// `on_reach_top` fires when less than this is left above the viewport, in logical pixels.
pub const REACH_TOP_DISTANCE: f32 = 600.0;
/// The label of the pill shown when a message arrived while the list was scrolled up.
pub const JUMP_TO_PRESENT: &str = "Jump to present";

/// Width of the strip on the right that holds the scrollbar.
const SCROLLBAR_WIDTH: f32 = 12.0;
/// Width of the scrollbar's thumb inside that strip.
const THUMB_WIDTH: f32 = 6.0;
/// The thumb never gets shorter than this.
const THUMB_MIN_HEIGHT: f32 = 32.0;
/// Rows built beyond each end of the viewport, so that a small scroll needs no new row.
const OVERSCAN_ROWS: usize = 2;
/// One notch of a mouse wheel.
const WHEEL_LINE: f32 = 60.0;
/// A glide has this many seconds to go to 1/e of what is left of it: a notch takes about
/// 0.2 s, most of it in the first 0.1 s.
const GLIDE_TIME: f32 = 0.04;
/// How long the first frame of a glide counts for, as no frame of it was drawn before.
const GLIDE_FIRST_FRAME: Duration = Duration::from_micros(16_667);
/// A glide with less than this left goes there at once.
const GLIDE_END: f32 = 0.5;
/// A list this close to its end counts as being at the end.
const BOTTOM_EPSILON: f32 = 1.0;
/// Distance between the pill and the bottom of the list.
const PILL_MARGIN: f32 = 16.0;
/// Laying out a row can correct its height, which can change which rows show; this bounds
/// how often one layout pass starts over.
const MAX_LAYOUT_PASSES: usize = 4;
/// A message jumped to is drawn this much below the middle (`CENTRE_ALIGNMENT_LIFT`).
const REVEAL_LIFT: f32 = 8.0;
/// ... and at least this far from the top of the list (`MESSAGE_REVEAL_PADDING`).
const REVEAL_PADDING: f32 = 16.0;

/// A row as the layout rules see it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    /// The message of the row; `None` for a day separator.
    pub id: Option<Snowflake>,
    /// Height in logical pixels.
    pub height: f32,
}

/// The rows that show, as indexes `start..end`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisibleRange {
    pub start: usize,
    /// One past the last row that shows; equal to `start` when nothing shows.
    pub end: usize,
    /// Where row `start` begins, measured down from the top of the viewport (negative when
    /// its top is cut off).
    pub first_top: f32,
}

/// The first message that shows and where it is: what stays in place when the rows above
/// it change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub id: Snowflake,
    /// Top of the message's row, measured down from the top of the viewport.
    pub offset: f32,
}

/// Where a list is, as [`ScrollMemory`] keeps it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Position {
    /// The [`MessageList::key`] it is for.
    key: Option<Snowflake>,
    stick_bottom: bool,
    anchor: Option<Anchor>,
    scroll: f32,
}

/// What a [`ScrollMemory`] holds.
#[derive(Debug, Default)]
struct Remembered {
    /// Where the list was at its last layout or scroll.
    position: Option<Position>,
    /// The list's account left the screen ([`ScrollMemory::park`]): the next list built with
    /// this memory starts where it was, for the same key.
    parked: bool,
}

/// Where a list is, kept outside the widget tree by the view-local state of one account
/// (`crate::AccountUi`), so that the list comes back there when that account is shown again
/// (multi-instance plan Task 19). A list given another memory than at its last layout starts
/// afresh: another account's list, though it shows a channel with the same id. Within one
/// account nothing changes: a list keeps its position for as long as its key, as without a
/// memory.
///
/// Clones share the memory. Each memory made with [`Default`] is a different one.
#[derive(Clone, Debug)]
pub struct ScrollMemory {
    /// Tells memories apart (never 0, the id of no memory).
    id: u64,
    remembered: Arc<Mutex<Remembered>>,
}

impl Default for ScrollMemory {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            remembered: Arc::default(),
        }
    }
}

impl ScrollMemory {
    /// The list's account leaves the screen: the next list built with this memory, when it
    /// shows the same key, starts where the list is now.
    pub fn park(&self) {
        self.lock().parked = true;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Remembered> {
        self.remembered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes where the list of `state` is.
    fn remember(&self, state: &State) {
        let mut remembered = self.lock();
        // A parked memory keeps the position it was parked with until a list takes it up.
        if remembered.parked {
            return;
        }
        remembered.position = Some(Position {
            key: state.key,
            stick_bottom: state.stick_bottom,
            anchor: state.anchor,
            scroll: state.scroll,
        });
    }

    /// Where a list of `key` starts that is new to this memory: where the list was parked,
    /// when it showed `key`; at its end otherwise. Either way the memory is taken up.
    fn take_up(&self, key: Option<Snowflake>) -> Option<Position> {
        let mut remembered = self.lock();
        let parked = std::mem::replace(&mut remembered.parked, false);
        remembered
            .position
            .filter(|position| parked && position.key == key)
    }
}

/// The id of `memory`; 0 for none.
fn memory_id(memory: Option<&ScrollMemory>) -> u64 {
    memory.map_or(0, |memory| memory.id)
}

/// A finite, non-negative length; anything else is 0.
fn length(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

/// The largest scroll offset: the height of the rows that do not fit in `viewport`.
#[must_use]
pub fn max_scroll(heights: &[f32], viewport: f32) -> f32 {
    (heights.iter().copied().map(length).sum::<f32>() - length(viewport)).max(0.0)
}

/// `scroll` within `0..=max_scroll`; not-a-number is the top.
fn clamp_scroll(scroll: f32, heights: &[f32], viewport: f32) -> f32 {
    if scroll.is_nan() {
        0.0
    } else {
        scroll.clamp(0.0, max_scroll(heights, viewport))
    }
}

/// How far down the first row starts when the rows do not fill the viewport.
fn lead(heights: &[f32], viewport: f32) -> f32 {
    (length(viewport) - heights.iter().copied().map(length).sum::<f32>()).max(0.0)
}

/// The rows of `heights` that show in a viewport `viewport` high, `scroll` pixels down from
/// the top of the list. `scroll` is clamped to the list. Rows that do not fill the viewport
/// are placed at its bottom.
#[must_use]
pub fn layout(heights: &[f32], viewport: f32, scroll: f32) -> VisibleRange {
    let viewport = length(viewport);
    let scroll = clamp_scroll(scroll, heights, viewport);
    let mut top = lead(heights, viewport) - scroll;
    let mut range: Option<VisibleRange> = None;
    for (index, height) in heights.iter().copied().map(length).enumerate() {
        if top >= viewport {
            break;
        }
        let bottom = top + height;
        if bottom > 0.0 {
            match &mut range {
                Some(range) => range.end = index + 1,
                None => {
                    range = Some(VisibleRange {
                        start: index,
                        end: index + 1,
                        first_top: top,
                    });
                }
            }
        }
        top = bottom;
    }
    range.unwrap_or(VisibleRange {
        start: 0,
        end: 0,
        first_top: 0.0,
    })
}

/// The anchor for `scroll`: the first message row that ends below the top of the viewport.
/// Day separators are skipped: an older page moves the separator of its day above itself.
#[must_use]
pub fn anchor_at(rows: &[Row], scroll: f32) -> Option<Anchor> {
    let mut top = 0.0;
    for row in rows {
        let bottom = top + length(row.height);
        if let Some(id) = row.id
            && bottom > scroll
        {
            return Some(Anchor {
                id,
                offset: top - scroll,
            });
        }
        top = bottom;
    }
    None
}

/// The scroll offset that puts the anchor's row back where it was; `None` when the row is
/// gone. Not clamped.
#[must_use]
pub fn scroll_for_anchor(rows: &[Row], anchor: Anchor) -> Option<f32> {
    let mut top = 0.0;
    for row in rows {
        if row.id == Some(anchor.id) {
            return Some(top - anchor.offset);
        }
        top += length(row.height);
    }
    None
}

/// Where the top of a row `height` high goes, down from the top of a viewport `viewport`
/// high, when the list brings it to its middle: the original's
/// `layoutGetNodeAlignedScrollTop(node, 'center', MESSAGE_REVEAL_PADDING)`, centred less
/// [`REVEAL_LIFT`], never closer to the top than [`REVEAL_PADDING`].
#[must_use]
pub fn reveal_offset(height: f32, viewport: f32) -> f32 {
    ((length(viewport) - length(height)) / 2.0 + REVEAL_LIFT).max(REVEAL_PADDING)
}

/// Decides when to ask for older messages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReachTop {
    /// The oldest message of the list when it was last asked for.
    asked_for: Option<Snowflake>,
}

impl ReachTop {
    /// Whether to ask now, given the oldest message of the list and the scroll offset.
    /// True once per oldest message while the top is closer than [`REACH_TOP_DISTANCE`];
    /// scrolling away forgets that, so coming back asks again.
    pub fn check(&mut self, oldest: Option<Snowflake>, scroll: f32) -> bool {
        if scroll.is_nan() || scroll >= REACH_TOP_DISTANCE {
            self.asked_for = None;
            return false;
        }
        if oldest.is_none() || self.asked_for == oldest {
            return false;
        }
        self.asked_for = oldest;
        true
    }
}

/// Decides when to report whether the list is at its end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AtBottom {
    /// What was reported last; `None` before the first report.
    reported: Option<bool>,
}

impl AtBottom {
    /// What to report now that the list is (or is not) `at_bottom`: the new value when it
    /// differs from the last report, else nothing.
    pub fn check(&mut self, at_bottom: bool) -> Option<bool> {
        if self.reported == Some(at_bottom) {
            return None;
        }
        self.reported = Some(at_bottom);
        Some(at_bottom)
    }
}

/// Decides when to report the messages that show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VisibleRows {
    /// What was reported last; `None` before the first report.
    reported: Option<Vec<Snowflake>>,
}

impl VisibleRows {
    /// What to report now that `ids` show: them when they differ from the last report, else
    /// nothing.
    pub fn check(&mut self, ids: Vec<Snowflake>) -> Option<Vec<Snowflake>> {
        if self.reported.as_ref() == Some(&ids) {
            return None;
        }
        self.reported = Some(ids.clone());
        Some(ids)
    }
}

/// What wheel notches still have to move the list, spread over the frames after them.
///
/// It is a distance, not a target offset: rows added above or measured meanwhile move the
/// offset, and the glide goes on from there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Glide {
    /// Pixels left to go, down when positive.
    left: f32,
    /// The last frame it moved in; `None` before its first.
    frame: Option<Instant>,
}

impl Glide {
    /// Adds `down` pixels to go; a notch the other way takes from what is left.
    pub fn push(&mut self, down: f32) {
        self.left += down;
    }

    /// Whether it has something left to go.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.left != 0.0
    }

    /// How far to move for the frame at `now`: the same distance over the same time at any
    /// frame rate, and nothing when asked again for the same frame.
    pub fn step(&mut self, now: Instant) -> f32 {
        let elapsed = self.frame.map_or(GLIDE_FIRST_FRAME, |frame| {
            now.saturating_duration_since(frame)
        });
        let left = self.left * (-elapsed.as_secs_f32() / GLIDE_TIME).exp();
        if left.abs() < GLIDE_END {
            return std::mem::take(self).left;
        }
        let step = self.left - left;
        *self = Self {
            left,
            frame: Some(now),
        };
        step
    }
}

/// The messages of `rows` that show in a viewport `viewport` high, `scroll` pixels down.
#[must_use]
pub fn visible_ids(rows: &[Row], viewport: f32, scroll: f32) -> Vec<Snowflake> {
    let heights: Vec<f32> = rows.iter().map(|row| row.height).collect();
    let range = layout(&heights, viewport, scroll);
    rows.get(range.start..range.end)
        .unwrap_or_default()
        .iter()
        .filter_map(|row| row.id)
        .collect()
}

/// What a row is, across rebuilds of the view: its state in the widget tree (a hovered
/// timestamp, a laid out paragraph) follows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum RowKey {
    Message(Snowflake),
    Day(Date),
    NewMessages,
    /// A group of messages from blocked users, by its first message.
    BlockedGroup(Snowflake),
}

impl RowKey {
    fn of(item: &MessageListItem<'_>) -> Self {
        match item {
            MessageListItem::DaySeparator(day) => Self::Day(*day),
            MessageListItem::NewMessagesMarker => Self::NewMessages,
            MessageListItem::Message { record, .. } => Self::Message(record.message.id),
            MessageListItem::BlockedGroup { first_id, .. } => Self::BlockedGroup(*first_id),
        }
    }

    fn message(self) -> Option<Snowflake> {
        match self {
            Self::Message(id) => Some(id),
            Self::Day(_) | Self::NewMessages | Self::BlockedGroup(_) => None,
        }
    }
}

/// What the list keeps in the widget tree.
#[derive(Debug)]
struct State {
    /// The [`MessageList::key`] this state belongs to.
    key: Option<Snowflake>,
    /// The list is at its end and stays there when rows are added.
    stick_bottom: bool,
    /// Where the list is when it is not at its end.
    anchor: Option<Anchor>,
    /// The scroll offset of the last layout.
    scroll: f32,
    /// The rows of the last layout.
    rows: Vec<Row>,
    /// Height of the viewport in the last layout.
    viewport: f32,
    /// Width the heights below are for.
    width: f32,
    /// The [`MessageList::metrics`] the heights below are for.
    metrics: u64,
    /// Row heights by message: `true` when it is the real height, `false` for an estimate.
    heights: HashMap<Snowflake, (f32, bool)>,
    /// The rows whose trees are `Tree::children[1..]`, in that order.
    child_keys: Vec<RowKey>,
    reach_top: ReachTop,
    at_bottom: AtBottom,
    visible: VisibleRows,
    /// The newest message of the last layout.
    newest: Option<Snowflake>,
    /// A message arrived while the list was scrolled up: the pill shows.
    unseen: bool,
    /// The scrollbar's thumb is being dragged: how far below its top it was grabbed.
    thumb_grab: Option<f32>,
    /// What the wheel still has to move the list ([`MessageList::smooth_wheel`]).
    glide: Glide,
    /// The last [`MessageList::reveal`] brought into view: it is not brought there again.
    revealed: Option<(Snowflake, u64)>,
    /// The last [`MessageList::to_end`] acted on: it is not acted on again.
    to_end: u64,
    /// The id of the [`ScrollMemory`] the state belongs to; 0 for none.
    memory: u64,
}

impl State {
    fn new(key: Option<Snowflake>, memory: u64) -> Self {
        Self {
            key,
            memory,
            stick_bottom: true,
            anchor: None,
            scroll: 0.0,
            rows: Vec::new(),
            viewport: 0.0,
            width: 0.0,
            metrics: 0,
            heights: HashMap::new(),
            child_keys: Vec::new(),
            reach_top: ReachTop::default(),
            at_bottom: AtBottom::default(),
            visible: VisibleRows::default(),
            newest: None,
            unseen: false,
            thumb_grab: None,
            glide: Glide::default(),
            revealed: None,
            to_end: 0,
        }
    }

    fn heights(&self) -> Vec<f32> {
        self.rows.iter().map(|row| row.height).collect()
    }

    /// The scroll offset the list should be at for its current rows.
    fn resolve_scroll(&self) -> f32 {
        let heights = self.heights();
        let wanted = if self.stick_bottom {
            f32::INFINITY
        } else {
            self.anchor
                .and_then(|anchor| scroll_for_anchor(&self.rows, anchor))
                .unwrap_or(self.scroll)
        };
        clamp_scroll(wanted, &heights, self.viewport)
    }

    /// Moves the list to `scroll` because the user asked for it; a glide stops there.
    fn scroll_to(&mut self, scroll: f32) {
        self.glide = Glide::default();
        self.move_to(scroll);
    }

    /// Moves the list as far as its glide goes in the frame at `now`.
    fn glide_on(&mut self, now: Instant) {
        let step = self.glide.step(now);
        if step == 0.0 {
            return;
        }
        self.move_to(self.scroll + step);
        let arrived = if step < 0.0 {
            self.scroll <= 0.0
        } else {
            self.stick_bottom
        };
        if arrived {
            self.glide = Glide::default();
        } else if self.stick_bottom && self.glide.is_active() {
            // A first step shorter than `BOTTOM_EPSILON` must not leave the list stuck.
            self.stick_bottom = false;
            self.anchor = anchor_at(&self.rows, self.scroll);
        }
    }

    fn move_to(&mut self, scroll: f32) {
        let heights = self.heights();
        let max = max_scroll(&heights, self.viewport);
        let scroll = clamp_scroll(scroll, &heights, self.viewport);
        self.scroll = scroll;
        self.stick_bottom = max - scroll < BOTTOM_EPSILON;
        if self.stick_bottom {
            self.anchor = None;
            self.unseen = false;
        } else {
            self.anchor = anchor_at(&self.rows, scroll);
        }
    }

    /// The scrollbar's thumb inside `bounds`; `None` when everything fits.
    fn thumb(&self, bounds: Rectangle) -> Option<Rectangle> {
        let heights = self.heights();
        let max = max_scroll(&heights, bounds.height);
        if max <= 0.0 {
            return None;
        }
        let total = max + bounds.height;
        let height = (bounds.height * bounds.height / total)
            .max(THUMB_MIN_HEIGHT)
            .min(bounds.height);
        let travel = bounds.height - height;
        Some(Rectangle {
            x: bounds.x + bounds.width - (SCROLLBAR_WIDTH + THUMB_WIDTH) / 2.0,
            y: bounds.y + travel * (self.scroll / max),
            width: THUMB_WIDTH,
            height,
        })
    }
}

/// The list as a scrollable for widget operations (a page key, Daily use 35): the offsets
/// are the scroll offset.
impl iced::advanced::widget::operation::Scrollable for State {
    fn snap_to(
        &mut self,
        offset: iced::advanced::widget::operation::scrollable::RelativeOffset<Option<f32>>,
    ) {
        if let Some(y) = offset.y {
            let max = max_scroll(&self.heights(), self.viewport);
            self.scroll_to(y * max);
        }
    }

    fn scroll_to(
        &mut self,
        offset: iced::advanced::widget::operation::scrollable::AbsoluteOffset<Option<f32>>,
    ) {
        if let Some(y) = offset.y {
            State::scroll_to(self, y);
        }
    }

    fn scroll_by(
        &mut self,
        offset: iced::advanced::widget::operation::scrollable::AbsoluteOffset,
        _bounds: Rectangle,
        _content_bounds: Rectangle,
    ) {
        let to = self.scroll + offset.y;
        State::scroll_to(self, to);
    }
}

/// The strip on the right of `bounds` that holds the scrollbar.
fn scrollbar_strip(bounds: Rectangle) -> Rectangle {
    Rectangle {
        x: bounds.x + bounds.width - SCROLLBAR_WIDTH,
        width: SCROLLBAR_WIDTH,
        ..bounds
    }
}

/// Estimates the height of a row at a width.
type Measure<'a> = Box<dyn Fn(&MessageListItem<'a>, f32) -> f32 + 'a>;
/// Builds a row.
type Render<'a, Message> = Box<dyn Fn(&MessageListItem<'a>) -> Element<'a, Message> + 'a>;
/// Builds the message reporting whether the list is at its end.
type OnAtBottom<'a, Message> = Box<dyn Fn(bool) -> Message + 'a>;
/// Builds the message reporting the messages that show.
type OnVisible<'a, Message> = Box<dyn Fn(Vec<Snowflake>) -> Message + 'a>;

/// See the module documentation.
pub struct MessageList<'a, Message> {
    items: Vec<MessageListItem<'a>>,
    measure: Measure<'a>,
    render: Render<'a, Message>,
    key: Option<Snowflake>,
    on_reach_top: Option<Message>,
    on_at_bottom: Option<OnAtBottom<'a, Message>>,
    on_visible: Option<OnVisible<'a, Message>>,
    /// The message to bring to the middle, and its jump's ticket.
    reveal: Option<(Snowflake, u64)>,
    /// The ticket of the last request to go to the end ([`MessageList::to_end`]).
    to_end: u64,
    /// What the rows' heights depend on besides the width ([`MessageList::metrics`]).
    metrics: u64,
    /// Where the list's position is kept outside the widget tree ([`MessageList::memory`]).
    memory: Option<ScrollMemory>,
    /// Wheel notches glide ([`MessageList::smooth_wheel`]).
    smooth_wheel: bool,
    /// The pill, then the rows built by the last layout. `Tree::children` and the layout's
    /// children are in the same order.
    children: Vec<Element<'a, Message>>,
}

impl<'a, Message: Clone + 'a> MessageList<'a, Message> {
    /// A list of `items` (oldest first). `measure` estimates the height of a row at a
    /// width, for rows that have not been laid out yet; `render` builds a row, and is only
    /// called for rows that show.
    pub fn new(
        items: Vec<MessageListItem<'a>>,
        measure: impl Fn(&MessageListItem<'a>, f32) -> f32 + 'a,
        render: impl Fn(&MessageListItem<'a>) -> Element<'a, Message> + 'a,
    ) -> Self {
        Self {
            items,
            measure: Box::new(measure),
            render: Box::new(render),
            key: None,
            on_reach_top: None,
            on_at_bottom: None,
            on_visible: None,
            reveal: None,
            to_end: 0,
            metrics: 0,
            memory: None,
            smooth_wheel: false,
            children: vec![jump_pill()],
        }
    }

    /// What the list shows (the channel). A list with another key starts at its end again.
    #[must_use]
    pub fn key(mut self, key: Option<Snowflake>) -> Self {
        self.key = key;
        self
    }

    /// Keeps the list's position in `memory` as well, for when its account is shown again
    /// ([`ScrollMemory`]). A list given another memory than at its last layout starts at its
    /// end.
    #[must_use]
    pub fn memory(mut self, memory: &ScrollMemory) -> Self {
        self.memory = Some(memory.clone());
        self
    }

    /// Published when the list is scrolled within [`REACH_TOP_DISTANCE`] of its top: once
    /// per oldest row (see [`ReachTop`]).
    #[must_use]
    pub fn on_reach_top(mut self, message: Message) -> Self {
        self.on_reach_top = Some(message);
        self
    }

    /// Published with whether the list is at its end, once per change (see [`AtBottom`]),
    /// when a frame is drawn.
    #[must_use]
    pub fn on_at_bottom(mut self, message: impl Fn(bool) -> Message + 'a) -> Self {
        self.on_at_bottom = Some(Box::new(message));
        self
    }

    /// Brings message `target.0` to the middle of the list ([`reveal_offset`]) once its row
    /// is in the list, once per ticket `target.1` (a jump): another jump to the same
    /// message brings it back, a scroll after it is the user's.
    #[must_use]
    pub fn reveal(mut self, target: Option<(Snowflake, u64)>) -> Self {
        self.reveal = target;
        self
    }

    /// Goes to the end of the list when `ticket` differs from the one it last went there
    /// for (#418: "Mark as read" of the new-messages bar scrolls a scrolled-up list to the
    /// present, as the original's `scrollManager.scrollSetToBottom`). A list whose state is
    /// new takes the ticket as already acted on.
    #[must_use]
    pub fn to_end(mut self, ticket: u64) -> Self {
        self.to_end = ticket;
        self
    }

    /// Whether the notches of a mouse wheel move the list over the next frames ([`Glide`])
    /// instead of at once: off for reduced motion. A wheel or touchpad that reports pixels
    /// moves it at once either way (on Windows none does: touchpads report parts of a notch).
    #[must_use]
    pub fn smooth_wheel(mut self, smooth: bool) -> Self {
        self.smooth_wheel = smooth;
        self
    }

    /// What the rows' heights depend on besides the width and their content: the display
    /// settings (`message_row::layout_metrics`). When it changes, every row is measured
    /// again, once; the heights are kept from one frame to the next otherwise.
    #[must_use]
    pub fn metrics(mut self, metrics: u64) -> Self {
        self.metrics = metrics;
        self
    }

    /// Published with the ids of the messages that show, once per change (see
    /// [`VisibleRows`]), when a frame is drawn.
    #[must_use]
    pub fn on_visible(mut self, message: impl Fn(Vec<Snowflake>) -> Message + 'a) -> Self {
        self.on_visible = Some(Box::new(message));
        self
    }
}

/// The pill shown when a message arrived while the list was scrolled up.
fn jump_pill<'a, Message: 'a>() -> Element<'a, Message> {
    container(
        text(JUMP_TO_PRESENT)
            .size(14)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_MEDIUM),
    )
    .padding([6, 16])
    .style(|theme: &Theme| container::Style {
        text_color: Some(theme.colors().text_on_brand_primary),
        background: Some(theme.colors().brand_primary.into()),
        border: border::rounded(theme.tokens().radii.full),
        ..container::Style::default()
    })
    .into()
}

impl<Message: Clone> Widget<Message, Theme, iced::Renderer> for MessageList<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        let mut state = State::new(self.key, memory_id(self.memory.as_ref()));
        state.to_end = self.to_end;
        tree::State::new(state)
    }

    fn children(&self) -> Vec<Tree> {
        self.children.iter().take(1).map(Tree::new).collect()
    }

    /// Only the pill: the rows are built, and their trees matched, in `layout`.
    fn diff(&self, tree: &mut Tree) {
        match (tree.children.first_mut(), self.children.first()) {
            (Some(pill_tree), Some(pill)) => pill_tree.diff(pill),
            _ => tree.children = self.children(),
        }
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
        let row_width = length(size.width - SCROLLBAR_WIDTH);
        let state = tree.state.downcast_mut::<State>();
        if state.key != self.key || state.memory != memory_id(self.memory.as_ref()) {
            *state = State::new(self.key, memory_id(self.memory.as_ref()));
            state.to_end = self.to_end;
            tree.children.truncate(1);
        }
        // Back on the screen after its account was parked: where it was.
        if let Some(position) = self
            .memory
            .as_ref()
            .and_then(|memory| memory.take_up(self.key))
        {
            state.stick_bottom = position.stick_bottom;
            state.anchor = position.anchor;
            state.scroll = position.scroll;
            state.glide = Glide::default();
        }
        if (state.width - row_width).abs() > f32::EPSILON || state.metrics != self.metrics {
            state.width = row_width;
            state.metrics = self.metrics;
            state.heights.clear();
        }
        state.viewport = length(size.height);

        // Every row's height: the one it was laid out with, or an estimate.
        let keys: Vec<RowKey> = self.items.iter().map(RowKey::of).collect();
        state.rows = self
            .items
            .iter()
            .zip(&keys)
            .map(|(item, key)| {
                let id = key.message();
                let height = match id {
                    Some(id) => {
                        state
                            .heights
                            .entry(id)
                            .or_insert_with(|| (length((self.measure)(item, row_width)), false))
                            .0
                    }
                    None => length((self.measure)(item, row_width)),
                };
                Row { id, height }
            })
            .collect();

        let newest = state.rows.iter().rev().find_map(|row| row.id);
        let newest_changed = newest != state.newest;
        if newest_changed {
            if state.newest.is_some() && newest > state.newest && !state.stick_bottom {
                state.unseen = true;
            }
            state.newest = newest;
        }
        // A message the user is sending shows at once: the list goes to its end for it.
        if matches!(
            self.items.last(),
            Some(MessageListItem::Message { record, .. }) if record.state == MessageState::Pending
        ) && newest_changed
        {
            state.stick_bottom = true;
            state.anchor = None;
            state.glide = Glide::default();
        }
        // A message jumped to: the list leaves its end for it, when its row is here.
        let revealing = self
            .reveal
            .filter(|target| state.revealed != Some(*target))
            .filter(|(id, _)| state.rows.iter().any(|row| row.id == Some(*id)));
        if let Some(target) = revealing {
            state.revealed = Some(target);
            state.stick_bottom = false;
            state.glide = Glide::default();
        }
        // Asked to go to the end: there, and it stays there.
        if state.to_end != self.to_end {
            state.to_end = self.to_end;
            state.stick_bottom = true;
            state.anchor = None;
            state.glide = Glide::default();
        }
        if state.stick_bottom {
            state.unseen = false;
        }

        // Build and lay out the rows that show. A row's real height replaces its estimate,
        // which can change which rows show, so this repeats until it settles.
        self.children.truncate(1);
        let mut old_trees: HashMap<RowKey, Tree> = if tree.children.len() > 1 {
            state
                .child_keys
                .drain(..)
                .zip(tree.children.drain(1..))
                .collect()
        } else {
            HashMap::new()
        };
        let row_limits = layout::Limits::new(Size::ZERO, Size::new(row_width, f32::INFINITY));
        let mut built: Vec<(usize, Element<'_, Message>, Tree, layout::Node)> = Vec::new();
        for _ in 0..MAX_LAYOUT_PASSES {
            // The row jumped to goes to the middle, with its height as laid out so far.
            if let Some((id, _)) = revealing
                && let Some(row) = state.rows.iter().find(|row| row.id == Some(id))
            {
                state.anchor = Some(Anchor {
                    id,
                    offset: reveal_offset(row.height, state.viewport),
                });
            }
            let range = layout(&state.heights(), state.viewport, state.resolve_scroll());
            let start = range.start.saturating_sub(OVERSCAN_ROWS);
            let end = (range.end + OVERSCAN_ROWS).min(self.items.len());
            let mut changed = false;
            for index in start..end {
                if built.iter().any(|(built_index, ..)| *built_index == index) {
                    continue;
                }
                let (Some(item), Some(key)) = (self.items.get(index), keys.get(index)) else {
                    continue;
                };
                let mut element = (self.render)(item);
                let mut row_tree = match old_trees.remove(key) {
                    Some(mut row_tree) => {
                        row_tree.diff(&element);
                        row_tree
                    }
                    None => Tree::new(&element),
                };
                let node = element
                    .as_widget_mut()
                    .layout(&mut row_tree, renderer, &row_limits);
                let height = length(node.size().height);
                if let Some(row) = state.rows.get_mut(index) {
                    if (row.height - height).abs() > 0.01 {
                        changed = true;
                    }
                    row.height = height;
                    if let Some(id) = row.id {
                        state.heights.insert(id, (height, true));
                    }
                }
                built.push((index, element, row_tree, node));
            }
            if !changed {
                break;
            }
        }
        built.sort_by_key(|(index, ..)| *index);

        // Place them.
        let heights = state.heights();
        state.scroll = state.resolve_scroll();
        // A message jumped to near the end leaves the list at its end: it stays there.
        if revealing.is_some()
            && max_scroll(&heights, state.viewport) - state.scroll < BOTTOM_EPSILON
        {
            state.stick_bottom = true;
            state.anchor = None;
        }
        let offset = lead(&heights, state.viewport) - state.scroll;
        let mut tops = Vec::with_capacity(heights.len());
        let mut top = 0.0;
        for height in &heights {
            tops.push(top);
            top += height;
        }

        let pill_node = match (self.children.first_mut(), tree.children.first_mut()) {
            (Some(pill), Some(pill_tree)) => {
                let node = pill.as_widget_mut().layout(
                    pill_tree,
                    renderer,
                    &layout::Limits::new(Size::ZERO, Size::new(row_width, state.viewport)),
                );
                let pill_size = node.size();
                node.move_to(Point::new(
                    ((row_width - pill_size.width) / 2.0).max(0.0),
                    (state.viewport - pill_size.height - PILL_MARGIN).max(0.0),
                ))
            }
            _ => layout::Node::new(Size::ZERO),
        };
        let mut nodes = vec![pill_node];
        state.child_keys.clear();
        for (index, element, row_tree, node) in built {
            let top = tops.get(index).copied().unwrap_or(0.0) + offset;
            nodes.push(node.move_to(Point::new(0.0, top)));
            if let Some(key) = keys.get(index) {
                state.child_keys.push(*key);
            }
            tree.children.push(row_tree);
            self.children.push(element);
        }
        if let Some(memory) = &self.memory {
            memory.remember(state);
        }
        layout::Node::with_children(size, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let bounds = layout.bounds();
        operation.container(None, bounds);
        let state = tree.state.downcast_mut::<State>();
        let content = Rectangle {
            height: state.heights().iter().sum::<f32>().max(bounds.height),
            ..bounds
        };
        let translation = Vector::new(0.0, state.scroll);
        operation.scrollable(
            Some(&iced::widget::Id::new(ID)),
            bounds,
            content,
            translation,
            state,
        );
        operation.traverse(&mut |operation| {
            self.children
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
                .skip(1)
                .for_each(|((row, row_tree), layout)| {
                    row.as_widget_mut()
                        .operate(row_tree, layout, renderer, operation);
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
        let strip = scrollbar_strip(bounds);
        let pill_bounds = layout.children().next().map(|pill| pill.bounds());

        // The pill and the scrollbar come before the rows under them.
        let state = tree.state.downcast_mut::<State>();
        let mut moved = false;
        let mut handled = false;
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if state.unseen && pill_bounds.is_some_and(|pill| cursor.is_over(pill)) {
                    state.scroll_to(f32::INFINITY);
                    (moved, handled) = (true, true);
                } else if let Some(position) = cursor.position_over(strip)
                    && let Some(thumb) = state.thumb(bounds)
                {
                    // A press beside the thumb moves the thumb's middle there first.
                    let grab = if thumb.contains(position) {
                        position.y - thumb.y
                    } else {
                        thumb.height / 2.0
                    };
                    state.thumb_grab = Some(grab);
                    state.scroll_to(scroll_for_thumb(state, bounds, thumb, position.y - grab));
                    (moved, handled) = (true, true);
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.thumb_grab = None;
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(grab) = state.thumb_grab
                    && let Some(thumb) = state.thumb(bounds)
                {
                    state.scroll_to(scroll_for_thumb(state, bounds, thumb, position.y - grab));
                    (moved, handled) = (true, true);
                }
            }
            _ => {}
        }

        if !handled {
            // Rows are clipped to the list: a pointer outside it is not over any of them. It
            // still has a place (levitating): a drag selecting a row's text goes on past the
            // list's edge (#946).
            let row_cursor = if cursor.is_over(bounds) {
                cursor
            } else {
                cursor.levitate()
            };
            let row_viewport = bounds.intersection(viewport).unwrap_or(bounds);
            for ((row, row_tree), row_layout) in self
                .children
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
                .skip(1)
            {
                row.as_widget_mut().update(
                    row_tree,
                    event,
                    row_layout,
                    row_cursor,
                    renderer,
                    clipboard,
                    shell,
                    &row_viewport,
                );
            }
        }

        let state = tree.state.downcast_mut::<State>();
        if !handled
            && !shell.is_event_captured()
            && let Event::Mouse(mouse::Event::WheelScrolled { delta }) = event
            && cursor.is_over(bounds)
        {
            let before = state.scroll;
            match *delta {
                mouse::ScrollDelta::Lines { y, .. } if self.smooth_wheel => {
                    state.glide.push(-y * WHEEL_LINE);
                }
                mouse::ScrollDelta::Lines { y, .. } => state.scroll_to(before - y * WHEEL_LINE),
                mouse::ScrollDelta::Pixels { y, .. } => state.scroll_to(before - y),
            }
            moved = (state.scroll - before).abs() > f32::EPSILON;
            handled = true;
        }
        // Before the reports below, so that they are about where this frame shows the list.
        if let Event::Window(iced::window::Event::RedrawRequested(now)) = event {
            let before = state.scroll;
            state.glide_on(*now);
            moved = (state.scroll - before).abs() > f32::EPSILON;
        }

        if handled {
            shell.capture_event();
        }
        if moved && let Some(memory) = &self.memory {
            memory.remember(state);
        }
        if moved {
            shell.invalidate_layout();
        }
        // Also when a glide did not move: iced sends a frame's `RedrawRequested` again after a
        // layout change, and only what the last one asked for counts.
        if moved || state.glide.is_active() {
            shell.request_redraw();
        }
        if let Some(message) = &self.on_reach_top {
            let oldest = state.rows.iter().find_map(|row| row.id);
            if state.reach_top.check(oldest, state.scroll) {
                shell.publish(message.clone());
            }
        }
        // Reported when a frame is drawn, so that it follows the layout that moved the list
        // (a scroll, new rows, another channel), and never with the event that moved it.
        if let Some(message) = &self.on_at_bottom
            && let Event::Window(iced::window::Event::RedrawRequested(_)) = event
            && let Some(at_bottom) = state.at_bottom.check(state.stick_bottom)
        {
            shell.publish(message(at_bottom));
        }
        if let Some(message) = &self.on_visible
            && let Event::Window(iced::window::Event::RedrawRequested(_)) = event
            && let Some(ids) =
                state
                    .visible
                    .check(visible_ids(&state.rows, state.viewport, state.scroll))
        {
            shell.publish(message(ids));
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
        let bounds = layout.bounds();
        let state = tree.state.downcast_ref::<State>();
        if state.thumb_grab.is_some() || cursor.is_over(scrollbar_strip(bounds)) {
            return mouse::Interaction::default();
        }
        if state.unseen
            && layout
                .children()
                .next()
                .is_some_and(|pill| cursor.is_over(pill.bounds()))
        {
            return mouse::Interaction::Pointer;
        }
        if !cursor.is_over(bounds) {
            return mouse::Interaction::default();
        }
        self.children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .skip(1)
            .map(|((row, row_tree), layout)| {
                row.as_widget()
                    .mouse_interaction(row_tree, layout, cursor, viewport, renderer)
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
        let bounds = layout.bounds();
        let Some(visible) = bounds.intersection(viewport) else {
            return;
        };
        let state = tree.state.downcast_ref::<State>();
        let row_cursor = if cursor.is_over(bounds) {
            cursor
        } else {
            mouse::Cursor::Unavailable
        };

        // The first and last row usually stick out of the list: clip them.
        renderer.with_layer(visible, |renderer| {
            for ((row, row_tree), row_layout) in self
                .children
                .iter()
                .zip(&tree.children)
                .zip(layout.children())
                .skip(1)
            {
                if row_layout.bounds().intersects(&visible) {
                    row.as_widget().draw(
                        row_tree, renderer, theme, style, row_layout, row_cursor, &visible,
                    );
                }
            }
        });

        renderer.with_layer(visible, |renderer| {
            if let Some(thumb) = state.thumb(bounds) {
                let highlighted =
                    state.thumb_grab.is_some() || cursor.is_over(scrollbar_strip(bounds));
                let colors = theme.colors();
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: thumb,
                        border: border::rounded(theme.tokens().radii.full),
                        ..renderer::Quad::default()
                    },
                    if highlighted {
                        colors.scrollbar_thumb_bg_hover
                    } else {
                        colors.scrollbar_thumb_bg
                    },
                );
            }
            if state.unseen
                && let (Some(pill), Some(pill_tree), Some(pill_layout)) = (
                    self.children.first(),
                    tree.children.first(),
                    layout.children().next(),
                )
            {
                pill.as_widget().draw(
                    pill_tree,
                    renderer,
                    theme,
                    style,
                    pill_layout,
                    cursor,
                    &visible,
                );
            }
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        overlay::from_children(
            &mut self.children,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// The scroll offset that puts the top of the thumb at `thumb_top` (a window coordinate).
fn scroll_for_thumb(state: &State, bounds: Rectangle, thumb: Rectangle, thumb_top: f32) -> f32 {
    let travel = bounds.height - thumb.height;
    if travel <= 0.0 {
        return 0.0;
    }
    let max = max_scroll(&state.heights(), bounds.height);
    ((thumb_top - bounds.y) / travel).clamp(0.0, 1.0) * max
}

impl<'a, Message: Clone + 'a> From<MessageList<'a, Message>> for Element<'a, Message> {
    fn from(list: MessageList<'a, Message>) -> Self {
        Element::new(list)
    }
}

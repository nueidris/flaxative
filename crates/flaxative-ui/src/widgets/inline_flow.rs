//! A paragraph of text runs and fixed boxes on shared lines: what iced's `rich_text` cannot
//! do, an image (an emoji) inside text (Text chat spec §7).
//!
//! ```text
//! InlineFlow::new(vec![
//!     Run::text("nice ", FONT_SANS, 16.0),
//!     Run::boxed(24.0, 24.0, 6.4, emoji),
//!     Run::Break,
//! ])
//! .line_height(22.0)
//! ```
//!
//! Lines break at word boundaries (after white space, and between CJK characters); a word
//! wider than the line is cut where it overflows, as `overflow-wrap: break-word` does. Boxes
//! sit on the text's baseline, their bottom `baseline_shift` under it (`vertical-align`), and
//! a line grows to hold them. Words are measured once and the layout is kept per width
//! ([`LayoutCache`]): resizing only re-places words.
//!
//! With [`InlineFlow::selectable`] the paragraph is one block of a message's text selection
//! (#946, [`text_selection`]): a press on its text starts a selection, a drag extends it,
//! and the selected characters are drawn in the selection colour behind the glyphs. A press
//! on a clickable run (a link, a mention, a spoiler) then acts on the release, and selects
//! instead when it drags. Hit-testing and the highlight use the layout the widget already
//! keeps.
//!
//! Right-to-left text (#295): a paragraph with Hebrew, Arabic or another right-to-left
//! script is laid out word by word, then each line's words and boxes are put in display
//! order by the Unicode bidi algorithm on a left-to-right paragraph, as the browser draws the
//! original's message text (`.markup` has no `dir`): right-to-left words read from right to
//! left, a box (an emoji) or a space between two of them goes with them, numbers keep their
//! digits' order. A word's own glyphs are shaped by cosmic-text. See [`reorder_bidi`].

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::text::{self as core_text, Paragraph as _, Renderer as _};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget};
use iced::alignment;
use iced::widget::text::{Alignment, LineHeight, Shaping, Wrapping};
use iced::{
    Border, Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Size, Vector, mouse,
};

use crate::theme::{Theme, user_fonts};
use crate::widgets::text_selection::{self, Gesture, Leaf, Release, TextPos};

type Renderer = iced::Renderer;
type Paragraph = <Renderer as core_text::Renderer>::Paragraph;

/// A filled, rounded box behind a text run (a mention pill, inline code).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pill {
    pub color: Color,
    pub radius: f32,
    /// Horizontal padding on both sides, inside the fill.
    pub padding: f32,
}

/// One piece of a paragraph.
pub enum Run<'a, Message> {
    /// Text in one style.
    Text {
        text: String,
        font: Font,
        size: f32,
        /// `None`: the surrounding text colour.
        color: Option<Color>,
        background: Option<Pill>,
        underline: bool,
        strikethrough: bool,
        /// Published when the run is clicked (a link, a spoiler).
        on_press: Option<Message>,
        /// Published, with the pointer's window position, when the run is right-pressed (a
        /// user mention opens the user's menu).
        on_right_press: Option<Box<dyn Fn(Point) -> Message + 'a>>,
        /// Published, with the clicked piece's bounds in window coordinates, when the run is
        /// clicked and has no [`on_press`](Run::Text::on_press) (a user mention opens the
        /// user's profile popout next to it, Daily use 38).
        on_click: Option<Box<dyn Fn(Rectangle) -> Message + 'a>>,
    },
    /// A fixed box drawn by `content`, its bottom `baseline_shift` under the baseline.
    Box {
        width: f32,
        height: f32,
        baseline_shift: f32,
        content: Element<'a, Message, Theme>,
        /// As a text run's: published, with the pointer's window position, when the box is
        /// right-pressed (a user mention drawn as a box, its name's emoji as images, #1566).
        on_right_press: Option<Box<dyn Fn(Point) -> Message + 'a>>,
        /// As a text run's: published, with the box's bounds in window coordinates, when the
        /// box is clicked (that mention's profile popout).
        on_click: Option<Box<dyn Fn(Rectangle) -> Message + 'a>>,
    },
    /// A line break.
    Break,
}

impl<'a, Message> Run<'a, Message> {
    /// A fixed box drawn by `content`, its bottom `baseline_shift` under the baseline, that
    /// does nothing when pressed.
    pub fn boxed(
        width: f32,
        height: f32,
        baseline_shift: f32,
        content: impl Into<Element<'a, Message, Theme>>,
    ) -> Self {
        Self::Box {
            width,
            height,
            baseline_shift,
            content: content.into(),
            on_right_press: None,
            on_click: None,
        }
    }

    /// A text run in the surrounding colour, with no decoration.
    pub fn text(text: impl Into<String>, font: Font, size: f32) -> Self {
        Self::Text {
            text: text.into(),
            font,
            size,
            color: None,
            background: None,
            underline: false,
            strikethrough: false,
            on_press: None,
            on_right_press: None,
            on_click: None,
        }
    }

    /// What layout needs to know of the run.
    #[must_use]
    pub fn shape(&self) -> Shape<'_> {
        match self {
            Self::Text {
                text,
                font,
                size,
                background,
                ..
            } => Shape::Text {
                text,
                font: *font,
                size: *size,
                padding: background.map_or(0.0, |pill| pill.padding),
            },
            Self::Box {
                width,
                height,
                baseline_shift,
                ..
            } => Shape::Box {
                width: *width,
                height: *height,
                baseline_shift: *baseline_shift,
            },
            Self::Break => Shape::Break,
        }
    }
}

/// A run as layout sees it. A text run with padding (a pill) is never broken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape<'s> {
    Text {
        text: &'s str,
        font: Font,
        size: f32,
        padding: f32,
    },
    Box {
        width: f32,
        height: f32,
        baseline_shift: f32,
    },
    Break,
}

/// What a fragment is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FragmentKind {
    Text,
    Box,
}

/// A run's piece on one line.
#[derive(Clone, Debug, PartialEq)]
pub struct Fragment {
    /// Index of the run.
    pub run: usize,
    pub kind: FragmentKind,
    /// The bytes of the run's text on this line (empty for a box).
    pub range: Range<usize>,
    /// Text: its line box (line height high, drawn from the top); box: the box.
    pub bounds: Rectangle,
    /// Text: where the glyphs start, after the pill's padding.
    pub inset: f32,
    pub line: usize,
}

/// A laid-out paragraph.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowLayout {
    pub fragments: Vec<Fragment>,
    pub size: Size,
    pub lines: usize,
}

/// Where the baseline sits in a line box `line_height` high holding text of `size`: the
/// glyphs are centred in the line box as cosmic-text does, with the ascent and descent of the
/// UI fonts (about 0.97 and 0.24 em).
#[must_use]
pub fn baseline_offset(line_height: f32, size: f32) -> f32 {
    line_height / 2.0 + 0.363 * size
}

/// Measures the advance of `text` in `font` at `size`.
pub type Measure<'m> = dyn FnMut(&str, Font, f32) -> f32 + 'm;

/// Whether a line may break before and after `c` (ideographs and kana).
fn breaks_around(c: char) -> bool {
    matches!(c as u32,
        0x2E80..=0x2FFF
        | 0x3040..=0x30FF
        | 0x3100..=0x31FF
        | 0x3400..=0x4DBF
        | 0x4E00..=0x9FFF
        | 0xF900..=0xFAFF
        | 0xFF00..=0xFFEF
        | 0x20000..=0x3FFFF)
}

/// The words of a line of text (no newline in it): `(word, trailing white space)` byte
/// ranges. A CJK character is a word of its own.
fn words(text: &str) -> Vec<(Range<usize>, Range<usize>)> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let end = i + c.len_utf8();
        let next = chars.peek().map(|(_, c)| *c);
        let word_ends = match next {
            None => true,
            Some(next) => {
                (c.is_whitespace() != next.is_whitespace())
                    || breaks_around(c)
                    || (breaks_around(next) && !c.is_whitespace())
            }
        };
        if word_ends {
            // Swallow the white space that follows.
            let mut ws_end = end;
            while let Some((j, w)) = chars.peek().copied() {
                if w.is_whitespace() {
                    ws_end = j + w.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            let word_end = text[start..end]
                .char_indices()
                .rev()
                .find(|(_, c)| !c.is_whitespace())
                .map_or(start, |(k, c)| start + k + c.len_utf8());
            out.push((start..word_end, word_end..ws_end));
            start = ws_end;
        }
    }
    out
}

/// Measured widths, by text, font and size.
#[derive(Debug, Default)]
struct Widths {
    known: HashMap<(String, Font, u32), f32>,
}

impl Widths {
    fn get(&mut self, text: &str, font: Font, size: f32, measure: &mut Measure<'_>) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        let key = (text.to_owned(), font, size.to_bits());
        if let Some(width) = self.known.get(&key) {
            return *width;
        }
        let width = measure(text, font, size);
        self.known.insert(key, width);
        width
    }
}

/// An item placed on a line before the line's height is known.
struct Placed {
    run: usize,
    kind: FragmentKind,
    range: Range<usize>,
    x: f32,
    width: f32,
    inset: f32,
    /// Above and below the baseline.
    ascent: f32,
    descent: f32,
}

struct Lines {
    /// Every word and space is a fragment of its own (a paragraph with right-to-left text,
    /// whose words [`reorder_bidi`] moves).
    split: bool,
    max_width: f32,
    line_height: f32,
    strut: (f32, f32),
    current: Vec<Placed>,
    x: f32,
    done: Vec<Vec<Placed>>,
}

impl Lines {
    fn new(max_width: f32, line_height: f32, base_size: f32) -> Self {
        let ascent = baseline_offset(line_height, base_size);
        Self {
            split: false,
            max_width,
            line_height,
            strut: (ascent, line_height - ascent),
            current: Vec::new(),
            x: 0.0,
            done: Vec::new(),
        }
    }

    fn finish(&mut self) {
        self.done.push(std::mem::take(&mut self.current));
        self.x = 0.0;
    }

    /// Room for `width` more on this line, or a fresh line (an item is never alone on a line
    /// it does not fit; it overflows instead).
    fn make_room(&mut self, width: f32) {
        if self.x > 0.0 && self.x + width > self.max_width + 0.01 {
            self.finish();
        }
    }

    fn text_metrics(&self, size: f32) -> (f32, f32) {
        let ascent = baseline_offset(self.line_height, size);
        (ascent, self.line_height - ascent)
    }

    /// Appends text to the current line, extending the run's last fragment there.
    fn push_text(&mut self, run: usize, range: Range<usize>, width: f32, size: f32, inset: f32) {
        if let Some(last) = self.current.last_mut().filter(|_| !self.split)
            && last.run == run
            && last.kind == FragmentKind::Text
            && last.range.end == range.start
        {
            last.range.end = range.end;
            last.width += width;
            self.x += width;
            return;
        }
        let (ascent, descent) = self.text_metrics(size);
        self.current.push(Placed {
            run,
            kind: FragmentKind::Text,
            range,
            x: self.x,
            width,
            inset,
            ascent,
            descent,
        });
        self.x += width;
    }

    fn into_layout(mut self) -> FlowLayout {
        if !self.current.is_empty() || self.done.is_empty() {
            self.finish();
        }
        let mut fragments = Vec::new();
        let mut y = 0.0f32;
        let mut width = 0.0f32;
        let lines = self.done.len();
        for (line, items) in self.done.into_iter().enumerate() {
            let ascent = items.iter().map(|p| p.ascent).fold(self.strut.0, f32::max);
            let descent = items.iter().map(|p| p.descent).fold(self.strut.1, f32::max);
            for item in items {
                let (top, height) = match item.kind {
                    FragmentKind::Text => (y + ascent - item.ascent, self.line_height),
                    FragmentKind::Box => (y + ascent - item.ascent, item.ascent + item.descent),
                };
                width = width.max(item.x + item.width);
                fragments.push(Fragment {
                    run: item.run,
                    kind: item.kind,
                    range: item.range,
                    bounds: Rectangle {
                        x: item.x,
                        y: top,
                        width: item.width,
                        height,
                    },
                    inset: item.inset,
                    line,
                });
            }
            y += ascent + descent;
        }
        FlowLayout {
            fragments,
            size: Size::new(width, y),
            lines,
        }
    }
}

/// Lays `shapes` out in lines at most `max_width` wide. `line_height` is the height of a
/// line of text and `base_size` the size of the paragraph's text (the strut every line has).
pub fn layout(
    shapes: &[Shape<'_>],
    max_width: f32,
    line_height: f32,
    base_size: f32,
    measure: &mut Measure<'_>,
) -> FlowLayout {
    layout_with(
        shapes,
        max_width,
        line_height,
        base_size,
        measure,
        &mut Widths::default(),
    )
}

fn layout_with(
    shapes: &[Shape<'_>],
    max_width: f32,
    line_height: f32,
    base_size: f32,
    measure: &mut Measure<'_>,
    widths: &mut Widths,
) -> FlowLayout {
    let mut lines = Lines::new(max_width.max(1.0), line_height, base_size);
    let bidi = shapes
        .iter()
        .any(|shape| matches!(shape, Shape::Text { text, .. } if text.chars().any(is_rtl)));
    lines.split = bidi;
    for (run, shape) in shapes.iter().enumerate() {
        match *shape {
            Shape::Break => lines.finish(),
            Shape::Box {
                width,
                height,
                baseline_shift,
            } => {
                lines.make_room(width);
                lines.current.push(Placed {
                    run,
                    kind: FragmentKind::Box,
                    range: 0..0,
                    x: lines.x,
                    width,
                    inset: 0.0,
                    ascent: height - baseline_shift,
                    descent: baseline_shift,
                });
                lines.x += width;
            }
            Shape::Text {
                text,
                font,
                size,
                padding,
            } if padding > 0.0 => {
                // A pill: one piece with its padding on both sides.
                let width = widths.get(text, font, size, measure) + 2.0 * padding;
                lines.make_room(width);
                lines.push_text(run, 0..text.len(), width, size, padding);
            }
            Shape::Text {
                text, font, size, ..
            } => {
                let mut offset = 0;
                for (index, line) in text.split('\n').enumerate() {
                    if index > 0 {
                        lines.finish();
                    }
                    for (word, space) in words(line) {
                        let word = word.start + offset..word.end + offset;
                        let space = space.start + offset..space.end + offset;
                        place_word(
                            &mut lines, run, text, word, space, font, size, measure, widths,
                        );
                    }
                    offset += line.len() + 1;
                }
            }
        }
    }
    let mut layout = lines.into_layout();
    if bidi {
        reorder_bidi(&mut layout, shapes);
    }
    layout
}

/// Characters of right-to-left scripts (Hebrew, Arabic, Syriac, Thaana, N'Ko, …): the bidi
/// classes R and AL.
#[must_use]
pub fn is_rtl(c: char) -> bool {
    matches!(c as u32,
        0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
}

/// A fragment's bidi class, as far as ordering words needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    /// Left-to-right letters.
    L,
    /// Right-to-left letters.
    R,
    /// A number (European or Arabic digits, no letter before them).
    Number,
    /// White space, punctuation, symbols, emoji and other boxes.
    Neutral,
}

/// The class of a fragment's text: that of its first strong character, else a number when
/// it has digits, else neutral.
fn class_of(text: &str) -> Class {
    let mut digits = false;
    for c in text.chars() {
        if is_rtl(c) {
            return Class::R;
        }
        if c.is_numeric() {
            digits = true;
        } else if c.is_alphabetic() {
            return Class::L;
        }
    }
    if digits {
        Class::Number
    } else {
        Class::Neutral
    }
}

/// Puts each line of `layout` (its fragments in the paragraph's order) in display order by
/// the Unicode bidi algorithm (UAX #9) on a paragraph of level 0, the browser's for a
/// left-to-right page, at the granularity of the fragments (words, spaces, boxes):
///
/// - W7: a number after left-to-right letters (or at the start) is left-to-right;
/// - N1, N2: neutrals between two right-to-left sides (a number counting as one) are
///   right-to-left, all others left-to-right;
/// - I1: right-to-left at level 1, numbers at level 2;
/// - L1: white space at the end of a line back to level 0;
/// - L2: from the highest level down to 1, each run of fragments at that level or above is
///   reversed; the line's fragments then stand side by side from its start.
fn reorder_bidi(layout: &mut FlowLayout, shapes: &[Shape<'_>]) {
    let classes: Vec<Class> = layout
        .fragments
        .iter()
        .map(|fragment| match (fragment.kind, shapes.get(fragment.run)) {
            (FragmentKind::Text, Some(Shape::Text { text, .. })) => {
                class_of(text.get(fragment.range.clone()).unwrap_or_default())
            }
            _ => Class::Neutral,
        })
        .collect();
    // W7: a number preceded by left-to-right letters (or nothing strong) is left-to-right.
    let mut resolved = classes.clone();
    let mut last_strong = Class::L;
    for class in &mut resolved {
        match *class {
            Class::L | Class::R => last_strong = *class,
            Class::Number if last_strong == Class::L => *class = Class::L,
            _ => {}
        }
    }
    // N1, N2: a run of neutrals takes the direction of its sides when they agree (numbers
    // count as right-to-left), else the paragraph's (left-to-right).
    let direction = |class: Class| match class {
        Class::L => Some(Class::L),
        Class::R | Class::Number => Some(Class::R),
        Class::Neutral => None,
    };
    let mut at = 0;
    while at < resolved.len() {
        if resolved[at] != Class::Neutral {
            at += 1;
            continue;
        }
        let end = (at..resolved.len())
            .find(|&i| resolved[i] != Class::Neutral)
            .unwrap_or(resolved.len());
        let before = at
            .checked_sub(1)
            .and_then(|i| direction(resolved[i]))
            .unwrap_or(Class::L);
        let after = resolved
            .get(end)
            .and_then(|class| direction(*class))
            .unwrap_or(Class::L);
        let side = if before == after { before } else { Class::L };
        for class in &mut resolved[at..end] {
            *class = side;
        }
        at = end;
    }
    // I1: the levels on a level 0 paragraph.
    let mut levels: Vec<u8> = resolved
        .iter()
        .map(|class| match class {
            Class::L | Class::Neutral => 0,
            Class::R => 1,
            Class::Number => 2,
        })
        .collect();
    // L1 and L2, line by line.
    let mut start = 0;
    while start < layout.fragments.len() {
        let line = layout.fragments[start].line;
        let end = (start..layout.fragments.len())
            .find(|&i| layout.fragments[i].line != line)
            .unwrap_or(layout.fragments.len());
        // L1: the line's trailing white space.
        for i in (start..end).rev() {
            let fragment = &layout.fragments[i];
            let blank = fragment.kind == FragmentKind::Text
                && matches!(shapes.get(fragment.run), Some(Shape::Text { text, .. })
                    if text.get(fragment.range.clone()).is_some_and(|piece| piece.trim().is_empty()));
            if !blank {
                break;
            }
            levels[i] = 0;
        }
        let mut order: Vec<usize> = (start..end).collect();
        let highest = levels[start..end].iter().copied().max().unwrap_or(0);
        for level in (1..=highest).rev() {
            let mut i = 0;
            while i < order.len() {
                if levels[order[i]] < level {
                    i += 1;
                    continue;
                }
                let run_end = (i..order.len())
                    .find(|&j| levels[order[j]] < level)
                    .unwrap_or(order.len());
                order[i..run_end].reverse();
                i = run_end;
            }
        }
        if highest > 0 {
            let origin = layout.fragments[start..end]
                .iter()
                .map(|fragment| fragment.bounds.x)
                .fold(f32::INFINITY, f32::min);
            let mut x = if origin.is_finite() { origin } else { 0.0 };
            // The fragments stay in the paragraph's order (selection and hit-testing walk
            // them so); only their places change.
            let mut places = vec![0.0f32; end - start];
            for index in order {
                places[index - start] = x;
                x += layout.fragments[index].bounds.width;
            }
            for (fragment, place) in layout.fragments[start..end].iter_mut().zip(places) {
                fragment.bounds.x = place;
            }
        }
        start = end;
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "one word of one run, with its context"
)]
fn place_word(
    lines: &mut Lines,
    run: usize,
    text: &str,
    mut word: Range<usize>,
    space: Range<usize>,
    font: Font,
    size: f32,
    measure: &mut Measure<'_>,
    widths: &mut Widths,
) {
    let space_width = |widths: &mut Widths, measure: &mut Measure<'_>| {
        let count = text[space.clone()].chars().count() as f32;
        count * widths.get(" ", font, size, measure)
    };
    let mut width = widths.get(&text[word.clone()], font, size, measure);
    lines.make_room(width);
    // Too wide even for a line of its own: cut it where it overflows.
    while width > lines.max_width - lines.x + 0.01 && word.len() > 1 {
        let room = lines.max_width - lines.x;
        let piece = &text[word.clone()];
        let bounds: Vec<usize> = piece
            .char_indices()
            .map(|(i, _)| i)
            .skip(1)
            .chain(std::iter::once(piece.len()))
            .collect();
        // The longest prefix that fits, at least one character.
        let (mut lo, mut hi) = (0usize, bounds.len() - 1);
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if measure(&piece[..bounds[mid]], font, size) <= room + 0.01 {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let cut = bounds[lo];
        if cut == piece.len() {
            break;
        }
        let head = word.start..word.start + cut;
        let head_width = measure(&text[head.clone()], font, size);
        lines.push_text(run, head, head_width, size, 0.0);
        lines.finish();
        word.start += cut;
        width = widths.get(&text[word.clone()], font, size, measure);
    }
    lines.push_text(run, word.clone(), width, size, 0.0);
    if !space.is_empty() {
        let width = space_width(widths, measure);
        lines.push_text(run, space, width, size, 0.0);
    }
}

/// The layout of one paragraph kept per width, and its words' widths kept across widths.
#[derive(Debug, Default)]
pub struct LayoutCache {
    widths: Widths,
    width: Option<u32>,
    layout: FlowLayout,
    computations: usize,
}

impl LayoutCache {
    /// The layout at `max_width`; computed only when the width changed since the last call.
    /// The caller clears the cache when the shapes change.
    pub fn layout(
        &mut self,
        shapes: &[Shape<'_>],
        max_width: f32,
        line_height: f32,
        base_size: f32,
        measure: &mut Measure<'_>,
    ) -> &FlowLayout {
        let key = max_width.to_bits();
        if self.width != Some(key) {
            self.layout = layout_with(
                shapes,
                max_width,
                line_height,
                base_size,
                measure,
                &mut self.widths,
            );
            self.width = Some(key);
            self.computations += 1;
        }
        &self.layout
    }

    /// How many layouts were computed.
    #[must_use]
    pub fn computations(&self) -> usize {
        self.computations
    }

    /// Forgets everything (the runs changed).
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// A paragraph of [`Run`]s.
pub struct InlineFlow<'a, Message> {
    runs: Vec<Run<'a, Message>>,
    /// The boxes' contents, in run order (taken out of the runs for the widget tree).
    boxes: Vec<Element<'a, Message, Theme>>,
    line_height: f32,
    size: f32,
    width: Length,
    selection: Option<Selection<'a, Message>>,
}

/// The paragraph as a block of a message's selection ([`InlineFlow::selectable`]).
struct Selection<'a, Message> {
    leaf: Leaf,
    /// Where each run starts in the block's displayed text, in characters, and (last) the
    /// block's length.
    starts: Vec<usize>,
    on_select: Box<dyn Fn(text_selection::Event) -> Message + 'a>,
}

impl<'a, Message> InlineFlow<'a, Message> {
    /// A paragraph of `runs`, 22 px lines of 16 px text, as wide as it may be.
    #[must_use]
    pub fn new(runs: Vec<Run<'a, Message>>) -> Self {
        let mut boxes = Vec::new();
        let runs = runs
            .into_iter()
            .map(|run| match run {
                Run::Box {
                    width,
                    height,
                    baseline_shift,
                    content,
                    on_right_press,
                    on_click,
                } => {
                    boxes.push(content);
                    Run::Box {
                        width,
                        height,
                        baseline_shift,
                        content: Element::new(iced::widget::Space::new()),
                        on_right_press,
                        on_click,
                    }
                }
                other => other,
            })
            .collect();
        Self {
            runs,
            boxes,
            line_height: 22.0,
            size: 16.0,
            width: Length::Fill,
            selection: None,
        }
    }

    /// Makes the paragraph block `leaf.block` of a message's selection. `run_chars` is how
    /// many characters of the block's displayed text each run stands for (a box, its
    /// emoji's text); `on_select` wraps what the paragraph reports.
    #[must_use]
    pub fn selectable(
        mut self,
        leaf: Leaf,
        run_chars: &[usize],
        on_select: impl Fn(text_selection::Event) -> Message + 'a,
    ) -> Self {
        let mut starts = Vec::with_capacity(run_chars.len() + 1);
        let mut at = 0;
        for chars in run_chars {
            starts.push(at);
            at += chars;
        }
        starts.push(at);
        self.selection = Some(Selection {
            leaf,
            starts,
            on_select: Box::new(on_select),
        });
        self
    }

    /// The height of a line of text.
    #[must_use]
    pub fn line_height(mut self, line_height: f32) -> Self {
        self.line_height = line_height;
        self
    }

    /// The size of the paragraph's text (sets the line's strut).
    #[must_use]
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    #[must_use]
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    fn shapes(&self) -> Vec<Shape<'_>> {
        self.runs.iter().map(Run::shape).collect()
    }

    fn key(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        user_fonts::generation().hash(&mut hasher);
        self.line_height.to_bits().hash(&mut hasher);
        self.size.to_bits().hash(&mut hasher);
        for shape in self.shapes() {
            match shape {
                Shape::Text {
                    text,
                    font,
                    size,
                    padding,
                } => {
                    0u8.hash(&mut hasher);
                    text.hash(&mut hasher);
                    font.hash(&mut hasher);
                    size.to_bits().hash(&mut hasher);
                    padding.to_bits().hash(&mut hasher);
                }
                Shape::Box {
                    width,
                    height,
                    baseline_shift,
                } => {
                    1u8.hash(&mut hasher);
                    width.to_bits().hash(&mut hasher);
                    height.to_bits().hash(&mut hasher);
                    baseline_shift.to_bits().hash(&mut hasher);
                }
                Shape::Break => 2u8.hash(&mut hasher),
            }
        }
        hasher.finish()
    }
}

/// What the widget keeps between frames.
#[derive(Default)]
struct State {
    key: u64,
    cache: LayoutCache,
    /// The computation the paragraphs were built for.
    built: usize,
    /// One per fragment; `None` for boxes.
    paragraphs: Vec<Option<Paragraph>>,
    /// The pointer's window position minus the position iced reports, from the last move:
    /// inside a scrollable the cursor is in content coordinates, and a right press is
    /// reported in the window's (as `message_actions::row_input` does).
    offset: Vector,
    /// Presses and drags, when the paragraph is selectable.
    gesture: Gesture,
}

fn paragraph(text: &str, font: Font, size: f32, line_height: f32) -> Paragraph {
    Paragraph::with_text(core_text::Text {
        content: text,
        bounds: Size::INFINITE,
        size: Pixels(size),
        line_height: LineHeight::Absolute(Pixels(line_height)),
        font,
        // Left, not the default: a right-to-left word would be aligned to the right of the
        // unbounded width (#295).
        align_x: Alignment::Left,
        align_y: alignment::Vertical::Top,
        shaping: Shaping::Advanced,
        wrapping: Wrapping::None,
    })
}

/// `pieces` (text and font) as one wrapped paragraph `width` wide, cut to at most `lines`
/// lines with an ellipsis after the last piece's longest prefix that fits
/// (`-webkit-line-clamp`); unchanged when it fits. Only the last piece is cut.
#[must_use]
pub fn clamp_lines(
    pieces: &[(&str, Font)],
    size: f32,
    line_height: f32,
    width: f32,
    lines: usize,
) -> String {
    let Some(((last, last_font), head)) = pieces.split_last() else {
        return String::new();
    };
    #[expect(clippy::cast_precision_loss, reason = "a few lines")]
    let room = line_height * lines as f32 + line_height / 2.0;
    let height = |tail: &str| {
        let spans: Vec<core_text::Span<'_, (), Font>> = head
            .iter()
            .map(|(text, font)| core_text::Span::new(*text).font(*font))
            .chain([core_text::Span::new(tail).font(*last_font)])
            .collect();
        Paragraph::with_spans::<()>(core_text::Text {
            content: &spans,
            bounds: Size::new(width.max(1.0), f32::INFINITY),
            size: Pixels(size),
            line_height: LineHeight::Absolute(Pixels(line_height)),
            font: *last_font,
            align_x: Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: Shaping::Advanced,
            wrapping: crate::theme::TEXT_WRAPPING,
        })
        .min_bounds()
        .height
    };
    if height(last) <= room {
        return (*last).to_owned();
    }
    let ends: Vec<usize> = last
        .char_indices()
        .map(|(index, _)| index)
        .skip(1)
        .chain([last.len()])
        .collect();
    let cut = |end: usize| format!("{}\u{2026}", last[..end].trim_end());
    let fits = ends.partition_point(|&end| height(&cut(end)) <= room);
    match fits {
        0 => "\u{2026}".to_owned(),
        fits => cut(ends[fits - 1]),
    }
}

/// The advance of `text` as iced draws it.
#[must_use]
pub fn measure_text(text: &str, font: Font, size: f32) -> f32 {
    paragraph(text, font, size, size).min_bounds().width
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for InlineFlow<'_, Message> {
    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Shrink)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.boxes.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.boxes);
        let key = self.key();
        let state = tree.state.downcast_mut::<State>();
        if state.key != key {
            state.key = key;
            state.cache.clear();
            state.built = 0;
            state.paragraphs.clear();
        }
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let limits = limits.width(self.width);
        let max_width = limits.max().width;
        let shapes: Vec<Shape<'_>> = self.runs.iter().map(Run::shape).collect();
        let state = tree.state.downcast_mut::<State>();
        let flow = state
            .cache
            .layout(
                &shapes,
                max_width,
                self.line_height,
                self.size,
                &mut measure_text,
            )
            .clone();
        if state.built != state.cache.computations() {
            state.paragraphs = flow
                .fragments
                .iter()
                .map(|fragment| match shapes[fragment.run] {
                    Shape::Text {
                        text, font, size, ..
                    } if fragment.kind == FragmentKind::Text => Some(paragraph(
                        text[fragment.range.clone()].trim_end_matches(char::is_whitespace),
                        font,
                        size,
                        self.line_height,
                    )),
                    _ => None,
                })
                .collect();
            state.built = state.cache.computations();
        }

        let mut children = Vec::with_capacity(self.boxes.len());
        let mut boxes = self.boxes.iter_mut().zip(tree.children.iter_mut());
        let mut box_runs = self
            .runs
            .iter()
            .enumerate()
            .filter(|(_, run)| matches!(run, Run::Box { .. }))
            .map(|(index, _)| index);
        // Boxes are laid out in run order; a run has one fragment.
        let positions: HashMap<usize, Rectangle> = flow
            .fragments
            .iter()
            .filter(|f| f.kind == FragmentKind::Box)
            .map(|f| (f.run, f.bounds))
            .collect();
        for run in box_runs.by_ref() {
            let Some((content, child)) = boxes.next() else {
                break;
            };
            let bounds = positions.get(&run).copied().unwrap_or_default();
            let node = content
                .as_widget_mut()
                .layout(
                    child,
                    renderer,
                    &layout::Limits::new(Size::ZERO, bounds.size()),
                )
                .move_to(bounds.position());
            children.push(node);
        }
        let size = limits.resolve(self.width, Length::Shrink, flow.size);
        layout::Node::with_children(Size::new(size.width, flow.size.height), children)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let origin = layout.bounds().position();
        let offset = Vector::new(origin.x, origin.y);
        let flow = &state.cache.layout;
        for (fragment, paragraph) in flow.fragments.iter().zip(&state.paragraphs) {
            let (
                Some(paragraph),
                Run::Text {
                    size,
                    color,
                    background,
                    underline,
                    strikethrough,
                    ..
                },
            ) = (paragraph, &self.runs[fragment.run])
            else {
                continue;
            };
            let bounds = fragment.bounds + offset;
            if !bounds.intersects(viewport) {
                continue;
            }
            let color = color.unwrap_or(style.text_color);
            let baseline = bounds.y + baseline_offset(self.line_height, *size);
            if let Some(pill) = background {
                // The fill covers the glyphs' em box plus a little, not the whole line.
                let height = (size * 1.25).min(bounds.height);
                renderer.fill_quad(
                    Quad {
                        bounds: Rectangle {
                            x: bounds.x,
                            y: baseline - size * 0.97 - (height - size * 1.21) / 2.0,
                            width: bounds.width,
                            height,
                        },
                        border: Border::default().rounded(theme.corner(pill.radius)),
                        ..Quad::default()
                    },
                    pill.color,
                );
            }
            renderer.fill_paragraph(
                paragraph,
                Point::new(bounds.x + fragment.inset, bounds.y),
                color,
                *viewport,
            );
            let text_width = paragraph.min_bounds().width;
            let mut line = |y: f32| {
                renderer.fill_quad(
                    Quad {
                        bounds: Rectangle {
                            x: bounds.x + fragment.inset,
                            y,
                            width: text_width,
                            height: 1.0,
                        },
                        ..Quad::default()
                    },
                    color,
                );
            };
            if *underline {
                line(baseline + 1.5);
            }
            if *strikethrough {
                line(baseline - size * 0.3);
            }
        }
        // The selection: over the pills, under the glyphs and the emoji (a layer draws its
        // quads before its text and images).
        for bounds in self.highlights(state) {
            text_selection::highlight(renderer, theme, bounds + offset);
        }
        for ((content, child), child_layout) in
            self.boxes.iter().zip(&tree.children).zip(layout.children())
        {
            content.as_widget().draw(
                child,
                renderer,
                theme,
                style,
                child_layout,
                cursor,
                viewport,
            );
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        for ((content, child), child_layout) in self
            .boxes
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            content.as_widget_mut().update(
                child,
                event,
                child_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
        if let Event::Mouse(mouse::Event::CursorMoved { position }) = event
            && let Some(local) = cursor.position()
        {
            tree.state.downcast_mut::<State>().offset = *position - local;
        }
        if let Some(selection) = &self.selection {
            let bounds = layout.bounds();
            match event {
                Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                    let state = tree.state.downcast_mut::<State>();
                    let len = selection.starts.last().copied().unwrap_or_default();
                    let hit = |at: Point| {
                        self.hit(
                            &state.cache.layout,
                            &state.paragraphs,
                            selection,
                            Point::new(at.x - bounds.x, at.y - bounds.y),
                        )
                    };
                    let events = state.gesture.moved(
                        &selection.leaf,
                        cursor.land().position(),
                        bounds,
                        len,
                        &hit,
                    );
                    for event in events {
                        shell.publish((selection.on_select)(event));
                    }
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    let release = tree.state.downcast_mut::<State>().gesture.release();
                    // A press on a link that did not move: the link acts now.
                    if let Release::Click(at) = release
                        && let Some(message) =
                            self.pressed(tree, layout, mouse::Cursor::Available(at))
                    {
                        shell.publish(message);
                    }
                }
                _ => {}
            }
        }
        if shell.is_event_captured() {
            return;
        }
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event {
            match &self.selection {
                Some(selection) => {
                    if let Some(at) = cursor.position_over(layout.bounds()) {
                        let on_link = self.pressed(tree, layout, cursor).is_some();
                        let origin = layout.bounds().position();
                        let state = tree.state.downcast_mut::<State>();
                        let offset = self.hit(
                            &state.cache.layout,
                            &state.paragraphs,
                            selection,
                            Point::new(at.x - origin.x, at.y - origin.y),
                        );
                        let pos = TextPos::new(selection.leaf.block, offset);
                        if let Some(event) = state.gesture.press(at, pos, on_link) {
                            shell.publish((selection.on_select)(event));
                        }
                        if on_link {
                            shell.capture_event();
                        }
                    }
                }
                None => {
                    if let Some(message) = self.pressed(tree, layout, cursor) {
                        shell.publish(message);
                        shell.capture_event();
                    }
                }
            }
        }
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event
            && let Some(message) = self.right_pressed(tree, layout, cursor)
        {
            shell.publish(message);
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if self.pressed(tree, layout, cursor).is_some() {
            return mouse::Interaction::Pointer;
        }
        let inner = self
            .boxes
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((content, child), child_layout)| {
                content.as_widget().mouse_interaction(
                    child,
                    child_layout,
                    cursor,
                    viewport,
                    renderer,
                )
            })
            .max()
            .unwrap_or_default();
        // Selectable text has the text cursor.
        if inner == mouse::Interaction::None
            && self.selection.is_some()
            && let Some(position) = cursor.position_in(layout.bounds())
            && tree
                .state
                .downcast_ref::<State>()
                .cache
                .layout
                .fragments
                .iter()
                .any(|fragment| fragment.bounds.contains(position))
        {
            return mouse::Interaction::Text;
        }
        inner
    }
}

impl<Message> InlineFlow<'_, Message> {
    /// Where fragment `fragment` starts and ends in the block's text, in characters.
    fn fragment_chars(
        &self,
        fragment: &Fragment,
        selection: &Selection<'_, Message>,
    ) -> Range<usize> {
        let start = selection
            .starts
            .get(fragment.run)
            .copied()
            .unwrap_or_default();
        match (&self.runs[fragment.run], fragment.kind) {
            (Run::Text { text, .. }, FragmentKind::Text) => {
                start + text_selection::chars_before(text, fragment.range.start)
                    ..start + text_selection::chars_before(text, fragment.range.end)
            }
            _ => {
                start
                    ..selection
                        .starts
                        .get(fragment.run + 1)
                        .copied()
                        .unwrap_or(start)
            }
        }
    }

    /// The character offset in the block of `local` (relative to the paragraph's top left),
    /// clamped into it: the nearest line, then the nearest place on it.
    fn hit(
        &self,
        flow: &FlowLayout,
        paragraphs: &[Option<Paragraph>],
        selection: &Selection<'_, Message>,
        local: Point,
    ) -> usize {
        let bands = line_bands(flow);
        let Some(line) = bands
            .iter()
            .position(|band| local.y < band.1)
            .or_else(|| bands.len().checked_sub(1))
        else {
            return 0;
        };
        let on_line: Vec<(&Fragment, Option<&Paragraph>)> = flow
            .fragments
            .iter()
            .zip(
                paragraphs
                    .iter()
                    .map(Option::as_ref)
                    .chain(std::iter::repeat(None)),
            )
            .filter(|(fragment, _)| fragment.line == line)
            .collect();
        let Some((first, _)) = on_line.first() else {
            return 0;
        };
        if local.x <= first.bounds.x {
            return self.fragment_chars(first, selection).start;
        }
        for (fragment, paragraph) in &on_line {
            if local.x >= fragment.bounds.x + fragment.bounds.width {
                continue;
            }
            let chars = self.fragment_chars(fragment, selection);
            let (Run::Text { text, .. }, Some(paragraph)) = (&self.runs[fragment.run], paragraph)
            else {
                // A box is one piece: its nearer edge.
                let middle = fragment.bounds.x + fragment.bounds.width / 2.0;
                return if local.x < middle {
                    chars.start
                } else {
                    chars.end
                };
            };
            let piece = &text[fragment.range.clone()];
            let drawn = piece.trim_end_matches(char::is_whitespace).len();
            let x = local.x - fragment.bounds.x - fragment.inset;
            let width = paragraph.min_bounds().width;
            let byte = if x <= 0.0 {
                0
            } else if x >= width {
                // In the trailing space: its nearer end.
                let full = fragment.bounds.width - fragment.inset;
                if x >= (width + full) / 2.0 && drawn < piece.len() {
                    piece.len()
                } else {
                    drawn
                }
            } else {
                paragraph
                    .buffer()
                    .hit(x, self.line_height / 2.0)
                    .map_or(drawn, |cursor| cursor.index.min(drawn))
            };
            return chars.start + text_selection::chars_before(piece, byte);
        }
        on_line.last().map_or(0, |(fragment, _)| {
            self.fragment_chars(fragment, selection).end
        })
    }

    /// The highlight's rectangles, relative to the paragraph's top left: none without a
    /// selection in this block.
    fn highlights(&self, state: &State) -> Vec<Rectangle> {
        let Some(selection) = &self.selection else {
            return Vec::new();
        };
        let len = selection.starts.last().copied().unwrap_or_default();
        let Some(range) = selection.leaf.selected(len) else {
            return Vec::new();
        };
        let flow = &state.cache.layout;
        let bands = line_bands(flow);
        let mut out = Vec::new();
        for (index, fragment) in flow.fragments.iter().enumerate() {
            let chars = self.fragment_chars(fragment, selection);
            let (from, to) = (range.start.max(chars.start), range.end.min(chars.end));
            if from >= to {
                continue;
            }
            let (top, bottom) = bands.get(fragment.line).copied().unwrap_or((
                fragment.bounds.y,
                fragment.bounds.y + fragment.bounds.height,
            ));
            let paragraph = state.paragraphs.get(index).and_then(Option::as_ref);
            let (x, width) = match (&self.runs[fragment.run], paragraph) {
                (Run::Text { text, .. }, Some(paragraph)) => {
                    let piece = &text[fragment.range.clone()];
                    let x_of = |offset: usize| {
                        let byte = text_selection::byte_of(piece, offset - chars.start);
                        x_in(
                            paragraph,
                            piece,
                            byte,
                            fragment.bounds.width - fragment.inset,
                        )
                    };
                    let (left, right) = (x_of(from), x_of(to));
                    (fragment.bounds.x + fragment.inset + left, right - left)
                }
                _ => (fragment.bounds.x, fragment.bounds.width),
            };
            out.push(Rectangle::new(
                Point::new(x, top),
                Size::new(width, bottom - top),
            ));
        }
        out
    }
}

/// The top and bottom of each line of `flow`.
fn line_bands(flow: &FlowLayout) -> Vec<(f32, f32)> {
    let mut bands = vec![(f32::INFINITY, f32::NEG_INFINITY); flow.lines];
    for fragment in &flow.fragments {
        if let Some(band) = bands.get_mut(fragment.line) {
            band.0 = band.0.min(fragment.bounds.y);
            band.1 = band.1.max(fragment.bounds.y + fragment.bounds.height);
        }
    }
    bands.retain(|band| band.0 <= band.1);
    bands
}

/// Where byte `byte` of `piece` is drawn in its fragment's paragraph (which draws `piece`
/// without its trailing white space), from the glyphs' start; past the drawn text, the
/// fragment's `full` width.
fn x_in(paragraph: &Paragraph, piece: &str, byte: usize, full: f32) -> f32 {
    let drawn = piece.trim_end_matches(char::is_whitespace).len();
    if byte > drawn {
        return full;
    }
    let buffer = paragraph.buffer();
    let mut end = 0.0f32;
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            if glyph.start >= byte {
                return glyph.x;
            }
        }
        end = end.max(run.line_w);
    }
    end
}

impl<Message: Clone> InlineFlow<'_, Message> {
    /// The message of the clickable text under the cursor.
    fn pressed(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor) -> Option<Message> {
        let position = cursor.position_in(layout.bounds())?;
        let state = tree.state.downcast_ref::<State>();
        let origin = layout.bounds().position() + state.offset;
        state.cache.layout.fragments.iter().find_map(|fragment| {
            if !fragment.bounds.contains(position) {
                return None;
            }
            match &self.runs[fragment.run] {
                Run::Text {
                    on_press: Some(message),
                    ..
                } => Some(message.clone()),
                Run::Text {
                    on_click: Some(on_click),
                    ..
                }
                | Run::Box {
                    on_click: Some(on_click),
                    ..
                } => Some(on_click(Rectangle::new(
                    origin + Vector::new(fragment.bounds.x, fragment.bounds.y),
                    fragment.bounds.size(),
                ))),
                _ => None,
            }
        })
    }

    /// The right-press message of the run under the cursor, with the pointer's window
    /// position.
    fn right_pressed(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) -> Option<Message> {
        let position = cursor.position_in(layout.bounds())?;
        let state = tree.state.downcast_ref::<State>();
        let window = cursor.position()? + state.offset;
        state.cache.layout.fragments.iter().find_map(|fragment| {
            let (Run::Text {
                on_right_press: Some(on_right),
                ..
            }
            | Run::Box {
                on_right_press: Some(on_right),
                ..
            }) = &self.runs[fragment.run]
            else {
                return None;
            };
            fragment.bounds.contains(position).then(|| on_right(window))
        })
    }
}

impl<'a, Message: Clone + 'a> From<InlineFlow<'a, Message>> for Element<'a, Message, Theme> {
    fn from(flow: InlineFlow<'a, Message>) -> Self {
        Element::new(flow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(text: &str) -> Vec<(&str, &str)> {
        words(text)
            .into_iter()
            .map(|(w, s)| (&text[w], &text[s]))
            .collect()
    }

    #[test]
    fn words_keep_their_trailing_space() {
        assert_eq!(
            texts("ab cd  e"),
            vec![("ab", " "), ("cd", "  "), ("e", "")]
        );
        assert_eq!(texts(" ab"), vec![("", " "), ("ab", "")]);
        assert_eq!(texts("日本 x"), vec![("日", ""), ("本", " "), ("x", "")]);
    }
}

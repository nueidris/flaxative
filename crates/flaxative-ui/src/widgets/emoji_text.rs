//! One line of text with its Unicode emoji drawn as images, cut with an ellipsis when it
//! does not fit: the names of channels, threads, forum posts, categories, guilds and DMs
//! (#622).
//!
//! ```text
//! emoji_text::name("✅ s̶e̶a̶r̶c̶h̶ ̶b̶o̶x̶", images.as_ref())
//!     .size(16.0)
//!     .line_height(20.0)
//!     .font(FONT_SANS_MEDIUM)
//! emoji_text::wanted(name, endpoints)      // the Twemoji URLs to request for it
//! ```
//!
//! The original draws these names as plain text (`{channel.name}` in a span with
//! `white-space: nowrap; overflow: hidden; text-overflow: ellipsis`), and the browser draws
//! their emoji in the colour emoji font, an em high. iced's font fallback finds no colour
//! glyphs, so the emoji are drawn the way message content draws them
//! ([`emoji`](super::emoji)): the Twemoji image once loaded, the system glyph until then, in a
//! box of the text's size. The emoji found are those a message finds
//! ([`emoji::unicode_ranges`]). A name wider than the room it is given is cut where the
//! rest no longer fits and ends with "…"; an emoji is never cut, and neither is a letter
//! from its combining marks (the strike-through U+0336 of `s̶`).

use std::hash::{Hash, Hasher};
use std::ops::Range;

use fluxer_proto::Endpoints;
use iced::advanced::layout::{self, Layout};
use iced::advanced::svg::{Renderer as _, Svg};
use iced::advanced::text::{self as core_text, Paragraph as _, Renderer as _};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Widget, renderer};
use iced::alignment;
use iced::widget::svg::Handle;
use iced::widget::text::{Alignment, LineHeight, Shaping, Style, Wrapping};
use iced::{Color, Element, Font, Length, Pixels, Point, Rectangle, Size, mouse};
use url::Url;

use super::emoji::{self, EmojiImages, EmojiRef};
use super::inline_flow::{InlineFlow, Run};
use crate::theme::{Theme, user_fonts};

type Renderer = iced::Renderer;
type Paragraph = <Renderer as core_text::Renderer>::Paragraph;

/// The end of a cut name (`text-overflow: ellipsis`).
pub const ELLIPSIS: &str = "\u{2026}";

/// A colour emoji glyph is a little wider than the em of the text around it (Noto Color
/// Emoji's advance is 1.275 em, Segoe UI Emoji's 1.33); the image's box is 1.2 em, within
/// the line.
const EMOJI_EM: f32 = 1.2;

/// The fallback glyph's size in its box, as [`emoji::view`] draws it.
const GLYPH_SCALE: f32 = 0.85;

/// A piece of a name: text, or one Unicode emoji.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    Emoji {
        /// The emoji as text (its glyph until the image has loaded).
        glyph: String,
        /// The loaded Twemoji image.
        image: Option<Handle>,
    },
}

/// A character that ends a bidi paragraph (Unicode bidi class B: line feed, carriage return,
/// the information separators U+001C to U+001E, next line U+0085 and the paragraph separator
/// U+2029).
#[must_use]
pub fn is_paragraph_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{1C}'..='\u{1E}' | '\u{85}' | '\u{2029}')
}

/// `text` on one line: each paragraph break ([`is_paragraph_break`]) a space.
///
/// A name is one line. cosmic-text 0.15 starts a new line only at `\n` and `\r`; any other
/// paragraph break leaves two bidi paragraphs on one line, and when their directions differ
/// (`"Ada\u{2029}עדה"`) its shaping asserts (`shape.rs:960`) and the panic poisons iced's font
/// system lock, after which every text of the process panics (#1363). The server's nickname
/// check lets these characters through. The vendored cosmic-text no longer asserts
/// (`third_party/cosmic-text/PATCHES.md`, which covers every other text too); a name keeps
/// this rule so it stays one bidi paragraph and one line.
#[must_use]
pub fn one_line(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains(is_paragraph_break) {
        std::borrow::Cow::Owned(text.replace(is_paragraph_break, " "))
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

/// `text` cut into text and emoji pieces, each emoji's image looked up in `images`, on one
/// line ([`one_line`]).
#[must_use]
pub fn pieces(text: &str, images: Option<&EmojiImages<'_>>) -> Vec<Piece> {
    let text = &*one_line(text);
    let mut pieces = Vec::new();
    let mut at = 0;
    for Range { start, end } in emoji::unicode_ranges(text) {
        if start > at {
            pieces.push(Piece::Text(text[at..start].to_owned()));
        }
        let glyph = text[start..end].to_owned();
        let image = images.and_then(|images| {
            let url = emoji::url(
                &EmojiRef::Unicode(glyph.clone()),
                images.endpoints,
                0.0,
                false,
            )?;
            images.images.svg(&url).cloned()
        });
        pieces.push(Piece::Emoji { glyph, image });
        at = end;
    }
    if at < text.len() || pieces.is_empty() {
        pieces.push(Piece::Text(text[at..].to_owned()));
    }
    pieces
}

/// The Twemoji URLs `text`'s emoji are drawn from, for the screen's image requests.
#[must_use]
pub fn wanted(text: &str, endpoints: &Endpoints) -> Vec<Url> {
    emoji::unicode_ranges(text)
        .into_iter()
        .filter_map(|range| {
            emoji::url(
                &EmojiRef::Unicode(text[range].to_owned()),
                endpoints,
                0.0,
                false,
            )
        })
        .collect()
}

/// What of a name is drawn: in order, at `x`, `width` wide.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub kind: PlacedKind,
    pub x: f32,
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PlacedKind {
    /// Text (a whole text piece, or the start of one, with the ellipsis when cut there).
    Text(String),
    /// The emoji of piece `index`.
    Emoji(usize),
}

/// Where the `pieces` of a name go on a line `room` wide: all of them when they fit, else
/// as many as fit followed by [`ELLIPSIS`] (`text-overflow: ellipsis`). `measure` gives a
/// text's advance, `emoji` an emoji's.
pub fn fit(
    pieces: &[Piece],
    room: f32,
    emoji: f32,
    measure: &mut dyn FnMut(&str) -> f32,
) -> Vec<Placed> {
    let widths: Vec<f32> = pieces
        .iter()
        .map(|piece| match piece {
            Piece::Text(text) => measure(text),
            Piece::Emoji { .. } => emoji,
        })
        .collect();
    let mut placed = Vec::with_capacity(pieces.len() + 1);
    let mut x = 0.0;
    // Half a pixel of slack: a name measured exactly as wide as its room is not cut.
    if widths.iter().sum::<f32>() <= room + 0.5 {
        for (index, (piece, width)) in pieces.iter().zip(&widths).enumerate() {
            let kind = match piece {
                Piece::Text(text) => PlacedKind::Text(text.clone()),
                Piece::Emoji { .. } => PlacedKind::Emoji(index),
            };
            placed.push(Placed {
                kind,
                x,
                width: *width,
            });
            x += width;
        }
        return placed;
    }
    let ellipsis = measure(ELLIPSIS);
    let avail = room - ellipsis;
    let mut cut_text: Option<String> = None;
    for (index, (piece, width)) in pieces.iter().zip(&widths).enumerate() {
        if x + width <= avail {
            let kind = match piece {
                Piece::Text(text) => PlacedKind::Text(text.clone()),
                Piece::Emoji { .. } => PlacedKind::Emoji(index),
            };
            placed.push(Placed {
                kind,
                x,
                width: *width,
            });
            x += width;
            continue;
        }
        if let Piece::Text(text) = piece {
            // The longest start that fits with the ellipsis; the width only grows with it.
            let ends = cut_points(text);
            let cut = |end: usize| format!("{}{ELLIPSIS}", text[..end].trim_end());
            let fits = ends.partition_point(|&end| x + measure(&cut(end)) <= room);
            if fits > 0 {
                cut_text = Some(cut(ends[fits - 1]));
            }
        }
        break;
    }
    match cut_text {
        Some(text) => {
            let width = measure(&text);
            placed.push(Placed {
                kind: PlacedKind::Text(text),
                x,
                width,
            });
        }
        None => {
            // The ellipsis after the last piece shown; a text piece ending in white space
            // loses it, as the cut does.
            if let Some(Placed {
                kind: PlacedKind::Text(text),
                ..
            }) = placed.last()
            {
                let joined = format!("{}{ELLIPSIS}", text.trim_end());
                let last = placed.last_mut().expect("a last piece");
                last.width = measure(&joined);
                last.kind = PlacedKind::Text(joined);
            } else {
                placed.push(Placed {
                    kind: PlacedKind::Text(ELLIPSIS.to_owned()),
                    x,
                    width: ellipsis,
                });
            }
        }
    }
    placed
}

/// Where `text` may be cut: after each character not followed by a combining mark, a
/// joiner or a variation selector (a letter keeps its strike-through), the whole text last.
fn cut_points(text: &str) -> Vec<usize> {
    let mut ends: Vec<usize> = text
        .char_indices()
        .skip(1)
        .filter(|(_, c)| !is_mark(*c))
        .map(|(index, _)| index)
        .collect();
    ends.push(text.len());
    ends
}

/// A character drawn on the one before it: the combining marks (diacritics, the
/// strike-through U+0336), zero-width joiners and variation selectors.
fn is_mark(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}'
        | '\u{0483}'..='\u{0489}'
        | '\u{0591}'..='\u{05BD}'
        | '\u{0610}'..='\u{061A}'
        | '\u{064B}'..='\u{065F}'
        | '\u{0900}'..='\u{0903}'
        | '\u{093A}'..='\u{094F}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{200C}'..='\u{200D}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{302A}'..='\u{302F}'
        | '\u{3099}'..='\u{309A}'
        | '\u{FE00}'..='\u{FE0F}'
        | '\u{FE20}'..='\u{FE2F}'
        | '\u{E0100}'..='\u{E01EF}')
}

/// The side of an emoji's box in a name `size` large on `line_height` lines, as
/// [`EmojiText`] draws it.
#[must_use]
pub fn emoji_side(size: f32, line_height: f32) -> f32 {
    (size * EMOJI_EM).min(line_height.max(size))
}

/// A name drawn by [`EmojiText`]: `text` with its emoji images from `images` (`None`: the
/// glyphs), 16 px on a 20 px line in the default font, in the surrounding text colour.
pub fn name<'a>(text: &str, images: Option<&EmojiImages<'_>>) -> EmojiText<'a> {
    EmojiText::new(pieces(text, images))
}

/// How far under the baseline the bottom of a wrapped name's emoji sits, in em: about where
/// a colour emoji glyph's bottom is.
const FLOW_BASELINE_SHIFT: f32 = 0.2;

/// A name that wraps (a thread's welcome heading, `overflow-wrap: anywhere`): its text and
/// its emoji images, `size` large on `line_height` lines in `font`, in `color` (`None`: the
/// surrounding colour).
pub fn flow<'a, M: Clone + 'a>(
    text: &str,
    images: Option<&EmojiImages<'_>>,
    font: Font,
    size: f32,
    line_height: f32,
    color: Option<Color>,
) -> InlineFlow<'a, M> {
    let side = size * EMOJI_EM;
    let runs = pieces(text, images)
        .into_iter()
        .map(|piece| match piece {
            Piece::Text(text) => {
                let mut run = Run::text(text, font, size);
                if let Run::Text {
                    color: run_color, ..
                } = &mut run
                {
                    *run_color = color;
                }
                run
            }
            Piece::Emoji { glyph, image } => {
                let content: Element<'a, M, Theme> = match image {
                    Some(handle) => iced::widget::svg(handle)
                        .width(side)
                        .height(side)
                        .content_fit(iced::ContentFit::Contain)
                        .into(),
                    None => iced::widget::container(
                        iced::widget::text(glyph)
                            .size(side * GLYPH_SCALE)
                            .line_height(LineHeight::Absolute(Pixels(side))),
                    )
                    .center_x(side)
                    .center_y(side)
                    .into(),
                };
                Run::boxed(side, side, size * FLOW_BASELINE_SHIFT, content)
            }
        })
        .collect();
    InlineFlow::new(runs).size(size).line_height(line_height)
}

/// The text's style, as `text`'s.
type StyleFn<'a> = Box<dyn Fn(&Theme) -> Style + 'a>;

/// One line of text and emoji images, cut with an ellipsis ([`name`]).
pub struct EmojiText<'a> {
    pieces: Vec<Piece>,
    size: f32,
    line_height: f32,
    /// `None`: the renderer's default font, as `text`'s.
    font: Option<Font>,
    width: Length,
    style: Option<StyleFn<'a>>,
    opacity: f32,
}

impl<'a> EmojiText<'a> {
    #[must_use]
    pub fn new(pieces: Vec<Piece>) -> Self {
        Self {
            pieces,
            size: 16.0,
            line_height: 20.0,
            font: None,
            width: Length::Shrink,
            style: None,
            opacity: 1.0,
        }
    }

    #[must_use]
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    #[must_use]
    pub fn line_height(mut self, line_height: f32) -> Self {
        self.line_height = line_height;
        self
    }

    #[must_use]
    pub fn font(mut self, font: Font) -> Self {
        self.font = Some(font);
        self
    }

    /// `Shrink` (the default): as wide as the name, at most the room given.
    #[must_use]
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    /// The text's colour, as `text`'s style gives it; without one, the surrounding colour.
    #[must_use]
    pub fn style(mut self, style: impl Fn(&Theme) -> Style + 'a) -> Self {
        self.style = Some(Box::new(style));
        self
    }

    /// The emoji images' opacity (a muted channel's row is at half opacity; its text
    /// colour says so for the text).
    #[must_use]
    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }

    /// The side of an emoji's box.
    fn emoji_size(&self) -> f32 {
        emoji_side(self.size, self.line_height)
    }

    fn key(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        user_fonts::generation().hash(&mut hasher);
        self.size.to_bits().hash(&mut hasher);
        self.line_height.to_bits().hash(&mut hasher);
        self.font.hash(&mut hasher);
        for piece in &self.pieces {
            match piece {
                Piece::Text(text) => (0u8, text).hash(&mut hasher),
                Piece::Emoji { glyph, .. } => (1u8, glyph).hash(&mut hasher),
            }
        }
        hasher.finish()
    }

    fn paragraph(&self, text: &str, size: f32) -> Paragraph {
        Paragraph::with_text(core_text::Text {
            content: text,
            bounds: Size::INFINITE,
            size: Pixels(size),
            line_height: LineHeight::Absolute(Pixels(self.line_height)),
            font: self.font.unwrap_or_default(),
            align_x: Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: Shaping::default(),
            wrapping: Wrapping::None,
        })
    }
}

/// What the widget keeps between layouts: the pieces placed for a key and a room.
#[derive(Default)]
struct State {
    key: u64,
    room: f32,
    placed: Vec<Placed>,
    /// One per placed piece: the text's paragraph, or the emoji's fallback glyph.
    paragraphs: Vec<Paragraph>,
    width: f32,
}

impl<Message> Widget<Message, Theme, Renderer> for EmojiText<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Shrink)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            key: u64::MAX,
            room: f32::NAN,
            ..State::default()
        })
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        if self.font.is_none() {
            self.font = Some(renderer.default_font());
        }
        let limits = limits.width(self.width).height(self.line_height);
        let room = limits.max().width;
        let key = self.key();
        let state = tree.state.downcast_mut::<State>();
        if state.key != key || state.room.to_bits() != room.to_bits() {
            let emoji = self.emoji_size();
            let mut measure = |text: &str| self.paragraph(text, self.size).min_bounds().width;
            let placed = fit(&self.pieces, room, emoji, &mut measure);
            state.paragraphs = placed
                .iter()
                .map(|placed| match &placed.kind {
                    PlacedKind::Text(text) => self.paragraph(text, self.size),
                    PlacedKind::Emoji(index) => match &self.pieces[*index] {
                        Piece::Emoji { glyph, .. } => self.paragraph(glyph, emoji * GLYPH_SCALE),
                        Piece::Text(text) => self.paragraph(text, self.size),
                    },
                })
                .collect();
            state.width = placed.last().map_or(0.0, |last| last.x + last.width);
            state.placed = placed;
            state.key = key;
            state.room = room;
        }
        let size = limits.resolve(
            self.width,
            Length::Shrink,
            Size::new(state.width, self.line_height),
        );
        layout::Node::new(size)
    }

    /// The whole name, as `text` reports its content (tests and accessibility read it).
    fn operate(
        &mut self,
        _tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        let name: String = self
            .pieces
            .iter()
            .map(|piece| match piece {
                Piece::Text(text) => text.as_str(),
                Piece::Emoji { glyph, .. } => glyph.as_str(),
            })
            .collect();
        operation.text(None, layout.bounds(), &name);
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let color: Color = self
            .style
            .as_ref()
            .and_then(|style| style(theme).color)
            .unwrap_or(style.text_color);
        let emoji = self.emoji_size();
        for (placed, paragraph) in state.placed.iter().zip(&state.paragraphs) {
            let x = bounds.x + placed.x;
            match &placed.kind {
                PlacedKind::Text(_) => {
                    renderer.fill_paragraph(paragraph, Point::new(x, bounds.y), color, clip);
                }
                PlacedKind::Emoji(index) => {
                    let image = match &self.pieces[*index] {
                        Piece::Emoji { image, .. } => image.as_ref(),
                        Piece::Text(_) => None,
                    };
                    let y = bounds.y + (self.line_height - emoji) / 2.0;
                    match image {
                        Some(handle) => renderer.draw_svg(
                            Svg::new(handle.clone()).opacity(self.opacity),
                            Rectangle::new(Point::new(x, y), Size::new(emoji, emoji)),
                            clip,
                        ),
                        None => {
                            let glyph = paragraph.min_bounds().width;
                            renderer.fill_paragraph(
                                paragraph,
                                Point::new(x + (emoji - glyph) / 2.0, bounds.y),
                                color,
                                clip,
                            );
                        }
                    }
                }
            }
        }
    }
}

impl<'a, Message: 'a> From<EmojiText<'a>> for Element<'a, Message, Theme> {
    fn from(text: EmojiText<'a>) -> Self {
        Element::new(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every character 10 px wide, the ellipsis too; marks have no width.
    fn measure(text: &str) -> f32 {
        text.chars().filter(|c| !is_mark(*c)).count() as f32 * 10.0
    }

    fn texts(placed: &[Placed], pieces: &[Piece]) -> Vec<String> {
        placed
            .iter()
            .map(|placed| match &placed.kind {
                PlacedKind::Text(text) => text.clone(),
                PlacedKind::Emoji(index) => match &pieces[*index] {
                    Piece::Emoji { glyph, .. } => format!("[{glyph}]"),
                    Piece::Text(text) => text.clone(),
                },
            })
            .collect()
    }

    const DONE: &str = "✅ s̶e̶a̶r̶c̶h̶ ̶b̶o̶x̶";

    #[test]
    fn emoji_and_struck_text_are_split() {
        let pieces = pieces(DONE, None);
        assert_eq!(
            pieces,
            vec![
                Piece::Emoji {
                    glyph: "✅".to_owned(),
                    image: None
                },
                Piece::Text(" s̶e̶a̶r̶c̶h̶ ̶b̶o̶x̶".to_owned()),
            ]
        );
        assert_eq!(
            super::pieces("general", None),
            vec![Piece::Text("general".to_owned())]
        );
        // The plain-text symbols stay text, as in messages.
        assert_eq!(
            super::pieces("Fluxer™", None),
            vec![Piece::Text("Fluxer™".to_owned())]
        );
        assert_eq!(
            super::pieces("🎮 games 👍🏽", None)
                .iter()
                .filter(|piece| matches!(piece, Piece::Emoji { .. }))
                .count(),
            2
        );
    }

    /// #1363: a paragraph break never reaches the text of a name.
    #[test]
    fn paragraph_breaks_become_spaces() {
        for separator in [
            '\n', '\r', '\u{1C}', '\u{1D}', '\u{1E}', '\u{85}', '\u{2029}',
        ] {
            let name = format!("Ada{separator}עדה 🎮{separator}");
            let text: String = pieces(&name, None)
                .iter()
                .map(|piece| match piece {
                    Piece::Text(text) => text.clone(),
                    Piece::Emoji { glyph, .. } => glyph.clone(),
                })
                .collect();
            assert_eq!(text, "Ada עדה 🎮 ", "U+{:04X}", u32::from(separator));
        }
        // U+2028 (line separator) is bidi class WS, not a paragraph break: kept.
        assert_eq!(one_line("a\u{2028}b"), "a\u{2028}b");
        assert!(matches!(one_line("Ada"), std::borrow::Cow::Borrowed("Ada")));
    }

    #[test]
    fn a_name_that_fits_is_whole() {
        let pieces = pieces(DONE, None);
        let placed = fit(&pieces, 200.0, 19.0, &mut measure);
        assert_eq!(texts(&placed, &pieces), vec!["[✅]", " s̶e̶a̶r̶c̶h̶ ̶b̶o̶x̶"]);
        assert_eq!(placed[1].x, 19.0);
    }

    #[test]
    fn a_long_name_ends_with_an_ellipsis_between_marks() {
        let pieces = pieces(DONE, None);
        // 19 for the emoji, then room for " s̶e̶" and the ellipsis.
        let placed = fit(&pieces, 19.0 + 40.0, 19.0, &mut measure);
        assert_eq!(texts(&placed, &pieces), vec!["[✅]", " s̶e̶…"]);
        // The cut keeps each letter's strike-through.
        let PlacedKind::Text(cut) = &placed[1].kind else {
            panic!("text");
        };
        assert!(cut.ends_with("e\u{336}…"));
    }

    #[test]
    fn an_emoji_is_never_cut() {
        let pieces = pieces("abc 🎮🎮", None);
        // "abc " is 40, each emoji 19: the first fits with the ellipsis, the second does not.
        let placed = fit(&pieces, 40.0 + 19.0 + 15.0, 19.0, &mut measure);
        assert_eq!(texts(&placed, &pieces), vec!["abc ", "[🎮]", "…"]);
        // Too narrow for the emoji: the text loses its trailing space for the ellipsis.
        let placed = fit(&pieces, 55.0, 19.0, &mut measure);
        assert_eq!(texts(&placed, &pieces), vec!["abc…"]);
    }

    #[test]
    fn no_room_leaves_the_ellipsis() {
        let pieces = pieces("general", None);
        let placed = fit(&pieces, 5.0, 19.0, &mut measure);
        assert_eq!(texts(&placed, &pieces), vec!["…"]);
    }

    #[test]
    fn wanted_lists_the_twemoji() {
        let endpoints = Endpoints {
            api: String::new(),
            api_client: String::new(),
            api_public: String::new(),
            gateway: String::new(),
            media: String::new(),
            static_cdn: "https://static.example".to_owned(),
            webapp: String::new(),
            upload_relay: None,
            invite: None,
            marketing: None,
            gift: None,
        };
        let urls = wanted(DONE, &endpoints);
        assert_eq!(urls.len(), 1);
        assert!(urls[0].path().contains("2705"), "{}", urls[0]);
        assert!(wanted("general", &endpoints).is_empty());
    }
}

//! The Markdown AST as a span model: plain data the widget draws and the tests assert on.
//!
//! [`blocks`] keeps the block structure (paragraphs, code blocks, quotes); [`spans`] flattens
//! it. Both are pure: names, colours, the time zone, the time formats and the revealed
//! spoilers come from the [`RenderCtx`].

use flaxative_core::theme_css::{ListMarker, Part, States};
use flaxative_core::time::TimeSettings;
use flaxative_core::time::format::{self, Style as TimeStyle};
use fluxer_markdown_parser::Node;
use fluxer_markdown_parser::ast::{EmojiKind, MentionKind, TimestampStyle};
use fluxer_markdown_parser::plaintext::{PlaintextOptions, render_ast_to_plaintext};
use fluxer_proto::Snowflake;
use iced::Color;
use time::OffsetDateTime;

use super::RenderCtx;
use crate::theme::tokens::Colors;
use crate::widgets::emoji::EmojiRef;

/// "Dim strikethrough text": `color-mix(in srgb, currentColor 55%, transparent)`.
pub const STRIKETHROUGH_DIM: f32 = 0.55;

/// One run of text with a single style.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SpanModel {
    /// The text to draw. May contain line breaks.
    pub text: String,
    /// `**strong**` (weight 600, as in the web app).
    pub bold: bool,
    /// `*emphasis*`.
    pub italic: bool,
    /// `~~strikethrough~~`.
    pub strike: bool,
    /// `__underline__`.
    pub underline: bool,
    /// Inline code or a code block: "Fluxer Mono".
    pub mono: bool,
    /// Text colour; `None` inherits the surrounding text colour.
    pub color: Option<Color>,
    /// Fill behind the text (inline code, mention pills); `None` for no fill.
    pub background: Option<Color>,
    /// Target URL when the span is a link.
    pub link: Option<String>,
    /// Index of the spoiler this span is part of: spoilers are numbered from 0 in document
    /// order within one message, and every span inside a spoiler carries its index.
    pub spoiler: Option<usize>,
    /// The span is inside a spoiler that has not been revealed.
    pub hidden: bool,
    /// The span is an emoji, drawn as an image where images are available; `text` is its
    /// fallback (the Unicode emoji, or `:name:` of a custom one).
    pub emoji: Option<EmojiRef>,
    /// The span is the mention pill of this user: a right press on it opens their menu
    /// (`MentionRenderer.tsx`, Daily use 31).
    pub user: Option<Snowflake>,
}

/// A vertical piece of a message.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// Inline content, wrapped as one paragraph.
    Paragraph(Vec<SpanModel>),
    /// A fenced code block.
    Code {
        /// The fence's language tag, if any.
        language: Option<String>,
        /// The code, verbatim.
        content: String,
        /// Index of the enclosing spoiler, as in [`SpanModel::spoiler`].
        spoiler: Option<usize>,
        /// The enclosing spoiler has not been revealed.
        hidden: bool,
    },
    /// A block quote and its content.
    Quote(Vec<Block>),
    /// A list (a bio's, #218; messages leave lists literal): its items' blocks, numbered
    /// from `start` when `ordered`, `depth` lists deep (0 for a list that is in none).
    List {
        ordered: bool,
        start: usize,
        depth: usize,
        items: Vec<Vec<Block>>,
    },
}

/// The marker of item `index` of a list (`.markup ul` / `ol` and their nested
/// `list-style-type`s): a disc, a circle, then a square, or the one a CSS theme gives every
/// item; decimal, lower-alpha, then lower-roman numbers, each with its dot.
#[must_use]
pub fn list_marker(ordered: bool, start: usize, depth: usize, index: usize) -> String {
    if !ordered {
        let themed = crate::theme::view_theme()
            .skin()
            .and_then(|skin| skin.style(Part::ListItem, States::NONE).list_marker);
        return match (themed, depth) {
            (Some(ListMarker::None), _) => "",
            (Some(ListMarker::Disc), _) | (None | Some(ListMarker::Other), 0) => "\u{2022}",
            (Some(ListMarker::Circle), _) | (None | Some(ListMarker::Other), 1) => "\u{25e6}",
            (Some(ListMarker::Square), _) | (None | Some(ListMarker::Other), _) => "\u{25aa}",
        }
        .to_owned();
    }
    let number = start.saturating_add(index);
    match depth {
        0 => format!("{number}."),
        1 => format!("{}.", alpha(number)),
        _ => format!("{}.", roman(number)),
    }
}

/// `lower-alpha`: 1 is a, 26 z, 27 aa.
fn alpha(mut number: usize) -> String {
    if number == 0 {
        return "0".to_owned();
    }
    let mut letters = Vec::new();
    while number > 0 {
        number -= 1;
        letters.push(char::from(b'a' + u8::try_from(number % 26).unwrap_or(0)));
        number /= 26;
    }
    letters.iter().rev().collect()
}

/// `lower-roman`, for 1 to 3999 (decimal beyond, as browsers do).
fn roman(number: usize) -> String {
    if number == 0 || number >= 4000 {
        return number.to_string();
    }
    const PARTS: [(usize, &str); 13] = [
        (1000, "m"),
        (900, "cm"),
        (500, "d"),
        (400, "cd"),
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let mut left = number;
    let mut out = String::new();
    for (value, part) in PARTS {
        while left >= value {
            out.push_str(part);
            left -= value;
        }
    }
    out
}

/// The block structure of a message.
#[must_use]
pub fn blocks(nodes: &[Node], ctx: &RenderCtx<'_>) -> Vec<Block> {
    let theme = crate::theme::view_theme();
    let mut builder = Builder {
        ctx,
        colors: theme.colors(),
        next_spoiler: 0,
        list_depth: 0,
    };
    let mut out = Vec::new();
    builder.walk(nodes, &Style::default(), &mut out);
    tidy(&mut out);
    out
}

/// The message as one flat span list: [`blocks`] with code blocks as mono spans, quotes
/// inlined and a line break between blocks.
#[must_use]
pub fn spans(nodes: &[Node], ctx: &RenderCtx<'_>) -> Vec<SpanModel> {
    let mut out = Vec::new();
    flatten(blocks(nodes, ctx), &mut out);
    out
}

fn flatten(blocks: Vec<Block>, out: &mut Vec<SpanModel>) {
    for block in blocks {
        if !out.is_empty() {
            push_span(
                out,
                SpanModel {
                    text: "\n".to_owned(),
                    ..SpanModel::default()
                },
            );
        }
        match block {
            Block::Paragraph(spans) => {
                for span in spans {
                    push_span(out, span);
                }
            }
            Block::Code {
                content,
                spoiler,
                hidden,
                ..
            } => push_span(
                out,
                SpanModel {
                    text: content,
                    mono: true,
                    spoiler,
                    hidden,
                    ..SpanModel::default()
                },
            ),
            Block::Quote(inner) => {
                let mut quoted = Vec::new();
                flatten(inner, &mut quoted);
                for span in quoted {
                    push_span(out, span);
                }
            }
            Block::List {
                ordered,
                start,
                depth,
                items,
            } => {
                for (index, item) in items.into_iter().enumerate() {
                    if index > 0 {
                        push_span(
                            out,
                            SpanModel {
                                text: "\n".to_owned(),
                                ..SpanModel::default()
                            },
                        );
                    }
                    push_span(
                        out,
                        SpanModel {
                            text: format!("{} ", list_marker(ordered, start, depth, index)),
                            ..SpanModel::default()
                        },
                    );
                    let mut inner = Vec::new();
                    flatten(item, &mut inner);
                    for span in inner {
                        push_span(out, span);
                    }
                }
            }
        }
    }
}

/// Appends a span, merging it into the previous one when only the text differs.
fn push_span(out: &mut Vec<SpanModel>, span: SpanModel) {
    if span.text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && same_style(last, &span)
    {
        last.text.push_str(&span.text);
        return;
    }
    out.push(span);
}

fn same_style(a: &SpanModel, b: &SpanModel) -> bool {
    a.bold == b.bold
        && a.italic == b.italic
        && a.strike == b.strike
        && a.underline == b.underline
        && a.mono == b.mono
        && a.color == b.color
        // Pills and inline code are drawn one box per span: never merge two of them.
        && a.background.is_none()
        && b.background.is_none()
        && a.link == b.link
        && a.spoiler == b.spoiler
        && a.hidden == b.hidden
        // An emoji is one box: never merged with its neighbours.
        && a.emoji.is_none()
        && b.emoji.is_none()
}

/// Drops the line breaks that only separate a block from its neighbours (the widget stacks
/// blocks vertically) and the paragraphs left empty by that.
fn tidy(blocks: &mut Vec<Block>) {
    let count = blocks.len();
    for (index, block) in blocks.iter_mut().enumerate() {
        match block {
            Block::Paragraph(spans) => {
                if index > 0
                    && let Some(first) = spans.first_mut()
                    && let Some(rest) = first.text.strip_prefix('\n')
                {
                    first.text = rest.to_owned();
                }
                if index + 1 < count
                    && let Some(last) = spans.last_mut()
                    && let Some(rest) = last.text.strip_suffix('\n')
                {
                    last.text = rest.to_owned();
                }
                spans.retain(|span| !span.text.is_empty());
            }
            Block::Quote(inner) => tidy(inner),
            Block::List { items, .. } => items.iter_mut().for_each(tidy),
            Block::Code { .. } => {}
        }
    }
    blocks.retain(|block| !matches!(block, Block::Paragraph(spans) if spans.is_empty()));
}

/// What a node inherits from the nodes around it.
#[derive(Clone, Default)]
struct Style {
    bold: bool,
    italic: bool,
    strike: bool,
    underline: bool,
    color: Option<Color>,
    link: Option<String>,
    spoiler: Option<usize>,
    hidden: bool,
}

impl Style {
    fn span(&self, text: String) -> SpanModel {
        SpanModel {
            text,
            bold: self.bold,
            italic: self.italic,
            strike: self.strike,
            underline: self.underline,
            mono: false,
            color: self.color,
            background: None,
            link: self.link.clone(),
            spoiler: self.spoiler,
            hidden: self.hidden,
            emoji: None,
            user: None,
        }
    }
}

struct Builder<'c> {
    ctx: &'c RenderCtx<'c>,
    colors: &'c Colors,
    next_spoiler: usize,
    /// How many lists the node being walked is in.
    list_depth: usize,
}

impl Builder<'_> {
    // Recursion is bounded by the parser (`MAX_INLINE_DEPTH`, `MAX_AST_NODES`).
    fn walk(&mut self, nodes: &[Node], style: &Style, out: &mut Vec<Block>) {
        for node in nodes {
            self.node(node, style, out);
        }
    }

    fn node(&mut self, node: &Node, style: &Style, out: &mut Vec<Block>) {
        match node {
            Node::Text { content } => inline(out, style.span(content.clone())),
            Node::Sequence { children } => self.walk(children, style, out),
            Node::Strong { children } => {
                let style = Style {
                    bold: true,
                    ..style.clone()
                };
                self.walk(children, &style, out);
            }
            Node::Emphasis { children } => {
                let style = Style {
                    italic: true,
                    ..style.clone()
                };
                self.walk(children, &style, out);
            }
            Node::Underline { children } => {
                let style = Style {
                    underline: true,
                    ..style.clone()
                };
                self.walk(children, &style, out);
            }
            // `.markup del { color: var(--markup-strikethrough-color, inherit) }`: dimmed, the
            // colour around it at 55 % ("Dim strikethrough text"); a link or a mention inside
            // keeps its own colour, as their rules come after. The colour around it is the
            // span's own, else the message text's (`--text-chat`, which the message view and
            // a bio draw their text in).
            Node::Strikethrough { children } => {
                let color = if self.ctx.display.dim_strikethrough {
                    Some(
                        style
                            .color
                            .unwrap_or(self.colors.text_chat)
                            .scale_alpha(STRIKETHROUGH_DIM),
                    )
                } else {
                    style.color
                };
                let style = Style {
                    strike: true,
                    color,
                    ..style.clone()
                };
                self.walk(children, &style, out);
            }
            Node::Subtext { children } => {
                let style = Style {
                    color: style.color.or(Some(self.colors.text_tertiary)),
                    ..style.clone()
                };
                self.walk(children, &style, out);
            }
            Node::Spoiler { children, .. } => {
                // A spoiler nested in another one belongs to the outer one: one click
                // reveals the whole thing.
                let (index, hidden) = match style.spoiler {
                    Some(index) => (index, style.hidden),
                    None => {
                        let index = self.next_spoiler;
                        self.next_spoiler += 1;
                        (index, !self.ctx.revealed_spoilers.contains(&index))
                    }
                };
                let style = Style {
                    spoiler: Some(index),
                    hidden,
                    ..style.clone()
                };
                self.walk(children, &style, out);
            }
            Node::InlineCode { content } => inline(
                out,
                SpanModel {
                    mono: true,
                    color: Some(self.colors.text_code),
                    background: Some(self.colors.bg_code),
                    ..style.span(content.clone())
                },
            ),
            Node::CodeBlock { language, content } => out.push(Block::Code {
                language: language.clone().filter(|language| !language.is_empty()),
                content: content.strip_suffix('\n').unwrap_or(content).to_owned(),
                spoiler: style.spoiler,
                hidden: style.hidden,
            }),
            Node::Blockquote { children, .. } => {
                let mut inner = Vec::new();
                self.walk(children, style, &mut inner);
                out.push(Block::Quote(inner));
            }
            // Only a bio's parser makes lists (`parse_bio`).
            Node::List { ordered, items } => {
                let start = items.first().and_then(|item| item.ordinal).unwrap_or(1);
                let depth = self.list_depth;
                self.list_depth += 1;
                let items = items
                    .iter()
                    .map(|item| {
                        let mut inner = Vec::new();
                        self.walk(&item.children, style, &mut inner);
                        tidy(&mut inner);
                        inner
                    })
                    .collect();
                self.list_depth -= 1;
                out.push(Block::List {
                    ordered: *ordered,
                    start,
                    depth,
                    items,
                });
            }
            // `.markup .link { text-decoration: var(--link-decoration, none) }`: underlined
            // with "Always underline links".
            Node::Link { text, url, .. } => {
                let style = Style {
                    color: Some(self.colors.text_link),
                    // A masked invite link has no URL: link-coloured text, nothing to click
                    // (`rich_text::mask_invite_links`).
                    link: (!url.is_empty()).then(|| url.clone()),
                    underline: style.underline || self.ctx.display.underline_links,
                    ..style.clone()
                };
                match text {
                    Some(text) => self.node(text, &style, out),
                    None => inline(out, style.span(url.clone())),
                }
            }
            Node::Mention { kind } => match self.mention(kind) {
                Some((text, color, background)) => inline(
                    out,
                    SpanModel {
                        color: Some(color),
                        background: Some(background),
                        user: match kind {
                            MentionKind::User { id } => snowflake(id),
                            _ => None,
                        },
                        ..style.span(text)
                    },
                ),
                None => inline(out, style.span(plaintext(node))),
            },
            Node::Timestamp {
                timestamp,
                style: format,
            } => inline(
                out,
                style.span(format_timestamp(
                    *timestamp,
                    *format,
                    self.ctx.utc_offset,
                    self.ctx.now_unix,
                    self.ctx.display.time,
                )),
            ),
            Node::Emoji { kind } => {
                let (text, emoji) = match kind {
                    EmojiKind::Standard { raw, .. } => {
                        (raw.clone(), Some(EmojiRef::Unicode(raw.clone())))
                    }
                    EmojiKind::Custom { name, id, animated } => (
                        format!(":{name}:"),
                        snowflake(id).map(|id| EmojiRef::Custom {
                            id,
                            name: name.clone(),
                            animated: *animated,
                        }),
                    ),
                };
                inline(
                    out,
                    SpanModel {
                        emoji,
                        ..style.span(text)
                    },
                );
            }
            // Not rendered natively yet (and not produced for messages, see
            // `parse_message`): show the plain text rather than nothing.
            Node::Heading { .. }
            | Node::Table { .. }
            | Node::TableRow { .. }
            | Node::TableCell { .. }
            | Node::Alert { .. } => inline(out, style.span(plaintext(node))),
        }
    }

    /// Text, text colour and fill of a mention pill; `None` for mentions without a native
    /// rendering (they fall back to plain text).
    fn mention(&self, kind: &MentionKind) -> Option<(String, Color, Color)> {
        let colors = self.colors;
        let pill = |text: String| (text, colors.markup_mention_text, colors.markup_mention_fill);
        match kind {
            MentionKind::User { id } => {
                let id = snowflake(id)?;
                Some(pill(format!("@{}", (self.ctx.resolve_user)(id))))
            }
            MentionKind::Channel { id } => {
                let id = snowflake(id)?;
                Some(pill(format!("#{}", (self.ctx.resolve_channel)(id))))
            }
            MentionKind::Role { id } => {
                let id = snowflake(id)?;
                let text = format!("@{}", (self.ctx.resolve_role)(id));
                Some(match (self.ctx.resolve_role_color)(id) {
                    // As the web app does: the role colour as text on a faint fill of it.
                    Some(color) => (text, color, Color { a: 0.1, ..color }),
                    None => pill(text),
                })
            }
            MentionKind::Everyone => Some((
                "@everyone".to_owned(),
                colors.markup_everyone_text,
                colors.markup_everyone_fill,
            )),
            MentionKind::Here => Some((
                "@here".to_owned(),
                colors.markup_here_text,
                colors.markup_here_fill,
            )),
            MentionKind::Command { .. } | MentionKind::GuildNavigation { .. } => None,
        }
    }
}

/// Appends inline content to the paragraph being built, starting one after a block.
fn inline(out: &mut Vec<Block>, span: SpanModel) {
    if span.text.is_empty() {
        return;
    }
    if let Some(Block::Paragraph(spans)) = out.last_mut() {
        push_span(spans, span);
    } else {
        out.push(Block::Paragraph(vec![span]));
    }
}

fn snowflake(id: &str) -> Option<Snowflake> {
    id.parse::<u64>().ok().map(Snowflake)
}

fn plaintext(node: &Node) -> String {
    render_ast_to_plaintext(std::slice::from_ref(node), &PlaintextOptions::default())
}

/// A `<t:…>` timestamp in the given UTC offset, through the one formatter
/// (`flaxative_core::time::format::styled`, Settings spec §7.4): the web app's `en-US` formats
/// with the account's time and date formats. A timestamp outside the representable range
/// renders as its number, like the web app.
fn format_timestamp(
    timestamp: u64,
    style: TimestampStyle,
    offset: time::UtcOffset,
    now_unix: i64,
    settings: TimeSettings,
) -> String {
    let Some(seconds) = i64::try_from(timestamp).ok() else {
        return timestamp.to_string();
    };
    let style = match style {
        TimestampStyle::RelativeTime => return format_relative(seconds.saturating_sub(now_unix)),
        TimestampStyle::ShortTime => TimeStyle::ShortTime,
        TimestampStyle::LongTime => TimeStyle::LongTime,
        TimestampStyle::ShortDate => TimeStyle::ShortDate,
        TimestampStyle::LongDate => TimeStyle::LongDate,
        TimestampStyle::ShortDateTime => TimeStyle::ShortDateTime,
        TimestampStyle::LongDateTime => TimeStyle::LongDateTime,
        TimestampStyle::ShortDateShortTime => TimeStyle::ShortDateShortTime,
        TimestampStyle::ShortDateMediumTime => TimeStyle::ShortDateMediumTime,
    };
    // An instant the offset cannot show stays its number here (the formatter would write it
    // in UTC).
    match OffsetDateTime::from_unix_timestamp(seconds)
        .ok()
        .filter(|at| at.checked_to_offset(offset).is_some())
    {
        Some(at) => format::styled(at, offset, style, settings),
        None => timestamp.to_string(),
    }
}

/// "3 days ago" / "in 2 hours", with the web app's unit thresholds (`DateFormatter.ts`).
fn format_relative(diff_seconds: i64) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;

    let magnitude = diff_seconds.unsigned_abs();
    let days = magnitude / DAY;
    let (count, unit) = if days >= 365 {
        (days / 365, "year")
    } else if days >= 30 {
        (days / 30, "month")
    } else if days >= 7 {
        (days / 7, "week")
    } else if days > 0 {
        (days, "day")
    } else if magnitude >= HOUR {
        (magnitude / HOUR, "hour")
    } else if magnitude >= MINUTE {
        (magnitude / MINUTE, "minute")
    } else {
        (magnitude, "second")
    };
    let plural = if count == 1 { "" } else { "s" };
    if diff_seconds >= 0 {
        format!("in {count} {unit}{plural}")
    } else {
        format!("{count} {unit}{plural} ago")
    }
}

//! Message content: the Markdown AST of the fork's parser (the one the server and the web
//! app run) drawn as iced rich text.
//!
//! ```text
//! let nodes = parse_message(&message.content);          // once per message; cache it
//! rich_text(&nodes, &ctx).map(UiMessage::RichText)       // in `view`
//! rich_text::wanted(&nodes, &endpoints)                  // the emoji images to request
//! ```
//!
//! - [`parse_message`] parses with the flags of message rendering.
//! - [`blocks`] / [`spans`] turn the AST into the span model ([`SpanModel`]): pure data,
//!   which is what the tests assert on.
//! - [`rich_text`] draws the model. It emits [`Message`]s; the widget does no I/O and keeps
//!   no state: the caller opens links and stores which spoilers are revealed
//!   ([`RenderCtx::revealed_spoilers`]).
//! - Emoji (Text chat spec §7): the parser gets an emoji context from `flaxative-emoji`
//!   ([`emoji::parser_context`]), so `:name:` and Unicode emoji are emoji nodes as in the web
//!   app. With [`RenderCtx::emoji`] set, a paragraph with emoji is drawn by the
//!   [`InlineFlow`] widget with the emoji as images (1.5 em, or 3 rem when the message is
//!   only emoji: [`is_jumbo`]); without it, or for right-to-left text, by iced's `rich_text`
//!   with the emoji as the system font's glyphs.
//! - Selection (#946): [`rich_text_selectable`] draws a message's text as the blocks of its
//!   text selection (paragraphs and code blocks, numbered in document order), and
//!   [`selectable_blocks`] gives their displayed text, which positions count in and copying
//!   copies from. Both walk the blocks in the same order.

mod ast_to_spans;
mod code_block;
pub use code_block::code_text;
pub mod highlight;

use std::collections::BTreeSet;

use flaxative_core::selectors::settings_pages;
use flaxative_core::theme_css::Part;
use flaxative_core::time::TimeSettings;
use fluxer_markdown_parser::ast::EmojiKind;
use fluxer_markdown_parser::{MarkdownParser, Node, ParserFlags};
use fluxer_proto::{Endpoints, Snowflake};
use iced::font::{Style as FontStyle, Weight};
use iced::widget::text::{LineHeight, Span};
use iced::widget::{Column, column, container, mouse_area, row};
use iced::{Color, Element, Font, Length, Pixels, border};
use time::UtcOffset;
use url::Url;

pub use self::ast_to_spans::{Block, STRIKETHROUGH_DIM, SpanModel, blocks, list_marker, spans};
pub use self::code_block::{code_block, code_block_selectable};
use crate::theme::fonts::{FONT_MONO, FONT_SANS};
use crate::theme::skin::surface;
use crate::theme::{TEXT_WRAPPING, Theme, Tokens};
use crate::widgets::emoji::{self, BASELINE_SHIFT, EmojiImages, EmojiRef, INLINE_SIZE, JUMBO_SIZE};
use crate::widgets::emoji_text;
use crate::widgets::inline_flow::{self, InlineFlow, Pill, Run, Shape};
use crate::widgets::text_selection::{self, BlockKind, BlockText, Leaf, Marks};

/// Message text size (the web app's 1rem).
const TEXT_SIZE: f32 = 16.0;
/// `code.inline`: 85 % of the surrounding text.
const INLINE_CODE_SCALE: f32 = 0.85;
/// `.mention`, `code.inline`: 0.1875rem corners.
const INLINE_RADIUS: f32 = 3.0;
/// `.blockquoteDivider`: 0.25rem wide, 0.25rem corners.
const QUOTE_BAR: f32 = 4.0;
/// `.blockquoteDivider`: margin-inline-end 0.75rem.
const QUOTE_GAP: f32 = 12.0;
/// Vertical gap between blocks (`.blockquoteContainer`, `.blockSpoilerWrapper`: 0.25rem).
const BLOCK_GAP: f32 = 4.0;

/// Flags of message rendering: everything except headings, lists, tables and alerts, which
/// stay literal text in a message.
const MESSAGE_FLAGS: u32 = ParserFlags::ALL
    & !(ParserFlags::ALLOW_HEADINGS
        | ParserFlags::ALLOW_LISTS
        | ParserFlags::ALLOW_TABLES
        | ParserFlags::ALLOW_ALERTS);

/// `RESTRICTED_USER_BIO_FLAGS` (`fork:fluxer_app/src/features/messaging/utils/markdown/MarkdownParserFlags.ts:37-46`):
/// no headings, code blocks, role or everyone mentions, subtext, tables or alerts. Lists are
/// drawn ([`Block::List`], #218).
const BIO_FLAGS: u32 = ParserFlags::ALL
    & !(ParserFlags::ALLOW_HEADINGS
        | ParserFlags::ALLOW_CODE_BLOCKS
        | ParserFlags::ALLOW_ROLE_MENTIONS
        | ParserFlags::ALLOW_EVERYONE_MENTIONS
        | ParserFlags::ALLOW_SUBTEXT
        | ParserFlags::ALLOW_TABLES
        | ParserFlags::ALLOW_ALERTS);

/// Parses a profile bio, with [`BIO_FLAGS`]. Like [`parse_message`], never nothing.
#[must_use]
pub fn parse_bio(content: &str) -> Vec<Node> {
    MarkdownParser::new(BIO_FLAGS, emoji::parser_context(content))
        .parse(content)
        .unwrap_or_else(|_| {
            vec![Node::Text {
                content: content.to_owned(),
            }]
        })
}

/// Parses message content into the Markdown AST. Content the parser rejects (it bounds
/// input size and node count) comes back as one literal text node: never nothing, never a
/// panic.
#[must_use]
pub fn parse_message(content: &str) -> Vec<Node> {
    MarkdownParser::new(MESSAGE_FLAGS, emoji::parser_context(content))
        .parse(content)
        .unwrap_or_else(|_| {
            vec![Node::Text {
                content: content.to_owned(),
            }]
        })
}

/// `INVITE_LINK_MASKED_DESCRIPTOR` (`messaging/components/markdown/renderers/
/// LinkRenderer.tsx:133-136`): what an invite link reads while streaming privacy masks
/// invite links.
pub const INVITE_LINK_MASKED: &str = "Invite link masked while sharing";

/// `nodes` with every invite link of the instance (`flaxative_core::invites::link_code`)
/// drawn as [`INVITE_LINK_MASKED`] in the link colour and not clickable
/// (`LinkRenderer.tsx:760-766`), while streaming privacy masks invite links (Settings plan
/// Task 22); `None` when nothing is masked. Its links have no URL: the span builder draws a
/// link without one as text.
#[must_use]
pub fn mask_invite_links(app: &flaxative_core::App, nodes: &[Node]) -> Option<Vec<Node>> {
    if !flaxative_core::settings::streamer::masks(app).invite_links {
        return None;
    }
    let endpoints = app.session.endpoints.as_ref()?;
    let is_invite = |url: &str| flaxative_core::invites::link_code(url, endpoints).is_some();
    let mut masked = nodes.to_vec();
    mask_in(&mut masked, &is_invite).then_some(masked)
}

/// `text` with every invite link of the instance replaced by [`INVITE_LINK_MASKED`], for text
/// drawn as plain text, while streaming privacy masks invite links (#1244): the links are the
/// ones [`mask_invite_links`] masks in the parsed text, and a Markdown link `[label](url)` or a
/// wrapped `<url>` is replaced whole, as the original's renderer draws one masked link
/// (`LinkRenderer.tsx:760-766`). `None` when nothing is masked.
#[must_use]
pub fn mask_invite_urls(app: &flaxative_core::App, text: &str) -> Option<String> {
    if !flaxative_core::settings::streamer::masks(app).invite_links {
        return None;
    }
    let endpoints = app.session.endpoints.as_ref()?;
    let found = std::cell::RefCell::new(Vec::<String>::new());
    let is_invite = |url: &str| {
        let invite =
            !url.is_empty() && flaxative_core::invites::link_code(url, endpoints).is_some();
        if invite {
            found.borrow_mut().push(url.to_owned());
        }
        invite
    };
    let mut nodes = parse_message(text);
    if !mask_in(&mut nodes, &is_invite) {
        return None;
    }
    let mut urls = found.into_inner();
    // The longest first, so that no link is cut by a shorter one it starts with.
    urls.sort_unstable_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    urls.dedup();
    let mut masked = text.to_owned();
    for url in &urls {
        masked = replace_markdown_links(&masked, url);
        masked = masked.replace(&format!("<{url}>"), INVITE_LINK_MASKED);
        masked = masked.replace(url.as_str(), INVITE_LINK_MASKED);
    }
    Some(masked)
}

/// `text` with every `[label](url)` replaced by [`INVITE_LINK_MASKED`].
fn replace_markdown_links(text: &str, url: &str) -> String {
    let target = format!("]({url})");
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(&target) {
        let end = at + target.len();
        if let Some(open) = rest[..at].rfind('[') {
            out.push_str(&rest[..open]);
            out.push_str(INVITE_LINK_MASKED);
        } else {
            out.push_str(&rest[..end]);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Masks the invite links of `nodes` in place; whether one was.
fn mask_in(nodes: &mut [Node], is_invite: &dyn Fn(&str) -> bool) -> bool {
    let mut any = false;
    for node in nodes {
        any |= match node {
            // Both are asked (`|`, not `||`): `mask_invite_urls` records each form it sees.
            Node::Link {
                text, url, raw_url, ..
            } if is_invite(url) | is_invite(raw_url) => {
                *text = Some(Box::new(Node::Text {
                    content: INVITE_LINK_MASKED.to_owned(),
                }));
                url.clear();
                raw_url.clear();
                true
            }
            Node::Link {
                text: Some(text), ..
            } => mask_in(std::slice::from_mut(&mut **text), is_invite),
            Node::Blockquote { children, .. }
            | Node::Strong { children }
            | Node::Emphasis { children }
            | Node::Underline { children }
            | Node::Strikethrough { children }
            | Node::Spoiler { children, .. }
            | Node::Heading { children, .. }
            | Node::Subtext { children }
            | Node::Sequence { children }
            | Node::TableCell { children }
            | Node::Alert { children, .. } => mask_in(children, is_invite),
            Node::List { items, .. } => items.iter_mut().fold(false, |any, item| {
                mask_in(&mut item.children, is_invite) | any
            }),
            Node::Table { header, rows, .. } => {
                mask_in(std::slice::from_mut(&mut **header), is_invite) | mask_in(rows, is_invite)
            }
            Node::TableRow { cells } => mask_in(cells, is_invite),
            _ => false,
        };
    }
    any
}

/// What rendering needs from outside the AST. The widget does no lookups or I/O itself.
#[derive(Clone, Copy)]
pub struct RenderCtx<'a> {
    /// Display name of a user, without the `@`.
    pub resolve_user: &'a dyn Fn(Snowflake) -> String,
    /// Name of a channel, without the `#`.
    pub resolve_channel: &'a dyn Fn(Snowflake) -> String,
    /// Name of a role, without the `@`.
    pub resolve_role: &'a dyn Fn(Snowflake) -> String,
    /// Colour of a role; `None` when the role has none (or is unknown).
    pub resolve_role_color: &'a dyn Fn(Snowflake) -> Option<Color>,
    /// Spoilers of this message the user has revealed, by spoiler index (see
    /// [`SpanModel::spoiler`]). Toggle an index on [`Message::SpoilerToggled`].
    pub revealed_spoilers: &'a BTreeSet<usize>,
    /// The user's UTC offset, for `<t:…>` timestamps.
    pub utc_offset: UtcOffset,
    /// The current time in Unix seconds, for relative timestamps.
    pub now_unix: i64,
    /// Where emoji images come from; `None` draws emoji as the system font's glyphs.
    pub emoji: Option<EmojiImages<'a>>,
    /// Animated custom emoji play (`animate_emoji`); otherwise their first frame shows.
    pub animate_emoji: bool,
    /// The user's chat font size and time formats ([`TextDisplay::of`]).
    pub display: TextDisplay,
}

/// What the user's settings change in message text (Settings spec §7.1, §7.4, §10.1): the
/// chat font size, which scales the text, its code blocks and its embeds' text (the original
/// sets `--font-size` on the message list, `useThemeCssVariables.ts:32-37`), the time and
/// date formats of its `<t:…>` timestamps, and the two Accessibility → Visual switches the
/// span builder reads (`useThemeCssVariables.ts:91-100`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextDisplay {
    /// "Chat font size", in px (16 by default).
    pub font_size: f32,
    /// The account's time and date formats.
    pub time: TimeSettings,
    /// "Always underline links" (`--link-decoration: underline`), off by default.
    pub underline_links: bool,
    /// "Dim strikethrough text" (`--markup-strikethrough-color: color-mix(in srgb,
    /// currentColor 55%, transparent)`), on by default.
    pub dim_strikethrough: bool,
}

impl Default for TextDisplay {
    /// 16 px, Auto and Auto, the account's defaults for the two Visual switches (links not
    /// underlined, strikethrough dimmed).
    fn default() -> Self {
        Self {
            font_size: TEXT_SIZE,
            time: TimeSettings::default(),
            underline_links: false,
            dim_strikethrough: true,
        }
    }
}

impl TextDisplay {
    /// The account's settings as shown (`selectors::settings_pages`).
    #[must_use]
    pub fn of(app: &flaxative_core::App) -> Self {
        let values = settings_pages::accessibility(app);
        Self {
            font_size: settings_pages::message_display(app).font_size,
            time: settings_pages::time_settings(app),
            underline_links: values.always_underline_links,
            dim_strikethrough: values.dim_strikethrough_text,
        }
    }

    /// Text that is not message text (a bio, a forum's guidelines): the default size, with
    /// the account's time formats and Visual switches, which the original applies to every
    /// `.markup`.
    #[must_use]
    pub fn markup(app: &flaxative_core::App) -> Self {
        Self {
            font_size: TEXT_SIZE,
            ..Self::of(app)
        }
    }

    /// How much larger than the default 16 px the text is: what the sizes given for 16 px
    /// (code blocks, embeds) are multiplied by.
    #[must_use]
    pub fn scale(self) -> f32 {
        self.font_size / TEXT_SIZE
    }
}

/// What the user did in a piece of rich text.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// A link was clicked; the caller opens it as an external link (`UserAction::OpenExternal`:
    /// at once for a trusted host, else behind the external-link warning).
    LinkClicked(String),
    /// A spoiler was clicked; the caller toggles its index in
    /// [`RenderCtx::revealed_spoilers`].
    SpoilerToggled(usize),
    /// A user mention was right-pressed at `position` (window coordinates): the caller opens
    /// the user's menu (`MentionRenderer.tsx` → `PreloadableUserPopout`, Daily use 31). Only
    /// [`rich_text`] (message text) sends it.
    UserMenu {
        user_id: Snowflake,
        position: iced::Point,
    },
    /// A user mention was clicked; `bounds` is the mention's piece in window coordinates:
    /// the caller opens the user's profile popout next to it (`MentionRenderer.tsx` →
    /// `PreloadableUserPopout`, Daily use 38). Only [`rich_text`] (message text) sends it.
    UserPopout {
        user_id: Snowflake,
        bounds: iced::Rectangle,
    },
    /// The text was pressed or dragged on (only [`rich_text_selectable`] sends it).
    Select(text_selection::Event),
}

/// What a click on a span does.
#[derive(Debug, Clone)]
enum Target {
    Url(String),
    Spoiler(usize),
}

impl From<Target> for Message {
    fn from(target: Target) -> Self {
        match target {
            Target::Url(url) => Self::LinkClicked(url),
            Target::Spoiler(index) => Self::SpoilerToggled(index),
        }
    }
}

/// Draws a parsed message. The element owns what it shows: it borrows neither the nodes
/// nor the context.
pub fn rich_text<'a>(nodes: &[Node], ctx: &RenderCtx<'_>) -> Element<'a, Message, Theme> {
    let draw = Draw {
        metrics: Metrics::message(ctx.display.font_size),
        code_scale: ctx.display.scale(),
        emoji: ctx.emoji,
        animate: ctx.animate_emoji,
        jumbo: is_jumbo(nodes),
        user_menus: true,
        select: None,
        weight: Weight::Normal,
        wrap: true,
    };
    view_blocks(blocks(nodes, ctx), draw, &mut 0)
}

/// [`rich_text`] whose paragraphs and code blocks are the blocks of the message's text
/// selection, `marks` being the message's selection when it has one.
pub fn rich_text_selectable<'a>(
    nodes: &[Node],
    ctx: &RenderCtx<'_>,
    marks: Option<Marks>,
) -> Element<'a, Message, Theme> {
    let blocks = blocks(nodes, ctx);
    let draw = Draw {
        metrics: Metrics::message(ctx.display.font_size),
        code_scale: ctx.display.scale(),
        emoji: ctx.emoji,
        animate: ctx.animate_emoji,
        jumbo: is_jumbo(nodes),
        user_menus: true,
        select: Some(Select {
            marks,
            count: leaf_count(&blocks),
        }),
        weight: Weight::Normal,
        wrap: true,
    };
    view_blocks(blocks, draw, &mut 0)
}

/// The displayed text of the blocks [`rich_text_selectable`] draws, in the same order.
#[must_use]
pub fn selectable_blocks(nodes: &[Node], ctx: &RenderCtx<'_>) -> Vec<BlockText> {
    fn walk(blocks: Vec<Block>, out: &mut Vec<BlockText>) {
        for block in blocks {
            match block {
                Block::Paragraph(spans) => {
                    let mut text = String::new();
                    let mut hidden = Vec::new();
                    let mut at = 0;
                    for span in spans {
                        let chars = span.text.chars().count();
                        if span.hidden {
                            hidden.push(at..at + chars);
                        }
                        text.push_str(&span.text);
                        at += chars;
                    }
                    out.push(BlockText {
                        text,
                        kind: BlockKind::Text,
                        hidden,
                    });
                }
                Block::Code {
                    content, hidden, ..
                } => {
                    let chars = content.chars().count();
                    out.push(BlockText {
                        text: content,
                        kind: BlockKind::Code,
                        hidden: if hidden {
                            std::iter::once(0..chars).collect()
                        } else {
                            Vec::new()
                        },
                    });
                }
                Block::Quote(inner) => walk(inner, out),
                Block::List { items, .. } => {
                    for item in items {
                        walk(item, out);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(blocks(nodes, ctx), &mut out);
    out
}

/// How many paragraphs and code blocks `blocks` has, quotes' included.
fn leaf_count(blocks: &[Block]) -> usize {
    blocks
        .iter()
        .map(|block| match block {
            Block::Quote(inner) => leaf_count(inner),
            Block::List { items, .. } => items.iter().map(|item| leaf_count(item)).sum(),
            Block::Paragraph(_) | Block::Code { .. } => 1,
        })
        .sum()
}

/// [`rich_text`] at another text size and line height (a profile bio: 14 px, 1.5).
pub fn rich_text_sized<'a>(
    nodes: &[Node],
    ctx: &RenderCtx<'_>,
    size: f32,
    line_height: f32,
) -> Element<'a, Message, Theme> {
    let draw = Draw {
        metrics: Metrics { size, line_height },
        code_scale: ctx.display.scale(),
        emoji: ctx.emoji,
        animate: ctx.animate_emoji,
        jumbo: false,
        user_menus: false,
        select: None,
        weight: Weight::Normal,
        wrap: true,
    };
    view_blocks(blocks(nodes, ctx), draw, &mut 0)
}

/// [`rich_text_sized`] with the text that has no weight of its own at `weight` (an embed's
/// title and field names, `font-weight: 600`). Spans without a colour of their own take the
/// enclosing container's text colour (a linked title's `--text-link`).
pub fn rich_text_weighted<'a>(
    nodes: &[Node],
    ctx: &RenderCtx<'_>,
    size: f32,
    line_height: f32,
    weight: Weight,
) -> Element<'a, Message, Theme> {
    let draw = Draw {
        metrics: Metrics { size, line_height },
        code_scale: ctx.display.scale(),
        emoji: ctx.emoji,
        animate: ctx.animate_emoji,
        jumbo: false,
        user_menus: false,
        select: None,
        weight,
        wrap: true,
    };
    view_blocks(blocks(nodes, ctx), draw, &mut 0)
}

/// [`rich_text_sized`] on one line (`white-space: nowrap`: the caller clips it), with the text
/// that has no weight of its own at `weight` (a markup inside a `font-weight` of the
/// original: the DM list's preview, `.dmItemSubtext`, 500).
pub fn rich_text_line<'a>(
    nodes: &[Node],
    ctx: &RenderCtx<'_>,
    size: f32,
    line_height: f32,
    weight: Weight,
) -> Element<'a, Message, Theme> {
    let draw = Draw {
        metrics: Metrics { size, line_height },
        code_scale: ctx.display.scale(),
        emoji: ctx.emoji,
        animate: ctx.animate_emoji,
        jumbo: false,
        user_menus: false,
        select: None,
        weight,
        wrap: false,
    };
    view_blocks(blocks(nodes, ctx), draw, &mut 0)
}

/// `shouldRenderAsJumboEmojis` (`JumboDetector.ts`): the message's top-level nodes are 1 to
/// 30 emoji and white space. (The web app never draws jumbo emoji in compact mode, which
/// this client does not have yet.)
#[must_use]
pub fn is_jumbo(nodes: &[Node]) -> bool {
    flaxative_emoji::is_jumbo(nodes.iter().map(|node| match node {
        Node::Emoji { .. } => flaxative_emoji::JumboToken::Emoji,
        Node::Text { content } => flaxative_emoji::JumboToken::Text(content),
        _ => flaxative_emoji::JumboToken::Other,
    }))
}

/// Every emoji of the message, in document order.
fn emoji_refs(nodes: &[Node], out: &mut Vec<EmojiRef>) {
    for node in nodes {
        match node {
            Node::Emoji {
                kind: EmojiKind::Standard { raw, .. },
            } => out.push(EmojiRef::Unicode(raw.clone())),
            Node::Emoji {
                kind: EmojiKind::Custom { name, id, animated },
            } => {
                if let Ok(id) = id.parse::<u64>() {
                    out.push(EmojiRef::Custom {
                        id: Snowflake(id),
                        name: name.clone(),
                        animated: *animated,
                    });
                }
            }
            Node::Sequence { children }
            | Node::Strong { children }
            | Node::Emphasis { children }
            | Node::Underline { children }
            | Node::Strikethrough { children }
            | Node::Subtext { children }
            | Node::Spoiler { children, .. }
            | Node::Blockquote { children, .. } => emoji_refs(children, out),
            Node::Link {
                text: Some(text), ..
            } => emoji_refs(std::slice::from_ref(text), out),
            _ => {}
        }
    }
}

/// The users and the roles a parsed message mentions, each in document order without
/// repeats: whose names its mention pills draw, with their emoji as images once loaded
/// (#655, #1566). Request those emoji with [`emoji_text::wanted`] on the resolved names.
#[must_use]
pub fn mentions(nodes: &[Node]) -> (Vec<Snowflake>, Vec<Snowflake>) {
    fn walk(nodes: &[Node], users: &mut Vec<Snowflake>, roles: &mut Vec<Snowflake>) {
        use fluxer_markdown_parser::ast::MentionKind;
        for node in nodes {
            match node {
                Node::Mention {
                    kind: MentionKind::User { id },
                } => {
                    if let Ok(id) = id.parse::<u64>().map(Snowflake)
                        && !users.contains(&id)
                    {
                        users.push(id);
                    }
                }
                Node::Mention {
                    kind: MentionKind::Role { id },
                } => {
                    if let Ok(id) = id.parse::<u64>().map(Snowflake)
                        && !roles.contains(&id)
                    {
                        roles.push(id);
                    }
                }
                Node::Sequence { children }
                | Node::Strong { children }
                | Node::Emphasis { children }
                | Node::Underline { children }
                | Node::Strikethrough { children }
                | Node::Subtext { children }
                | Node::Spoiler { children, .. }
                | Node::Blockquote { children, .. } => walk(children, users, roles),
                Node::Link {
                    text: Some(text), ..
                } => walk(std::slice::from_ref(text), users, roles),
                _ => {}
            }
        }
    }
    let (mut users, mut roles) = (Vec::new(), Vec::new());
    walk(nodes, &mut users, &mut roles);
    (users, roles)
}

/// The emoji images a parsed message shows, still variants, in document order without
/// repeats: Twemoji SVGs and custom emoji at the message rung (the enlarged one for a jumbo
/// message). Request them so [`rich_text`] can draw them.
#[must_use]
pub fn wanted(nodes: &[Node], endpoints: &Endpoints) -> Vec<Url> {
    wanted_with(nodes, endpoints, false)
}

/// The animated variants of the message's animated custom emoji, to request while they play.
#[must_use]
pub fn wanted_animated(nodes: &[Node], endpoints: &Endpoints) -> Vec<Url> {
    wanted_with(nodes, endpoints, true)
}

fn wanted_with(nodes: &[Node], endpoints: &Endpoints, animated: bool) -> Vec<Url> {
    let size = if is_jumbo(nodes) {
        JUMBO_SIZE
    } else {
        INLINE_SIZE
    };
    let mut refs = Vec::new();
    emoji_refs(nodes, &mut refs);
    let mut urls: Vec<Url> = Vec::new();
    for emoji in refs {
        let url = if animated {
            matches!(emoji, EmojiRef::Custom { animated: true, .. })
                .then(|| emoji::url(&emoji, endpoints, size, true))
                .flatten()
        } else {
            emoji::url(&emoji, endpoints, size, false)
        };
        if let Some(url) = url
            && !urls.contains(&url)
        {
            urls.push(url);
        }
    }
    urls
}

/// The shapes [`InlineFlow`] lays out for a paragraph of message text (16 px): what
/// [`rich_text`] draws, as data.
#[must_use]
pub fn flow_shapes(spans: &[SpanModel], jumbo: bool) -> Vec<Shape<'_>> {
    spans
        .iter()
        .map(|span| flow_piece(span, TEXT_SIZE, jumbo).shape(&span.text))
        .collect()
}

/// How the paragraphs are drawn.
#[derive(Clone, Copy)]
struct Draw<'a> {
    metrics: Metrics,
    /// Code blocks' size against the default chat font size ([`TextDisplay::scale`]).
    code_scale: f32,
    emoji: Option<EmojiImages<'a>>,
    animate: bool,
    /// The message is only emoji: they are drawn at 3 rem.
    jumbo: bool,
    /// A right press on a user mention sends [`Message::UserMenu`], a click
    /// [`Message::UserPopout`] (message text only).
    user_menus: bool,
    /// The blocks are selectable ([`rich_text_selectable`]).
    select: Option<Select>,
    /// The weight of text without its own ([`rich_text_line`]; normal elsewhere).
    weight: Weight,
    /// Paragraphs wrap ([`TEXT_WRAPPING`]), or stay on one line ([`rich_text_line`]).
    wrap: bool,
}

/// The message's selection, for its blocks.
#[derive(Clone, Copy)]
struct Select {
    marks: Option<Marks>,
    /// How many blocks the message has.
    count: usize,
}

impl Draw<'_> {
    /// Block `index`'s place in the selection, when the blocks are selectable.
    fn leaf(&self, index: usize) -> Option<Leaf> {
        self.select.map(|select| Leaf {
            block: index,
            first: index == 0,
            last: index + 1 == select.count,
            marks: select.marks,
        })
    }
}

/// Text size and line height of the paragraphs.
#[derive(Clone, Copy)]
struct Metrics {
    size: f32,
    line_height: f32,
}

impl Metrics {
    /// Message text at `font_size` px: the line height keeps its ratio to the text (22 px
    /// at the default 16 px).
    fn message(font_size: f32) -> Self {
        Self {
            size: font_size,
            line_height: crate::theme::view_message_line() * font_size / TEXT_SIZE,
        }
    }
}

/// The blocks, `next` being the index of the first paragraph or code block among them.
fn view_blocks<'a>(
    blocks: Vec<Block>,
    draw: Draw<'_>,
    next: &mut usize,
) -> Element<'a, Message, Theme> {
    let mut elements: Vec<Element<'a, Message, Theme>> = blocks
        .into_iter()
        .map(|block| view_block(block, draw, next))
        .collect();
    if elements.len() == 1
        && let Some(only) = elements.pop()
    {
        return only;
    }
    Column::with_children(elements)
        .spacing(BLOCK_GAP)
        .width(Length::Fill)
        .into()
}

fn view_block<'a>(block: Block, draw: Draw<'_>, next: &mut usize) -> Element<'a, Message, Theme> {
    match block {
        Block::Paragraph(spans) => {
            let leaf = draw.leaf(*next);
            *next += 1;
            match draw.emoji {
                Some(images) if wants_flow(&spans) => {
                    flow_paragraph(&spans, draw, Some(&images), leaf)
                }
                // A user mention that opens a menu needs the flow, which knows its runs.
                _ if draw.user_menus && has_user_mention(&spans) => {
                    flow_paragraph(&spans, draw, None, leaf)
                }
                _ => paragraph(&spans, draw, leaf),
            }
        }
        Block::Code {
            language,
            content,
            spoiler,
            hidden,
        } => {
            let leaf = draw.leaf(*next);
            *next += 1;
            let select = leaf.map(|leaf| -> code_block::Select<'a, Message> {
                (leaf, Box::new(Message::Select))
            });
            let block = code_block_selectable(
                language.as_deref(),
                &content,
                hidden,
                select,
                draw.code_scale,
            );
            match spoiler {
                Some(index) => mouse_area(block)
                    .on_press(Message::SpoilerToggled(index))
                    .interaction(iced::mouse::Interaction::Pointer)
                    .into(),
                None => block,
            }
        }
        Block::Quote(inner) => {
            let quote = row![
                container(iced::widget::Space::new())
                    .width(QUOTE_BAR)
                    .height(Length::Fill)
                    .style(surface(Part::BlockquoteBar, |theme: &Theme| {
                        container::Style {
                            background: Some(theme.colors().interactive_muted.into()),
                            border: border::rounded(QUOTE_BAR),
                            ..container::Style::default()
                        }
                    })),
                container(view_blocks(inner, draw, next))
                    .padding([4, 0])
                    .width(Length::Fill),
            ]
            .spacing(QUOTE_GAP)
            .height(Length::Shrink);
            container(quote)
                .style(surface(Part::Blockquote, |_| container::Style::default()))
                .into()
        }
        // `.markup ul, ol`: 0.25rem above, the items 0.25rem apart; the marker outside the
        // text, in a 1.25rem margin (`calc(0.65em + digits × 0.6em)` for numbers).
        Block::List {
            ordered,
            start,
            depth,
            items,
        } => {
            let size = draw.metrics.size;
            let last = start.saturating_add(items.len().saturating_sub(1));
            #[expect(clippy::cast_precision_loss, reason = "a few digits")]
            let margin = if ordered {
                size * (0.65 + 0.6 * last.to_string().len() as f32)
            } else {
                LIST_MARGIN
            };
            let rows: Vec<Element<'a, Message, Theme>> = items
                .into_iter()
                .enumerate()
                .map(|(index, item)| {
                    let marker =
                        iced::widget::text(ast_to_spans::list_marker(ordered, start, depth, index))
                            .size(size)
                            .line_height(LineHeight::Absolute(Pixels(draw.metrics.line_height)))
                            .wrapping(iced::widget::text::Wrapping::None);
                    row![
                        container(marker)
                            .width(margin)
                            .align_x(iced::alignment::Horizontal::Right)
                            .padding(iced::Padding {
                                right: LIST_MARKER_GAP,
                                ..iced::Padding::ZERO
                            }),
                        container(view_blocks(item, draw, next)).width(Length::Fill),
                    ]
                    .into()
                })
                .collect();
            container(Column::with_children(rows).spacing(BLOCK_GAP))
                .padding(iced::Padding {
                    top: BLOCK_GAP,
                    ..iced::Padding::ZERO
                })
                .width(Length::Fill)
                .into()
        }
    }
}

/// `.markup ul { margin-inline-start: 1.25rem }`.
const LIST_MARGIN: f32 = 20.0;
/// The space between an outside marker and its item's text (about 0.5em).
const LIST_MARKER_GAP: f32 = 6.0;

fn paragraph<'a>(
    spans: &[SpanModel],
    draw: Draw<'_>,
    leaf: Option<Leaf>,
) -> Element<'a, Message, Theme> {
    let (metrics, weight) = (draw.metrics, draw.weight);
    let wrapping = if draw.wrap {
        TEXT_WRAPPING
    } else {
        iced::widget::text::Wrapping::None
    };
    let theme = crate::theme::view_theme();
    let base = Font {
        weight,
        ..FONT_SANS
    };
    let spans: Vec<Span<'static, Target>> = spans
        .iter()
        .map(|span| iced_span(span, theme.tokens(), metrics.size, weight))
        .collect();
    let runs = leaf.map(|_| {
        spans
            .iter()
            .map(|span| text_selection::Run {
                text: span.text.to_string(),
                font: span.font,
                size: span.size.map(|size| size.0),
            })
            .collect::<Vec<_>>()
    });
    let element: Element<'a, Message, Theme> = iced::widget::rich_text(spans)
        .on_link_click(Message::from)
        .wrapping(wrapping)
        .size(metrics.size)
        .line_height(LineHeight::Absolute(Pixels(metrics.line_height)))
        .font(base)
        .width(Length::Fill)
        .into();
    match (leaf, runs) {
        (Some(leaf), Some(runs)) => text_selection::selectable(
            element,
            runs,
            text_selection::Metrics {
                font: base,
                size: metrics.size,
                line_height: metrics.line_height,
                wrapping,
                shaping: iced::widget::text::Shaping::Advanced,
            },
            leaf,
            Message::Select,
        ),
        _ => element,
    }
}

/// Whether a paragraph of `spans` is drawn with [`InlineFlow`] when there are emoji images
/// ([`wants_flow`]).
#[must_use]
pub fn uses_flow(spans: &[SpanModel]) -> bool {
    wants_flow(spans)
}

/// Whether a paragraph is drawn with [`InlineFlow`]: it has an emoji to show as an image
/// (right-to-left text too: the flow orders it by the bidi algorithm, #295).
fn wants_flow(spans: &[SpanModel]) -> bool {
    spans
        .iter()
        .any(|span| (span.emoji.is_some() && !span.hidden) || emoji_pill(span))
}

/// Whether a span is a mention pill (a channel's, a role's, a user's) whose name has Unicode
/// emoji: with images it is drawn as one box, its emoji as images (#655). A user's box opens
/// the user's menu and popout as its text run does (#1566).
#[must_use]
pub fn emoji_pill(span: &SpanModel) -> bool {
    span.background.is_some()
        && !span.mono
        && !span.hidden
        && span.emoji.is_none()
        && span.link.is_none()
        && span.spoiler.is_none()
        && !span.text.is_ascii()
        && !emoji::unicode_ranges(&span.text).is_empty()
}

/// A mention pill with emoji in its name ([`emoji_pill`]) as one box of the flow: the fill
/// as a text pill's (the glyphs' em box plus a little, its corners rounded), the name in it
/// with its emoji as images, on the paragraph's baseline. A user's opens the user's menu on
/// a right press and their popout on a click, as [`flow_paragraph`]'s text runs do.
fn emoji_pill_box<'a>(
    span: &SpanModel,
    draw: Draw<'_>,
    images: &EmojiImages<'_>,
) -> Run<'a, Message> {
    let size = draw.metrics.size;
    let line_height = draw.metrics.line_height;
    let font = span_font_on(span, draw.weight);
    let pieces = emoji_text::pieces(&span.text, Some(images));
    let emoji_side = emoji_text::emoji_side(size, line_height);
    let content_width: f32 = pieces
        .iter()
        .map(|piece| match piece {
            emoji_text::Piece::Text(text) => inline_flow::measure_text(text, font, size),
            emoji_text::Piece::Emoji { .. } => emoji_side,
        })
        .sum();
    let padding = 2.0;
    // Rounded up, so the name is never cut by its own box.
    let width = (content_width + 2.0 * padding).ceil();
    let baseline = inline_flow::baseline_offset(line_height, size);
    let fill_height = (size * 1.25).min(line_height);
    let fill_top = baseline - size * 0.97 - (fill_height - size * 1.21) / 2.0;
    let fill = span.background.unwrap_or(Color::TRANSPARENT);
    let color = span.color;
    let name = emoji_text::EmojiText::new(pieces)
        .size(size)
        .line_height(line_height)
        .font(font)
        .style(move |_: &Theme| iced::widget::text::Style { color });
    let content = iced::widget::stack![
        column![
            iced::widget::Space::new().height(fill_top.max(0.0)),
            container(iced::widget::Space::new())
                .width(Length::Fill)
                .height(fill_height)
                .style(move |_: &Theme| container::Style {
                    background: Some(fill.into()),
                    border: border::rounded(INLINE_RADIUS),
                    ..container::Style::default()
                }),
        ],
        container(name).padding([0.0, padding]),
    ]
    .width(width)
    .height(line_height);
    let user = span.user.filter(|_| draw.user_menus);
    Run::Box {
        width,
        height: line_height,
        baseline_shift: line_height - baseline,
        content: content.into(),
        on_right_press: user.map(|user_id| -> Box<dyn Fn(iced::Point) -> Message + 'a> {
            Box::new(move |position| Message::UserMenu { user_id, position })
        }),
        on_click: user.map(|user_id| -> Box<dyn Fn(iced::Rectangle) -> Message + 'a> {
            Box::new(move |bounds| Message::UserPopout { user_id, bounds })
        }),
    }
}

/// Whether a paragraph has a user mention that shows (not under a covered spoiler).
fn has_user_mention(spans: &[SpanModel]) -> bool {
    spans.iter().any(|span| span.user.is_some() && !span.hidden)
}

/// What one span becomes in the flow, before its content is attached.
enum Piece {
    Text {
        font: Font,
        size: f32,
        color: Option<Color>,
        background: Option<Pill>,
        target: Option<Target>,
    },
    Emoji {
        emoji: EmojiRef,
        size: f32,
    },
}

impl Piece {
    fn shape<'s>(&self, text: &'s str) -> Shape<'s> {
        match self {
            Self::Text {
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
            Self::Emoji { size, .. } => Shape::Box {
                width: *size,
                height: *size,
                baseline_shift: BASELINE_SHIFT,
            },
        }
    }
}

/// The span as a flow piece, styled as [`iced_span`] styles it. Emoji are images only when
/// `images` is set; otherwise they are the system font's glyphs, as in [`iced_span`].
fn flow_piece(model: &SpanModel, size: f32, jumbo: bool) -> Piece {
    flow_piece_with(model, size, jumbo, true, Weight::Normal)
}

fn flow_piece_with(
    model: &SpanModel,
    size: f32,
    jumbo: bool,
    images: bool,
    weight: Weight,
) -> Piece {
    if let Some(emoji) = model.emoji.clone().filter(|_| !model.hidden && images) {
        return Piece::Emoji {
            emoji,
            size: if jumbo { JUMBO_SIZE } else { size * 1.5 },
        };
    }
    let theme = crate::theme::view_theme();
    let colors = theme.colors();
    let pill = |color: Color| Pill {
        color,
        radius: INLINE_RADIUS,
        padding: 2.0,
    };
    let (color, background, target) = if model.hidden {
        (
            Some(Color::TRANSPARENT),
            Some(pill(Color {
                a: 0.16,
                ..colors.text_primary
            })),
            model.spoiler.map(Target::Spoiler),
        )
    } else {
        (
            model.color,
            model
                .background
                .or_else(|| model.spoiler.map(|_| colors.spoiler_overlay_color))
                .map(pill),
            model
                .link
                .clone()
                .map(Target::Url)
                .or_else(|| model.spoiler.map(Target::Spoiler)),
        )
    };
    Piece::Text {
        font: span_font_on(model, weight),
        size: if model.mono {
            size * INLINE_CODE_SCALE
        } else {
            size
        },
        color,
        background,
        target,
    }
}

/// A paragraph laid out by [`InlineFlow`]: with emoji images (`images`), or with user
/// mentions that open a menu on a right press.
fn flow_paragraph<'a>(
    spans: &[SpanModel],
    draw: Draw<'_>,
    images: Option<&EmojiImages<'_>>,
    leaf: Option<Leaf>,
) -> Element<'a, Message, Theme> {
    let size = draw.metrics.size;
    let runs: Vec<Run<'a, Message>> = spans
        .iter()
        .map(|span| {
            if let Some(images) = images.filter(|_| emoji_pill(span)) {
                return emoji_pill_box(span, draw, images);
            }
            match (
                flow_piece_with(span, size, draw.jumbo, images.is_some(), draw.weight),
                images,
            ) {
                (Piece::Emoji { emoji, size }, Some(images)) => Run::boxed(
                    size,
                    size,
                    BASELINE_SHIFT * draw.metrics.size / TEXT_SIZE,
                    emoji::view(&emoji, size, images, draw.animate),
                ),
                // Not reached: without images an emoji is a text piece.
                (Piece::Emoji { .. }, None) => {
                    Run::text(span.text.clone(), span_font_on(span, draw.weight), size)
                }
                (
                    Piece::Text {
                        font,
                        size,
                        color,
                        background,
                        target,
                    },
                    _,
                ) => Run::Text {
                    text: span.text.clone(),
                    font,
                    size,
                    color,
                    background,
                    underline: span.underline && !span.hidden,
                    strikethrough: span.strike && !span.hidden,
                    on_press: target.map(Message::from),
                    on_right_press: span.user.filter(|_| draw.user_menus && !span.hidden).map(
                        |user_id| -> Box<dyn Fn(iced::Point) -> Message + 'a> {
                            Box::new(move |position| Message::UserMenu { user_id, position })
                        },
                    ),
                    on_click: span.user.filter(|_| draw.user_menus && !span.hidden).map(
                        |user_id| -> Box<dyn Fn(iced::Rectangle) -> Message + 'a> {
                            Box::new(move |bounds| Message::UserPopout { user_id, bounds })
                        },
                    ),
                },
            }
        })
        .collect();
    let flow = InlineFlow::new(runs)
        .size(size)
        .line_height(draw.metrics.line_height)
        .width(Length::Fill);
    match leaf {
        Some(leaf) => {
            let chars: Vec<usize> = spans.iter().map(|span| span.text.chars().count()).collect();
            flow.selectable(leaf, &chars, Message::Select).into()
        }
        None => flow.into(),
    }
}

/// The font of a span: mono or sans, at the weight and style of its formatting; `weight`
/// for a span whose formatting sets none (normal but in [`rich_text_line`]).
fn span_font_on(model: &SpanModel, weight: Weight) -> Font {
    Font {
        weight: if model.bold {
            // `.markup strong`: 600.
            Weight::Semibold
        } else if model.background.is_some() && !model.mono {
            // `.mention`: 500.
            Weight::Medium
        } else {
            weight
        },
        style: if model.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        ..if model.mono { FONT_MONO } else { FONT_SANS }
    }
}

/// One span of the model as an iced span.
fn iced_span(
    model: &SpanModel,
    tokens: &Tokens,
    size: f32,
    weight: Weight,
) -> Span<'static, Target> {
    let colors = &tokens.colors;
    let mut span: Span<'static, Target> = Span::new(model.text.clone())
        .underline(model.underline)
        .strikethrough(model.strike);

    if model.mono || model.bold || model.italic || model.background.is_some() {
        span = span.font(span_font_on(model, weight));
    }
    if model.mono {
        span = span.size(size * INLINE_CODE_SCALE);
    }

    if model.hidden {
        // `--markup-spoiler-hidden-bg`: the text colour at 16 %, with the text not drawn.
        // A hidden link is not clickable: the first click reveals.
        return span
            .color(Color::TRANSPARENT)
            .background(Color {
                a: 0.16,
                ..colors.text_primary
            })
            .border(border::rounded(INLINE_RADIUS))
            .padding([0, 2])
            .link_maybe(model.spoiler.map(Target::Spoiler));
    }

    span = span.color_maybe(model.color);
    let background = model.background.or_else(|| {
        // A revealed spoiler keeps a faint box so it can be told apart and hidden again.
        model.spoiler.map(|_| colors.spoiler_overlay_color)
    });
    if let Some(background) = background {
        span = span
            .background(background)
            .border(border::rounded(INLINE_RADIUS))
            .padding([0, 2]);
    }
    span.link_maybe(
        model
            .link
            .clone()
            .map(Target::Url)
            .or_else(|| model.spoiler.map(Target::Spoiler)),
    )
}

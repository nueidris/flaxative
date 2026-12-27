//! Rich text: the Markdown AST of the fork's parser maps to the span model the widget
//! draws. The model is tested instead of pixels.

use std::collections::BTreeSet;

use flaxative_ui::theme::tokens::DARK;
use flaxative_ui::widgets::rich_text::{
    Block, Message, RenderCtx, SpanModel, blocks, parse_message, rich_text, spans,
};
use fluxer_markdown_parser::Node;
use fluxer_markdown_parser::ast::{MentionKind, TableAlignment, TimestampStyle};
use fluxer_proto::Snowflake;
use iced::Color;
use time::UtcOffset;

/// 2021-04-20 16:20:30 UTC, a Tuesday.
const APRIL_20: u64 = 1_618_935_630;

fn user(id: Snowflake) -> String {
    format!("user{}", id.0)
}

fn channel(id: Snowflake) -> String {
    format!("channel{}", id.0)
}

fn role(id: Snowflake) -> String {
    format!("role{}", id.0)
}

fn role_color(id: Snowflake) -> Option<Color> {
    (id.0 == 7).then_some(Color::from_rgb(1.0, 0.0, 0.0))
}

static NONE_REVEALED: BTreeSet<usize> = BTreeSet::new();

fn ctx(revealed: &BTreeSet<usize>) -> RenderCtx<'_> {
    RenderCtx {
        resolve_user: &user,
        resolve_channel: &channel,
        resolve_role: &role,
        resolve_role_color: &role_color,
        revealed_spoilers: revealed,
        utc_offset: UtcOffset::UTC,
        now_unix: i64::try_from(APRIL_20).unwrap_or(0) + 3 * 86_400,
        emoji: None,
        animate_emoji: false,
        display: Default::default(),
    }
}

fn spans_of(content: &str) -> Vec<SpanModel> {
    spans(&parse_message(content), &ctx(&NONE_REVEALED))
}

fn text_of(spans: &[SpanModel]) -> String {
    spans.iter().map(|span| span.text.as_str()).collect()
}

fn span_with<'a>(spans: &'a [SpanModel], text: &str) -> &'a SpanModel {
    spans
        .iter()
        .find(|span| span.text == text)
        .unwrap_or_else(|| panic!("no span {text:?} in {spans:#?}"))
}

fn text(content: &str) -> Node {
    Node::Text {
        content: content.to_owned(),
    }
}

#[test]
fn plain_text_is_one_unstyled_span() {
    let spans = spans_of("hello world");
    assert_eq!(
        spans,
        vec![SpanModel {
            text: "hello world".to_owned(),
            ..SpanModel::default()
        }]
    );
}

#[test]
fn bold_italic_nest() {
    let spans = spans_of("a **bold *both* bold** z");
    assert_eq!(text_of(&spans), "a bold both bold z");

    let plain = span_with(&spans, "a ");
    assert!(!plain.bold && !plain.italic);
    let bold = span_with(&spans, "bold ");
    assert!(bold.bold && !bold.italic);
    let both = span_with(&spans, "both");
    assert!(both.bold && both.italic);
    let tail = span_with(&spans, " z");
    assert!(!tail.bold && !tail.italic);
}

#[test]
fn underline_and_strikethrough() {
    let spans = spans_of("__under__ ~~gone~~");
    let under = span_with(&spans, "under");
    assert!(under.underline && !under.strike);
    let gone = span_with(&spans, "gone");
    assert!(gone.strike && !gone.underline);
}

#[test]
fn inline_code_is_mono() {
    let spans = spans_of("run `cargo xtask ci` now");
    let code = span_with(&spans, "cargo xtask ci");
    assert!(code.mono);
    assert_eq!(code.background, Some(DARK.colors.bg_code));
    assert_eq!(code.color, Some(DARK.colors.text_code));
    assert!(!span_with(&spans, "run ").mono);
}

#[test]
fn inline_code_content_is_not_parsed_as_markdown() {
    let spans = spans_of("`**not bold**`");
    let code = span_with(&spans, "**not bold**");
    assert!(code.mono && !code.bold);
}

#[test]
fn mention_user_resolves_name() {
    let spans = spans_of("hi <@42>!");
    let mention = span_with(&spans, "@user42");
    assert_eq!(mention.color, Some(DARK.colors.markup_mention_text));
    assert_eq!(mention.background, Some(DARK.colors.markup_mention_fill));
    assert_eq!(text_of(&spans), "hi @user42!");
}

#[test]
fn mention_channel_role_everyone_here() {
    let spans = spans_of("<#5> <@&7> <@&8> @everyone @here");
    assert_eq!(text_of(&spans), "#channel5 @role7 @role8 @everyone @here");
    assert_eq!(
        span_with(&spans, "@role7").color,
        Some(Color::from_rgb(1.0, 0.0, 0.0)),
        "a role mention takes the role's colour"
    );
    assert_eq!(
        span_with(&spans, "@role8").color,
        Some(DARK.colors.markup_mention_text),
        "a role without a colour looks like any mention"
    );
    assert_eq!(
        span_with(&spans, "@everyone").color,
        Some(DARK.colors.markup_everyone_text)
    );
    assert_eq!(
        span_with(&spans, "@here").color,
        Some(DARK.colors.markup_here_text)
    );
}

#[test]
fn mention_with_unparseable_id_falls_back_to_plaintext() {
    let nodes = [Node::Mention {
        kind: MentionKind::User {
            id: "not-a-number".to_owned(),
        },
    }];
    let spans = spans(&nodes, &ctx(&NONE_REVEALED));
    assert!(!text_of(&spans).is_empty());
    assert!(spans.iter().all(|span| span.background.is_none()));
}

#[test]
fn link_has_url() {
    let spans = spans_of("see https://example.com/a?b=1 ok");
    let link = span_with(&spans, "https://example.com/a?b=1");
    assert_eq!(link.link.as_deref(), Some("https://example.com/a?b=1"));
    assert_eq!(link.color, Some(DARK.colors.text_link));
    assert_eq!(span_with(&spans, "see ").link, None);
}

#[test]
fn masked_link_shows_its_text_and_keeps_formatting() {
    let spans = spans_of("[the **docs**](https://example.com/docs)");
    assert_eq!(text_of(&spans), "the docs");
    assert!(
        spans
            .iter()
            .all(|span| span.link.as_deref() == Some("https://example.com/docs"))
    );
    assert!(span_with(&spans, "docs").bold);
}

#[test]
fn spoiler_is_hidden_until_revealed() {
    let nodes = parse_message("a ||one|| b ||two||");

    let hidden = spans(&nodes, &ctx(&NONE_REVEALED));
    let one = span_with(&hidden, "one");
    assert_eq!(one.spoiler, Some(0));
    assert!(one.hidden);
    let two = span_with(&hidden, "two");
    assert_eq!(two.spoiler, Some(1));
    assert!(two.hidden);
    assert_eq!(span_with(&hidden, "a ").spoiler, None);

    let revealed = BTreeSet::from([1]);
    let shown = spans(&nodes, &ctx(&revealed));
    assert!(span_with(&shown, "one").hidden);
    let two = span_with(&shown, "two");
    assert_eq!(two.spoiler, Some(1));
    assert!(!two.hidden);
}

#[test]
fn link_inside_hidden_spoiler_keeps_its_url_in_the_model() {
    let spans = spans_of("||https://example.com/x||");
    let link = span_with(&spans, "https://example.com/x");
    assert!(link.hidden);
    assert_eq!(link.link.as_deref(), Some("https://example.com/x"));
}

#[test]
fn code_block_is_its_own_block_with_language() {
    let nodes = parse_message("before\n```rust\nfn main() {}\n```\nafter");
    let blocks = blocks(&nodes, &ctx(&NONE_REVEALED));
    let code: Vec<_> = blocks
        .iter()
        .filter_map(|block| match block {
            Block::Code {
                language, content, ..
            } => Some((language.as_deref(), content.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(code.len(), 1, "{blocks:#?}");
    assert_eq!(code[0].0, Some("rust"));
    assert_eq!(code[0].1.trim_end(), "fn main() {}");
    assert!(matches!(blocks.first(), Some(Block::Paragraph(_))));
    assert!(matches!(blocks.last(), Some(Block::Paragraph(_))));

    let flat = spans(&nodes, &ctx(&NONE_REVEALED));
    let code = flat
        .iter()
        .find(|span| span.text.contains("fn main() {}"))
        .expect("the code block is in the flat span list");
    assert!(code.mono);
    assert!(!code.bold);
}

#[test]
fn blockquote_nests_its_content() {
    let nodes = parse_message("> quoted **text**\nafter");
    let blocks = blocks(&nodes, &ctx(&NONE_REVEALED));
    let Some(Block::Quote(inner)) = blocks.first() else {
        panic!("expected a quote first: {blocks:#?}");
    };
    let Some(Block::Paragraph(quoted)) = inner.first() else {
        panic!("expected a paragraph in the quote: {inner:#?}");
    };
    assert_eq!(text_of(quoted).trim_end(), "quoted text");
    assert!(span_with(quoted, "text").bold);
    assert!(text_of(&spans(&nodes, &ctx(&NONE_REVEALED))).contains("after"));
}

#[test]
fn timestamp_formats_per_style_in_the_given_offset() {
    let at = |style, offset: UtcOffset| {
        let nodes = [Node::Timestamp {
            timestamp: APRIL_20,
            style,
        }];
        let ctx = RenderCtx {
            utc_offset: offset,
            ..ctx(&NONE_REVEALED)
        };
        text_of(&spans(&nodes, &ctx))
    };
    let utc = UtcOffset::UTC;
    assert_eq!(at(TimestampStyle::ShortTime, utc), "4:20 PM");
    assert_eq!(at(TimestampStyle::LongTime, utc), "4:20:30 PM");
    assert_eq!(at(TimestampStyle::ShortDate, utc), "4/20/2021");
    assert_eq!(at(TimestampStyle::LongDate, utc), "April 20, 2021");
    assert_eq!(
        at(TimestampStyle::ShortDateTime, utc),
        "April 20, 2021 at 4:20 PM"
    );
    assert_eq!(
        at(TimestampStyle::LongDateTime, utc),
        "Tuesday, April 20, 2021 at 4:20 PM"
    );
    assert_eq!(
        at(TimestampStyle::ShortDateShortTime, utc),
        "4/20/2021, 4:20 PM"
    );
    assert_eq!(
        at(TimestampStyle::ShortDateMediumTime, utc),
        "4/20/2021, 4:20:30 PM"
    );
    assert_eq!(at(TimestampStyle::RelativeTime, utc), "3 days ago");

    let plus_nine = UtcOffset::from_hms(9, 0, 0).expect("valid offset");
    assert_eq!(at(TimestampStyle::ShortTime, plus_nine), "1:20 AM");
    assert_eq!(at(TimestampStyle::ShortDate, plus_nine), "4/21/2021");
}

#[test]
fn timestamp_out_of_range_renders_the_number() {
    let nodes = [Node::Timestamp {
        timestamp: u64::MAX,
        style: TimestampStyle::LongDateTime,
    }];
    assert_eq!(
        text_of(&spans(&nodes, &ctx(&NONE_REVEALED))),
        u64::MAX.to_string()
    );
}

#[test]
fn custom_emoji_is_a_name_placeholder() {
    let spans = spans_of("nice <:blobcat:123456789012345678>");
    assert_eq!(text_of(&spans), "nice :blobcat:");
}

#[test]
fn unsupported_node_falls_back_to_plaintext() {
    let row = |cells: &[&str]| Node::TableRow {
        cells: cells
            .iter()
            .map(|cell| Node::TableCell {
                children: vec![text(cell)],
            })
            .collect(),
    };
    let nodes = [Node::Table {
        header: Box::new(row(&["name", "size"])),
        alignments: vec![TableAlignment::None, TableAlignment::None],
        rows: vec![row(&["fluxer", "big"])],
    }];
    let spans = spans(&nodes, &ctx(&NONE_REVEALED));
    let rendered = text_of(&spans);
    for cell in ["name", "size", "fluxer", "big"] {
        assert!(
            rendered.contains(cell),
            "{cell:?} missing from {rendered:?}"
        );
    }
}

#[test]
fn headings_and_lists_stay_literal_in_messages() {
    // Messages are parsed without headings, lists, tables and alerts.
    assert_eq!(text_of(&spans_of("# not a heading")), "# not a heading");
    assert_eq!(text_of(&spans_of("- not a list")), "- not a list");
}

#[test]
fn hostile_input_never_panics() {
    let deep = format!("{}x{}", "**_~~||".repeat(400), "||~~_**".repeat(400));
    let long_fence = format!("```{}", "a\n".repeat(5_000));
    for content in [
        "",
        "\n\n\n",
        "**",
        "||",
        "```",
        "> ",
        "<@>",
        "<@99999999999999999999999999>",
        "<t:99999999999999999999:R>",
        "[](",
        "\u{0}\u{202e}\u{feff}",
        deep.as_str(),
        long_fence.as_str(),
    ] {
        let nodes = parse_message(content);
        let _ = spans(&nodes, &ctx(&NONE_REVEALED));
        let _ = blocks(&nodes, &ctx(&NONE_REVEALED));
        let ctx = ctx(&NONE_REVEALED);
        let _ = rich_text(&nodes, &ctx);
    }
}

#[test]
fn widget_builds_for_every_block_kind() {
    let nodes = parse_message(
        "text **bold** `code` ||spoiler|| <@1> https://example.com\n> quote\n```rs\ncode\n```",
    );
    let ctx = ctx(&NONE_REVEALED);
    let _element = rich_text(&nodes, &ctx);
    // The messages the widget emits are plain data the caller maps.
    assert_ne!(
        Message::LinkClicked("https://example.com".to_owned()),
        Message::SpoilerToggled(0)
    );
}

/// A bio's lists (#218, `ListRenderer`): a list block per list, its items' blocks, numbered
/// from the first item's number; nested lists one deeper. Messages keep lists literal.
#[test]
fn bio_lists_are_list_blocks() {
    use flaxative_ui::widgets::rich_text::{list_marker, parse_bio};
    let bio = blocks(
        &parse_bio("Likes:\n- tea\n- cats\n  - big ones\n\n3. three\n4. four"),
        &ctx(&NONE_REVEALED),
    );
    let lists: Vec<(bool, usize, usize, usize)> = bio
        .iter()
        .filter_map(|block| match block {
            Block::List {
                ordered,
                start,
                depth,
                items,
            } => Some((*ordered, *start, *depth, items.len())),
            _ => None,
        })
        .collect();
    assert_eq!(lists, [(false, 1, 0, 2), (true, 3, 0, 2)], "{bio:?}");
    // "cats" holds the nested list, one deeper.
    let Some(Block::List { items, .. }) =
        bio.iter().find(|block| matches!(block, Block::List { .. }))
    else {
        panic!("a list");
    };
    assert!(items[1].iter().any(|block| matches!(
        block,
        Block::List {
            depth: 1,
            ordered: false,
            ..
        }
    )));
    // A message leaves the same text literal.
    let message = blocks(&parse_message("- tea\n- cats"), &ctx(&NONE_REVEALED));
    assert!(
        message
            .iter()
            .all(|block| !matches!(block, Block::List { .. }))
    );
    // The markers of `.markup`'s list styles.
    assert_eq!(list_marker(false, 1, 0, 0), "\u{2022}");
    assert_eq!(list_marker(false, 1, 1, 3), "\u{25e6}");
    assert_eq!(list_marker(false, 1, 2, 0), "\u{25aa}");
    assert_eq!(list_marker(true, 3, 0, 1), "4.");
    assert_eq!(list_marker(true, 1, 1, 27), "ab.");
    assert_eq!(list_marker(true, 1, 2, 13), "xiv.");
}

#[test]
fn a_css_theme_gives_every_list_its_marker() {
    use flaxative_ui::theme::{Skin, Theme, set_view_theme};
    use flaxative_ui::widgets::rich_text::list_marker;

    let markers = |css: &str| {
        let sheet = flaxative_core::theme_css::Theme::parse(css).unwrap();
        let size = iced::Size::new(1280.0, 720.0);
        let skin = Skin::new(&sheet, Theme::DARK, size, false).unwrap();
        set_view_theme(skin.theme());
        let markers = [0, 1, 2].map(|depth| list_marker(false, 1, depth, 0));
        let number = list_marker(true, 1, 0, 0);
        set_view_theme(Theme::DARK);
        assert_eq!(number, "1.");
        markers
    };
    let native = ["\u{2022}", "\u{25e6}", "\u{25aa}"];
    assert_eq!(markers(""), native);
    assert_eq!(markers("li { list-style: none }"), [""; 3]);
    assert_eq!(markers("li { list-style: circle }"), ["\u{25e6}"; 3]);
    assert_eq!(markers("li { list-style: '>' }"), native);
}

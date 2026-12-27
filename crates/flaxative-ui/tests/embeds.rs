//! Embeds (Text chat 23, spec §3.5 and §9.3): which embeds show, how each is laid out, and
//! that no embed the server can send makes the client panic. The layout decisions are pure
//! functions of the embeds and the display settings (`message_content::embed::models`), so
//! they are tested on the model; drawing is covered by the screenshot tests.

use flaxative_core::App;
use flaxative_ui::widgets::message_content::embed::{
    self, CardModel, Display, EMBED_MEDIA_MAX_WIDTH, EMBED_TEXT_OUTER_WIDTH, EmbedModel, FieldCell,
};
use flaxative_ui::widgets::message_content::embed_media::{MediaKind, fit};
use flaxative_ui::widgets::message_content::mosaic;
use fluxer_proto::models::{Embed, EmbedField};
use fluxer_proto::{EmbedType, Message, Permissions, Snowflake};
use serde_json::{Value, json};
use time::UtcOffset;

mod common;
use common::{ADA, CHARLIE, GENERAL, app_with_history};

const MESSAGE_EMBEDS: &str = include_str!("../../../fixtures/rest/message_embeds.json");

/// 2026-11-12T12:00:00Z: the fixture's embeds were made that morning.
const NOON: i64 = 1_794_484_800;

fn display() -> Display {
    Display {
        render_embeds: true,
        inline_media: true,
        suppress: false,
        now_unix: NOON,
        utc_offset: UtcOffset::UTC,
        time: Default::default(),
    }
}

fn embed(value: Value) -> Embed {
    serde_json::from_value(value).expect("an embed")
}

fn fixture_embeds() -> Vec<Embed> {
    let message: Message = serde_json::from_str(MESSAGE_EMBEDS).expect("message_embeds.json");
    message.embeds
}

fn card<'e>(model: &'e EmbedModel<'e>) -> &'e CardModel<'e> {
    match model {
        EmbedModel::Card(card) => card,
        other => panic!("expected a card, got {other:?}"),
    }
}

fn media(width: u32, height: u32) -> Value {
    json!({
        "url": "https://example.org/a.png",
        "proxy_url": "https://fluxer.example/media/external/a.png",
        "content_type": "image/png",
        "width": width,
        "height": height,
    })
}

#[test]
fn field_grid_rows() {
    let field = |name: &str, inline: bool| EmbedField {
        name: name.to_owned(),
        value: "v".to_owned(),
        inline,
    };
    let fields = [
        field("a", true),
        field("b", true),
        field("c", true),
        field("d", true),
        field("e", false),
        field("f", true),
        field("g", true),
    ];
    let cell = |index, column, span| FieldCell {
        index,
        column,
        span,
    };
    // `groupFields` (`EmbedParts.tsx`): at most three inline fields share a row of the
    // 12-column grid; a field that is not inline has a row of its own.
    assert_eq!(
        embed::field_rows(&fields),
        vec![
            vec![cell(0, 0, 4), cell(1, 4, 4), cell(2, 8, 4)],
            vec![cell(3, 0, 12)],
            vec![cell(4, 0, 12)],
            vec![cell(5, 0, 6), cell(6, 6, 6)],
        ]
    );
    assert!(embed::field_rows(&[]).is_empty());
}

#[test]
fn width_432_with_media_else_516() {
    assert_eq!(EMBED_MEDIA_MAX_WIDTH, 432.0);
    assert_eq!(EMBED_TEXT_OUTER_WIDTH, 516.0);
    let cases = [
        // Large media: the narrow card.
        (
            json!({"type": "article", "title": "t", "image": media(1200, 630)}),
            432.0,
        ),
        // Text only.
        (
            json!({"type": "rich", "title": "t", "description": "d"}),
            516.0,
        ),
        // A thumbnail drawn at 80 px beside the text is not large media.
        (
            json!({"type": "rich", "title": "t", "thumbnail": media(128, 128)}),
            516.0,
        ),
        // Bluesky without media; with media, the media's width plus the card's chrome.
        (json!({"type": "bluesky", "description": "d"}), 516.0),
        (
            json!({"type": "bluesky", "description": "d", "image": media(1200, 600)}),
            429.0,
        ),
        (
            json!({"type": "bluesky", "description": "d", "image": media(100, 100)}),
            349.0,
        ),
    ];
    for (value, width) in cases {
        let embeds = [embed(value.clone())];
        let models = embed::models(&embeds, &display());
        assert_eq!(card(&models[0]).max_width, width, "{value}");
    }
}

#[test]
fn thumbnail_promoted_for_article_and_image() {
    for kind in ["article", "image"] {
        let embeds = [embed(
            json!({"type": kind, "title": "t", "thumbnail": media(640, 480)}),
        )];
        let models = embed::models(&embeds, &display());
        let card = card(&models[0]);
        assert!(card.thumbnail.is_none(), "{kind}");
        let media = card.media.as_ref().expect("the thumbnail as the media");
        assert_eq!(media.kind, MediaKind::Image, "{kind}");
        assert_eq!((media.width, media.height), (400, 300), "{kind}");
    }
    for kind in ["rich", "link", "video"] {
        let embeds = [embed(
            json!({"type": kind, "title": "t", "thumbnail": media(640, 480)}),
        )];
        let models = embed::models(&embeds, &display());
        let card = card(&models[0]);
        assert!(card.thumbnail.is_some(), "{kind}");
        assert!(card.media.is_none(), "{kind}");
    }
}

#[test]
fn duplicate_embeds_dropped() {
    let embeds = [
        embed(
            json!({"type": "rich", "title": "one", "url": "https://a.example/x/", "image": media(10, 10)}),
        ),
        embed(json!({"type": "rich", "title": "two", "url": "https://a.example/x"})),
        embed(json!({"type": "rich", "title": "three", "url": "not a url"})),
        embed(json!({"type": "rich", "title": "four", "url": "not a url"})),
        embed(json!({"type": "rich", "title": "five", "url": "https://b.example/"})),
    ];
    assert_eq!(
        embed::normalize_url("https://A.example/x/"),
        Some("https://a.example/x".to_owned())
    );
    assert!(!embed::is_duplicate(0, &embeds));
    assert!(embed::is_duplicate(1, &embeds));
    // Only URLs that parse are compared.
    assert!(!embed::is_duplicate(3, &embeds));
    let models = embed::models(&embeds, &display());
    let titles: Vec<&str> = models
        .iter()
        .map(|model| card(model).embed.title.as_deref().unwrap_or_default())
        .collect();
    assert_eq!(titles, ["one", "three", "four", "five"]);

    // The images of embeds that share a URL make one gallery on the first (at most 10).
    let gallery: Vec<Embed> = (0..12)
        .map(|n| {
            let mut image = media(100, 100);
            image["url"] = json!(format!("https://example.org/{n}.png"));
            embed(
                json!({"type": "rich", "title": "g", "url": "https://g.example/p", "image": image}),
            )
        })
        .collect();
    let models = embed::models(&gallery, &display());
    assert_eq!(models.len(), 1);
    let card = card(&models[0]);
    assert_eq!(card.gallery.len(), 10);
    assert!(
        card.media.is_none(),
        "the gallery replaces the single image"
    );
    assert_eq!(card.max_width, 432.0);
}

/// Embed galleries use the attachment mosaic (#319): the grid of `mosaic::layout` across the
/// card's media width, one picture at its own size.
#[test]
fn galleries_use_the_attachment_mosaic() {
    let gallery = |count: usize, width: u32, height: u32| -> Vec<Embed> {
        (0..count)
            .map(|n| {
                let mut image = media(width, height);
                image["url"] = json!(format!("https://example.org/{n}.png"));
                embed(json!({
                    "type": "rich", "title": "g", "url": "https://g.example/p", "image": image
                }))
            })
            .collect()
    };
    for count in 2..=10 {
        let embeds = gallery(count, 800, 600);
        let models = embed::models(&embeds, &display());
        let card = card(&models[0]);
        assert_eq!(card.gallery.len(), count);
        let placement = embed::gallery_placement(&card.gallery);
        let expected = mosaic::place(&mosaic::layout(count), EMBED_MEDIA_MAX_WIDTH);
        assert_eq!(placement, expected, "{count} pictures");
        assert!(
            placement
                .rects
                .iter()
                .all(|rect| rect.x + rect.width <= EMBED_MEDIA_MAX_WIDTH + 0.01),
            "{count} pictures fit the card"
        );
    }
    // Three: the mosaic's hero on the left over both rows, two squares on the right.
    let embeds = gallery(3, 800, 600);
    let models = embed::models(&embeds, &display());
    let rects = embed::gallery_placement(&card(&models[0]).gallery).rects;
    assert!(rects[0].width > rects[1].width);
    assert_eq!(rects[1].x, rects[2].x);
    assert!(rects[2].y > rects[1].y);
}

#[test]
fn markdown_only_in_rich() {
    for (kind, markdown) in [
        ("rich", true),
        ("bluesky", true),
        ("article", false),
        ("link", false),
        ("video", false),
        ("image", false),
        ("gifv", false),
        ("poll", false),
    ] {
        let value = embed(json!({"type": kind, "title": "**t**", "description": "*d*"}));
        assert_eq!(embed::allows_markdown(&value), markdown, "{kind}");
        let embeds = [value];
        let models = embed::models(&embeds, &display());
        assert_eq!(card(&models[0]).markdown, markdown, "{kind}");
    }
}

#[test]
fn unknown_type_renders_as_link_card() {
    let embeds = [embed(json!({
        "type": "poll",
        "title": "Lunch?",
        "url": "https://example.org/poll/1",
        "description": "**Pizza** or pasta",
        "provider": {"name": "Polls"},
    }))];
    assert_eq!(embeds[0].r#type, EmbedType::Unknown("poll".to_owned()));
    let models = embed::models(&embeds, &display());
    assert_eq!(models.len(), 1);
    let card = card(&models[0]);
    assert!(!card.markdown);
    assert!(card.description);
    assert!(!card.bluesky);
    assert_eq!(card.max_width, 516.0);
    // An unknown type without any content to show is nothing, as in the original.
    let empty = [embed(
        json!({"type": "poll", "url": "https://example.org/poll/2"}),
    )];
    assert!(embed::models(&empty, &display()).is_empty());
}

#[test]
fn fixture_embeds_take_the_original_paths() {
    let embeds = fixture_embeds();
    let models = embed::models(&embeds, &display());
    assert_eq!(models.len(), 7);

    // 0: a bot's rich embed: fields, the thumbnail beside the text, footer with the time.
    let rich = card(&models[0]);
    assert!(rich.markdown && rich.thumbnail.is_some() && rich.media.is_none());
    assert_eq!(rich.bar, Some(3_066_993));
    assert_eq!(rich.fields.len(), 2);
    assert_eq!(rich.footer_time.as_deref(), Some("Today at 9:30 AM"));
    // 1: an article: the image under the text.
    let article = card(&models[1]);
    assert_eq!(
        article
            .media
            .as_ref()
            .map(|media| (media.kind, media.width, media.height)),
        Some((MediaKind::Image, 400, 210))
    );
    assert_eq!(article.bar, None);
    // 2: YouTube: the poster, no description.
    let youtube = card(&models[2]);
    assert_eq!(
        youtube.media.as_ref().map(|media| media.kind),
        Some(MediaKind::YouTube)
    );
    assert!(!youtube.description);
    // 3: Tenor's GIFV: media only, the animated thumbnail at the video's size.
    match &models[3] {
        EmbedModel::Media { media, .. } => {
            assert_eq!(
                (media.kind, media.width, media.height),
                (MediaKind::Gifv, 400, 225)
            );
            assert!(media.animated);
        }
        other => panic!("{other:?}"),
    }
    // 4: an image.
    assert!(
        matches!(&models[4], EmbedModel::Media { media, .. } if media.kind == MediaKind::Image)
    );
    // 5: audio with a title has rich content, so it is a card of its title, as in the original
    // (`EmbedMediaRenderer` draws no audio); without the title it is the audio card.
    assert!(card(&models[5]).media.is_none());
    let mut untitled = embeds[5].clone();
    untitled.title = None;
    let untitled = [untitled];
    let models = embed::models(&untitled, &display());
    assert!(
        matches!(&models[0], EmbedModel::Media { media, .. } if media.kind == MediaKind::Audio)
    );
    let models = embed::models(&embeds, &display());
    // 6: Bluesky with its quoted post nested.
    let bluesky = card(&models[6]);
    assert!(bluesky.bluesky);
    let child = bluesky.child.as_deref().expect("the quoted post");
    assert!(child.nested && child.child.is_none());
}

#[test]
fn display_settings_apply() {
    let embeds = fixture_embeds();
    let off = Display {
        render_embeds: false,
        ..display()
    };
    assert!(embed::models(&embeds, &off).is_empty());

    // Without inline media, media-only embeds are their link and cards lose large media.
    let links = Display {
        inline_media: false,
        ..display()
    };
    let models = embed::models(&embeds, &links);
    assert!(card(&models[1]).media.is_none());
    assert_eq!(card(&models[1]).max_width, 516.0);
    assert!(
        matches!(&models[3], EmbedModel::Link { url, .. } if url == "https://tenor.com/view/party-123")
    );
}

#[test]
fn footer_time_is_relative() {
    let at = |text: &str| -> fluxer_proto::Timestamp {
        serde_json::from_value(json!(text)).expect("a timestamp")
    };
    let utc = UtcOffset::UTC;
    // Auto: twelve-hour (Settings spec §7.4).
    let auto = flaxative_core::time::TimeSettings::default();
    assert_eq!(
        embed::footer_time(&at("2026-11-12T09:30:00Z"), NOON, utc, auto),
        "Today at 9:30 AM"
    );
    assert_eq!(
        embed::footer_time(&at("2026-11-11T23:05:00Z"), NOON, utc, auto),
        "Yesterday at 11:05 PM"
    );
    assert_eq!(
        embed::footer_time(&at("2026-11-03T07:00:00Z"), NOON, utc, auto),
        "11/3/2026, 7:00 AM"
    );
    // In the user's time zone.
    let minus_ten = UtcOffset::from_hms(-10, 0, 0).expect("an offset");
    assert_eq!(
        embed::footer_time(&at("2026-11-12T09:30:00Z"), NOON, minus_ten, auto),
        "Yesterday at 11:30 PM"
    );
}

#[test]
fn media_fits_the_original_bounds() {
    // `fitMediaWithinBounds`: scale down to the width, then to the height; never up.
    assert_eq!(fit(1200, 630, 400, 300), (400, 210));
    assert_eq!(fit(480, 360, 400, 300), (400, 300));
    assert_eq!(fit(100, 50, 400, 300), (100, 50));
    assert_eq!(fit(200, 3840, 400, 300), (16, 300));
    // Zero sizes count as 1, as `normalizeDimensions` does.
    assert_eq!(fit(0, 0, 400, 300), (1, 1));
    assert_eq!(fit(u32::MAX, 1, 400, 300), (400, 1));
}

/// Embeds as a hostile or buggy server could send them: each parses (members that do not
/// are dropped by the protocol crate) and gets a model, a footer time and a view without
/// panicking.
#[test]
fn malformed_embeds_never_panic() {
    let cases = [
        json!({}),
        json!({"type": null}),
        json!({"type": "rich"}),
        json!({"type": "rich", "title": ""}),
        json!({"type": "rich", "title": null, "fields": [{}]}),
        json!({"type": "rich", "fields": [{"name": null, "value": null, "inline": null}]}),
        json!({"type": "rich", "fields": "nope", "color": -1}),
        json!({"type": "rich", "color": 4_294_967_295_u64, "title": "c"}),
        json!({"type": "rich", "title": "t", "image": {"url": "x", "proxy_url": "y", "width": 0, "height": 0}}),
        json!({"type": "rich", "title": "t", "image": {"url": "x", "width": -5, "height": 1e40}}),
        json!({"type": "rich", "title": "t", "image": {"url": "x", "proxy_url": "", "width": 1, "height": 1}}),
        json!({"type": "image", "thumbnail": {"url": "x", "proxy_url": "https://p/x.gif", "width": 4_294_967_295_u64, "height": 1, "flags": 4_294_967_295_u64}}),
        json!({"type": "image", "thumbnail": {"url": ""}}),
        json!({"type": "gifv", "url": "https://t/1", "video": {"url": "v"}, "thumbnail": {"url": "t"}}),
        json!({"type": "gifv", "video": media(0, 0), "thumbnail": media(0, 0)}),
        json!({"type": "video", "video": media(0, 0)}),
        json!({"type": "video", "provider": {"url": "https://www.youtube.com"}, "video": media(1, 100_000)}),
        json!({"type": "audio", "audio": {"url": "a", "proxy_url": "b", "duration": "long"}}),
        json!({"type": "audio", "audio": {"url": "a", "proxy_url": "b", "duration": -1e308}}),
        json!({"type": "bluesky", "children": [{"type": "bluesky", "children": [{"type": "bluesky"}]}]}),
        json!({"type": "bluesky", "children": [{"type": "rich", "title": "x"}], "fields": [{"name": "likeCount", "value": "0.00"}, {"name": "repostCount", "value": " "}]}),
        json!({"type": "bluesky", "fields": [{"name": "likeCount", "value": "12"}, {"name": "saveCount", "value": "3"}]}),
        json!({"type": "rich", "timestamp": "9999-12-31T23:59:59Z", "footer": {"text": null}}),
        json!({"type": "rich", "timestamp": "0000-01-01T00:00:00Z", "footer": {}}),
        json!({"type": "rich", "timestamp": "yesterday", "author": {"name": null, "proxy_icon_url": "::"}}),
        json!({"type": "\u{202e}weird", "title": "\u{0}\u{202e}", "url": "javascript:alert(1)"}),
        json!({"type": "link", "url": "https://[::1", "title": "x".repeat(10_000), "description": "y\n".repeat(5_000)}),
        json!({"type": "rich", "description": "<@1> <#2> <@&3> ||spoiler|| `code` ```\nblock\n``` <t:99999999999999:R> :not_an_emoji: <:x:0>"}),
    ];
    let mut embeds = Vec::new();
    for case in &cases {
        let parsed: Embed =
            serde_json::from_value(case.clone()).unwrap_or_else(|error| panic!("{case}: {error}"));
        embeds.push(parsed);
    }
    for extreme in [i64::MIN, -1, 0, NOON, i64::MAX] {
        let display = Display {
            now_unix: extreme,
            ..display()
        };
        for (n, value) in embeds.iter().enumerate() {
            let single = [value.clone()];
            let models = embed::models(&single, &display);
            assert!(models.len() <= 1, "case {n}");
            if let Some(timestamp) = &value.timestamp {
                let _ = embed::footer_time(timestamp, extreme, UtcOffset::UTC, Default::default());
            }
            draw(&models);
        }
        // All of them in one message: duplicates and galleries across them.
        let models = embed::models(&embeds, &display);
        draw(&models);
    }
}

/// Builds the view of `models` (headless: building an element tree needs no renderer).
fn draw(models: &[EmbedModel<'_>]) {
    use std::collections::BTreeSet;

    let revealed = BTreeSet::new();
    let name = |_: Snowflake| "x".to_owned();
    let none = |_: Snowflake| None;
    let ctx = context(&name, &none, &revealed);
    for model in models {
        let _element = embed::view(model, &ctx);
    }
}

fn context<'a>(
    name: &'a dyn Fn(Snowflake) -> String,
    none: &'a dyn Fn(Snowflake) -> Option<iced::Color>,
    revealed: &'a std::collections::BTreeSet<usize>,
) -> embed::ViewCtx<'a> {
    use flaxative_ui::widgets::rich_text::RenderCtx;
    let render = RenderCtx {
        resolve_user: name,
        resolve_channel: name,
        resolve_role: name,
        resolve_role_color: none,
        revealed_spoilers: revealed,
        utc_offset: UtcOffset::UTC,
        now_unix: NOON,
        emoji: None,
        animate_emoji: false,
        display: Default::default(),
    };
    embed::ViewCtx {
        images: None,
        elapsed: std::time::Duration::ZERO,
        autoplay: true,
        render,
        suppress: true,
        suppress_available: true,
        videos: None,
        spoilers: Default::default(),
    }
}

#[test]
fn media_card_hover_keeps_its_geometry() {
    use flaxative_ui::{
        testing::Offscreen,
        theme::{Skin, Theme},
    };
    let sheet = flaxative_core::theme_css::Theme::parse(
        "[class*='embedFull_'] { background: rgba(32,24,40,0.6) }",
    )
    .unwrap();
    let skin = Skin::new(&sheet, Theme::DARK, iced::Size::new(1280.0, 720.0), false).unwrap();
    let embeds = [embed(
        json!({"type":"article","title":"Synthetic media","image":media(1200,630)}),
    )];
    let models = embed::models(&embeds, &display());
    let revealed = Default::default();
    let mut ctx = context(&|_| "test".to_owned(), &|_| None, &revealed);
    for theme in [Theme::DARK, skin.theme()] {
        let mut renderer = Offscreen::tiny_skia().with_theme(theme);
        let sizes = [false, true, false].map(|hover| {
            ctx.suppress = hover;
            let view = embed::view(&models[0], &ctx)
                .map(|_| -> flaxative_ui::UiMessage { unreachable!() });
            renderer.content_size(view, (1090, 720))
        });
        assert!(sizes[0].0 <= 432 && sizes[0].0 > 0);
        assert_eq!(sizes[0], sizes[1]);
        assert_eq!(sizes[0], sizes[2]);
    }
}

#[test]
fn raw_media_link_hover_keeps_geometry_and_only_reserves_available_suppress_slot() {
    use flaxative_ui::{
        testing::Offscreen,
        theme::{Skin, Theme},
    };

    let sheet = flaxative_core::theme_css::Theme::parse(
        "[class*='embedFull_'] { background: rgba(32,24,40,0.6) }",
    )
    .unwrap();
    let skin = Skin::new(&sheet, Theme::DARK, iced::Size::new(1280.0, 720.0), false).unwrap();
    let revealed = Default::default();
    let mut ctx = context(&|_| "test".to_owned(), &|_| None, &revealed);
    let raw_display = Display {
        inline_media: false,
        ..display()
    };

    let urls = [
        "https://example.org/a.png".to_owned(),
        format!("https://example.org/{}/a.png", "long-video-path/".repeat(20)),
    ];
    for (index, url) in urls.iter().enumerate() {
        let embeds = [embed(json!({
            "type": "image",
            "url": url,
            "thumbnail": media(1200, 630)
        }))];
        let models = embed::models(&embeds, &raw_display);
        assert!(matches!(&models[..], [EmbedModel::Link { url: raw, .. }] if raw == url));
        for theme in [Theme::DARK, skin.theme()] {
            let mut renderer = Offscreen::tiny_skia().with_theme(theme);
            for width in [240, 1090] {
                let sizes = [
                    (true, false),
                    (true, true),
                    (true, false),
                    (false, false),
                    (false, true),
                ]
                .map(|(available, hovered)| {
                    ctx.suppress_available = available;
                    ctx.suppress = hovered;
                    let view = embed::view(&models[0], &ctx)
                        .map(|_| -> flaxative_ui::UiMessage { unreachable!() });
                    renderer.content_size(view, (width, 720))
                });
                assert!(sizes[0].0 > 0 && sizes[0].0 <= width);
                assert_eq!(sizes[0], sizes[1], "hover changed link bounds");
                assert_eq!(sizes[0], sizes[2], "unhover changed link bounds");
                assert_eq!(sizes[3], sizes[4], "ineligible hover changed bounds");
                if index == 0 && width == 1090 {
                    // The short URL does not wrap here: X's 24px plus the 6px gap
                    // is reserved only while the suppress action is available.
                    assert_eq!(sizes[0].0, sizes[3].0 + 30);
                }
            }
        }
    }
}

#[test]
fn suppress_x_only_for_author_or_mod() {
    let mods = Permissions::MANAGE_MESSAGES;
    let none = Permissions::empty();
    // (author, private channel, permissions, setting) -> shown
    for (author, private, permissions, setting, shown) in [
        (true, false, none, true, true),
        (true, true, none, true, true),
        (false, false, mods, true, true),
        (false, false, none, true, false),
        // In a DM only the author may.
        (false, true, Permissions::all(), true, false),
        // "Show suppress embeds button" off hides it for everyone.
        (true, false, mods, false, false),
    ] {
        assert_eq!(
            embed::may_suppress(author, private, permissions, setting),
            shown,
            "{author} {private} {permissions:?} {setting}"
        );
    }

    // Through the store: the user (CHARLIE) owns the guild of the history fixture.
    let message = |id: u64, author: u64| -> Message {
        common::message(id, author, "2026-11-11T13:50:00Z", "hi")
    };
    let theirs = message(1_554_249_000_000_000_001, ADA);
    let mine = message(1_554_249_000_000_000_002, CHARLIE);
    let mut app: App = app_with_history(vec![theirs.clone(), mine.clone()]);
    assert_eq!(theirs.channel_id, GENERAL);
    assert!(embed::can_suppress(&app, &mine));
    assert!(embed::can_suppress(&app, &theirs), "the owner moderates");
    // Not the owner, and without the Moderators role: no MANAGE_MESSAGES.
    let guild = app.guilds.by_id.get_mut(&common::GUILD).expect("the guild");
    guild.guild.owner_id = Snowflake(ADA);
    if let Some(member) = guild.members.get_mut(&Snowflake(CHARLIE)) {
        member.roles.clear();
    }
    assert!(embed::can_suppress(&app, &mine));
    assert!(!embed::can_suppress(&app, &theirs));
}

#[test]
fn embed_clicks_become_user_actions() {
    use flaxative_core::UserAction;
    use flaxative_ui::screens::main::messages::{self, Message as ViewMessage, State};

    let app = app_with_history(Vec::new());
    let mut state = State::default();
    let message = Snowflake(42);
    let event = |event| ViewMessage::Embed { message, event };
    let actions = messages::update(
        &mut state,
        event(embed::Message::OpenUrl("https://example.org/a".to_owned())),
        &app,
    );
    assert!(
        matches!(actions.as_slice(), [UserAction::OpenExternal { url }] if url == "https://example.org/a")
    );
    // Server data: a link that is not a URL opens nothing.
    assert!(
        messages::update(
            &mut state,
            event(embed::Message::OpenUrl("::".to_owned())),
            &app
        )
        .is_empty()
    );
    let actions = messages::update(&mut state, event(embed::Message::Suppress), &app);
    assert!(matches!(
        actions.as_slice(),
        [UserAction::SuppressEmbeds { channel_id, message_id, confirmed: false }]
            if *channel_id == GENERAL && *message_id == message
    ));
    // A picture of an embed opens the lightbox on that embed's items (#319, #475).
    let actions = messages::update(
        &mut state,
        event(embed::Message::OpenMedia { embed: 2, index: 1 }),
        &app,
    );
    assert!(matches!(
        actions.as_slice(),
        [UserAction::OpenEmbedMedia { channel_id, message_id, embed_index: 2, index: 1 }]
            if *channel_id == GENERAL && *message_id == message
    ));
}

/// #381: `||https://…||` covers the embeds of that link (`extractSpoileredUrls`,
/// `canonicalizeMediaUrl`); YouTube links match by video, signatures and a trailing slash do
/// not count.
#[test]
fn spoilered_links_cover_their_embeds() {
    assert_eq!(
        embed::spoilered_urls(
            "see ||https://example.org/a/ and https://youtu.be/abc|| but https://x.org"
        ),
        vec!["https://example.org/a".to_owned(), "youtube:abc".to_owned()]
    );
    assert!(embed::spoilered_urls("https://example.org ||no link||").is_empty());
    assert_eq!(
        embed::canonical_media_url("https://www.youtube.com/watch?v=abc&t=3").as_deref(),
        Some("youtube:abc")
    );
    assert_eq!(
        embed::canonical_media_url("https://cdn.example.org/f.png?ex=1&is=2&hm=3&size=4")
            .as_deref(),
        Some("https://cdn.example.org/f.png?size=4")
    );
    let embeds = [
        embed(json!({"type": "link", "url": "https://example.org/a", "title": "A"})),
        embed(json!({"type": "video", "url": "https://www.youtube.com/watch?v=abc", "title": "V"})),
        embed(json!({"type": "link", "url": "https://other.org", "title": "O"})),
    ];
    assert_eq!(
        embed::spoilered(
            "||https://example.org/a|| ||https://youtu.be/abc||",
            &embeds
        ),
        vec![0, 1]
    );
    assert!(embed::spoilered("https://example.org/a", &embeds).is_empty());
}

/// #381: each piece of each embed's text keeps its spoilers apart from the message's and
/// from each other, and a click on one reveals only it.
#[test]
fn embed_spoilers_have_their_own_state() {
    use flaxative_ui::screens::main::messages;

    let keys = [
        embed::spoiler_key(0, embed::PART_COVER, 0),
        embed::spoiler_key(0, embed::PART_TITLE, 0),
        embed::spoiler_key(0, embed::PART_DESCRIPTION, 0),
        embed::spoiler_key(0, embed::field_part(0), 0),
        embed::spoiler_key(0, embed::field_part(0) + 1, 0),
        embed::spoiler_key(1, embed::PART_DESCRIPTION, 0),
        embed::spoiler_key(1, embed::PART_DESCRIPTION, 1),
    ];
    let unique: std::collections::BTreeSet<usize> = keys.iter().copied().collect();
    assert_eq!(unique.len(), keys.len());
    assert!(
        keys.iter().all(|key| *key > 1_000_000),
        "past the message's own spoilers"
    );

    let message = Snowflake(1_554_300_000_000_000_001);
    let app = app_with_history(vec![common::message(
        message.0,
        ADA,
        "2026-11-11T12:00:00.000Z",
        "||secret||",
    )]);
    let mut state = messages::State::default();
    state.sync(&app);
    let key = embed::spoiler_key(1, embed::PART_DESCRIPTION, 0);
    let click = |state: &mut messages::State| {
        messages::update(
            state,
            messages::Message::Embed {
                message,
                event: embed::Message::Spoiler(key),
            },
            &app,
        )
    };
    assert!(click(&mut state).is_empty());
    let revealed = state.revealed_spoilers(message).expect("revealed");
    assert!(revealed.contains(&key));
    assert!(
        !revealed.contains(&0),
        "the message's own first spoiler stays covered"
    );
    click(&mut state);
    assert!(
        !state
            .revealed_spoilers(message)
            .is_some_and(|set| set.contains(&key))
    );
}

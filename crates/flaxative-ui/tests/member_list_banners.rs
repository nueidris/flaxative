//! Member banners behind member-list rows (Member cosmetics plan, Task 26; spec §5.9, §7):
//! the picture's place in the row ([`nameplate::cover_rect`]), the dimming and the scrim as
//! drawn, the text's contrast over the worst banners, offline rows, streamer mode, what is
//! drawn above the banner, and how many banners the list asks for.

use flaxative_core::App;
use flaxative_ui::Local;
use flaxative_ui::images::LoadedImage;
use flaxative_ui::screens::main::member_list::ListKind;
use flaxative_ui::screens::main::{self, media, member_list};
use flaxative_ui::theme::Theme;
use flaxative_ui::widgets::nameplate::{
    self, DIM_ALPHA_DARK, DIM_ALPHA_LIGHT, FADE_END, MIN_CONTRAST, SCRIM_ALPHA_DARK,
    SCRIM_ALPHA_LIGHT,
};
use iced::{Color, Rectangle, Size};
use serde_json::{Value, json};
use url::Url;

mod common;
mod headless;
use common::cosmetics::{
    DUNES, MEDIA, TIDE, app_from_ready, cosmetics_app, cosmetics_app_with, ready, still_1x,
};
use common::{ADA, CHARLIE, GUILD};

/// `actual` is `expected` up to rounding.
#[track_caller]
fn assert_rect(actual: Rectangle, expected: Rectangle) {
    let parts = |r: Rectangle| [r.x, r.y, r.width, r.height];
    assert!(
        parts(actual)
            .iter()
            .zip(parts(expected))
            .all(|(a, e)| (a - e).abs() < 1e-3),
        "{actual:?} is not {expected:?}"
    );
}

fn ids(urls: &[Url]) -> Vec<String> {
    urls.iter().map(|url| url.path().to_owned()).collect()
}

#[test]
fn cover_rect_anchors_right_and_crops_centre() {
    // A two-line row (40 px) and a three-line one (64 px), 248 px wide; the stored banner
    // (640x128) and the 1x one (320x64), and the same rows at 2x.
    for image in [Size::new(640.0, 128.0), Size::new(320.0, 64.0)] {
        // 248 / 5 = 49.6 > 40: as wide as the row, cut above and below.
        let rect = nameplate::cover_rect(image, Size::new(248.0, 40.0));
        assert_rect(
            rect,
            Rectangle::new((0.0, -4.8).into(), (248.0, 49.6).into()),
        );
        // 64 * 5 = 320 > 248: as tall as the row, its left part cut, its right edge on the
        // row's.
        let rect = nameplate::cover_rect(image, Size::new(248.0, 64.0));
        assert_rect(
            rect,
            Rectangle::new((-72.0, 0.0).into(), (320.0, 64.0).into()),
        );
        // At 2x every length doubles.
        let rect = nameplate::cover_rect(image, Size::new(496.0, 80.0));
        assert_rect(
            rect,
            Rectangle::new((0.0, -9.6).into(), (496.0, 99.2).into()),
        );
        let rect = nameplate::cover_rect(image, Size::new(496.0, 128.0));
        assert_rect(
            rect,
            Rectangle::new((-144.0, 0.0).into(), (640.0, 128.0).into()),
        );
    }
    // Always covering, the right edges and the middles together.
    for (image, row) in [
        (Size::new(640.0, 128.0), Size::new(248.0, 76.0)),
        (Size::new(100.0, 100.0), Size::new(248.0, 40.0)),
    ] {
        let rect = nameplate::cover_rect(image, row);
        assert!(
            rect.width >= row.width && rect.height >= row.height,
            "{rect:?}"
        );
        assert!((rect.x + rect.width - row.width).abs() < 1e-3, "{rect:?}");
        assert!(
            (rect.y + rect.height / 2.0 - row.height / 2.0).abs() < 1e-3,
            "{rect:?}"
        );
    }
}

/// The scrim's alpha over a white banner leaves `text_chat` legible (WCAG 2 relative
/// luminance; colours blend in sRGB, as the renderer does with `web-colors`).
mod contrast {
    use super::*;

    fn linear(channel: f32) -> f32 {
        if channel <= 0.040_45 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    }

    fn luminance(color: Color) -> f32 {
        0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
    }

    pub fn ratio(a: Color, b: Color) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// `top` at `alpha` over `under`.
    pub fn over(top: Color, alpha: f32, under: Color) -> Color {
        let mix = |t: f32, u: f32| t * alpha + u * (1.0 - alpha);
        Color::from_rgb(
            mix(top.r, under.r),
            mix(top.g, under.g),
            mix(top.b, under.b),
        )
    }
}

/// The lines of a member row other than its name, and their colours in `theme` before the
/// row's opacity (`member_list::member_row`): the custom status (`text_primary_muted` at
/// `status_popout::LINE_ALPHA`) and the game's line (the same colour since §7.8).
fn secondary_lines(theme: &Theme) -> [(&'static str, Color); 2] {
    let colors = theme.colors();
    // The game's line (game icons spec §7.8) is in the custom status line's muted colour;
    // the row has no clock any more (the Activity card has it, on its own surface).
    let muted = colors
        .text_primary_muted
        .scale_alpha(main::status_popout::LINE_ALPHA);
    [("custom status", muted), ("game", muted)]
}

/// The worst contrast `color` (with its own alpha) has on a row at `opacity` over a white
/// and a black banner, wherever it lies under the row's text: there the dimming is at least
/// the scrim and at most the larger of the scrim and the gradient's left edge (over black in
/// Light, the green clock's contrast falls and then rises as the dimming thickens, so every
/// hundredth between is tried).
fn worst_contrast(theme: &Theme, color: Color, opacity: f32) -> f32 {
    let background = theme.colors().background_secondary;
    let scrim = nameplate::scrim_alpha(theme);
    let most = scrim.max(nameplate::dim_alpha(theme));
    let steps = ((most - scrim) * 100.0).round() as usize;
    let mut worst = f32::INFINITY;
    for banner in [Color::WHITE, Color::BLACK] {
        let banner = contrast::over(banner, opacity, background);
        for step in 0..=steps {
            let dimming = scrim + step as f32 / 100.0;
            let under = contrast::over(background, dimming.min(most), banner);
            let shown = contrast::ratio(contrast::over(color, color.a * opacity, under), under);
            worst = worst.min(shown);
        }
    }
    worst
}

/// Charles, 2026-11-27: the banner is dimmed, never hidden, at the row's left; under the text
/// the dimming is the larger of the gradient and the scrim, so `text_chat` keeps 4.5:1 over a
/// white and a black banner wherever a name lies: a short one, one that reaches the gradient's
/// end, one that fills the row.
#[test]
fn contrast_of_text_chat_over_white_and_black_banners_is_at_least_4_5() {
    for (theme, scrim, dim) in [
        (Theme::DARK, SCRIM_ALPHA_DARK, DIM_ALPHA_DARK),
        (Theme::LIGHT, SCRIM_ALPHA_LIGHT, DIM_ALPHA_LIGHT),
        (Theme::COAL, SCRIM_ALPHA_DARK, DIM_ALPHA_DARK),
        (Theme::DARK_LEGACY, SCRIM_ALPHA_DARK, DIM_ALPHA_DARK),
    ] {
        assert_eq!(nameplate::scrim_alpha(&theme), scrim);
        assert_eq!(nameplate::dim_alpha(&theme), dim);
        let colors = theme.colors();
        let background = colors.background_secondary;
        for banner in [Color::WHITE, Color::BLACK] {
            for text_width in [80.0, member_list::ROW_WIDTH * FADE_END, 240.0] {
                let worst = (member_list::TEXT_LEFT as usize..=text_width as usize)
                    .map(|x| {
                        let dimming = nameplate::dimming_at(
                            x as f32,
                            member_list::ROW_WIDTH,
                            text_width,
                            dim,
                            scrim,
                        );
                        assert!(dimming >= scrim, "{x}: {dimming}");
                        let under = contrast::over(background, dimming, banner);
                        contrast::ratio(colors.text_chat, under)
                    })
                    .fold(f32::INFINITY, f32::min);
                assert!(
                    worst >= MIN_CONTRAST,
                    "{:?} over a {banner:?} banner, text to {text_width}: {worst:.2}:1",
                    theme.id()
                );
            }
        }
    }
}

/// What the lines other than an online row's name show over the worst banner under the one
/// scrim every row has (Charles, 2026-11-27: "do as Discord does", one dimming for every row;
/// they are not held to 4.5:1), and every line of an offline row, at its 0.3: measured on
/// 2026-11-27 and recorded here, so that a later change cannot make any of them worse
/// unnoticed (`docs/parity/member-cosmetics.md`, deviation 11).
#[test]
fn secondary_lines_keep_their_measured_contrast() {
    // (theme, line, the row's opacity, the worst contrast measured).
    const MEASURED: &[(&str, &str, f32, f32)] = &[
        ("Dark", "custom status", 1.0, 2.91),
        ("Dark", "game", 1.0, 2.91),
        ("Dark", "name", 0.3, 2.39),
        ("Dark", "custom status", 0.3, 1.84),
        ("Dark", "game", 0.3, 1.84),
        ("Light", "custom status", 1.0, 1.99),
        ("Light", "game", 1.0, 1.99),
        ("Light", "name", 0.3, 1.69),
        ("Light", "custom status", 0.3, 1.34),
        ("Light", "game", 0.3, 1.34),
        ("Coal", "custom status", 1.0, 3.56),
        ("Coal", "game", 1.0, 3.56),
        ("Coal", "name", 0.3, 2.30),
        ("Coal", "custom status", 0.3, 1.71),
        ("Coal", "game", 0.3, 1.71),
        ("DarkLegacy", "custom status", 1.0, 2.67),
        ("DarkLegacy", "game", 1.0, 2.67),
        ("DarkLegacy", "name", 0.3, 2.36),
        ("DarkLegacy", "custom status", 0.3, 1.78),
        ("DarkLegacy", "game", 0.3, 1.78),
    ];
    const MARGIN: f32 = 0.02;
    let mut missing = Vec::new();
    for theme in [Theme::DARK, Theme::LIGHT, Theme::COAL, Theme::DARK_LEGACY] {
        let theme_name = format!("{:?}", theme.id());
        let name = ("name", theme.colors().text_chat);
        for opacity in [1.0, 0.3] {
            let lines = secondary_lines(&theme);
            let offline_name = (opacity < 1.0).then_some(name);
            for (line, color) in offline_name.into_iter().chain(lines) {
                let worst = worst_contrast(&theme, color, opacity);
                eprintln!("(\"{theme_name}\", \"{line}\", {opacity:?}, {worst:.2}),");
                match MEASURED
                    .iter()
                    .find(|m| m.0 == theme_name && m.1 == line && m.2 == opacity)
                {
                    Some(&(.., measured)) => assert!(
                        worst >= measured - MARGIN,
                        "{theme_name} {line} at {opacity}: {worst:.2}:1, measured {measured:.2}:1"
                    ),
                    None => missing.push(format!("{theme_name} {line} {opacity}")),
                }
            }
        }
    }
    assert!(missing.is_empty(), "not measured: {missing:?}");
}

/// The layer drawing in the headless harness (iced's software renderer).
mod drawn {
    use super::*;
    use flaxative_core::persist::LocalSettings;
    use flaxative_core::settings::{LocalChange, SettingsAction, StreamerKey};
    use flaxative_core::{CoreConfig, CoreEvent, PersistResult, UserAction};
    use flaxative_ui::screens::main::MemberGroupModel;
    use flaxative_ui::widgets::nameplate::{SCRIM_FADE, SCRIM_PAD};
    use fluxer_proto::Snowflake;
    use iced::Point;

    use super::common::BOB;
    use super::common::cosmetics::log_in;

    /// relay, offline in the `dailyuse` READY.
    const RELAY: u64 = BOB;

    use super::headless::{Harness, pixel, pixel_scaled};

    const ROW: Size = Size::new(248.0, 40.0);

    /// A plain banner of `color`, 320x64.
    pub fn plain(color: [u8; 4]) -> image::RgbaImage {
        image::RgbaImage::from_pixel(320, 64, image::Rgba(color))
    }

    fn handle(color: [u8; 4]) -> iced::widget::image::Handle {
        let image = plain(color);
        iced::widget::image::Handle::from_rgba(image.width(), image.height(), image.into_raw())
    }

    pub fn rgba(color: Color) -> [u8; 4] {
        color.into_rgba8()
    }

    pub fn close(actual: [u8; 4], expected: [u8; 4]) -> bool {
        actual
            .iter()
            .zip(expected)
            .take(3)
            .all(|(a, e)| a.abs_diff(e) <= 3)
    }

    /// The layer of a white banner in `theme`, `text_width` of text, at `opacity`, drawn
    /// alone at the window's top left; its pixels.
    fn layer_pixels(theme: &Theme, text_width: f32, opacity: f32) -> Vec<u8> {
        let mut harness = Harness::new();
        let white = handle([255, 255, 255, 255]);
        let element: flaxative_ui::Element<'_, ()> =
            nameplate::layer(Some(&white), ROW, text_width, theme, opacity);
        let frame = harness.frame(element);
        harness.draw(&frame, Point::new(800.0, 500.0), "banner_layer")
    }

    fn at(pixels: &[u8], fraction: f32) -> [u8; 4] {
        pixel(pixels, (ROW.width * fraction) as usize, 20)
    }

    /// The layer of a plain `banner` in `theme` on a row of `size` whose text reaches
    /// `text_width`, at `opacity`, drawn on the list's surface at the window's top left; its
    /// pixels.
    fn row_pixels(
        theme: &Theme,
        banner: [u8; 4],
        size: Size,
        text_width: f32,
        opacity: f32,
    ) -> Vec<u8> {
        use iced::widget::container;
        let mut harness = Harness::new();
        let picture = handle(banner);
        let surface = theme.colors().background_secondary;
        let layer = nameplate::layer(Some(&picture), size, text_width, theme, opacity);
        let element: flaxative_ui::Element<'_, ()> = container(layer)
            .style(move |_: &Theme| container::Style {
                background: Some(surface.into()),
                ..container::Style::default()
            })
            .into();
        let frame = harness.frame(element);
        harness.draw(&frame, Point::new(800.0, 500.0), "banner_row")
    }

    /// How far `shown` is from `target`, summed over the channels.
    fn distance(shown: [u8; 4], target: [u8; 4]) -> u32 {
        shown
            .iter()
            .zip(target)
            .take(3)
            .map(|(a, b)| u32::from(a.abs_diff(b)))
            .sum()
    }

    /// Charles, 2026-11-27 ("on discord the name style banners don't go completely dark on
    /// the left side"): at the row's left edge, inside the rounded box, a saturated red banner
    /// still reads as red, dimmed, in Dark and in Light: red well above green and blue, and
    /// redder than the bare surface. The picker's sample row and the list's own row alike.
    #[test]
    fn left_edge_of_a_saturated_banner_shows_its_colour() {
        const RED: [u8; 4] = [255, 0, 0, 255];
        let picture = handle(RED);
        let redness = |shown: [u8; 4]| i32::from(shown[0]) - i32::from(shown[1].max(shown[2]));
        let reddish = |shown: [u8; 4], surface: [u8; 4], what: &str| {
            assert!(
                redness(shown) >= 40,
                "{what}: {shown:?} does not read as red"
            );
            assert!(
                redness(shown) >= redness(surface) + 40 && shown[0] >= surface[0],
                "{what}: {shown:?} is no redder than the surface {surface:?}"
            );
        };
        for theme in [Theme::DARK, Theme::LIGHT] {
            let surface = rgba(theme.colors().background_secondary);
            let mut harness = Harness::new();
            let element: flaxative_ui::Element<'_, ()> = member_list::sample_row(
                flaxative_ui::widgets::avatar::Source::Placeholder,
                "ada",
                flaxative_ui::theme::fonts::FONT_SANS_MEDIUM,
                Some(&picture),
                None,
                theme,
                theme.colors().background_secondary,
            );
            let frame = harness.frame(element);
            let pixels = harness.draw(&frame, Point::new(800.0, 500.0), "banner_left_edge");
            // Four pixels in, clear of the corners' curve and of the avatar (8 px in).
            for y in [10, 20, 30] {
                reddish(
                    pixel(&pixels, 4, y),
                    surface,
                    &format!("{:?} sample (4, {y})", theme.id()),
                );
            }
            // What the dimming gives there, within rounding.
            let expected = rgba(contrast::over(
                theme.colors().background_secondary,
                nameplate::dim_alpha(&theme),
                Color::from_rgba8(255, 0, 0, 1.0),
            ));
            let shown = pixel(&pixels, 2, 20);
            assert!(
                distance(shown, expected) <= 12,
                "{:?}: {shown:?} for {expected:?}",
                theme.id()
            );
        }
        // The list's row (Dark), at its left edge.
        let app = cosmetics_app(&[(ADA, DUNES)]);
        let (pixels, rows) = list_pixels(&app, Some(RED));
        let (top, height) = row_of(&rows, ADA);
        reddish(
            pixel(&pixels, 8 + 4, (top + height / 2.0) as usize),
            rgba(Theme::DARK.colors().background_secondary),
            "list row",
        );
    }

    /// The dimming is strongest at the row's left edge and falls steadily to nothing at
    /// [`FADE_END`]: ten points left to right, each as near the banner as the one before or
    /// nearer; at the left, the gradient's own alpha; past [`FADE_END`], the banner whole.
    #[test]
    fn dimming_falls_from_the_left_edge_to_nothing_at_fade_end() {
        for (theme, banner) in [
            (Theme::DARK, [255, 255, 255, 255]),
            (Theme::LIGHT, [0, 0, 0, 255]),
            (Theme::DARK, [255, 0, 0, 255]),
            (Theme::LIGHT, [255, 0, 0, 255]),
        ] {
            let colors = theme.colors();
            let pixels = row_pixels(&theme, banner, ROW, 0.0, 1.0);
            let points: Vec<[u8; 4]> = (0..10)
                .map(|step| at(&pixels, 0.05 + 0.1 * step as f32))
                .collect();
            for pair in points.windows(2) {
                assert!(
                    distance(pair[1], banner) <= distance(pair[0], banner) + 2,
                    "{:?} over {banner:?}: {pair:?}",
                    theme.id()
                );
            }
            let banner_color = Color::from_rgba8(banner[0], banner[1], banner[2], 1.0);
            let left = rgba(contrast::over(
                colors.background_secondary,
                nameplate::gradient_alpha(nameplate::dim_alpha(&theme), 0.05),
                banner_color,
            ));
            assert!(
                distance(points[0], left) <= 9,
                "{:?} at 5 %: {:?} for {left:?}",
                theme.id(),
                points[0]
            );
            assert!(
                distance(points[0], banner) > 60,
                "{:?}: dimmed at the left",
                theme.id()
            );
            for fraction in [0.71, 0.8, 0.9, 0.99] {
                let shown = at(&pixels, fraction);
                assert!(close(shown, banner), "{fraction}: {shown:?}");
            }
            // Half way to the gradient's end, between the two.
            let middle = at(&pixels, FADE_END / 2.0);
            assert!(
                !close(middle, banner) && !close(middle, rgba(colors.background_secondary)),
                "{middle:?}"
            );
        }
    }

    /// The dimming only ever takes the banner towards the surface: every pixel of the row
    /// lies between the banner and the list's surface on each channel (nothing brighter than
    /// a white banner in Dark, nothing darker than a black one in Light, no tint of its own),
    /// with a short name's scrim and a long one's.
    #[test]
    fn every_pixel_lies_between_the_banner_and_the_surface() {
        for (theme, banner) in [
            (Theme::DARK, [255, 255, 255, 255]),
            (Theme::LIGHT, [0, 0, 0, 255]),
            (Theme::DARK, [255, 0, 0, 255]),
            (Theme::LIGHT, [255, 0, 0, 255]),
        ] {
            let colors = theme.colors();
            let surface = rgba(colors.background_secondary);
            for text_width in [60.0, 200.0] {
                let pixels = row_pixels(&theme, banner, ROW, text_width, 1.0);
                for y in 0..ROW.height as usize {
                    for x in 0..ROW.width as usize {
                        let shown = pixel(&pixels, x, y);
                        for channel in 0..3 {
                            let (low, high) = (
                                banner[channel].min(surface[channel]),
                                banner[channel].max(surface[channel]),
                            );
                            assert!(
                                u16::from(shown[channel]) + 2 >= u16::from(low)
                                    && u16::from(shown[channel]) <= u16::from(high) + 2,
                                "{:?} over {banner:?}, text to {text_width}: ({x}, {y}) \
                                 shows {shown:?}",
                                theme.id()
                            );
                        }
                    }
                }
            }
        }
    }

    /// The contrast of a row's text as drawn, for a short name, a name that reaches past
    /// [`FADE_END`], a row with a custom status and a game row (the name and the game's
    /// muted line, §7.8), in Dark and Light, over a white and a black banner, online and
    /// offline. An online row's name keeps 4.5:1 at the start, the middle and the end of its
    /// extent; the other lines (at the start, the middle and the end of the row's text) and
    /// offline rows are not held to it (Charles, 2026-11-27: "do as Discord does"), but keep
    /// at least what they were measured at, 2026-11-27, less a little for the drawn pixels'
    /// rounding ([`secondary_lines_keep_their_measured_contrast`] for the worst case).
    #[test]
    fn text_keeps_its_contrast_at_its_start_middle_and_end() {
        use flaxative_ui::theme::fonts::FONT_SANS_MEDIUM;
        // (theme, line, the row's opacity, the worst contrast measured as drawn).
        const MEASURED: &[(&str, &str, f32, f32)] = &[
            ("Dark", "name", 0.3, 2.38),
            ("Light", "name", 0.3, 1.69),
            ("Dark", "custom status", 1.0, 2.91),
            ("Dark", "custom status", 0.3, 1.84),
            ("Light", "custom status", 1.0, 2.00),
            ("Light", "custom status", 0.3, 1.34),
            ("Dark", "game", 1.0, 2.91),
            ("Dark", "game", 0.3, 1.84),
            ("Light", "game", 1.0, 2.00),
            ("Light", "game", 0.3, 1.34),
        ];
        const MARGIN: f32 = 0.03;
        let block = member_list::GameBlock {
            name: "Example Quest".to_owned(),
            clock: Some("10:00".to_owned()),
            since: None,
            icon: None,
            key: flaxative_core::games::groups::PlayKey::of("Example Quest", None),
        };
        let custom = flaxative_core::presence::CustomStatusView {
            text: Some("prickle power, all day long".to_owned()),
            emoji: None,
            expires_at: None,
        };
        let cases = [
            (
                "short name",
                member_list::TextLines {
                    name: "ada",
                    name_font: FONT_SANS_MEDIUM,
                    custom: None,
                    game: None,
                    chip: None,
                    bot: false,
                },
                member_list::PLAIN_ROW_HEIGHT,
            ),
            (
                "long name",
                member_list::TextLines {
                    name: "Wilhelmina Mumford-Fitzgerald",
                    name_font: FONT_SANS_MEDIUM,
                    custom: None,
                    game: None,
                    chip: None,
                    bot: false,
                },
                member_list::PLAIN_ROW_HEIGHT,
            ),
            (
                "custom status row",
                member_list::TextLines {
                    name: "ada",
                    name_font: FONT_SANS_MEDIUM,
                    custom: Some(&custom),
                    game: None,
                    chip: None,
                    bot: false,
                },
                member_list::PLAIN_ROW_HEIGHT,
            ),
            (
                "game row",
                member_list::TextLines {
                    name: "ada",
                    name_font: FONT_SANS_MEDIUM,
                    custom: None,
                    game: Some(block.name.as_str()),
                    chip: None,
                    bot: false,
                },
                // The name (20) and the game's line (14), the padding (8).
                42.0,
            ),
        ];
        // The bundled fonts, loaded as a window loads them, before anything is measured.
        drop(Harness::new());
        let mut worst: Vec<(String, &str, f32, f32)> = Vec::new();
        for (what, lines, height) in cases {
            let extent = member_list::text_extent(&lines);
            let name_extent = member_list::text_extent(&member_list::TextLines {
                custom: None,
                game: None,
                ..lines
            });
            if what == "long name" {
                assert!(extent > member_list::ROW_WIDTH * FADE_END, "{extent}");
            }
            let size = Size::new(member_list::ROW_WIDTH, height);
            for theme in [Theme::DARK, Theme::LIGHT] {
                let theme_name = format!("{:?}", theme.id());
                let name = theme.colors().text_chat;
                let secondary = secondary_lines(&theme);
                let mut text: Vec<(&str, Color, f32)> = vec![("name", name, name_extent)];
                if lines.custom.is_some() {
                    text.push(("custom status", secondary[0].1, extent));
                }
                if lines.game.is_some() {
                    text.push(("game", secondary[1].1, extent));
                }
                for banner in [[255, 255, 255, 255], [0, 0, 0, 255]] {
                    for opacity in [1.0, 0.3] {
                        let pixels = row_pixels(&theme, banner, size, extent, opacity);
                        let start = member_list::TEXT_LEFT;
                        for &(line, color, reach) in &text {
                            for (place, x) in [
                                ("start", start),
                                ("middle", (start + reach) / 2.0),
                                ("end", reach - 1.0),
                            ] {
                                let shown = pixel(&pixels, x as usize, (height / 2.0) as usize);
                                let under = Color::from_rgba8(shown[0], shown[1], shown[2], 1.0);
                                let ratio = contrast::ratio(
                                    contrast::over(color, color.a * opacity, under),
                                    under,
                                );
                                eprintln!(
                                    "{theme_name} {what} {} banner, opacity {opacity}, {line} \
                                     {place}: {ratio:.2}:1",
                                    if banner[0] == 255 { "white" } else { "black" },
                                );
                                if line == "name" && opacity == 1.0 {
                                    assert!(
                                        ratio >= MIN_CONTRAST,
                                        "{theme_name} {what} over {banner:?}, {place} ({x}): \
                                         {ratio:.2}:1"
                                    );
                                    continue;
                                }
                                match worst
                                    .iter_mut()
                                    .find(|w| w.0 == theme_name && w.1 == line && w.2 == opacity)
                                {
                                    Some(entry) => entry.3 = entry.3.min(ratio),
                                    None => worst.push((theme_name.clone(), line, opacity, ratio)),
                                }
                            }
                        }
                    }
                }
            }
        }
        let mut missing = Vec::new();
        for (theme_name, line, opacity, ratio) in &worst {
            eprintln!("(\"{theme_name}\", \"{line}\", {opacity:?}, {ratio:.2}),");
            match MEASURED
                .iter()
                .find(|m| m.0 == theme_name && m.1 == *line && m.2 == *opacity)
            {
                Some(&(.., measured)) => assert!(
                    *ratio >= measured - MARGIN,
                    "{theme_name} {line} at {opacity}: {ratio:.2}:1, measured {measured:.2}:1"
                ),
                None => missing.push(format!("{theme_name} {line} {opacity}")),
            }
        }
        assert!(missing.is_empty(), "not measured: {missing:?}");
    }

    #[test]
    fn scrim_covers_text_width_plus_8() {
        for theme in [Theme::DARK, Theme::LIGHT] {
            let colors = theme.colors();
            let alpha = nameplate::scrim_alpha(&theme);
            // The text reaches 150 px, where the gradient is weaker than the scrim: the scrim
            // to 158 px over white.
            let pixels = layer_pixels(&theme, 150.0, 1.0);
            let scrim = rgba(contrast::over(
                colors.background_secondary,
                alpha,
                Color::WHITE,
            ));
            for x in [130, 150, 157] {
                let shown = pixel(&pixels, x, 20);
                assert!(close(shown, scrim), "{x}: {shown:?} for {scrim:?}");
            }
            // Then eased to the bare banner over 80 px: past FADE_END and 238 px, nothing.
            for x in [239, 243, 247] {
                let shown = pixel(&pixels, x, 20);
                assert!(close(shown, [255, 255, 255, 255]), "{x}: {shown:?}");
            }
            assert_eq!(150.0 + SCRIM_PAD + SCRIM_FADE, 238.0);
        }
    }

    /// The scrim's right end eases from its alpha to none over [`SCRIM_FADE`] px (smoothstep:
    /// flat where it starts and where it ends), so that a row whose text reaches where the
    /// dimming gradient is weak shows no edge after it: a box behind the text with a visible
    /// right side is what Charles saw (2026-11-27). Under the text it keeps its alpha (the
    /// 4.5:1 of `contrast_of_text_chat_over_white_and_black_banners_is_at_least_4_5`).
    #[test]
    fn scrim_ends_in_an_eased_gradient() {
        for theme in [Theme::DARK, Theme::LIGHT] {
            let colors = theme.colors();
            let alpha = nameplate::scrim_alpha(&theme);
            let pixels = layer_pixels(&theme, 150.0, 1.0);
            let at_alpha =
                |a: f32| rgba(contrast::over(colors.background_secondary, a, Color::WHITE));
            // Under the text and its pad: the scrim's whole alpha.
            for x in [130, 150, 157] {
                let shown = pixel(&pixels, x, 20);
                assert!(close(shown, at_alpha(alpha)), "{x}: {shown:?}");
            }
            // Across the fade, as the eased curve has it: a quarter, half and three quarters
            // of the way.
            let end = 150.0 + SCRIM_PAD;
            for fraction in [0.25, 0.5, 0.75] {
                let x = end + SCRIM_FADE * fraction;
                let expected = at_alpha(nameplate::scrim_at(x + 0.5, ROW.width, 150.0, alpha));
                let shown = pixel(&pixels, x as usize, 20);
                assert!(
                    shown
                        .iter()
                        .zip(expected)
                        .take(3)
                        .all(|(a, e)| a.abs_diff(e) <= 6),
                    "{x}: {shown:?} for {expected:?}"
                );
            }
            // Steadily towards the banner, never a step: in Dark, the most the fade moves a
            // channel from one pixel to the next is 1.5 / 48 of the scrim's own distance from
            // white (about 2 levels in each of three channels), and less at its two ends than
            // in its middle.
            let distance = |shown: [u8; 4]| -> i32 {
                shown
                    .iter()
                    .take(3)
                    .map(|channel| 255 - i32::from(*channel))
                    .sum()
            };
            let steps: Vec<i32> = (150..=242)
                .map(|x| distance(pixel(&pixels, x, 20)))
                .collect();
            let total = distance(at_alpha(alpha));
            let most = (total as f32 * 1.5 / SCRIM_FADE).ceil() as i32 + 3;
            for pair in steps.windows(2) {
                assert!(pair[1] <= pair[0] + 3, "{steps:?}");
                assert!(pair[0] - pair[1] <= most, "a step: {pair:?} ({most})");
            }
            let step = |x: usize| steps[x - 150] - steps[x + 1 - 150];
            let middle = step((end + SCRIM_FADE / 2.0) as usize);
            assert!(
                step(end as usize + 1) <= middle && step((end + SCRIM_FADE) as usize - 2) <= middle,
                "{steps:?}"
            );
        }
    }

    /// Charles, 2026-11-27 ("on discord the box has rounded corners"): the banner, its fade
    /// and its scrim are a box with the channel rows' corner radius (`--radius-md`; the
    /// member row has no highlight of its own), so the row's four corner pixels show the
    /// list's surface, not the banner, while the banner shows up to the box's straight
    /// edges; in Dark and Light, at scale 1 and 1.25. The picker's sample row is the list's
    /// row drawn in a theme of its own, here on the list's surface.
    #[test]
    fn banner_box_has_rounded_corners() {
        const RED: [u8; 4] = [255, 0, 0, 255];
        let picture = handle(RED);
        for theme in [Theme::DARK, Theme::LIGHT] {
            let background = rgba(theme.colors().background_secondary);
            let radius = theme.tokens().radii.md;
            assert!((radius - 6.0).abs() < f32::EPSILON, "{radius}");
            for scale in [1.0_f32, 1.25] {
                let mut harness = Harness::new();
                let element: flaxative_ui::Element<'_, ()> = member_list::sample_row(
                    flaxative_ui::widgets::avatar::Source::Placeholder,
                    "ada",
                    flaxative_ui::theme::fonts::FONT_SANS_MEDIUM,
                    Some(&picture),
                    None,
                    theme,
                    theme.colors().background_secondary,
                );
                let frame = harness.frame(element);
                let pixels =
                    harness.draw_scaled(&frame, Point::new(800.0, 500.0), "banner_box", scale);
                let (right, bottom) = (
                    (member_list::ROW_WIDTH * scale).round() as usize - 1,
                    (member_list::PLAIN_ROW_HEIGHT * scale).round() as usize - 1,
                );
                let at = |x: usize, y: usize| pixel_scaled(&pixels, scale, x, y);
                for (x, y) in [(0, 0), (right, 0), (0, bottom), (right, bottom)] {
                    let shown = at(x, y);
                    assert!(
                        close(shown, background),
                        "{:?} at {scale}: corner ({x}, {y}) shows {shown:?}, not the surface \
                         {background:?}",
                        theme.id()
                    );
                }
                // Well inside, and along the box's straight edges past the curve: the banner.
                let past = (2.0 * radius * scale).ceil() as usize;
                for (x, y) in [
                    (right - 20, bottom / 2),
                    (right - past, 0),
                    (right - past, bottom),
                    (right, bottom / 2),
                ] {
                    let shown = at(x, y);
                    assert!(
                        close(shown, RED),
                        "{:?} at {scale}: ({x}, {y}) shows {shown:?}, not the banner",
                        theme.id()
                    );
                }
            }
        }
    }

    /// The picker's Light sample on a Dark sheet: its corners are cut in the sheet's colour,
    /// with or without a banner, so the sample is a rounded tile, not a light square round a
    /// rounded box.
    #[test]
    fn sample_row_corners_show_the_sheet() {
        let sheet = Theme::DARK.colors().background_secondary;
        let surface = rgba(Theme::LIGHT.colors().background_secondary);
        let picture = handle([255, 0, 0, 255]);
        for banner in [Some(&picture), None] {
            let mut harness = Harness::new();
            let element: flaxative_ui::Element<'_, ()> = member_list::sample_row(
                flaxative_ui::widgets::avatar::Source::Placeholder,
                "ada",
                flaxative_ui::theme::fonts::FONT_SANS_MEDIUM,
                banner,
                None,
                Theme::LIGHT,
                sheet,
            );
            let frame = harness.frame(element);
            let pixels = harness.draw(&frame, Point::new(800.0, 500.0), "banner_sample_tile");
            let (right, bottom) = (
                member_list::ROW_WIDTH as usize - 1,
                member_list::PLAIN_ROW_HEIGHT as usize - 1,
            );
            for (x, y) in [(0, 0), (right, 0), (0, bottom), (right, bottom)] {
                let shown = pixel(&pixels, x, y);
                assert!(close(shown, rgba(sheet)), "({x}, {y}): {shown:?}");
            }
            // The tile's own past the curve on its left: its surface, or its banner dimmed
            // (Charles, 2026-11-27: dimmed, not hidden, at the left).
            let shown = pixel(&pixels, 14, 0);
            let expected = match banner {
                None => surface,
                Some(_) => {
                    let lines = member_list::TextLines {
                        name: "ada",
                        name_font: flaxative_ui::theme::fonts::FONT_SANS_MEDIUM,
                        custom: None,
                        game: None,
                        chip: None,
                        bot: false,
                    };
                    let dimming = nameplate::dimming_at(
                        14.5,
                        member_list::ROW_WIDTH,
                        member_list::text_extent(&lines),
                        nameplate::dim_alpha(&Theme::LIGHT),
                        nameplate::scrim_alpha(&Theme::LIGHT),
                    );
                    rgba(contrast::over(
                        Theme::LIGHT.colors().background_secondary,
                        dimming,
                        Color::from_rgb(1.0, 0.0, 0.0),
                    ))
                }
            };
            assert!(
                distance(shown, expected) <= 9 && !close(shown, rgba(sheet)),
                "{banner:?}: {shown:?} for {expected:?}"
            );
        }
    }

    /// The same in the member list itself: a banner row's corners show the list's surface.
    /// The member row has no hover or selected highlight, so a hovered row is the same.
    #[test]
    fn member_list_banner_row_has_rounded_corners() {
        let app = cosmetics_app(&[(ADA, DUNES)]);
        let (pixels, rows) = list_pixels(&app, Some([255, 0, 0, 255]));
        let background = rgba(Theme::DARK.colors().background_secondary);
        let (top, height) = row_of(&rows, ADA);
        let (left, right) = (8, 8 + member_list::ROW_WIDTH as usize - 1);
        let (top_y, bottom_y) = (top as usize, (top + height) as usize - 1);
        for (x, y) in [
            (left, top_y),
            (right, top_y),
            (left, bottom_y),
            (right, bottom_y),
        ] {
            let shown = pixel(&pixels, x, y);
            assert!(close(shown, background), "({x}, {y}): {shown:?}");
        }
        let shown = pixel(&pixels, right - 20, (top + height / 2.0) as usize);
        assert!(close(shown, [255, 0, 0, 255]), "{shown:?}");
    }

    #[test]
    fn offline_banner_is_at_0_3() {
        // Drawn alone, the layer lies on the harness's black (in the list, on the list's
        // surface: `offline_row_draws_its_banner_at_0_3`).
        let pixels = layer_pixels(&Theme::DARK, 0.0, 0.3);
        let expected = rgba(contrast::over(Color::WHITE, 0.3, Color::BLACK));
        let shown = at(&pixels, 0.9);
        assert!(close(shown, expected), "{shown:?} for {expected:?}");
    }

    /// The member list of `app` drawn alone, with every banner the list asks for loaded as
    /// a plain `color` picture (and the avatars left out); its rows, as laid out, by user.
    pub fn list_pixels(app: &App, color: Option<[u8; 4]>) -> (Vec<u8>, Vec<(Snowflake, f32, f32)>) {
        list_pixels_with(app, Local::default(), color)
    }

    /// [`list_pixels`] with `local`'s state (its loaded name fonts).
    pub fn list_pixels_with(
        app: &App,
        mut local: Local,
        color: Option<[u8; 4]>,
    ) -> (Vec<u8>, Vec<(Snowflake, f32, f32)>) {
        // First, as a window loads them: the bundled fonts the rows' text is measured in.
        let mut harness = Harness::new();
        let model = main::model(app);
        if let Some(color) = color {
            for url in media::banners_wanted(&model, app, &local) {
                local
                    .media
                    .images
                    .insert(url, LoadedImage::Still(plain(color)));
            }
        }
        let groups = model.members.clone().expect("the member list").groups();
        let element = member_list::view_groups(
            app,
            &groups,
            member_list::ListKind::Community,
            &local.media,
            &local.fonts,
            &member_list::State::default(),
            Some(GUILD),
            app.ui.selected_channel,
        );
        let frame = harness.frame(element);
        let pixels = harness.draw(&frame, Point::new(800.0, 500.0), "banner_list");
        (pixels, row_tops(&groups))
    }

    /// Each row's user, top and height, laid out as the list does (a 32 px header before each
    /// group, a 44 px slot per member, nothing between them; the row centred in its slot).
    fn row_tops(groups: &[MemberGroupModel]) -> Vec<(Snowflake, f32, f32)> {
        const SLOT: f32 = 44.0;
        let mut rows = Vec::new();
        // After the Activity section, when a member plays (game icons spec §7.8).
        let section = member_list::activity_height(groups, false);
        let mut y = section;
        for group in groups {
            y += 32.0;
            for member in &group.members {
                let height = member_list::row_height(member, member_list::ListKind::Community);
                rows.push((member.user_id, y + (SLOT - height) / 2.0, height));
                y += SLOT;
            }
        }
        rows
    }

    pub fn row_of(rows: &[(Snowflake, f32, f32)], user: u64) -> (f32, f32) {
        rows.iter()
            .find(|(id, _, _)| id.0 == user)
            .map(|(_, top, height)| (*top, *height))
            .unwrap_or_else(|| panic!("no row for {user} in {rows:?}"))
    }

    /// How many pixels of `rect` are within 24 of `color` on each channel.
    pub fn count(pixels: &[u8], rect: Rectangle, color: Color) -> usize {
        let target = rgba(color);
        let mut n = 0;
        for y in rect.y as usize..(rect.y + rect.height) as usize {
            for x in rect.x as usize..(rect.x + rect.width) as usize {
                let shown = pixel(pixels, x, y);
                if shown
                    .iter()
                    .zip(target)
                    .take(3)
                    .all(|(a, e)| a.abs_diff(e) <= 24)
                {
                    n += 1;
                }
            }
        }
        n
    }

    /// Where the scrim's eased end is half way on `user`'s row, its banner white (in Dark):
    /// the first x from the gradient's end, along the row's top padding (clear of the text),
    /// at least half way from the scrim to the bare banner; in the row's coordinates.
    fn scrim_middle(pixels: &[u8], rows: &[(Snowflake, f32, f32)], user: u64) -> f32 {
        let (top, _) = row_of(rows, user);
        let y = (top + 2.0) as usize;
        let scrim = rgba(contrast::over(
            Theme::DARK.colors().background_secondary,
            SCRIM_ALPHA_DARK,
            Color::WHITE,
        ));
        let half = (255 - u32::from(scrim[0])) / 2;
        // The list's padding: the row starts 8 px in.
        let from = (member_list::ROW_WIDTH * FADE_END).ceil() as usize + 1;
        (from..member_list::ROW_WIDTH as usize)
            .find(|&x| 255 - u32::from(pixel(pixels, 8 + x, y)[0]) <= half)
            .unwrap_or_else(|| panic!("the scrim reaches the row's end")) as f32
    }

    /// Where Task 26 meets Task 29: the scrim behind a banner wearer's text is as wide as
    /// her name in the font it is drawn in: `FONT_SANS_MEDIUM` while her name font is not
    /// loaded, her font once it is.
    #[test]
    fn scrim_follows_the_font_the_name_is_drawn_in() {
        use super::common::name_fonts::{self, COSMETICS_SANS, name_font_json};
        use flaxative_ui::theme::fonts::FONT_SANS_MEDIUM;
        use flaxative_ui::widgets::inline_flow::measure_text;
        use iced::Font;

        // Wider in "Cosmetics Sans" than in Fluxer Sans; in both, the scrim's eased end is half
        // way between the gradient's end and the row's.
        const NAME: &str = "Wilhelmina Mum";
        let mut frame = ready(true, &[(ADA, DUNES)]);
        let guild = frame["d"]["guilds"]
            .as_array_mut()
            .expect("guilds")
            .iter_mut()
            .find(|guild| guild["id"] == json!(GUILD.0.to_string()))
            .expect("Forked");
        let ada = guild["members"]
            .as_array_mut()
            .expect("members")
            .iter_mut()
            .find(|member| member["user"]["id"] == json!(ADA.to_string()))
            .expect("ada");
        ada["nick"] = json!(NAME);
        ada["cosmetics"]["name_font"] =
            name_font_json(COSMETICS_SANS, "Cosmetics Sans")["name_font"].clone();
        let app = app_from_ready(true, &frame);
        // The bundled fonts, loaded as a window loads them, before anything is measured.
        drop(Harness::new());

        let extent = |font: Font| member_list::TEXT_LEFT + measure_text(NAME, font, 16.0);
        let sans = extent(FONT_SANS_MEDIUM);

        // Not loaded: measured in the fallback font.
        let (pixels, rows) = list_pixels_with(&app, Local::default(), Some([255; 4]));
        let unloaded = scrim_middle(&pixels, &rows, ADA);
        assert!(
            (unloaded - (sans + SCRIM_PAD + SCRIM_FADE / 2.0)).abs() <= 1.5,
            "{unloaded} for {}",
            sans + SCRIM_PAD + SCRIM_FADE / 2.0
        );

        // Loaded: measured in her font, whose name is of another width.
        let mut local = Local::default();
        assert!(name_fonts::load_font(
            &app,
            &mut local,
            ADA,
            name_fonts::SANS,
            "Cosmetics Sans"
        ));
        let worn = extent(Font::with_name("Cosmetics Sans"));
        assert!(
            (worn - sans).abs() > 4.0,
            "the fonts draw the name {worn} and {sans} wide"
        );
        let (pixels, rows) = list_pixels_with(&app, local, Some([255; 4]));
        let loaded = scrim_middle(&pixels, &rows, ADA);
        assert!(
            (loaded - (worn + SCRIM_PAD + SCRIM_FADE / 2.0)).abs() <= 1.5,
            "{loaded} for {}",
            worn + SCRIM_PAD + SCRIM_FADE / 2.0
        );
    }

    /// UI review finding 1: a banner row half scrolled out of the member list paints nothing
    /// above the list's top edge (iced does not clip a layer to its parent's clip, so the
    /// fade and the scrim are clipped by the layer itself). The list is drawn under a 100 px
    /// band, 60 px high, and scrolled so that ada's row is half under its top edge; the band
    /// is the same with and without her banner.
    #[test]
    fn a_banner_row_scrolled_half_out_paints_nothing_above_the_list() {
        use iced::widget::{column, container, space};
        use iced::{Event, mouse, window};

        const BAND: f32 = 100.0;
        let app = cosmetics_app(&[(ADA, DUNES)]);
        let model = main::model(&app);
        let groups = model.members.clone().expect("the member list").groups();
        let (top, height) = row_of(&row_tops(&groups), ADA);
        let scene = |banner: bool| {
            let mut local = Local::default();
            if banner {
                for url in media::banners_wanted(&model, &app, &local) {
                    local
                        .media
                        .images
                        .insert(url, LoadedImage::Still(plain([255, 255, 255, 255])));
                }
            }
            let mut harness = Harness::new();
            let list = member_list::view_groups(
                &app,
                &groups,
                member_list::ListKind::Community,
                &local.media,
                &local.fonts,
                &member_list::State::default(),
                Some(GUILD),
                app.ui.selected_channel,
            );
            let element: flaxative_ui::Element<'_, main::Message> =
                column![space().height(BAND), container(list).height(60.0)].into();
            let mut frame = harness.frame(element);
            let inside = Point::new(100.0, BAND + 30.0);
            let wheel = Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Pixels {
                    x: 0.0,
                    y: -(top + height / 2.0),
                },
            });
            harness.event(&mut frame, inside, &wheel);
            let redraw = Event::Window(window::Event::RedrawRequested(
                std::time::Instant::now() + std::time::Duration::from_millis(16),
            ));
            harness.event(&mut frame, inside, &redraw);
            harness.draw(&frame, Point::new(800.0, 500.0), "banner_scrolled_out")
        };
        let (with, without) = (scene(true), scene(false));
        // The banner shows in the list's part of the row.
        let shown = pixel(&with, 8 + 244, (BAND + 2.0) as usize);
        assert!(close(shown, [255, 255, 255, 255]), "{shown:?}");
        // The viewport's edge cuts the rounded box square: its last column shows the banner
        // right up to the list's top (the box's rounded corner is above it, cut away).
        let edge = 8 + member_list::ROW_WIDTH as usize - 1;
        let shown = pixel(&with, edge, BAND as usize);
        assert!(close(shown, [255, 255, 255, 255]), "cut edge: {shown:?}");
        for y in 0..BAND as usize {
            for x in 0..300 {
                assert_eq!(
                    pixel(&with, x, y),
                    pixel(&without, x, y),
                    "painted above the list at ({x}, {y})"
                );
            }
        }
    }

    /// Cosmetics re-check, nit 9: the same at the list's bottom edge, and at the top edge in a
    /// window of scale 1.25 (where the clip is rounded to physical pixels: at most one row of
    /// them may differ at the edge).
    #[test]
    fn a_banner_row_half_out_paints_nothing_past_the_bottom_or_at_a_fractional_scale() {
        use iced::widget::{column, container, space};
        use iced::{Event, mouse, window};

        const BAND: f32 = 100.0;
        let app = cosmetics_app(&[(ADA, DUNES)]);
        let model = main::model(&app);
        let groups = model.members.clone().expect("the member list").groups();
        let (top, height) = row_of(&row_tops(&groups), ADA);
        // `bottom`: the list ends halfway down ada's row, the band under it; else the band
        // is above and the list scrolled so that her row is half under its top edge.
        let scene = |banner: bool, bottom: bool, scale: f32| {
            let mut local = Local::default();
            if banner {
                for url in media::banners_wanted(&model, &app, &local) {
                    local
                        .media
                        .images
                        .insert(url, LoadedImage::Still(plain([255, 255, 255, 255])));
                }
            }
            let mut harness = Harness::new();
            let list = member_list::view_groups(
                &app,
                &groups,
                member_list::ListKind::Community,
                &local.media,
                &local.fonts,
                &member_list::State::default(),
                Some(GUILD),
                app.ui.selected_channel,
            );
            let element: flaxative_ui::Element<'_, main::Message> = if bottom {
                column![
                    container(list).height(top + height / 2.0),
                    space().height(BAND)
                ]
                .into()
            } else {
                column![space().height(BAND), container(list).height(60.0)].into()
            };
            let mut frame = harness.frame(element);
            if !bottom {
                let inside = Point::new(100.0, BAND + 30.0);
                let wheel = Event::Mouse(mouse::Event::WheelScrolled {
                    delta: mouse::ScrollDelta::Pixels {
                        x: 0.0,
                        y: -(top + height / 2.0),
                    },
                });
                harness.event(&mut frame, inside, &wheel);
                let redraw = Event::Window(window::Event::RedrawRequested(
                    std::time::Instant::now() + std::time::Duration::from_millis(16),
                ));
                harness.event(&mut frame, inside, &redraw);
            }
            harness.draw_scaled(&frame, Point::new(800.0, 500.0), "banner_half_out", scale)
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "small positive pixel positions"
        )]
        let physical = |logical: f32, scale: f32| (logical * scale) as usize;

        // The bottom edge, at scale 1: the band under the list is untouched.
        let (with, without) = (scene(true, true, 1.0), scene(false, true, 1.0));
        let edge = physical(top + height / 2.0, 1.0);
        let shown = pixel(&with, 8 + 244, edge - 2);
        assert!(
            close(shown, [255, 255, 255, 255]),
            "the banner shows: {shown:?}"
        );
        for y in edge..edge + BAND as usize {
            for x in 0..300 {
                assert_eq!(
                    pixel(&with, x, y),
                    pixel(&without, x, y),
                    "painted below the list at ({x}, {y})"
                );
            }
        }

        // The top edge at 1.25: nothing above the list but its edge's physical row.
        let scale = 1.25;
        let (with, without) = (scene(true, false, scale), scene(false, false, scale));
        let edge = physical(BAND, scale);
        let shown = pixel_scaled(&with, scale, physical(8.0 + 244.0, scale), edge + 3);
        assert!(
            close(shown, [255, 255, 255, 255]),
            "the banner shows: {shown:?}"
        );
        for y in 0..edge - 1 {
            for x in 0..physical(300.0, scale) {
                assert_eq!(
                    pixel_scaled(&with, scale, x, y),
                    pixel_scaled(&without, scale, x, y),
                    "painted above the list at ({x}, {y}) at {scale}"
                );
            }
        }
    }

    #[test]
    fn offline_row_draws_its_banner_at_0_3() {
        let app = cosmetics_app(&[(RELAY, DUNES)]);
        let (pixels, rows) = list_pixels(&app, Some([255, 255, 255, 255]));
        let (top, height) = row_of(&rows, RELAY);
        // The list's padding (8), then the row's right end, clear of the short name.
        let shown = pixel(&pixels, 8 + 240, (top + height / 2.0) as usize);
        let background = Theme::DARK.colors().background_secondary;
        let expected = rgba(contrast::over(Color::WHITE, 0.3, background));
        assert!(close(shown, expected), "{shown:?} for {expected:?}");
    }

    #[test]
    fn crown_presence_and_controller_drawn_above_the_banner() {
        // ada owns Forked, is idle (her presence dot) and plays with a shared start: a row with
        // everything that must stay above the banner, here plain white. The game's line is in
        // the custom status's muted colour since game icons §7.8 (its alpha shows the banner
        // through, as the status line does: `text_keeps_its_contrast_at_its_start_middle_and_end`
        // measures it); the green controller and the clock are on the Activity card, which
        // has no banner.
        let scene = |banner: bool| {
            let wearing: &[(u64, (u64, &str))] = if banner { &[(ADA, DUNES)] } else { &[] };
            let mut app = cosmetics_app(wearing);
            let now = app.notif_settings.now().unix_millis();
            common::cosmetics::presence(
                &mut app,
                ADA,
                "ada",
                "idle",
                Some(json!({"type": 0, "name": "Example Quest", "started_at": now - 600_000})),
            );
            app
        };
        let (with, rows) = list_pixels(&scene(true), Some([255, 255, 255, 255]));
        let (without, rows_without) = list_pixels(&scene(false), None);
        assert_eq!(rows, rows_without, "the banner changes no row's place");
        let (top, height) = row_of(&rows, ADA);
        // The row's content box: the list's padding (8) and the row's (8, 4).
        let (left, right) = (16.0, 8.0 + 248.0 - 8.0);
        let colors = Theme::DARK.colors();
        let regions = [
            (
                "crown",
                // Centred on the row, as in every row with two lines.
                Rectangle::new(
                    (right - 14.0, top + height / 2.0 - 7.0).into(),
                    (14.0, 14.0).into(),
                ),
                colors.text_warning,
            ),
            (
                "presence",
                Rectangle::new(
                    (left + 16.0, top + height / 2.0).into(),
                    (18.0, 18.0).into(),
                ),
                colors.status_idle,
            ),
        ];
        // The banner is behind: white shows on the row's right.
        let shown = pixel(&with, 8 + 244, (top + height - 6.0) as usize);
        assert!(close(shown, [255, 255, 255, 255]), "{shown:?}");
        for (what, rect, color) in regions {
            let plain = count(&without, rect, color);
            let over = count(&with, rect, color);
            assert!(plain > 5, "{what}: {plain} pixels without a banner");
            assert!(
                over * 10 >= plain * 8,
                "{what}: {over} of {plain} pixels in its colour over the banner"
            );
        }
    }

    /// Not a test: the member list with real banners, so that the look can be judged on
    /// pictures rather than the fixtures' flat stripes. `FLUXER_BANNER_PREVIEW` names three
    /// pictures (comma-separated), `FLUXER_BANNER_PREVIEW_OUT` the path the list is written
    /// to, `-dark.png` and `-light.png` appended: ada playing a game, charlie, relay offline.
    #[test]
    #[ignore = "a preview drawn on demand from pictures named in FLUXER_BANNER_PREVIEW"]
    fn preview_with_real_banners() {
        use super::common::cosmetics::AURORA;
        use iced::widget::themer;

        let (Ok(paths), Ok(out)) = (
            std::env::var("FLUXER_BANNER_PREVIEW"),
            std::env::var("FLUXER_BANNER_PREVIEW_OUT"),
        ) else {
            return;
        };
        let pictures: Vec<image::RgbaImage> = paths
            .split(',')
            .map(|path| image::open(path).expect("a picture").to_rgba8())
            .collect();
        assert_eq!(pictures.len(), 3, "three pictures");
        let plates = [DUNES, TIDE, AURORA];
        let mut app = cosmetics_app(&[(ADA, DUNES), (CHARLIE, TIDE), (RELAY, AURORA)]);
        let now = app.notif_settings.now().unix_millis();
        common::cosmetics::presence(
            &mut app,
            ADA,
            "ada",
            "online",
            Some(json!({"type": 0, "name": "Example Quest", "started_at": now - 600_000})),
        );
        let model = main::model(&app);
        let groups = model.members.clone().expect("the member list").groups();
        let rows = row_tops(&groups);
        let bottom = rows
            .iter()
            .map(|(_, top, height)| top + height)
            .fold(0.0_f32, f32::max);
        for theme in [Theme::DARK, Theme::LIGHT] {
            flaxative_ui::theme::palette::set_view_theme(theme);
            let mut local = Local::default();
            for url in media::banners_wanted(&model, &app, &local) {
                let index = plates
                    .iter()
                    .position(|(id, _)| url.path().contains(&id.to_string()))
                    .expect("a plate of the three");
                local
                    .media
                    .images
                    .insert(url, LoadedImage::Still(pictures[index].clone()));
            }
            let mut harness = Harness::new();
            let list = member_list::view_groups(
                &app,
                &groups,
                member_list::ListKind::Community,
                &local.media,
                &local.fonts,
                &member_list::State::default(),
                Some(GUILD),
                app.ui.selected_channel,
            );
            let element: flaxative_ui::Element<'_, main::Message> =
                themer(Some(theme), list).into();
            let frame = harness.frame(element);
            let pixels = harness.draw(&frame, Point::new(890.0, 590.0), "banner_preview");
            let (width, height) = (super::headless::SIZE.width as u32, bottom as u32 + 8);
            let full =
                image::RgbaImage::from_raw(width, super::headless::SIZE.height as u32, pixels)
                    .expect("the frame");
            let list_width = (member_list::ROW_WIDTH + 16.0) as u32;
            let cropped = image::imageops::crop_imm(&full, 0, 0, list_width, height).to_image();
            let name = if theme == Theme::LIGHT {
                "light"
            } else {
                "dark"
            };
            cropped
                .save(format!("{out}-{name}.png"))
                .expect("the preview written");
        }
        flaxative_ui::theme::palette::set_view_theme(Theme::DARK);
    }

    #[test]
    fn banner_shows_in_streamer_mode() {
        let mut app = App::new(CoreConfig::new(common::cosmetics::instance()));
        let mut settings = LocalSettings::new(uuid::Uuid::from_u128(7), "status".to_owned());
        settings.instance_url = common::cosmetics::instance();
        app.apply(CoreEvent::Persisted(PersistResult::Loaded {
            token: None,
            settings,
            cached_ready: None,
        }));
        log_in(&mut app, true, &ready(true, &[(ADA, DUNES)]));
        for key in [StreamerKey::Enabled, StreamerKey::HidePersonalInformation] {
            app.apply(CoreEvent::User(UserAction::Settings(
                SettingsAction::Local(LocalChange::Streamer(key, true)),
            )));
        }
        assert!(
            flaxative_core::settings::streamer::active(&app),
            "streamer mode is on"
        );
        let model = main::model(&app);
        assert_eq!(
            ids(&media::banners_wanted(&model, &app, &Local::default())),
            ids(&[still_1x(DUNES)])
        );
        let (pixels, rows) = list_pixels(&app, Some([255, 255, 255, 255]));
        let (top, height) = row_of(&rows, ADA);
        let shown = pixel(&pixels, 8 + 244, (top + height / 2.0) as usize);
        assert!(close(shown, [255, 255, 255, 255]), "{shown:?}");
    }
}

#[test]
fn banners_go_only_through_the_restricted_load() {
    let app = cosmetics_app(&[(ADA, DUNES), (CHARLIE, TIDE)]);
    let local = Local::default();
    let model = main::model_with(&app, &local.member_list);
    let banners = media::banners_wanted(&model, &app, &local);
    assert_eq!(
        {
            let mut banners = ids(&banners);
            banners.sort();
            banners
        },
        {
            let mut expected = ids(&[still_1x(DUNES), still_1x(TIDE)]);
            expected.sort();
            expected
        }
    );
    assert!(banners.iter().all(|url| url.as_str().starts_with(MEDIA)));
    // Not among the ordinary loads, still or animated.
    let (still, animated) = media::wanted(&model, &app, &local);
    assert!(
        !still
            .iter()
            .chain(&animated)
            .any(|url| url.path().contains("/nameplates/")),
        "{still:?} {animated:?}"
    );
}

#[test]
fn no_banner_without_the_capability() {
    let app = cosmetics_app_with(false, &[(ADA, DUNES), (CHARLIE, TIDE)]);
    let model = main::model(&app);
    assert!(
        model
            .members
            .iter()
            .flat_map(|members| members.members())
            .all(|member| member.cosmetics.is_none())
    );
    assert!(media::banners_wanted(&model, &app, &Local::default()).is_empty());
}

#[test]
fn banners_are_decoded_at_display_size() {
    // Review of PR #1478: at a scale factor of 1 the 320 px picture, above it the 640 px one.
    let app = cosmetics_app(&[(ADA, DUNES)]);
    let model = main::model(&app);
    let mut local = Local::default();
    let asked = |local: &Local| media::banners_wanted(&model, &app, local);
    assert_eq!(asked(&local), [still_1x(DUNES)]);
    local.media.monitor_scale = Some(1.0);
    assert_eq!(asked(&local), [still_1x(DUNES)]);
    local.media.monitor_scale = Some(2.0);
    let (id, asset) = DUNES;
    assert_eq!(
        asked(&local),
        [Url::parse(&format!("{MEDIA}/nameplates/{id}/{asset}.webp?size=640")).expect("a URL")]
    );
    // A broken report counts as 1.
    local.media.monitor_scale = Some(f32::NAN);
    assert_eq!(asked(&local), [still_1x(DUNES)]);
}

/// Ids of the generated members and banners, as the devserver's `cosmetics_large` makes them.
const GENERATED_USER_BASE: u64 = 1_557_000_000_000_000_000;
const GENERATED_BANNER_BASE: u64 = 1_561_000_000_000_000_000;

/// The shape of the devserver's `cosmetics_large` scenario (`[cosmetics.generate]` of
/// `fixtures/scenarios/cosmetics_large.toml`, `generate_large` in `fluxer-devserver`) on the
/// `dailyuse` READY: Forked grown to 1,000 members (`member0001`, …; every third one online),
/// the n-th of the first 200 wearing the instance banner n (every twentieth animated).
fn large_app() -> App {
    let mut frame = ready(true, &[]);
    let d = &mut frame["d"];
    let guild = d["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"].as_str().and_then(|id| id.parse::<u64>().ok()) == Some(GUILD.0))
        .expect("Forked");
    let existing = guild["members"].as_array().map_or(0, Vec::len);
    let mut members = Vec::new();
    let mut presences = Vec::new();
    for n in 1..=(1_000 - existing as u64) {
        let id = (GENERATED_USER_BASE + n).to_string();
        let user = json!({
            "id": id,
            "username": format!("member{n:04}"),
            "discriminator": "0000",
            "global_name": format!("Member {n:04}"),
            "avatar": null,
            "avatar_color": null,
            "bot": false,
            "system": false,
            "flags": 0,
        });
        let mut member = json!({
            "user": user,
            "roles": [],
            "joined_at": "2026-10-02T18:04:11.000Z",
            "mute": false,
            "deaf": false,
        });
        if n <= 200 {
            let digest = format!("{:08x}", 0x5eed_0000 + n);
            let asset = if n % 20 == 0 {
                format!("a_{digest}")
            } else {
                digest
            };
            member["cosmetics"] = json!({
                "nameplate": {"id": (GENERATED_BANNER_BASE + n).to_string(), "asset": asset},
            });
        }
        if n % 3 == 0 {
            presences.push(json!({
                "user": user,
                "status": "online",
                "afk": false,
                "mobile": false,
                "custom_status": null,
            }));
        }
        members.push(member);
    }
    guild["members"]
        .as_array_mut()
        .expect("members")
        .extend(members);
    guild["member_count"] = json!(1_000);
    let mut guild_presences: Vec<Value> =
        guild["presences"].as_array().cloned().unwrap_or_default();
    guild_presences.extend(presences);
    guild["presences"] = Value::Array(guild_presences);
    app_from_ready(true, &frame)
}

#[test]
fn still_banners_decoded_stay_within_40() {
    let app = large_app();
    let groups = &common::whole_list(&app);
    let rows: Vec<_> = groups.iter().flat_map(|group| &group.members).collect();
    assert_eq!(rows.len(), 1_000);
    let worn = rows
        .iter()
        .filter(|member| member.cosmetics.is_some())
        .count();
    assert_eq!(worn, 200);

    // At one scroll position, at 2x (the larger pictures): the first screen of a tall
    // window's list, then the middle of the online members.
    let mut local = Local::default();
    local.media.monitor_scale = Some(2.0);
    for viewport in [
        member_list::MemberViewport::default(),
        member_list::MemberViewport {
            offset_y: 1_500.0,
            height: 800.0,
        },
    ] {
        local.member_list.scrolled(viewport);
        let range = member_list::visible_rows(groups, ListKind::Community, viewport, false);
        let near = rows[range.clone()]
            .iter()
            .filter(|member| member.cosmetics.is_some())
            .count();
        assert!(
            near > 40,
            "{near} banners near {viewport:?}: the cap is not tested"
        );
        let model = main::model_with(&app, &local.member_list);
        let banners = media::banners_wanted(&model, &app, &local);
        assert_eq!(banners.len(), media::MAX_STILL_BANNERS);
        assert_eq!(media::MAX_STILL_BANNERS, 40);
        // The rows on screen come first: the banner of the row in its middle is asked for.
        let middle = member_list::visible_rows(
            groups,
            ListKind::Community,
            member_list::MemberViewport {
                offset_y: viewport.offset_y + viewport.height / 2.0,
                height: 0.0,
            },
            false,
        );
        let on_screen = rows[middle.start..]
            .iter()
            .find_map(|member| member.cosmetics.as_ref()?.banner.as_ref())
            .expect("a banner below the middle");
        assert!(banners.contains(on_screen.still_at(2.0)));
    }

    // Decoded, they stay within the budget of spec §7 however far the list is scrolled
    // (review of PR #1482): top to bottom, as the shell asks for them (`request_all`, then
    // `media::request_banners`), each load finishing at 640x128 before the next step.
    struct NoLoads;
    impl flaxative_ui::images::ImageLoader for NoLoads {
        fn load(
            &self,
            _url: Url,
        ) -> iced::futures::future::BoxFuture<
            'static,
            Result<LoadedImage, flaxative_ui::images::ImageError>,
        > {
            Box::pin(async { Err(flaxative_ui::images::ImageError("none".to_owned())) })
        }
    }
    let mut images = flaxative_ui::images::Images::new(std::sync::Arc::new(NoLoads));
    let mut seen = std::collections::HashSet::new();
    let height = 800.0;
    let mut offset_y = 0.0;
    loop {
        let viewport = member_list::MemberViewport { offset_y, height };
        local.member_list.scrolled(viewport);
        let model = main::model_with(&app, &local.member_list);
        let banners = media::banners_wanted(&model, &app, &local);
        let _ = images.request_all([]);
        let _ = media::request_banners(&mut images, &banners);
        for url in &banners {
            if images.picture(url).is_none() {
                images.update(flaxative_ui::images::Message::Loaded {
                    load_id: images.loading_id(url).expect("load in flight"),
                    url: url.clone(),
                    result: Ok(flaxative_ui::images::Picture::from_loaded(
                        LoadedImage::Still(image::RgbaImage::new(640, 128)),
                    )),
                });
            }
            seen.insert(url.clone());
        }
        let decoded = images.still_banners_decoded();
        assert!(
            decoded <= media::MAX_STILL_BANNERS,
            "{decoded} at {offset_y}"
        );
        assert!(
            images.bytes() <= media::MAX_STILL_BANNERS * 640 * 128 * 4,
            "{} bytes at {offset_y}",
            images.bytes()
        );
        if member_list::visible_rows(groups, ListKind::Community, viewport, false).end >= rows.len()
        {
            break;
        }
        offset_y += height;
    }
    assert!(
        seen.len() > 2 * media::MAX_STILL_BANNERS,
        "only {} banners scrolled past: the budget is not tested",
        seen.len()
    );
}

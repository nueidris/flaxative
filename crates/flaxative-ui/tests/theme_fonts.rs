//! The fonts of the user's CSS theme on screen: drawn as soon as they are chosen, in widgets
//! that keep their shaped text too, and gone with the theme. One test, in a binary of its own:
//! the fonts are the whole process's.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use flaxative_core::settings::local::AppFontKind;
use flaxative_core::voice::SoundBytes;
use flaxative_ui::UiMessage;
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::screens::settings::custom_theme::{Fonts, Message};
use flaxative_ui::testing::Offscreen;
use flaxative_ui::theme::Theme;
use flaxative_ui::theme::fonts::{self, FONT_MONO, FONT_SANS, FONT_SANS_BOLD};
use flaxative_ui::user_theme::{
    About, CustomTheme, SavedTheme, Start, Surroundings, ThemeStore, UserTheme,
};
use flaxative_ui::widgets::emoji_text;
use iced::Size;
use iced::advanced::graphics::text::font_system;
use iced::futures::future::BoxFuture;
use iced::widget::{column, text};
use image::RgbaImage;

const SANS: &[u8] = include_bytes!("../../../fixtures/fonts/cosmetics-sans.ttf");

struct Nowhere;

impl SoundFileReader for Nowhere {
    fn read(
        &self,
        _path: PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<SoundBytes, FileError>> {
        Box::pin(async { Err(FileError::Unsupported) })
    }
}

impl ThemeStore for Nowhere {
    fn save(&self, _theme: Option<SavedTheme>) -> BoxFuture<'static, Result<(), FileError>> {
        Box::pin(async { Ok(()) })
    }

    fn save_about(&self, _about: About) -> BoxFuture<'static, Result<(), FileError>> {
        Box::pin(async { Ok(()) })
    }
}

/// Plain, bold and kept text on top, code under it.
const SPLIT: u32 = 90;

fn draw(offscreen: &mut Offscreen) -> [RgbaImage; 2] {
    let sample = "Hamburgefonstiv 0123";
    let words = column![
        text(sample).font(FONT_SANS).height(30),
        text(sample).font(FONT_SANS_BOLD).height(30),
        emoji_text::name(sample, None),
    ]
    .height(SPLIT);
    let view: flaxative_ui::Element<'_, UiMessage> =
        column![words, text(sample).font(FONT_MONO)].into();
    let image = offscreen.render(view, (400, 120));
    let part = |top, height| image::imageops::crop_imm(&image, 0, top, 400, height).to_image();
    [part(0, SPLIT), part(SPLIT, 120 - SPLIT)]
}

/// How many faces answer to the client's text font.
fn own_faces() -> usize {
    let mut system = font_system().write().expect("font system");
    let faces = system.raw().db().faces();
    faces
        .filter(|face| face.families.iter().any(|(name, _)| name == "Fluxer Sans"))
        .count()
}

fn send(theme: &mut UserTheme, message: Message) -> Option<Fonts> {
    let files: Arc<dyn SoundFileReader> = Arc::new(Nowhere);
    drop(theme.update(message, &files, None));
    theme.model().fonts
}

#[test]
fn chosen_fonts_are_drawn_until_the_theme_is_gone() {
    let mut offscreen = Offscreen::tiny_skia();
    let own = draw(&mut offscreen);
    let faces = own_faces();

    let custom = CustomTheme {
        store: Arc::new(Nowhere),
        downloads: None,
        player: None,
        start: Start::With(Ok(Some(SavedTheme {
            about: About {
                name: "Mine".to_owned(),
                enabled: true,
                options: BTreeMap::new(),
                sidebar_width: None,
                voice_chat_width: None,
                preset: false,
            },
            css: "body { font-family: 'Not Installed Anywhere', sans-serif }".into(),
            pictures: [None, None],
            fonts: Vec::new(),
        }))),
    };
    let over = Surroundings {
        base: Theme::DARK,
        reduced_motion: false,
        viewport: Size::new(1280.0, 720.0),
        app_font: AppFontKind::FluxerSans,
    };
    let mut theme = UserTheme::new(custom, over);
    let fonts = theme.model().fonts.expect("a theme is worn");
    assert_eq!(
        fonts.in_use.missing.as_deref(),
        Some("Not Installed Anywhere")
    );
    assert_eq!(draw(&mut offscreen), own);

    let chosen = || Message::FontsRead(vec![Ok(SANS.to_vec().into())]);
    let fonts = send(&mut theme, chosen()).expect("a theme is worn");
    assert!(fonts.chosen);
    assert_eq!(fonts.in_use.sans.as_deref(), Some("Cosmetics Sans"));
    let mine = draw(&mut offscreen);
    let rows = |image: &RgbaImage, row: u32| {
        image::imageops::crop_imm(image, 0, row * 30, 400, 30).to_image()
    };
    for row in 0..3 {
        assert_ne!(rows(&mine[0], row), rows(&own[0], row), "row {row}");
    }
    assert_eq!(mine[1], own[1], "code keeps the client's font");
    assert_eq!(own_faces(), faces, "one face for each weight and slant");

    // iced loads the bundled fonts when it starts, after the shell put the theme on.
    for font in fonts::load() {
        font_system().write().expect("font system").load_font(font);
    }
    assert_eq!(own_faces(), faces);
    assert_eq!(draw(&mut offscreen), mine);
    // The device fallback changes at runtime, but a selected CSS family/face keeps the exact
    // glyphs and cache generation until the theme is disabled.
    let generation = flaxative_ui::theme::user_fonts::generation();
    let system = Surroundings {
        app_font: AppFontKind::System,
        ..over
    };
    theme.follow(system);
    assert_eq!(draw(&mut offscreen), mine);
    assert_eq!(flaxative_ui::theme::user_fonts::generation(), generation);
    send(&mut theme, Message::Enable(false));
    let system_drawn = draw(&mut offscreen);
    // Confirm the app's actual fontdb contains a supported Windows face before demanding
    // different rendered pixels; headless hosts may have no installed interface fonts.
    if cfg!(windows) {
        use iced::advanced::graphics::text::cosmic_text::fontdb::{Source, Style};
        let mut fonts = font_system().write().expect("font system");
        let has_segoe = fonts.raw().db().faces().any(|face| {
            !matches!(face.source, Source::Binary(_))
                && face.style == Style::Normal
                && face.families.iter().any(|(name, _)| name == "Segoe UI")
        });
        if has_segoe {
            assert_ne!(system_drawn[0], own[0]);
        } else {
            assert_eq!(system_drawn[0], own[0]);
        }
    }
    assert_eq!(system_drawn[1], own[1]);
    theme.follow(over);
    assert_eq!(draw(&mut offscreen), own);
    theme.follow(system);
    assert_eq!(draw(&mut offscreen), system_drawn);
    theme.follow(over);
    send(&mut theme, Message::Enable(true));
    assert_eq!(draw(&mut offscreen), mine);

    send(&mut theme, Message::Enable(false));
    assert_eq!(draw(&mut offscreen), own);
    send(&mut theme, Message::Enable(true));
    assert_eq!(draw(&mut offscreen), mine);
    send(&mut theme, Message::ForgetFonts);
    assert_eq!(draw(&mut offscreen), own);
    send(&mut theme, chosen());
    assert_eq!(draw(&mut offscreen), mine);
    send(&mut theme, Message::Remove);
    assert_eq!(draw(&mut offscreen), own);
    assert_eq!(own_faces(), faces);

    // The saved device preference must take effect on a fresh startup without a custom theme.
    let boot = CustomTheme {
        store: Arc::new(Nowhere),
        downloads: None,
        player: None,
        start: Start::With(Ok(None)),
    };
    let mut restarted = UserTheme::new(boot, system);
    assert_eq!(draw(&mut offscreen), system_drawn);
    restarted.follow(over);
    assert_eq!(draw(&mut offscreen), own);
}

//! The user's CSS theme through the shell: worn from the first frame, following the base
//! theme, changed from Settings → Themes, and kept out of the in-game overlay.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flaxative_core::persist::PersistResult;
use flaxative_core::voice::SoundBytes;
use flaxative_core::{App, CoreConfig, CoreEvent, LocalSettings, SettingsTab, WindowCommand};
use flaxative_ui::UiMessage;
use flaxative_ui::app::{Services, TestDaemon};
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::screens::settings::{self, custom_theme};
use flaxative_ui::shell::WindowSystem;
use flaxative_ui::testing::Offscreen;
use flaxative_ui::theme::palette::{Theme, main_window_theme};
use flaxative_ui::user_theme::{About, CustomTheme, SavedTheme, Start, ThemeStore, Without};
use flaxative_video::FrameBus;
use fluxer_proto::Theme as Choice;
use iced::Color;
use iced::futures::future::BoxFuture;
use tokio::sync::{mpsc, watch};
use url::Url;
use uuid::Uuid;

mod common;

/// The shell publishes its theme process-wide: the tests take turns.
fn one_shell() -> MutexGuard<'static, ()> {
    static SHELL: Mutex<()> = Mutex::new(());
    SHELL.lock().unwrap_or_else(PoisonError::into_inner)
}

struct NoFiles;

impl SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<SoundBytes, FileError>> {
        Box::pin(async { Err(FileError::Unsupported) })
    }
}

#[derive(Default)]
struct Kept(Mutex<Vec<Option<SavedTheme>>>);

impl ThemeStore for Kept {
    fn save(&self, theme: Option<SavedTheme>) -> BoxFuture<'static, Result<(), FileError>> {
        self.0.lock().expect("store").push(theme);
        Box::pin(async { Ok(()) })
    }

    fn save_about(&self, _about: About) -> BoxFuture<'static, Result<(), FileError>> {
        Box::pin(async { Ok(()) })
    }
}

fn app_choosing(theme: Choice) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.test").expect("instance URL"),
    ));
    let mut settings = LocalSettings::new(Uuid::nil(), "token".to_owned());
    settings.appearance.theme_sync = false;
    settings.appearance.local_theme = theme;
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    app
}

fn boot(start: Start) -> (TestDaemon, Arc<Kept>) {
    boot_with(app_choosing(Choice::Dark), start)
}

fn boot_with(app: App, start: Start) -> (TestDaemon, Arc<Kept>) {
    let store = Arc::new(Kept::default());
    let (_snapshots, snapshots) = watch::channel(flaxative_ui::testing::solo(app));
    let (events, _received) = mpsc::channel(64);
    let mut services = Services::new(Arc::new(NoFiles), FrameBus::new());
    services.custom_theme = Some(CustomTheme {
        store: Arc::clone(&store) as Arc<dyn ThemeStore>,
        downloads: None,
        player: None,
        start,
    });
    let daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::Wayland);
    (daemon, store)
}

fn saved() -> SavedTheme {
    SavedTheme {
        about: About {
            name: "Mine".to_owned(),
            enabled: true,
            options: BTreeMap::new(),
            sidebar_width: None,
            voice_chat_width: None,
            preset: false,
        },
        css: ":root { --background-primary: #102030 }".into(),
        pictures: [None, None],
        fonts: Vec::new(),
    }
}

fn choose(daemon: &mut TestDaemon, theme: Choice) {
    daemon.update(UiMessage::Snapshot(flaxative_ui::testing::solo(
        app_choosing(theme),
    )));
}

fn send(daemon: &mut TestDaemon, message: custom_theme::Message) {
    daemon.update(UiMessage::Settings(settings::Message::CustomTheme(message)));
}

fn primary(daemon: &TestDaemon) -> Color {
    daemon.theme().colors().background_primary
}

const MINE: Color = Color::from_rgb8(0x10, 0x20, 0x30);

#[test]
fn a_saved_theme_is_worn_from_the_first_frame_and_not_by_the_overlay() {
    let _shell = one_shell();
    let (mut daemon, store) = boot(Start::With(Ok(Some(saved()))));
    assert_eq!(primary(&daemon), MINE);
    assert_eq!(main_window_theme(), Theme::DARK);

    choose(&mut daemon, Choice::Light);
    assert_eq!(primary(&daemon), MINE);
    assert_eq!(daemon.theme().id(), Theme::LIGHT.id());
    assert_eq!(main_window_theme(), Theme::LIGHT);
    assert!(store.0.lock().expect("store").is_empty());
}

#[test]
fn the_ground_under_the_whole_client_has_the_colour_of_the_theme() {
    let _shell = one_shell();
    let mut theme = saved();
    theme.css = "[class*='App.module__appContainer_'] { background: #a05000 }
                 [class*='AppLayout.module__appLayout_'] { background: none; padding: 10px }"
        .into();
    let app = common::app_with_history(Vec::new());
    let (daemon, _) = boot_with(app, Start::With(Ok(Some(theme))));
    let mut offscreen = Offscreen::tiny_skia().with_theme(daemon.theme());
    let image = offscreen.render(daemon.view(), (1280, 720));
    for at in [(5, 5), (5, 360), (1275, 360), (640, 715)] {
        assert_eq!(
            image.get_pixel(at.0, at.1).0,
            [0xa0, 0x50, 0, 0xff],
            "{at:?}"
        );
    }
}

#[test]
fn sidebar_width_in_the_window_follows_drag_then_theme_reset() {
    let _shell = one_shell();
    for (app, initial) in [
        (common::app_with_history(Vec::new()), 280),
        (common::dm_previews_app(), 260),
    ] {
        let mut theme = saved();
        theme.css = "[class*='guildNavbarContainer_'] { width: 280px; background: #00a000 }
                     [class*='dmListContainer_'] { width: 260px; background: #00a000 }"
            .into();
        let (mut daemon, _) = boot_with(app, Start::With(Ok(Some(theme))));
        let width = |daemon: &TestDaemon| {
            let mut renderer = Offscreen::tiny_skia().with_theme(daemon.theme());
            let image = renderer.render(daemon.view(), (1280, 720));
            let mut columns = (0..image.width()).filter(|&x| {
                (0..image.height()).any(|y| image.get_pixel(x, y).0 == [0, 160, 0, 255])
            });
            let left = columns.next().expect("sidebar background");
            columns.next_back().expect("right edge") + 1 - left
        };
        assert_eq!(width(&daemon), initial);
        daemon.update(UiMessage::Main(
            flaxative_ui::screens::main::Message::SidebarResized(366),
        ));
        assert_eq!(width(&daemon), 366);
        send(&mut daemon, custom_theme::Message::ResetOptions);
        assert_eq!(width(&daemon), initial);
    }
}

#[test]
#[ignore = "synthetic timing probe, run alone with --nocapture"]
fn measure_dm_sweep() {
    use flaxative_ui::screens::main::{self, media::Hovered};
    use std::time::Instant;
    let _shell = one_shell();
    for preset in [false, true] {
        let mut app = common::dm_previews_app();
        let dm = app.channels.by_id[&common::DM_ADA].clone();
        let mut ids = Vec::new();
        while main::dms::rows(&app).len() < 100 {
            let mut item = dm.clone();
            item.id = fluxer_proto::Snowflake(common::NEW + 10000 + ids.len() as u64);
            ids.push(item.id);
            app.channels.by_id.insert(item.id, item);
            assert!(ids.len() <= 100);
        }
        let (mut daemon, _) = boot_with(app, Start::With(Ok(None)));
        if preset {
            send(&mut daemon, custom_theme::Message::SelectPreset(true));
        }
        let mut renderer = Offscreen::tiny_skia().with_theme(daemon.theme());
        let (mut updates, mut frames, mut scans) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..130 {
            let target = Hovered::Dm(ids[i % ids.len()]);
            let begin = Instant::now();
            daemon.update(UiMessage::Main(main::Message::Hover(target)));
            assert_eq!(daemon.local().media.hovered, Some(target));
            let update = begin.elapsed();
            let start = Instant::now();
            std::hint::black_box(renderer.render(daemon.view(), (1280, 720)));
            let frame = start.elapsed();
            let start = Instant::now();
            std::hint::black_box(main::media::wanted(
                &main::model(daemon.app()),
                daemon.app(),
                daemon.local(),
            ));
            let scan = start.elapsed();
            let begin = Instant::now();
            daemon.update(UiMessage::Main(main::Message::Unhover(target)));
            if i >= 10 {
                updates.push(update + begin.elapsed());
                frames.push(frame);
                scans.push(scan);
            }
        }
        for (label, mut times) in [
            ("enter+exit", updates),
            ("software frame", frames),
            ("model+wanted", scans),
        ] {
            times.sort_unstable();
            println!(
                "preset={preset} {label} p50={:?} p95={:?}",
                times[59], times[113]
            );
        }
    }
}

#[test]
fn guild_name_tooltip_contrasts_with_its_surface() {
    use flaxative_ui::{theme::Skin, widgets::tooltip::name_tooltip_for};
    use iced::widget::{space, tooltip::Position};
    let _shell = one_shell();
    let sheet = flaxative_core::theme_css::Theme::parse(
        "[class*='tooltip_'] { background: #101010; color: #101010 }",
    )
    .unwrap();
    let skin = Skin::new(&sheet, Theme::DARK, iced::Size::new(320.0, 80.0), false).unwrap();
    let mut renderer = Offscreen::tiny_skia().with_theme(skin.theme());
    let view = name_tooltip_for::<UiMessage>(
        space().width(48).height(48),
        "Guild name",
        None,
        Position::Right,
    );
    let pixels = renderer.render_at(
        view.into(),
        (320, 80),
        iced::mouse::Cursor::Available(iced::Point::new(20.0, 20.0)),
    );
    let bright = pixels
        .enumerate_pixels()
        .filter(|(x, y, p)| {
            *x > 64 && (15..33).contains(y) && p[0] > 180 && p[1] > 180 && p[2] > 180
        })
        .count();
    assert!(
        bright > 20,
        "expected visible glyphs beside the rail: {bright}"
    );
}

#[test]
fn typing_padding_reserves_the_same_room_while_idle() {
    use flaxative_ui::screens::main::composer::status_rail;
    use flaxative_ui::theme::Skin;
    let _shell = one_shell();
    let sheet = flaxative_core::theme_css::Theme::parse(
        "[data-flx='channel.lexical-channel-textarea-content.flx-channel-textarea-typing-slot'] { padding: 8px 0 }",
    ).unwrap();
    let skin = Skin::new(&sheet, Theme::DARK, iced::Size::new(1280.0, 720.0), false).unwrap();
    for (theme, height) in [(Theme::DARK, 24), (skin.theme(), 40)] {
        let mut renderer = Offscreen::tiny_skia().with_theme(theme);
        for line in [None, Some("Ada is typing...")] {
            let view = status_rail::view::<UiMessage>(line, None, 8.0);
            assert_eq!(renderer.content_size(view, (260, 100)).1, height);
        }
    }
}

#[test]
fn safe_mode_starts_on_the_base_theme() {
    let _shell = one_shell();
    let (daemon, _) = boot(Start::Without {
        why: Without::Asked,
        about: Ok(Some(saved().about)),
    });
    assert_eq!(daemon.theme(), Theme::DARK);
    let model = daemon.local().settings.custom_theme.as_ref();
    let without = model.expect("the page's model").without;
    assert_eq!(without, Some(Without::Asked));
}

#[test]
fn the_tray_turns_the_theme_off_and_leaves_it_there() {
    let _shell = one_shell();
    let (mut daemon, store) = boot(Start::With(Ok(Some(saved()))));
    assert_eq!(primary(&daemon), MINE);
    daemon.update(UiMessage::WindowCommand(WindowCommand::TurnOffTheme));
    assert_eq!(daemon.theme(), Theme::DARK);
    let model = daemon.local().settings.custom_theme.clone();
    assert_eq!(
        model.expect("the page's model").name.as_deref(),
        Some("Mine")
    );
    assert!(store.0.lock().expect("store").is_empty());

    send(&mut daemon, custom_theme::Message::Enable(true));
    assert_eq!(primary(&daemon), MINE);
}

#[test]
fn a_theme_is_imported_turned_off_and_removed_from_the_settings() {
    let _shell = one_shell();
    let (mut daemon, store) = boot(Start::With(Ok(None)));
    assert_eq!(daemon.theme(), Theme::DARK);

    let css = saved().css.as_bytes().to_vec();
    let file = Some(("glass.css".to_owned(), Ok(css.into())));
    send(&mut daemon, custom_theme::Message::Read(file));
    assert_eq!(primary(&daemon), MINE);
    let kept = store.0.lock().expect("store").clone();
    assert!(matches!(kept.as_slice(), [Some(theme)] if theme.about.name == "glass"));

    let name = |daemon: &TestDaemon| {
        let model = daemon.local().settings.custom_theme.clone();
        model.expect("the page's model").name
    };
    for leave in [
        settings::Message::SelectTab(SettingsTab::Appearance),
        settings::Message::Close,
    ] {
        daemon.update(UiMessage::Settings(leave));
        assert_eq!(name(&daemon).as_deref(), Some("glass"));
    }

    send(&mut daemon, custom_theme::Message::Enable(false));
    assert_eq!(daemon.theme(), Theme::DARK);
    choose(&mut daemon, Choice::Coal);
    assert_eq!(daemon.theme(), Theme::COAL);
    send(&mut daemon, custom_theme::Message::Enable(true));
    assert_eq!(primary(&daemon), MINE);
    send(&mut daemon, custom_theme::Message::Remove);
    assert_eq!(daemon.theme(), Theme::COAL);
    assert_eq!(name(&daemon), None);
}

//! The window as the desktop sees it: its title and application id.

use flaxative_core::{App, CoreConfig, UserAction};
use flaxative_ui::app::{APP_ID, TITLE, window_settings, window_title};

mod common;
use common::{DM_ADA, GENERAL, GROUP_DM, GUILD, textchat_app, user};
use fluxer_proto::Snowflake;

/// The voice channel of the `textchat` scenario's guild.
const HANGOUT: Snowflake = Snowflake(1_554_245_923_565_993_994);

const RELEASE: &str = "2026.1116.343";
const DEV: &str = "dev 5817ae6c0d1e";

#[test]
fn window_title_is_aurora() {
    assert_eq!(TITLE, "Aurora");
}

/// With nothing open (or logged out) the title is the product and the build (#760): the
/// release version of a release build, `dev` and the commit of a development build.
#[test]
fn window_settings_include_the_selected_app_icon() {
    let icon = flaxative_ui::app::window_settings(None).icon.expect("packaged Veil icon");
    let (rgba, size) = icon.into_raw();
    assert_eq!(size.width, 256);
    assert_eq!(size.height, 256);
    assert_eq!(rgba.len(), 256 * 256 * 4);
    assert!(rgba.chunks_exact(4).any(|pixel| pixel == [0xf5, 0xa9, 0xb8, 255]));
}

#[test]
fn window_title_without_a_channel_is_the_product_and_version() {
    let logged_out = App::new(CoreConfig::new(
        url::Url::parse("https://fluxer.test").expect("a URL"),
    ));
    assert_eq!(
        window_title(&logged_out, RELEASE),
        "Aurora 2026.1116.343"
    );
    assert_eq!(window_title(&logged_out, DEV), "Aurora dev 5817ae6c0d1e");
    assert_eq!(window_title(&logged_out, ""), "Aurora");

    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(None));
    app.ui.selected_channel = None;
    assert_eq!(window_title(&app, RELEASE), "Aurora 2026.1116.343");
    assert_eq!(window_title(&app, DEV), "Aurora dev 5817ae6c0d1e");
}

/// With a channel open, it comes first, as in the original's document title, and the
/// product and build come last, so a task bar shows the channel (#760).
#[test]
fn window_title_with_a_channel_puts_the_channel_first() {
    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    assert_eq!(
        window_title(&app, RELEASE),
        "#general | Forked \u{2014} Aurora 2026.1116.343"
    );
    assert_eq!(
        window_title(&app, DEV),
        "#general | Forked \u{2014} Aurora dev 5817ae6c0d1e"
    );
    // A voice channel has no `#` (`GuildChannelView.tsx`).
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    assert_eq!(
        window_title(&app, RELEASE),
        "Hangout | Forked \u{2014} Aurora 2026.1116.343"
    );
    // A DM is `@` and the other user's display name; a group DM its name (`DMChannelView.tsx`).
    user(&mut app, UserAction::SelectGuild(None));
    user(&mut app, UserAction::SelectChannel(DM_ADA));
    assert_eq!(
        window_title(&app, RELEASE),
        "@Ada L. \u{2014} Aurora 2026.1116.343"
    );
    user(&mut app, UserAction::SelectChannel(GROUP_DM));
    assert_eq!(
        window_title(&app, DEV),
        "Weekend plans \u{2014} Aurora dev 5817ae6c0d1e"
    );
}

#[test]
fn linux_app_id_is_flaxative() {
    assert_eq!(APP_ID, "flaxative");
    // iced hands it to winit as the Wayland `app_id` and the X11 `WM_CLASS`, which the
    // desktop file's `StartupWMClass` and icon name match.
    #[cfg(target_os = "linux")]
    assert_eq!(
        window_settings(None).platform_specific.application_id,
        APP_ID
    );
    #[cfg(not(target_os = "linux"))]
    let _ = window_settings(None);
}

/// Any keyboard, mouse-button, wheel or pointer-move event in a window is the user's last
/// input, which the runtime reads where the system has no idle time (Daily use 28, spec §17
/// Q4); window events are not.
#[test]
fn window_input_updates_last_input() {
    use std::time::{Duration, Instant};

    use flaxative_ui::app::{last_input, window_event};
    use iced::{Point, event, mouse, window};

    let moved = iced::Event::Mouse(mouse::Event::CursorMoved {
        position: Point::new(10.0, 20.0),
    });
    let clicked = iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    let wheel = iced::Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Lines { x: 0.0, y: -1.0 },
    });
    for input in [moved, clicked, wheel] {
        std::thread::sleep(Duration::from_millis(5));
        // `last_input` keeps whole microseconds, rounded down, so it may read up to 1 µs
        // before an `Instant` taken in the same microsecond, and never after the input (#923:
        // a first input, in the origin's first microsecond, used to read 1 µs late).
        let before = Instant::now() - Duration::from_micros(1);
        // Taken by a widget or not, it counts.
        let _ = window_event(input.clone(), event::Status::Captured, window::Id::unique());
        assert!(last_input() >= before, "{input:?}");
        assert!(last_input() <= Instant::now());
    }

    // Focus changes are not the user touching anything.
    std::thread::sleep(Duration::from_millis(5));
    let noted = last_input();
    let _ = window_event(
        iced::Event::Window(window::Event::Focused),
        event::Status::Ignored,
        window::Id::unique(),
    );
    assert_eq!(last_input(), noted);
}

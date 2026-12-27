//! Exercise the actual settings entry point, not an isolated mock card.

use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_ui::screens::settings::{self, Message, Outcome};
use flaxative_ui::theme::Theme;
use flaxative_ui::widgets::settings_shell::{self, DIALOG_ID, PAGE_ID, SIDEBAR_ID};
use flaxative_ui::{Element, Local};
use iced::widget::{button, container};
use iced::{Color, Fill, Point, Rectangle, Size, mouse};

mod common;
mod headless;
use headless::{Harness, pixel};

fn open(tab: SettingsTab) -> App {
    let mut app = common::app_with_history(Vec::new());
    common::user(&mut app, UserAction::OpenSettings(Some(tab)));
    app
}

fn text_in(placed: &[(String, Rectangle)], region: Rectangle, want: &str) -> Option<Point> {
    placed
        .iter()
        .find(|(label, bounds)| label == want && region.contains(bounds.center()))
        .map(|(_, bounds)| bounds.center())
}

#[test]
fn the_real_settings_entry_point_keeps_a_centered_desktop_card() {
    let app = open(SettingsTab::PrivacySafety);
    let local = Local::default();
    let mut harness = Harness::sized(Size::new(1919.0, 1079.0));
    let mut frame = harness.frame(flaxative_ui::view(&app, &local));
    let [card]: [Rectangle; 1] = harness
        .containers(&mut frame, DIALOG_ID)
        .try_into()
        .expect("one dialog");
    let [sidebar]: [Rectangle; 1] = harness
        .containers(&mut frame, SIDEBAR_ID)
        .try_into()
        .expect("one sidebar");
    let [page]: [Rectangle; 1] = harness
        .containers(&mut frame, PAGE_ID)
        .try_into()
        .expect("one page");
    assert!((1398.0..=1400.0).contains(&card.width), "{card:?}");
    assert!(
        card.y > 0.0 && card.height < harness.size().height,
        "{card:?}"
    );
    assert!((card.center().x - harness.size().width / 2.0).abs() <= 1.0);
    assert!((319.0..=320.0).contains(&sidebar.width), "{sidebar:?}");
    assert!(sidebar.x < page.x);
    let placed = harness.placed(&mut frame);
    assert!(text_in(&placed, sidebar, "Edit your profile").is_some());
    assert!(text_in(&placed, page, "Profile privacy").is_some());
}

#[test]
fn backdrop_closes_the_dialog_but_not_the_screen_under_it() {
    let app = open(SettingsTab::PrivacySafety);
    let mut harness = Harness::new();
    let screen = settings_shell::over_screen(
        button("Underlay")
            .on_press(Message::LogOut)
            .width(Fill)
            .height(Fill)
            .into(),
        Some(settings::view(&app)),
    );
    let mut frame = harness.frame(screen);
    assert_eq!(
        harness.click(&mut frame, Point::new(3.0, 3.0), mouse::Button::Left),
        [Message::Close]
    );
    assert!(
        harness
            .click(&mut frame, Point::new(800.0, 38.0), mouse::Button::Left)
            .is_empty()
    );
}

#[test]
fn there_is_no_wallpaper_bleed_into_either_pane() {
    let app = open(SettingsTab::PrivacySafety);
    let mut harness = Harness::new();
    let page_at = |color: Color| -> Element<'_, Message> {
        let backdrop = container(iced::widget::space().width(Fill).height(Fill)).style(
            move |_theme: &Theme| container::Style {
                background: Some(color.into()),
                ..container::Style::default()
            },
        );
        settings_shell::over_screen(backdrop.into(), Some(settings::view(&app)))
    };
    let pixels = |harness: &mut Harness, frame: &headless::Frame<'_, Message>| {
        harness.draw(frame, Point::ORIGIN, "settings_dialog_opaque")
    };
    let red = Color::from_rgb(1.0, 0.0, 0.0);
    let blue = Color::from_rgb(0.0, 0.0, 1.0);
    let frame = harness.frame(page_at(red));
    let red = pixels(&mut harness, &frame);
    let frame = harness.frame(page_at(blue));
    let blue = pixels(&mut harness, &frame);
    assert_ne!(
        pixel(&red, 3, 250),
        pixel(&blue, 3, 250),
        "dimmed underlay remains visible"
    );
    assert_eq!(
        pixel(&red, 45, 320),
        pixel(&blue, 45, 320),
        "opaque sidebar"
    );
    assert_eq!(pixel(&red, 800, 320), pixel(&blue, 800, 320), "opaque page");
}

#[test]
fn privacy_section_links_jump_and_the_active_tab_can_fold() {
    let app = open(SettingsTab::PrivacySafety);
    let mut state = settings::State::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view_with(&app, &state));
    let sidebar = harness.containers(&mut frame, SIDEBAR_ID)[0];
    let placed = harness.placed(&mut frame);
    let friends = text_in(&placed, sidebar, "Friends & direct messages").expect("Privacy section");
    let message = Message::JumpToSection(SettingsTab::PrivacySafety, "connections");
    assert_eq!(
        harness.click(&mut frame, friends, mouse::Button::Left),
        [message.clone()]
    );
    assert!(matches!(
        settings::update_with(&mut state, message, &app),
        Outcome::JumpToSection("connections")
    ));
    let privacy = text_in(&placed, sidebar, "Privacy").expect("active tab");
    let toggle = Message::ToggleSections(SettingsTab::PrivacySafety);
    assert_eq!(
        harness.click(&mut frame, privacy, mouse::Button::Left),
        [toggle.clone()]
    );
    assert!(matches!(
        settings::update_with(&mut state, toggle, &app),
        Outcome::None
    ));
    let mut frame = harness.frame_after(settings::view_with(&app, &state), frame.into_tree());
    let placed = harness.placed(&mut frame);
    assert!(text_in(&placed, sidebar, "Friends & direct messages").is_none());
}

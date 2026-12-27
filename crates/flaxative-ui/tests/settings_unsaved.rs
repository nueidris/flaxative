//! The user settings screen with unsaved profile changes (Profile plan, Task 7; spec §8 "The
//! settings screen"): while `selectors::profile_edit::bar` is `Some`, the header is the
//! community settings' unsaved-changes bar (`screens/entity_settings/bar.rs`), whose "Reset"
//! and "Save changes" are `ProfileAction`s; tab clicks and the close button still emit their
//! actions (the store's guard answers them); the identity check's modal and the toast are
//! drawn above the settings screen.
//!
//! The store's form is made dirty directly (`App::profile_edit.form`), so the form's rules
//! (Task 5) are not needed here.

use std::time::{Duration, Instant};

use flaxative_core::admin::form::Form;
use flaxative_core::admin::{SudoMethod, SudoPrompt};
use flaxative_core::profile_edit::{ProfileAction, ProfileDraft};
use flaxative_core::{ApiRequest, App, SettingsTab, UserAction};
use flaxative_ui::screens::entity_settings::bar::{COLOR_FADE, FLASH_DURATION};
use flaxative_ui::screens::settings::{self, Message, Outcome};
use flaxative_ui::theme::Theme;
use flaxative_ui::widgets::settings_shell::{PAGE_ID, SIDEBAR_ID};
use flaxative_ui::{Local, UiMessage};
use fluxer_proto::UserPatch;
use iced::{Event, Point, Rectangle, mouse, window};

mod common;
mod headless;
use common::{app_with_history, user};
use headless::{Harness, pixel};

/// The bar's strings (`UnsavedChangesBannerContent.tsx`).
const UNSAVED: &str = "You have unsaved changes.";
const RESET: &str = "Reset";
const SAVE: &str = "Save changes";
/// The Profile tab's title.
const TITLE: &str = "Profile";

/// Logged in, the settings open on the Profile tab, the form clean.
fn on_profile() -> App {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    let me = app.session.user().expect("logged in").clone();
    app.profile_edit.form = Some(Form::new(ProfileDraft::from_user(&me)));
    app
}

/// [`on_profile`] with the display name changed: the form is dirty.
fn dirty() -> App {
    let mut app = on_profile();
    let form = app.profile_edit.form.as_mut().expect("the form");
    form.draft.global_name = "Someone else".to_owned();
    assert!(form.dirty());
    app
}

fn texts(app: &App) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view(app));
    harness.texts(&mut frame)
}

fn bounds_of(placed: &[(String, Rectangle)], label: &str) -> Rectangle {
    placed
        .iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("{label:?} is drawn: {placed:?}"))
}

fn is_profile(outcome: &Outcome, expected: &ProfileAction) -> bool {
    matches!(outcome, Outcome::Action(UserAction::Profile(action)) if action == expected)
}

#[test]
fn header_is_the_title_when_clean() {
    let texts = texts(&on_profile());
    assert!(texts.iter().any(|text| text == TITLE), "{texts:?}");
    assert!(!texts.iter().any(|text| text == UNSAVED), "{texts:?}");
    assert!(!texts.iter().any(|text| text == SAVE), "{texts:?}");
}

#[test]
fn header_is_the_bar_when_dirty() {
    let app = dirty();
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view(&app));
    let placed = harness.placed(&mut frame);
    let page = harness.containers(&mut frame, PAGE_ID)[0];
    let header_contains =
        |bounds: Rectangle| page.contains(bounds.center()) && bounds.y < page.y + 60.0;
    for label in [UNSAVED, RESET, SAVE] {
        let bounds = bounds_of(&placed, label);
        // In the header, at the right of the navigation.
        assert!(header_contains(bounds), "{label} at {bounds:?}");
    }
    // The bar takes the title's place.
    let header_title = placed
        .iter()
        .any(|(text, bounds)| text == TITLE && header_contains(*bounds));
    assert!(!header_title, "{placed:?}");
}

#[test]
fn reset_and_save_emit_profile_actions() {
    let app = dirty();
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view(&app));
    let placed = harness.placed(&mut frame);
    let reset = harness.click(
        &mut frame,
        bounds_of(&placed, RESET).center(),
        mouse::Button::Left,
    );
    assert_eq!(reset, [Message::ProfileReset]);
    let save = harness.click(
        &mut frame,
        bounds_of(&placed, SAVE).center(),
        mouse::Button::Left,
    );
    assert_eq!(save, [Message::ProfileSave]);
    assert!(is_profile(
        &settings::update(Message::ProfileReset, &app),
        &ProfileAction::Reset
    ));
    assert!(is_profile(
        &settings::update(Message::ProfileSave, &app),
        &ProfileAction::Save
    ));
}

#[test]
fn save_spins_while_saving() {
    let mut app = dirty();
    let mut harness = Harness::new();
    let idle = {
        let mut frame = harness.frame(settings::view(&app));
        bounds_of(&harness.placed(&mut frame), SAVE)
    };
    app.profile_edit
        .form
        .as_mut()
        .expect("the form")
        .begin_save();
    let mut frame = harness.frame(settings::view(&app));
    let placed = harness.placed(&mut frame);
    // The label keeps the button's width under the spinner; neither button answers.
    assert_eq!(bounds_of(&placed, SAVE), idle);
    for label in [RESET, SAVE] {
        let clicked = harness.click(
            &mut frame,
            bounds_of(&placed, label).center(),
            mouse::Button::Left,
        );
        assert!(clicked.is_empty(), "{label}: {clicked:?}");
    }
}

#[test]
fn error_line_shows() {
    let mut app = dirty();
    // `fixtures/errors/profile_global_name_invalid.json`'s message.
    let message = "Global name must be between 1 and 32 characters.";
    app.profile_edit.form.as_mut().expect("the form").error = Some(message.to_owned());
    let texts = texts(&app);
    assert!(texts.iter().any(|text| text == message), "{texts:?}");
    assert!(texts.iter().any(|text| text == UNSAVED), "{texts:?}");
}

#[test]
fn flash_on_new_count_only() {
    let colors = Theme::DARK.colors();
    let danger = colors.status_danger.into_rgba8();
    let normal = colors.background_primary.into_rgba8();
    // Inside the header, right of the navigation, above the bar's text.
    // The 900x600 test shell centers its 574 px card, beginning at y=13.
    let probe = (700, 20);
    let redraw = |at: Instant| Event::Window(window::Event::RedrawRequested(at));
    let colour_at = |harness: &mut Harness, frame: &headless::Frame<'_, Message>| {
        let pixels = harness.draw(frame, Point::ORIGIN, "settings_unsaved_flash");
        pixel(&pixels, probe.0, probe.1)
    };
    let start = Instant::now();
    let mut harness = Harness::new();

    // The bar appears with a count already above zero: it does not flash.
    let mut app = dirty();
    app.profile_edit.flash = 3;
    let mut frame = harness.frame(settings::view(&app));
    harness.event(&mut frame, Point::ORIGIN, &redraw(start));
    assert_eq!(colour_at(&mut harness, &frame), normal);

    // A new count flashes, for the bar's 300 ms, its colour fading in and out over 200 ms
    // (#777 item 5).
    app.profile_edit.flash = 4;
    let mut frame = harness.frame_after(settings::view(&app), frame.into_tree());
    harness.event(&mut frame, Point::ORIGIN, &redraw(start));
    assert_eq!(colour_at(&mut harness, &frame), normal);
    harness.event(&mut frame, Point::ORIGIN, &redraw(start + COLOR_FADE));
    assert_eq!(colour_at(&mut harness, &frame), danger);
    let over = start + FLASH_DURATION + COLOR_FADE + Duration::from_millis(1);
    harness.event(&mut frame, Point::ORIGIN, &redraw(over));
    assert_eq!(colour_at(&mut harness, &frame), normal);

    // The same count again (another snapshot) does not.
    let mut frame = harness.frame_after(settings::view(&app), frame.into_tree());
    harness.event(&mut frame, Point::ORIGIN, &redraw(over));
    assert_eq!(colour_at(&mut harness, &frame), normal);
}

#[test]
fn tab_click_and_close_still_emit() {
    let app = dirty();
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view(&app));
    let placed = harness.placed(&mut frame);
    // A tab of the navigation (left of the page).
    let sidebar = harness.containers(&mut frame, SIDEBAR_ID)[0];
    let appearance = placed
        .iter()
        .find(|(text, bounds)| text == "Appearance" && sidebar.contains(bounds.center()))
        .map(|(_, bounds)| *bounds)
        .expect("the Appearance tab");
    assert_eq!(
        harness.click(&mut frame, appearance.center(), mouse::Button::Left),
        [Message::SelectTab(SettingsTab::Appearance)]
    );
    assert!(matches!(
        settings::update(Message::SelectTab(SettingsTab::Appearance), &app),
        Outcome::Action(UserAction::OpenSettings(Some(SettingsTab::Appearance)))
    ));
    assert!(matches!(
        settings::update(Message::Close, &app),
        Outcome::Action(UserAction::CloseSettings)
    ));
}

/// The identity check holding a profile save, over the settings screen.
#[test]
fn sudo_modal_is_above_settings() {
    let mut app = dirty();
    app.admin.sudo.prompt = Some(SudoPrompt {
        request: Box::new(ApiRequest::UpdateProfile {
            patch: Box::new(UserPatch::default()),
            avatar: None,
            banner: None,
            sudo: None,
        }),
        methods: vec![SudoMethod::Password],
        error: None,
        attempts: 0,
    });
    let local = Local::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(flaxative_ui::view(&app, &local));
    let texts = harness.texts(&mut frame);
    assert!(
        texts
            .iter()
            .any(|text| text == flaxative_core::admin::sudo::VERIFY_ITS_YOU),
        "{texts:?}"
    );
    assert!(texts.iter().any(|text| text == UNSAVED), "{texts:?}");
    // The modal's backdrop takes the click meant for the bar's "Save changes".
    let placed = harness.placed(&mut frame);
    let save = bounds_of(&placed, SAVE);
    let clicked = harness.click(&mut frame, save.center(), mouse::Button::Left);
    assert!(
        !clicked
            .iter()
            .any(|message| matches!(message, UiMessage::Settings(_))),
        "{clicked:?}"
    );
}

#[test]
fn toast_is_above_settings() {
    let app = dirty();
    let mut local = Local::default();
    local.account.menus.show_toast("Profile updated");
    let mut harness = Harness::new();
    let mut frame = harness.frame(flaxative_ui::view(&app, &local));
    let texts = harness.texts(&mut frame);
    assert!(
        texts.iter().any(|text| text == "Profile updated"),
        "{texts:?}"
    );
    assert!(texts.iter().any(|text| text == UNSAVED), "{texts:?}");
}

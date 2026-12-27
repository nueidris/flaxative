//! The settings search (#1252): what its index holds, what a query finds, what opening a
//! result does, which tabs it leaves out, and a guard that every row a page draws is in the
//! index (and every row of the index is drawn), laid out with the software renderer.

use std::collections::BTreeSet;

use flaxative_core::settings::{LocalChange, SettingsAction, StreamerKey, developer_mode_change};
use flaxative_core::settings_search::SearchItem;
use flaxative_core::settings_tabs::TABS;
use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_ui::keybinds::{Chord, Command, Context, Key, resolve};
use flaxative_ui::screens::settings::{self, Message, Outcome, nav, search};
use flaxative_ui::widgets::settings_shell::{PAGE_ID, SIDEBAR_ID};

mod common;
mod headless;
use headless::Harness;

/// Logged in, the machine's settings loaded (the pages that need them are built).
fn app() -> App {
    common::app_with_history_in_zone(0, Vec::new())
}

/// [`app`] with the instance's premium features and the account's developer mode.
fn app_with_everything() -> App {
    let mut app = app();
    common::user(&mut app, UserAction::Settings(developer_mode_change(true)));
    app.session.premium_features = true;
    app
}

/// [`app`] with streaming privacy on: its masks hide the account pages.
fn app_streaming() -> App {
    let mut app = app();
    common::user(
        &mut app,
        UserAction::Settings(SettingsAction::Local(LocalChange::Streamer(
            StreamerKey::Enabled,
            true,
        ))),
    );
    app
}

fn tabs_of(items: &[SearchItem]) -> BTreeSet<&'static str> {
    items.iter().map(|item| item.tab.id()).collect()
}

/// The texts a row of `tab` can be found by: its labels, descriptions and keywords.
fn terms(items: &[SearchItem], tab: SettingsTab) -> BTreeSet<String> {
    let mut terms = BTreeSet::new();
    for item in items.iter().filter(|item| item.tab == tab) {
        terms.insert(item.label.clone());
        terms.extend(item.description.clone());
        terms.extend(item.keywords.iter().cloned());
    }
    terms
}

/// What a page draws that is not a row: values (names, addresses, times, sizes, keys),
/// buttons that act on a row, and the sentences the pages show in place of rows.
fn not_a_row(text: &str) -> bool {
    const NOT_ROWS: &[&str] = &[
        // Values.
        "charlie#0000",
        "*******@example.com",
        "Last changed: never",
        "Charlie",
        // An account's row of Settings → Accounts: who, where (multi-instance plan Task 22).
        "charlie",
        "fluxer.example",
        "fluxer.forked.io",
        // Buttons of a row, and its states.
        "Reveal",
        "Set up",
        "Manage",
        "Change avatar",
        "Remove avatar",
        "Edit profile local time",
        // The username row's button, on an instance with tags too (#1093).
        "Change username",
        "Preview sound",
        "Show more sound effects",
        "Configure",
        "Get Plutonium",
        "Change in Shortcuts",
        "Toggle with Ctrl+Shift+O",
        "Add shortcut",
        "No shortcut set",
        "Global shortcut",
        "Search keybinds…",
        // Settings → Accounts: an account's buttons and states.
        "Switch to",
        "Move up",
        "Move down",
        "Log out",
        "Remove account",
        "Active account",
        "Connecting",
        "Expired",
        "Can't reach the instance",
        // Sentences in place of rows, or about them.
        "Not available in Aurora yet.",
        // The "Badges" section while its list loads (#1095).
        "Loading…",
        "Other settings",
        // The Interface preview is a synthetic channel, not a setting.
        settings::appearance::TYPING_PREVIEW_CHANNEL,
        "No blocked users",
        "You haven't blocked anyone yet.",
        "Profile banners are not enabled on this instance.",
        "Custom entrance sounds are not enabled on this instance.",
        "No camera found",
        "Connect a camera and try again.",
        "This instance currently allows screen sharing up to 720p at 30 FPS.",
        "Set by the Screen share preset. Picking a value here switches to Custom.",
        "Unlock HD screen share with Plutonium",
        "Share your screen in high definition (1080p), quad HD (1440p), or native source \
         resolution, at up to 60 FPS.",
        "Frame rates above 30 FPS require Plutonium",
        "This server does not support game activity. Games are still detected for the stream \
         button and the overlay.",
        "Games you play or add appear here.",
        "People using the web app don't see game activity yet.",
        "Custom themes are not available in Aurora yet.",
        "This is a development build. It does not update itself.",
        "Add passkeys in the web app.",
        // The mic test's note while the activity threshold follows the room.
        "Automatic",
        "Change your password in the web app.",
        // The overlay's notes about the platform, under its switch (Windows; GNOME's X11).
        flaxative_ui::screens::settings::voice_video::overlay::FULLSCREEN_NOTE,
        flaxative_ui::screens::settings::voice_video::overlay::EXPERIMENTAL_NOTE,
    ];
    // Key caps, percentages, sizes, times, counters.
    let value = text.is_empty()
        || text.chars().count() <= 2
        || text.chars().all(|c| !c.is_alphabetic())
        || text.ends_with("px")
        || text.ends_with(" PM")
        || text.ends_with(" AM")
        || [
            "Ctrl",
            "Shift",
            "Alt",
            "Tab",
            "Esc",
            "Enter",
            "Page up",
            "Page down",
        ]
        .contains(&text);
    value || NOT_ROWS.contains(&text)
}

/// The page of `tab` in `app`: the texts it draws right of the navigation, its title
/// (the first) left out.
fn page_texts(harness: &mut Harness, app: &App, tab: SettingsTab) -> Vec<String> {
    let mut app = app.clone();
    common::user(&mut app, UserAction::OpenSettings(Some(tab)));
    let mut frame = harness.frame(settings::view(&app));
    let page = harness.containers(&mut frame, PAGE_ID)[0];
    harness
        .placed(&mut frame)
        .into_iter()
        .filter(|(_, bounds)| bounds.x >= page.x && bounds.y >= page.y + 60.0)
        .map(|(text, _)| text)
        .collect()
}

#[test]
fn the_index_has_a_row_of_every_listed_tab_and_nothing_of_the_others() {
    let app = app();
    let items = search::index(&app);
    let listed: BTreeSet<&str> = TABS
        .into_iter()
        .filter(|tab| tab.listed(&app))
        .map(SettingsTab::id)
        .collect();
    assert_eq!(tabs_of(&items), listed);
    // Neither the Billing group without premium features nor the developer tabs without
    // developer mode.
    for hidden in [
        SettingsTab::Plutonium,
        SettingsTab::GiftInventory,
        SettingsTab::EmbedDebugger,
        SettingsTab::ComponentGallery,
    ] {
        assert!(!listed.contains(hidden.id()), "{hidden:?}");
    }
    // Every built tab has rows beyond its own name.
    for tab in [
        SettingsTab::MyProfile,
        SettingsTab::AccountSecurity,
        SettingsTab::PrivacySafety,
        SettingsTab::Appearance,
        SettingsTab::Themes,
        SettingsTab::Notifications,
        SettingsTab::ChatSettings,
        SettingsTab::VoiceVideo,
        SettingsTab::Accessibility,
        SettingsTab::Language,
        SettingsTab::Keybinds,
        SettingsTab::DesktopSettings,
        SettingsTab::AdvancedSettings,
    ] {
        assert!(
            items.iter().filter(|item| item.tab == tab).count() > 1,
            "{tab:?} has rows"
        );
    }
}

#[test]
fn channel_typing_modes_are_searchable_in_appearance() {
    let items = search::index(&app());
    for (_, label, _) in settings::appearance::TYPING_OPTIONS {
        assert!(items.iter().any(|item| item.tab == SettingsTab::Appearance
            && item.label == label
            && item.section.as_deref() == Some(settings::appearance::TYPING_INDICATORS)));
    }
}

#[test]
fn premium_features_and_developer_mode_add_their_tabs() {
    let items = search::index(&app_with_everything());
    let tabs = tabs_of(&items);
    for tab in TABS {
        assert!(tabs.contains(tab.id()), "{tab:?}");
    }
}

#[test]
fn the_account_pages_are_not_searched_while_streaming_privacy_hides_them() {
    let app = app_streaming();
    let items = search::index(&app);
    let tabs = tabs_of(&items);
    for gated in [
        SettingsTab::AccountSecurity,
        SettingsTab::Devices,
        SettingsTab::AuthorizedApps,
    ] {
        assert!(!tabs.contains(gated.id()), "{gated:?}");
    }
    // Their rows are found again once it is off.
    let open = search::index(&app_with_everything());
    assert!(open.iter().any(|item| item.label == "Passkeys"));
    assert!(!items.iter().any(|item| item.label == "Passkeys"));
    assert!(
        items
            .iter()
            .any(|item| item.tab == SettingsTab::ChatSettings)
    );
}

#[test]
fn a_query_finds_a_row_by_its_label_and_by_its_description() {
    let app = app();
    let mut state = search::State::default();
    let query = |state: &mut search::State, text: &str| {
        let outcome = search::update(state, search::Message::Query(text.to_owned()), &app);
        assert!(matches!(outcome, Outcome::None));
    };
    query(&mut state, "smileys");
    assert!(state.active());
    let found: Vec<(SettingsTab, &str)> = state
        .results
        .iter()
        .flat_map(|tab| {
            tab.found
                .iter()
                .map(move |found| (tab.tab, found.item.label.as_str()))
        })
        .collect();
    assert!(found.contains(&(SettingsTab::ChatSettings, "Turn text smileys into emoji")));
    // By description only: "Play soundboard sounds" says "Hear sounds that people play…".
    query(&mut state, "people play");
    assert_eq!(state.results[0].tab, SettingsTab::VoiceVideo);
    assert_eq!(
        state.results[0].found[0].item.label,
        "Play soundboard sounds"
    );
    // Case and diacritics do not matter.
    query(&mut state, "RÉACTIONS");
    assert!(
        state
            .results
            .iter()
            .any(|tab| tab.tab == SettingsTab::ChatSettings)
    );
    // Nothing found: the page says so, the navigation lists nothing.
    query(&mut state, "zzzz nothing");
    assert!(state.active() && state.results.is_empty());
    let mut harness = Harness::new();
    let mut opened = app.clone();
    common::user(
        &mut opened,
        UserAction::OpenSettings(Some(SettingsTab::ChatSettings)),
    );
    let local = settings::State {
        search: state.clone(),
        ..settings::State::default()
    };
    let mut frame = harness.frame(settings::view_with(&opened, &local));
    let texts = harness.texts(&mut frame);
    assert!(texts.contains(&search::SEARCH_RESULTS.to_owned()));
    assert_eq!(
        texts
            .iter()
            .filter(|text| *text == search::NO_SETTINGS_FOUND)
            .count(),
        2,
        "in the navigation and on the page"
    );
    assert!(texts.contains(&search::TRY_SEARCHING.to_owned()));
    assert!(!texts.contains(&"Appearance".to_owned()), "no tab listed");
    // Clearing gives the navigation back.
    search::update(&mut state, search::Message::Clear, &app);
    assert!(!state.active() && state.results.is_empty());
}

#[test]
fn the_navigation_lists_only_the_tabs_found_and_the_page_their_rows() {
    let mut app = app();
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    let mut state = settings::State::default();
    search::update(
        &mut state.search,
        search::Message::Query("emoji".to_owned()),
        &app,
    );
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view_with(&app, &state));
    let placed = harness.placed(&mut frame);
    let page_left = harness.containers(&mut frame, PAGE_ID)[0].x;
    let nav_texts: Vec<&str> = placed
        .iter()
        .filter(|(_, bounds)| bounds.x < page_left)
        .map(|(text, _)| text.as_str())
        .collect();
    assert!(nav_texts.contains(&"Chat"));
    assert!(nav_texts.contains(&"Accessibility"));
    assert!(!nav_texts.contains(&"Language"));
    let page: Vec<&str> = placed
        .iter()
        .filter(|(_, bounds)| bounds.x >= page_left)
        .map(|(text, _)| text.as_str())
        .collect();
    assert_eq!(page[0], search::SEARCH_RESULTS);
    let total: usize = state.search.results.iter().map(|tab| tab.found.len()).sum();
    assert!(page.contains(&search::found_line(total, state.search.results.len()).as_str()));
    assert!(page.contains(&"Play animated emojis"));
    // A click on a tab of the navigation empties the field.
    let message = Message::SelectTab(SettingsTab::ChatSettings);
    settings::apply_local(&mut state, &message);
    settings::update_with(&mut state, message, &app);
    assert!(!state.search.active());
}

#[test]
fn opening_a_result_opens_its_tab_and_finds_the_row_to_scroll_to() {
    let mut app = app();
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    let mut state = settings::State::default();
    let message = Message::Search(search::Message::Query("show emoji reactions".to_owned()));
    settings::apply_local(&mut state, &message);
    settings::update_with(&mut state, message, &app);
    let found = &state.search.results[0];
    assert_eq!(found.tab, SettingsTab::ChatSettings);
    let target = search::Target::of(&found.found[0].item);
    assert_eq!(target.label, "Show emoji reactions on messages");
    assert_eq!(target.section.as_deref(), Some("Reactions"));

    // The row's tab opens; the field empties; the row waits for the tab.
    let message = Message::Search(search::Message::Open(target.clone()));
    settings::apply_local(&mut state, &message);
    let outcome = settings::update_with(&mut state, message, &app);
    let Outcome::Action(action) = outcome else {
        panic!("the tab opens: {outcome:?}");
    };
    assert!(matches!(
        action,
        UserAction::OpenSettings(Some(SettingsTab::ChatSettings))
    ));
    assert!(!state.search.active());
    assert_eq!(
        search::take_reveal(&mut state.search, &app),
        None,
        "not yet"
    );
    common::user(&mut app, action);
    assert_eq!(
        search::take_reveal(&mut state.search, &app),
        Some(target.clone())
    );
    assert_eq!(search::take_reveal(&mut state.search, &app), None, "once");

    // The page draws it: the operation finds its label under its heading.
    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view_with(&app, &state));
    let placed = harness.placed(&mut frame);
    let page_left = harness.containers(&mut frame, PAGE_ID)[0].x;
    let label = placed
        .iter()
        .find(|(text, bounds)| text == "Show emoji reactions on messages" && bounds.x >= page_left)
        .map(|(_, bounds)| *bounds)
        .expect("the row is drawn");
    let located = harness
        .run(&mut frame, search::locate(target.clone()))
        .expect("the row is found");
    assert_eq!(located.tab, SettingsTab::ChatSettings);
    assert!((located.bounds.width - label.width).abs() < 0.5);
    assert!(located.offset.y > 0.0 && located.offset.y < located.bounds.y);
    // A row the page does not draw is not found.
    let missing = search::Target {
        label: "No such row".to_owned(),
        ..target.clone()
    };
    assert!(harness.run(&mut frame, search::locate(missing)).is_none());

    // Found, it is marked, for a moment.
    let message = Message::Search(search::Message::Located(located));
    let outcome = settings::update_with(&mut state, message, &app);
    let Outcome::Later(after, Message::Search(search::Message::Unmark(serial))) = outcome else {
        panic!("the mark ends later: {outcome:?}");
    };
    assert_eq!(after.as_secs(), search::MARK_SECONDS);
    assert!(state.search.mark.is_some());
    settings::update_with(
        &mut state,
        Message::Search(search::Message::Unmark(serial)),
        &app,
    );
    assert!(state.search.mark.is_none());

    // A row of the tab already open is shown at once.
    let message = Message::Search(search::Message::Open(target.clone()));
    settings::apply_local(&mut state, &message);
    let outcome = settings::update_with(&mut state, message, &app);
    assert!(matches!(outcome, Outcome::Reveal(ref shown) if *shown == target));
}

#[test]
fn ctrl_f_in_the_settings_is_their_search() {
    let settings = Context {
        main: true,
        composer_empty: true,
        settings_open: true,
        ..Context::default()
    };
    assert_eq!(
        resolve(Chord::new(Key::Char('f')).ctrl(), &settings),
        Some(Command::FocusSearch)
    );
}

#[test]
fn closing_the_settings_empties_the_search() {
    let mut app = app();
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::ChatSettings)),
    );
    let mut state = settings::State::default();
    search::update(
        &mut state.search,
        search::Message::Query("emoji".to_owned()),
        &app,
    );
    settings::sync(&mut state, &app);
    assert!(state.search.active());
    common::user(&mut app, UserAction::CloseSettings);
    settings::sync(&mut state, &app);
    assert!(!state.search.active());
}

/// The guard: on every tab, in each of the states below, what the page draws as a row is in
/// the index, and what the index holds for the tab is drawn. A row added to a page without
/// its entry, or an entry left after its row went, fails here.
/// "sensitivity", "mic sensitivity" and "voice detection" find the activity threshold's rows
/// and the mic test that marks it (Charles, 2026-11-27).
#[test]
fn sensitivity_finds_the_activity_threshold_and_the_mic_test() {
    use flaxative_core::voice::{VoiceProcessingMode, VoiceSettingChange};
    use flaxative_ui::screens::settings::voice_video::{mic_test, processing};

    let mut app = app();
    for change in [
        VoiceSettingChange::ProcessingMode(VoiceProcessingMode::Custom),
        VoiceSettingChange::VadAutoSensitivity(false),
    ] {
        common::user(&mut app, UserAction::SetVoiceSetting(change));
    }
    for query in ["sensitivity", "mic sensitivity", "voice detection"] {
        let found: Vec<String> =
            flaxative_core::settings_search::search(search::index(&app), query)
                .into_iter()
                .filter(|tab| tab.tab == SettingsTab::VoiceVideo)
                .flat_map(|tab| tab.found.into_iter().map(|found| found.item.label))
                .collect();
        for label in [processing::ACTIVITY_THRESHOLD, mic_test::TITLE] {
            assert!(
                found.iter().any(|found| found == label),
                "{query:?} finds {found:?}, not {label:?}"
            );
        }
    }
}

#[test]
fn every_row_a_page_draws_is_in_the_index_and_back() {
    let mut harness = Harness::new();
    let mut problems = Vec::new();
    for (name, app) in [
        ("fixture", common::app_with_history(Vec::new())),
        (
            "settings loaded, premium, developer mode",
            app_with_everything(),
        ),
        ("streaming privacy", app_streaming()),
    ] {
        let items = search::index(&app);
        // A tab that is the streaming privacy gate is not searched (above).
        for tab in TABS
            .into_iter()
            .filter(|tab| tab.listed(&app) && !settings::streamer::gated(&app, *tab))
        {
            let drawn = page_texts(&mut harness, &app, tab);
            let terms = terms(&items, tab);
            for text in &drawn {
                if !terms.contains(text) && !not_a_row(text) {
                    problems.push(format!("{name}: {tab:?} draws {text:?}, not in the index"));
                }
            }
            for item in items.iter().filter(|item| item.tab == tab) {
                // The tab's own row is its page's title.
                if item.section.is_none() {
                    continue;
                }
                // Drawn in another state of the page than these stores': the community form's
                // first field, in a community scope (Community profiles 10).
                if item.label == settings::profile::COMMUNITY_NICKNAME {
                    continue;
                }
                let shown = drawn.contains(&item.label)
                    || item
                        .description
                        .as_ref()
                        .is_some_and(|description| drawn.contains(description));
                if !shown {
                    problems.push(format!(
                        "{name}: {tab:?} indexes {:?}, which it does not draw",
                        item.label
                    ));
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// The guard against the recorded rows (`tests/form_widgets_settings_rows.txt`, which
/// `form_widgets::user_settings_rows_unchanged` keeps): every text of those pages is in the
/// index, or is not a row.
#[test]
fn the_recorded_rows_are_in_the_index() {
    let recorded = include_str!("form_widgets_settings_rows.txt");
    let items = search::index(&common::app_with_history(Vec::new()));
    let mut problems = Vec::new();
    let mut tab = None;
    let mut title = false;
    for line in recorded.lines() {
        if let Some(name) = line.strip_prefix("== ") {
            tab = TABS.into_iter().find(|tab| format!("{tab:?}") == name);
            title = true;
            continue;
        }
        let Some(tab) = tab else { continue };
        // `"text" x y width height`: the text is the quoted part.
        let Some(end) = line.rfind('"') else { continue };
        let text: String = serde_json::from_str(&line[..=end]).expect("a quoted text");
        let x: f32 = line[end + 1..]
            .split_whitespace()
            .next()
            .and_then(|x| x.parse().ok())
            .expect("its x");
        if x < nav::WIDTH {
            continue;
        }
        if title {
            title = false;
            continue;
        }
        if !terms(&items, tab).contains(&text) && !not_a_row(&text) {
            problems.push(format!("{tab:?}: {text:?}"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Enter in the field opens the best row found; with nothing found it does nothing.
#[test]
fn enter_in_the_field_opens_the_best_result() {
    use iced::{Event, keyboard, keyboard::key, mouse};
    let enter = Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(key::Named::Enter),
        modified_key: keyboard::Key::Named(key::Named::Enter),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    });
    let mut app = app();
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    let mut harness = Harness::new();
    for (query, expected) in [
        (
            "people play",
            Some(search::Target {
                tab: SettingsTab::VoiceVideo,
                section: Some("Soundboard".to_owned()),
                label: "Play soundboard sounds".to_owned(),
            }),
        ),
        ("zzzz nothing", None),
    ] {
        let mut state = settings::State::default();
        search::update(
            &mut state.search,
            search::Message::Query(query.to_owned()),
            &app,
        );
        assert_eq!(state.search.best(), expected);
        let mut frame = harness.frame(settings::view_with(&app, &state));
        let field = search_field(&mut harness, &mut frame);
        let mut published = harness.click(&mut frame, field, mouse::Button::Left);
        published.extend(harness.event(&mut frame, field, &enter));
        let opened: Vec<search::Target> = published
            .into_iter()
            .filter_map(|message| match message {
                Message::Search(search::Message::Open(target)) => Some(target),
                _ => None,
            })
            .collect();
        assert_eq!(opened, expected.into_iter().collect::<Vec<_>>(), "{query}");
    }
}

/// The one-account sidebar's search input starts 16 px below its actual top.
fn search_field(harness: &mut Harness, frame: &mut headless::Frame<'_, Message>) -> iced::Point {
    let sidebar = harness.containers(frame, SIDEBAR_ID)[0];
    iced::Point::new(sidebar.center().x, sidebar.y + 31.0)
}

/// The page's text boxes, with whether each has the focus: `(bounds, focused)`.
fn page_fields(
    harness: &mut Harness,
    frame: &mut headless::Frame<'_, Message>,
) -> Vec<(iced::Rectangle, bool)> {
    use iced::advanced::widget::operation::{Focusable, Operation, Outcome as Done};
    struct Fields {
        page_left: f32,
        fields: Vec<(iced::Rectangle, bool)>,
    }
    impl Operation<Vec<(iced::Rectangle, bool)>> for Fields {
        fn traverse(
            &mut self,
            operate: &mut dyn FnMut(&mut dyn Operation<Vec<(iced::Rectangle, bool)>>),
        ) {
            operate(self);
        }
        fn focusable(
            &mut self,
            id: Option<&iced::widget::Id>,
            bounds: iced::Rectangle,
            state: &mut dyn Focusable,
        ) {
            if bounds.x >= self.page_left
                && !id.is_some_and(flaxative_ui::widgets::key_press::is_key_press)
            {
                self.fields.push((bounds, state.is_focused()));
            }
        }
        fn finish(&self) -> Done<Vec<(iced::Rectangle, bool)>> {
            Done::Some(self.fields.clone())
        }
    }
    let page_left = harness.containers(frame, PAGE_ID)[0].x;
    harness
        .run(
            frame,
            Fields {
                page_left,
                fields: Vec::new(),
            },
        )
        .unwrap_or_default()
}

/// The mark over a row opened from the results comes and goes without the page's widgets
/// losing their state: a field of the page keeps its focus when the mark starts and when
/// it ends (the page's widget tree has the same shape with and without it).
#[test]
fn the_mark_coming_and_going_keeps_the_pages_widgets_state() {
    use iced::mouse;
    let mut app = app();
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    let mut harness = Harness::new();
    let mut state = settings::State::default();
    let mut frame = harness.frame(settings::view_with(&app, &state));
    let fields = page_fields(&mut harness, &mut frame);
    let (field, _) = *fields.first().expect("the profile page has a text box");
    harness.click(&mut frame, field.center(), mouse::Button::Left);
    assert!(
        page_fields(&mut harness, &mut frame)[0].1,
        "the click focuses it"
    );

    // The mark starts.
    state.search.mark = Some(search::Mark {
        tab: SettingsTab::MyProfile,
        bounds: field,
        serial: 1,
    });
    let mut frame = harness.frame_after(settings::view_with(&app, &state), frame.into_tree());
    assert!(
        page_fields(&mut harness, &mut frame)[0].1,
        "the field keeps the focus when the mark starts"
    );

    // The mark ends.
    state.search.mark = None;
    let mut frame = harness.frame_after(settings::view_with(&app, &state), frame.into_tree());
    assert!(
        page_fields(&mut harness, &mut frame)[0].1,
        "the field keeps the focus when the mark ends"
    );
}

/// Opens `target` from the results as the app does: the screen's own state, then its
/// update.
fn open(state: &mut settings::State, app: &App, target: &search::Target) -> Outcome {
    let message = Message::Search(search::Message::Open(target.clone()));
    settings::apply_local(state, &message);
    settings::update_with(state, message, app)
}

/// A mark's end leaves a newer mark, though a result opened between them changed the tab
/// (each mark has its own serial).
#[test]
fn an_old_marks_end_leaves_a_newer_one_across_tab_changes() {
    let mut app = app();
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    let mut state = settings::State::default();
    let mark = |state: &mut settings::State, app: &App, tab| {
        let located = search::Located {
            tab,
            offset: iced::widget::scrollable::AbsoluteOffset { x: 0.0, y: 0.0 },
            bounds: iced::Rectangle::new(iced::Point::ORIGIN, iced::Size::new(10.0, 10.0)),
        };
        let outcome = settings::update_with(
            state,
            Message::Search(search::Message::Located(located)),
            app,
        );
        let Outcome::Later(_, Message::Search(search::Message::Unmark(serial))) = outcome else {
            panic!("the mark ends later: {outcome:?}");
        };
        serial
    };
    let first = mark(&mut state, &app, SettingsTab::Appearance);

    // Another result, on another tab: the tab changes, then its row is marked.
    let target = search::Target {
        tab: SettingsTab::ChatSettings,
        section: Some("Reactions".to_owned()),
        label: "Show emoji reactions on messages".to_owned(),
    };
    let Outcome::Action(action) = open(&mut state, &app, &target) else {
        panic!("the tab opens");
    };
    common::user(&mut app, action);
    let second = mark(&mut state, &app, SettingsTab::ChatSettings);
    assert_ne!(first, second);

    // The first mark's end leaves the second.
    settings::update_with(
        &mut state,
        Message::Search(search::Message::Unmark(first)),
        &app,
    );
    assert!(state.search.mark.is_some(), "the newer mark stays");
    settings::update_with(
        &mut state,
        Message::Search(search::Message::Unmark(second)),
        &app,
    );
    assert!(state.search.mark.is_none());
}

/// A mark's end leaves a newer mark, though the settings were closed and opened again
/// between them (closing empties the search, but the marks keep counting).
#[test]
fn an_old_marks_end_leaves_a_newer_one_across_closing_the_settings() {
    let mut app = app();
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    let mut state = settings::State::default();
    let mark = |state: &mut settings::State, app: &App| {
        let located = search::Located {
            tab: SettingsTab::Appearance,
            offset: iced::widget::scrollable::AbsoluteOffset { x: 0.0, y: 0.0 },
            bounds: iced::Rectangle::new(iced::Point::ORIGIN, iced::Size::new(10.0, 10.0)),
        };
        let outcome = settings::update_with(
            state,
            Message::Search(search::Message::Located(located)),
            app,
        );
        let Outcome::Later(_, Message::Search(search::Message::Unmark(serial))) = outcome else {
            panic!("the mark ends later: {outcome:?}");
        };
        serial
    };
    let first = mark(&mut state, &app);

    // The settings close, which empties the search, and open again.
    common::user(&mut app, UserAction::CloseSettings);
    settings::sync(&mut state, &app);
    assert!(state.search.mark.is_none(), "closing drops the mark");
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    settings::sync(&mut state, &app);
    let second = mark(&mut state, &app);
    assert_ne!(first, second);

    // The first mark's end leaves the second.
    settings::update_with(
        &mut state,
        Message::Search(search::Message::Unmark(first)),
        &app,
    );
    assert!(state.search.mark.is_some(), "the newer mark stays");
}

/// With unsaved profile edits the store refuses the tab change, and the search keeps its
/// query, as the original's `handleTabSelect` returns before `setSearchQuery('')`.
#[test]
fn unsaved_profile_edits_keep_the_query() {
    let mut app = app();
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    let form = app
        .profile_edit
        .form
        .as_mut()
        .expect("the tab builds the form");
    form.draft.bio = "edited, not saved".to_owned();
    assert!(flaxative_core::selectors::profile_edit::bar(&app).is_some());

    let mut state = settings::State::default();
    let message = Message::Search(search::Message::Query("theme".to_owned()));
    settings::apply_local(&mut state, &message);
    settings::update_with(&mut state, message, &app);
    let target = state.search.best().expect("found");
    open(&mut state, &app, &target);
    assert_eq!(state.search.query, "theme", "a result opened");

    let message = Message::SelectTab(SettingsTab::ChatSettings);
    settings::apply_local(&mut state, &message);
    settings::update_with(&mut state, message, &app);
    assert_eq!(state.search.query, "theme", "a tab clicked");
}

struct NoFiles;

impl flaxative_ui::files::SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> iced::futures::future::BoxFuture<
        'static,
        Result<flaxative_core::voice::SoundBytes, flaxative_ui::files::FileError>,
    > {
        Box::pin(async { Err(flaxative_ui::files::FileError::Unsupported) })
    }
}

/// Escape in the settings (`app.rs`): with anything in the field (white space too, since the
/// field then shows its "Clear search") it empties the field and leaves the settings open;
/// the next Escape closes them.
#[test]
fn escape_empties_the_field_then_closes_the_settings() {
    use std::sync::Arc;

    use flaxative_core::CoreEvent;
    use flaxative_ui::app::{Services, TestDaemon};
    use flaxative_ui::shell::WindowSystem;
    use flaxative_ui::{UiMessage, WindowEvent};
    use tokio::sync::{mpsc, watch};

    let mut app = app();
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::ChatSettings)),
    );
    for query in ["emoji", "   "] {
        let (_snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(app.clone()));
        let (events, mut received) = mpsc::channel(64);
        let services = Services::new(Arc::new(NoFiles), flaxative_video::FrameBus::new());
        let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::Wayland);
        daemon.update(UiMessage::Settings(Message::Search(
            search::Message::Query(query.to_owned()),
        )));
        assert_eq!(daemon.local().settings.search.query, query);

        daemon.update(UiMessage::Window(WindowEvent::Escape));
        assert_eq!(daemon.local().settings.search.query, "", "{query:?}");
        let closed =
            |event: &CoreEvent| matches!(event, CoreEvent::User(UserAction::CloseSettings));
        let mut sent = Vec::new();
        while let Some(event) = received
            .try_recv()
            .ok()
            .and_then(flaxative_ui::testing::account_event)
        {
            sent.push(event);
        }
        assert!(
            !sent.iter().any(closed),
            "{query:?}: the first Escape closed the settings"
        );

        daemon.update(UiMessage::Window(WindowEvent::Escape));
        let mut sent = Vec::new();
        while let Some(event) = received
            .try_recv()
            .ok()
            .and_then(flaxative_ui::testing::account_event)
        {
            sent.push(event);
        }
        assert!(
            sent.iter().any(closed),
            "{query:?}: the second Escape left the settings open"
        );
    }
}

/// ↑ and ↓ in the field move a selection through the rows found, drawn as hovered, and
/// Enter opens the selected row (#1279).
#[test]
fn arrow_keys_choose_a_result() {
    use flaxative_core::Dir;
    use iced::{Event, Point, keyboard, keyboard::key, mouse};

    // The field's arrows are the search's while it holds a query.
    let searching = Context {
        main: true,
        settings_open: true,
        settings_search: true,
        focus: flaxative_ui::keybinds::Focus::Input,
        ..Context::default()
    };
    assert_eq!(
        resolve(Chord::new(Key::Down), &searching),
        Some(Command::SettingsSearch(Dir::Next))
    );
    assert_eq!(
        resolve(Chord::new(Key::Up), &searching),
        Some(Command::SettingsSearch(Dir::Previous))
    );
    assert_eq!(resolve(Chord::new(Key::Down).ctrl(), &searching), None);
    let empty = Context {
        settings_search: false,
        ..searching
    };
    assert_eq!(resolve(Chord::new(Key::Down), &empty), None);

    let mut app = app();
    common::user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    let mut state = settings::State::default();
    search::update(
        &mut state.search,
        search::Message::Query("sound".to_owned()),
        &app,
    );
    let rows: Vec<search::Target> = state.search.rows().map(search::Target::of).collect();
    assert!(rows.len() >= 3, "{rows:?}");
    assert_eq!(state.search.selected, None);
    assert_eq!(state.search.chosen(), state.search.best());

    let step = |state: &mut settings::State, dir| {
        search::update(&mut state.search, search::Message::Move(dir), &app);
    };
    // ↑ with nothing selected stays there; ↓ is the first row, then the next.
    step(&mut state, Dir::Previous);
    assert_eq!(state.search.selected, None);
    step(&mut state, Dir::Next);
    assert_eq!(state.search.chosen().as_ref(), Some(&rows[0]));
    step(&mut state, Dir::Next);
    assert_eq!(state.search.selected, Some(1));
    assert_eq!(state.search.chosen().as_ref(), Some(&rows[1]));
    // It stops at either end.
    for _ in 0..rows.len() + 2 {
        step(&mut state, Dir::Next);
    }
    assert_eq!(state.search.selected, Some(rows.len() - 1));
    for _ in 0..rows.len() + 2 {
        step(&mut state, Dir::Previous);
    }
    assert_eq!(state.search.selected, Some(0));
    step(&mut state, Dir::Next);

    // Drawn as hovered: the page differs from the one with nothing selected.
    let mut harness = Harness::new();
    let drawn = |harness: &mut Harness, state: &settings::State| {
        let frame = harness.frame(settings::view_with(&app, state));
        harness.draw(&frame, Point::new(-1.0, -1.0), "settings_search_selected")
    };
    let unselected = settings::State {
        search: search::State {
            selected: None,
            ..state.search.clone()
        },
        ..settings::State::default()
    };
    assert!(drawn(&mut harness, &state) != drawn(&mut harness, &unselected));

    // Enter in the field opens the selected row.
    let enter = Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(key::Named::Enter),
        modified_key: keyboard::Key::Named(key::Named::Enter),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    });
    let mut frame = harness.frame(settings::view_with(&app, &state));
    let field = search_field(&mut harness, &mut frame);
    let mut published = harness.click(&mut frame, field, mouse::Button::Left);
    published.extend(harness.event(&mut frame, field, &enter));
    let opened: Vec<search::Target> = published
        .into_iter()
        .filter_map(|message| match message {
            Message::Search(search::Message::Open(target)) => Some(target),
            _ => None,
        })
        .collect();
    assert_eq!(opened, vec![rows[1].clone()]);
    drop(frame);

    // A new query starts over.
    search::update(
        &mut state.search,
        search::Message::Query("sounds".to_owned()),
        &app,
    );
    assert_eq!(state.search.selected, None);
}

/// The original's keywords (#1280): each is a row's here (a renamed row would lose them
/// silently), and a query only a keyword holds finds its row.
#[test]
fn the_originals_keywords_find_their_rows() {
    let items = search::index(&app_with_everything());
    // Shown only with a recovery kit or two-factor on.
    const CONDITIONAL: &[&str] = &["Recovery kit", "Backup codes"];
    for (label, keywords) in settings::search_keywords::KEYWORDS {
        assert!(!keywords.is_empty(), "{label}: no keywords");
        if CONDITIONAL.contains(label) {
            continue;
        }
        let item = items
            .iter()
            .find(|item| item.label == *label)
            .unwrap_or_else(|| panic!("{label:?} has keywords but is no row of the index"));
        for keyword in *keywords {
            assert!(
                item.keywords.iter().any(|kw| kw == keyword),
                "{label}: {keyword}"
            );
        }
    }
    // `AppearanceIndex.ts:122`: "Tooltip shortcuts" finds the keyboard hints row.
    let found = flaxative_core::settings_search::search(items, "tooltip shortcuts");
    let first = &found.first().expect("a match").found[0].item;
    assert_eq!(first.label, settings::advanced::KEYBOARD_HINTS);
}

/// Community profiles 10 (#1092; spec §3.6, `MyProfileIndex.ts:208-233`): "Profile type" is
/// found by "per-community profile" and "global profile", "Community nickname" by
/// "nickname", and both open the Profile tab.
#[test]
fn profile_type_and_community_nickname_are_found() {
    let app = app();
    let items = search::index(&app);
    let row = |label: &str| {
        items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("{label:?} is a row of the index"))
            .clone()
    };
    let profile_type = row(settings::profile::PROFILE_TYPE);
    assert_eq!(profile_type.tab, SettingsTab::MyProfile);
    assert_eq!(
        profile_type.description.as_deref(),
        Some("Switch between your global profile and per-community profiles")
    );
    let nickname = row(settings::profile::COMMUNITY_NICKNAME);
    assert_eq!(nickname.tab, SettingsTab::MyProfile);
    assert_eq!(
        nickname.description.as_deref(),
        Some("Change your nickname for a community profile")
    );
    let finds = |query: &str, label: &str| {
        let found = flaxative_core::settings_search::search(items.clone(), query);
        found
            .iter()
            .flat_map(|tab| tab.found.iter())
            .any(|found| found.item.label == label)
    };
    for query in ["per-community profile", "global profile"] {
        assert!(finds(query, settings::profile::PROFILE_TYPE), "{query}");
    }
    assert!(finds("nickname", settings::profile::COMMUNITY_NICKNAME));
    for label in [
        settings::profile::PROFILE_TYPE,
        settings::profile::COMMUNITY_NICKNAME,
    ] {
        let mut state = settings::State::default();
        let target = search::Target::of(&row(label));
        let outcome = open(&mut state, &app, &target);
        assert!(
            matches!(
                outcome,
                Outcome::Action(UserAction::OpenSettings(Some(SettingsTab::MyProfile)))
            ),
            "{label}: {outcome:?}"
        );
    }
}

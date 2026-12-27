//! The header's popouts (the search suggestions, the pins, the inbox) open under what opened
//! them, whatever is open on the right (#779: with a thread or a forum post open in the side
//! panel, "Search filters" opened over the panel, as far right as the window's edge, instead
//! of under the search bar). The main screen is laid out through iced's widget protocol with
//! the software renderer: no window, no GPU.

use flaxative_core::chat::InboxTab;
use flaxative_core::{ApiResult, App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::{self, forum, search, threads};
use fluxer_proto::Snowflake;
use iced::{Rectangle, Size};

mod common;
use common::{GENERAL, GUILD, IDEAS, forum_app, textchat_app, user};

mod headless;
use headless::Harness;

/// "Release checklist", a thread of #general the user joined.
const THREAD: Snowflake = Snowflake(1_554_256_794_769_948_672);
/// "Keyboard shortcut to jump to unread", a post of the "ideas" forum.
const POST: Snowflake = Snowflake(1_553_959_083_072_028_683);

/// A window wide enough for the rail, the channel list, the channel and the panel.
const WINDOW: Size = Size::new(1600.0, 900.0);

/// The header's padding, the gap between its tools and a tool button's width
/// (`--channel-header-padding-inline`, `--channel-header-gap`).
const EDGE: f32 = 16.0;
const GAP: f32 = 16.0;
const TOOL: f32 = 32.0;

/// #general, "Release checklist" open in the side panel.
fn thread_app() -> App {
    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    user(&mut app, UserAction::OpenThread(THREAD));
    app
}

/// The "ideas" forum, the post open in the side panel.
fn post_app() -> App {
    let mut app = forum_app(IDEAS);
    let open = forum::update(
        &mut forum::State::default(),
        forum::Message::Open(POST),
        &app,
    );
    for action in open {
        user(&mut app, action);
    }
    app
}

/// #general with nothing on the side; the member list open or closed.
fn channel_app(members: bool) -> App {
    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    if app.ui.member_list_open != members {
        user(&mut app, UserAction::ToggleMemberList);
    }
    app
}

fn local_for(app: &App) -> Local {
    // What the view measures while it is built needs the bundled fonts (#1511).
    flaxative_ui::testing::load_fonts();
    let mut local = Local::default();
    local.account.messages.sync(app);
    local.account.threads.sync(app, &local.account.messages);
    local
}

/// The width of what is right of the channel's header: the side panel while it is open.
fn panel_width(app: &App, local: &Local) -> f32 {
    if threads::panel::model(app).is_some() {
        f32::from(local.account.threads.panel.width)
    } else {
        0.0
    }
}

/// Where `label` is drawn on the main screen, with the popouts open that `local` and `app`
/// say.
fn placed(app: &App, local: &Local, label: &str) -> Option<Rectangle> {
    let mut harness = Harness::sized(WINDOW);
    let model = main::model_with(app, &local.member_list);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness
        .placed(&mut frame)
        .into_iter()
        .filter(|(text, _)| text == label)
        .map(|(_, bounds)| bounds)
        .next_back()
}

/// The cases: a thread in the panel, a forum post in the panel, the member list open, the
/// member list closed.
fn cases() -> Vec<(&'static str, App)> {
    vec![
        ("thread panel", thread_app()),
        ("forum post panel", post_app()),
        ("member list open", channel_app(true)),
        ("member list closed", channel_app(false)),
    ]
}

/// The search bar's right edge: the inbox button, a gap from the header's edge (no update
/// button in the fixtures), left of the panel.
fn bar_right(app: &App, local: &Local) -> f32 {
    WINDOW.width - panel_width(app, local) - EDGE - TOOL - GAP
}

/// The search bar's width: 9 rem beside the side panel (`.headerContainerThreadPanelOpen`,
/// the header wider than 32 rem in this window, #656).
fn bar_width(app: &App, local: &Local) -> f32 {
    if panel_width(app, local) > 0.0 {
        search::bar::WIDTH_THREAD_PANEL
    } else {
        search::bar::WIDTH
    }
}

#[test]
fn search_filters_open_under_the_search_bar() {
    for (case, app) in cases() {
        let mut local = local_for(&app);
        local.account.search.suggesting = true;
        let bar_right = bar_right(&app, &local);
        let bar_left = bar_right - bar_width(&app, &local);
        let filter = placed(&app, &local, "from:")
            .unwrap_or_else(|| panic!("{case}: the suggestions offer from:"));
        // Right-aligned with the bar (`bottom-end`), as wide as its content: the popout
        // starts at most its width left of the bar's right edge, and ends at that edge.
        assert!(
            filter.x < bar_right && filter.x > bar_right - search::suggestions::WIDTH - EDGE,
            "{case}: from: at x = {} is under the bar ({bar_left}..{bar_right})",
            filter.x
        );
        let panel_left = WINDOW.width - panel_width(&app, &local);
        assert!(
            filter.x + filter.width <= panel_left,
            "{case}: the popout stays out of the side panel (from {panel_left}): {filter:?}"
        );
    }
}

#[test]
fn pins_and_inbox_open_under_their_buttons() {
    for (case, app) in cases() {
        let panel_left = WINDOW.width - panel_width(&app, &local_for(&app));
        // The inbox: right-aligned with its button, the header's last tool.
        let mut inbox = app.clone();
        inbox.apply(CoreEvent::User(UserAction::OpenInbox(InboxTab::Bookmarks)));
        inbox.apply(CoreEvent::Api(ApiResult::SavedMessages {
            id: inbox.chat.inbox.loading.expect("a request"),
            items: Vec::new(),
        }));
        let local = local_for(&inbox);
        let title = placed(&inbox, &local, "No bookmarks")
            .unwrap_or_else(|| panic!("{case}: the inbox popout is open"));
        assert!(
            title.x + title.width <= panel_left - EDGE,
            "{case}: the inbox popout stays left of the panel (from {panel_left}): {title:?}"
        );
        assert!(
            title.x > panel_left - main::inbox::WIDTH - EDGE,
            "{case}: the inbox popout is under its button (left of {panel_left}): {title:?}"
        );
        // The pins (not in a forum): right-aligned with their button, left of the member
        // list toggle and the search bar.
        if forum::selected_forum(&app).is_some() {
            continue;
        }
        let mut pins = app.clone();
        let channel = pins.ui.selected_channel.expect("a channel is open");
        pins.apply(CoreEvent::User(UserAction::OpenPins(channel)));
        let local = local_for(&pins);
        let pins_right = bar_right(&pins, &local) - bar_width(&pins, &local) - GAP - TOOL - GAP;
        let title = placed(&pins, &local, "Pinned messages")
            .unwrap_or_else(|| panic!("{case}: the pins popout is open"));
        assert!(
            title.x < pins_right && title.x > pins_right - main::pins::WIDTH,
            "{case}: the pins popout is under its button (right edge {pins_right}): {title:?}"
        );
    }
}

/// #1268: the filters popout is the original's width (`MessageSearchBar.tsx:226-235`: the
/// bar's width, at least 380 px), and a hint that does not fit in it ends with an ellipsis
/// (`.optionDescription { white-space: nowrap; text-overflow: ellipsis }`,
/// `MessageSearchBar.module.css:279-288`) instead of being cut at the popout's edge: "has:"
/// lists more values than fit.
#[test]
fn search_filter_hints_end_with_an_ellipsis() {
    use flaxative_ui::theme::fonts::FONT_SANS;
    use flaxative_ui::widgets::inline_flow::measure_text;
    assert!((search::suggestions::WIDTH - 380.0).abs() < f32::EPSILON);
    let app = channel_app(false);
    let mut local = local_for(&app);
    local.account.search.suggesting = true;
    let mut harness = Harness::sized(WINDOW);
    let model = main::model_with(&app, &local.member_list);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let placed = harness.placed(&mut frame);
    // Inside the popout's border (1 px), the list's padding (4 px) and the row's (8 px).
    let right = bar_right(&app, &local) - 1.0 - 4.0 - 8.0;
    let hint = |start: &str| {
        placed
            .iter()
            .find(|(text, _)| text.starts_with(start))
            .cloned()
            .unwrap_or_else(|| panic!("no hint {start:?} in {placed:?}"))
    };
    let (drawn, bounds) = hint("image, video, link");
    assert!(drawn.ends_with('…'), "{drawn:?} is cut with an ellipsis");
    let width = measure_text(&drawn, FONT_SANS, 13.0);
    assert!(
        bounds.x + width <= right + 0.5,
        "{drawn:?} ({width} px from x = {}) ends inside the popout (x = {right})",
        bounds.x
    );
    let (drawn, _) = hint("a user");
    assert_eq!(drawn, "a user", "a hint that fits is drawn whole");
}

/// #656: beside the thread panel the header keeps the channel's name: the topic is hidden and
/// the search bar shrinks to 9 rem, and to a button's size once the header is at most 32 rem
/// wide (`.headerContainerThreadPanelOpen`, `@container (max-width: 32rem)`), as at 1280 px.
#[test]
fn header_beside_the_thread_panel_keeps_the_name() {
    let app = thread_app();
    for (window, search) in [
        (Size::new(1280.0, 720.0), search::bar::WIDTH_COLLAPSED),
        (WINDOW, search::bar::WIDTH_THREAD_PANEL),
    ] {
        let local = local_for(&app);
        let mut harness = Harness::sized(window);
        let model = main::model_with(&app, &local.member_list);
        let mut frame = harness.frame(main::view(
            &model,
            &main::RailModel::solo(&app),
            &local,
            &app,
        ));
        let placed = harness.placed(&mut frame);
        let header_right = window.width - panel_width(&app, &local);
        let name = placed
            .iter()
            .find(|(text, bounds)| text == "general" && bounds.y < 56.0 && bounds.x > 300.0)
            .map(|(_, bounds)| *bounds)
            .unwrap_or_else(|| panic!("{window:?}: the header names #general: {placed:?}"));
        // Pins, the members toggle, the bar and the inbox, with their gaps, right of it.
        let tools = 3.0 * TOOL + search + 4.0 * GAP + EDGE;
        assert!(
            name.x + name.width <= header_right - tools + 0.5,
            "{window:?}: the name ends before the tools: {name:?}"
        );
        assert!(
            name.width > 40.0,
            "{window:?}: the name is drawn whole: {name:?}"
        );
    }
}

#[test]
fn compact_header_search_popout_is_aligned_with_collapsed_control() {
    let app = channel_app(false);
    let mut local = local_for(&app);
    local.account.search.suggesting = true;
    let size = Size::new(900.0,600.0);
    let mut harness = Harness::sized(size);
    let model = main::model_with(&app, &local.member_list);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(&app), &local, &app));
    let filter = harness.placed(&mut frame).into_iter()
        .find(|(label, _)| label == "from:").expect("search suggestions").1;
    let right = size.width - EDGE - TOOL - 12.0;
    assert!(filter.x < right && filter.x > right - search::suggestions::WIDTH - EDGE, "{filter:?}");
    assert!(filter.x + filter.width <= right, "suggestion lies under the actual compact search, not the inbox");
}

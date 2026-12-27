//! The thread view (Text chat 44, spec §18.2.5): the full view with its crumb header, the
//! welcome section, the starter message, the composer notices, the side panel's "Open in
//! full view", the thread browser, the thread menu, the settings modal and the members
//! popout. Models only: no renderer, so these run on Windows too.

use flaxative_core::chat::thread_admin::{
    BrowserState, StarterModel, ThreadMenuAction, ThreadNotice,
};
use flaxative_core::chat::{BrowserTab, ThreadEdit};
use flaxative_core::selectors::thread_menu;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, UserAction};
use flaxative_ui::screens::main::messages;
use flaxative_ui::screens::main::threads::{
    self, browser, crumb, full_view, members, menu, notices, panel, settings, starter, welcome,
};
use fluxer_proto::models::EditThreadRequest;
use fluxer_proto::{GatewayEvent, Message, Snowflake};
use iced::{Point, Rectangle};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");
const HISTORY: &str = include_str!("../../../fixtures/textchat/history.json");
const CHANNEL_TYPES: &str = include_str!("../../../fixtures/textchat/channel_types.json");
const MEMBER_LIST: &str = include_str!("../../../fixtures/gateway/thread_member_list_update.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// "Release checklist": started from the message with its id; the user joined it.
const THREAD: Snowflake = Snowflake(1_554_256_794_769_948_672);
/// "Old bikeshed": archived, and the user is not in it.
const ARCHIVED: Snowflake = Snowflake(1_554_257_298_086_428_672);
/// ada's release message in #general.
const RELEASE: Snowflake = Snowflake(1_554_250_503_313_948_672);
const CHARLIE: u64 = 1_554_240_000_000_000_001;
const ADA: u64 = 1_554_240_000_000_000_002;
/// A public thread of #general the user is not in.
const OTHER: Snowflake = Snowflake(1_554_258_000_000_000_500);

/// `UserAction` has no `PartialEq`: compare what `Debug` prints.
fn same(actual: Vec<UserAction>, expected: Vec<UserAction>) {
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("typed dispatch"))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn apply_all(app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        user(app, action);
    }
}

/// Logged in as charlie with #general open and its showcase messages loaded; `moderator`
/// keeps charlie's Moderators role (MANAGE_THREADS).
fn general(moderator: bool) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let mut ready: Value = serde_json::from_str(READY).expect("the READY fixture");
    if !moderator {
        for member in ready["d"]["guilds"][0]["members"]
            .as_array_mut()
            .expect("members")
        {
            if member["user"]["id"] == json!(CHARLIE.to_string()) {
                member["roles"] = json!([]);
            }
        }
    }
    app.apply(gateway("READY", ready["d"].clone()));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let value: Value = serde_json::from_str(HISTORY).expect("the history fixture");
    let mut items: Vec<Message> =
        serde_json::from_value(value["messages"].clone()).expect("messages");
    items.retain(|message| message.channel_id == GENERAL);
    items.sort_by_key(|message| std::cmp::Reverse(message.id));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items,
    }));
    app
}

fn thread_message(id: u64, author: u64, content: &str, extra: Value) -> Message {
    let mut value = json!({
        "id": id.to_string(),
        "channel_id": THREAD.to_string(),
        "author": {"id": author.to_string(), "username": format!("user{}", author % 10), "discriminator": "0000"},
        "type": 0,
        "content": content,
        "timestamp": "2026-09-28T22:31:10.000Z",
    });
    if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        for (key, field) in extra {
            base.insert(key.clone(), field.clone());
        }
    }
    serde_json::from_value(value).expect("a thread message")
}

/// The starter (type 21, pointing at the release message) and two replies: the whole
/// history of the thread, so the list reaches its start.
fn thread_history() -> Vec<Message> {
    let starter = thread_message(
        THREAD.0 + 1,
        ADA,
        "",
        json!({
            "type": 21,
            "message_reference": {
                "channel_id": GENERAL.to_string(),
                "message_id": THREAD.to_string(),
                "guild_id": GUILD.to_string(),
                "type": 0
            }
        }),
    );
    vec![
        starter,
        thread_message(THREAD.0 + 2, ADA, "Docs are updated.", json!({})),
        thread_message(THREAD.0 + 3, CHARLIE, "Packaging next.", json!({})),
    ]
}

/// `thread`'s history as `GET /channels/{thread}/messages` answers it, newest first.
fn load_thread(app: &mut App, thread: Snowflake, mut items: Vec<Message>) {
    items.reverse();
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: thread,
        before: None,
        items,
    }));
}

/// The full view of "Release checklist" with its history.
fn full(moderator: bool) -> App {
    let mut app = general(moderator);
    user(&mut app, UserAction::OpenThreadFull(THREAD));
    load_thread(&mut app, THREAD, thread_history());
    app
}

fn channel_types_thread(id: Snowflake) -> Value {
    let value: Value = serde_json::from_str(CHANNEL_TYPES).expect("the channel types fixture");
    value["threads"]
        .as_array()
        .expect("threads")
        .iter()
        .find(|thread| thread["id"] == id.to_string())
        .expect("the thread")
        .clone()
}

/// The store's copy of "Release checklist" with `metadata` changed.
fn update_thread(app: &mut App, change: impl FnOnce(&mut Value)) {
    let thread = app
        .chat
        .threads
        .by_id
        .get(&THREAD)
        .expect("the thread")
        .clone();
    let mut value = serde_json::to_value(&thread).expect("a channel");
    change(&mut value);
    app.apply(gateway("THREAD_UPDATE", value));
}

/// An active public thread of #general the user is not in.
fn add_other(app: &mut App) {
    let mut other = channel_types_thread(ARCHIVED);
    other["id"] = json!(OTHER.to_string());
    other["name"] = json!("Logo ideas");
    other["thread_metadata"]["archived"] = json!(false);
    app.apply(gateway("THREAD_CREATE", other));
}

fn threads_update(
    state: &mut threads::State,
    app: &mut App,
    message: threads::Message,
) -> Vec<UserAction> {
    let actions = threads::update(state, message, app);
    apply_all(app, actions.clone());
    actions
}

const AT: Rectangle = Rectangle {
    x: 900.0,
    y: 8.0,
    width: 32.0,
    height: 32.0,
};

#[test]
fn selecting_thread_shows_full_view_with_messages() {
    let app = full(true);
    assert_eq!(app.ui.selected_channel, Some(THREAD));
    let model = full_view::model(&app).expect("the full view");
    assert_eq!(model.thread_id, THREAD);
    assert_eq!(model.header.header.name, "Release checklist");
    let (parent, name, _) = model.header.header.parent.clone().expect("the crumb");
    assert_eq!((parent, name.as_str()), (GENERAL, "general"));
    assert_eq!(model.messages.len(), 3);
    assert!(model.composer);
    assert_eq!(model.notice, None, "a joined, open thread has no notice");

    // The message view is the thread's, with its composer.
    let mut state = messages::State::default();
    state.sync(&app);
    let view = messages::model(&app, &state);
    assert_eq!(view.channel, Some(THREAD));
    assert_eq!(view.rows.len(), 3);

    // The header's buttons: the bell (joined), "Threads" (a text parent in a guild with
    // threads) and "Thread members".
    assert!(model.header.header.joined);
    assert!(model.header.header.browser);
    assert!(model.header.header.members);

    // #general is not a thread: no full view.
    let general = general(true);
    assert!(full_view::model(&general).is_none());
    assert!(crumb::model(&general).is_none());

    // A sidebar row opens the full view (`SidebarThreadList.tsx`: `openThreadFullView`).
    let mut threads_state = threads::State::default();
    same(
        threads::update(
            &mut threads_state,
            threads::Message::OpenFromSidebar {
                parent: GENERAL,
                thread: THREAD,
            },
            &general,
        ),
        vec![UserAction::OpenThreadFull(THREAD)],
    );
}

#[test]
fn crumb_back_selects_parent() {
    let mut app = full(true);
    let mut state = threads::State::default();
    let actions = threads_update(
        &mut state,
        &mut app,
        threads::Message::Header(crumb::Message::Parent(GENERAL)),
    );
    same(actions, vec![UserAction::SelectChannel(GENERAL)]);
    assert_eq!(app.ui.selected_channel, Some(GENERAL));
    assert!(full_view::model(&app).is_none());
}

#[test]
fn starter_message_renders_parent_and_deleted() {
    let app = full(true);
    let history = thread_history();
    match starter::model(&app, &history[0]) {
        Some(StarterModel::Message(parent)) => {
            assert_eq!(parent.id, THREAD);
            assert_eq!(parent.channel_id, GENERAL);
        }
        other => panic!("the parent's message, got {other:?}"),
    }
    // Not a starter: drawn as itself.
    assert!(starter::model(&app, &history[1]).is_none());

    // The parent's message is gone.
    let gone = thread_message(
        THREAD.0 + 9,
        ADA,
        "",
        json!({
            "type": 21,
            "message_reference": {
                "channel_id": GENERAL.to_string(),
                "message_id": RELEASE.to_string(),
                "guild_id": GUILD.to_string(),
                "type": 0
            },
            "referenced_message": null
        }),
    );
    assert_eq!(starter::model(&app, &gone), Some(StarterModel::Deleted));
    assert_eq!(starter::DELETED, "Original message was deleted.");
    assert_eq!(starter::record(&history[1]).message.id, history[1].id);
}

#[test]
fn welcome_started_by() {
    let app = full(true);
    let model = full_view::model(&app).expect("the full view");
    let section = model.welcome.expect("the history reaches the start");
    assert_eq!(section.name, "Release checklist");
    let by = section.started_by.expect("a thread names who started it");
    assert_eq!(welcome::started_by(&by), format!("Started by {by}"));

    // Not before the history reaches the start.
    let mut app = general(true);
    user(&mut app, UserAction::OpenThreadFull(THREAD));
    let mut items: Vec<Message> = (0..50)
        .map(|n| thread_message(THREAD.0 + 10 + n, ADA, "more", json!({})))
        .collect();
    items.sort_by_key(|message| message.id);
    load_thread(&mut app, THREAD, items);
    assert!(full_view::model(&app).expect("full view").welcome.is_none());
}

#[test]
fn locked_notice_hides_composer() {
    let mut app = full(false);
    update_thread(&mut app, |thread| {
        thread["thread_metadata"]["locked"] = json!(true);
    });
    let model = full_view::model(&app).expect("the full view");
    assert_eq!(model.notice, Some(ThreadNotice::Locked));
    assert!(!model.composer);
    assert_eq!(
        ThreadNotice::Locked.text(),
        "This thread is locked. Only moderators can send messages."
    );

    // A moderator may still send: no notice.
    let mut moderator = full(true);
    update_thread(&mut moderator, |thread| {
        thread["thread_metadata"]["locked"] = json!(true);
    });
    let model = full_view::model(&moderator).expect("the full view");
    assert!(model.composer);
    assert_ne!(model.notice, Some(ThreadNotice::Locked));
}

#[test]
fn closed_notice_and_join_button() {
    let mut app = full(false);
    update_thread(&mut app, |thread| {
        thread["thread_metadata"]["archived"] = json!(true);
    });
    let model = full_view::model(&app).expect("the full view");
    assert_eq!(model.notice, Some(ThreadNotice::Closed));
    assert!(model.composer, "sending opens it again");

    // A thread the user is not in: "Join thread".
    let mut app = general(false);
    add_other(&mut app);
    user(&mut app, UserAction::OpenThreadFull(OTHER));
    let model = full_view::model(&app).expect("the full view");
    assert_eq!(model.notice, Some(ThreadNotice::Join));
    assert!(model.composer);
    assert_eq!(notices::JOIN_THREAD, "Join thread");
    let mut state = messages::State::default();
    state.sync(&app);
    same(
        messages::update(
            &mut state,
            messages::Message::ThreadNotice(notices::Message::Join(OTHER)),
            &app,
        ),
        vec![UserAction::JoinThread(OTHER)],
    );
}

#[test]
fn panel_open_full_view_emits() {
    let mut app = general(true);
    user(&mut app, UserAction::OpenThread(THREAD));
    let mut state = threads::State::default();
    let actions = threads_update(
        &mut state,
        &mut app,
        threads::Message::Panel(panel::Message::OpenFullView),
    );
    same(actions, vec![UserAction::OpenThreadFull(THREAD)]);
    assert_eq!(app.ui.selected_channel, Some(THREAD));

    // The panel's "..." opens the thread menu where it was clicked.
    let mut app = general(true);
    user(&mut app, UserAction::OpenThread(THREAD));
    threads_update(
        &mut state,
        &mut app,
        threads::Message::Panel(panel::Message::More(AT)),
    );
    let open = state.menu.expect("the thread menu");
    assert_eq!(open.thread, THREAD);
    assert_eq!(open.kind, menu::Kind::Thread);
}

#[test]
fn browser_tabs_and_sections() {
    let mut app = full(true);
    add_other(&mut app);
    let mut state = threads::State::default();
    let actions = threads_update(
        &mut state,
        &mut app,
        threads::Message::Header(crumb::Message::Browser(AT)),
    );
    same(actions, vec![UserAction::OpenThreadBrowser(GENERAL)]);
    assert_eq!(state.browser_anchor, Some(AT));
    let model = browser::model(&app).expect("the browser");
    assert_eq!(
        model
            .tabs
            .iter()
            .map(|tab| browser::tab_label(*tab))
            .collect::<Vec<_>>(),
        vec!["Active", "Closed", "Closed private"],
        "a moderator of a text channel has the private tab"
    );
    assert_eq!(model.tab, BrowserTab::Active);
    assert_eq!(model.state, BrowserState::Ready);
    assert_eq!(
        model
            .joined
            .iter()
            .map(|row| row.thread_id)
            .collect::<Vec<_>>(),
        vec![THREAD]
    );
    assert!(model.other.iter().any(|row| row.thread_id == OTHER));
    assert!(model.can_create);
    assert_eq!(browser::message_count(1), "1 message");
    assert_eq!(browser::relative(0, 3 * 86_400), "3 days ago");

    // A member's browser has no private tab.
    let mut member = full(false);
    user(&mut member, UserAction::OpenThreadBrowser(GENERAL));
    assert_eq!(
        browser::model(&member).expect("the browser").tabs,
        vec![BrowserTab::Active, BrowserTab::Archived]
    );

    // A row opens the thread in the panel next to its parent; the browser closes.
    let actions = threads_update(
        &mut state,
        &mut app,
        threads::Message::Browser(browser::Message::Open(OTHER)),
    );
    same(
        actions,
        vec![
            UserAction::CloseThreadBrowser,
            UserAction::SelectChannel(GENERAL),
            UserAction::OpenThread(OTHER),
        ],
    );
    assert!(browser::model(&app).is_none());
    assert_eq!(app.chat.threads.open_panel, Some(OTHER));

    // "See all threads" of a system message opens it too.
    let mut state = messages::State::default();
    state.sync(&app);
    let actions = messages::update(
        &mut state,
        messages::Message::System(
            flaxative_ui::widgets::message_content::system::Message::Link(
                flaxative_ui::widgets::message_content::system::Link::SeeAllThreads(GENERAL),
            ),
        ),
        &app,
    );
    same(actions, vec![UserAction::OpenThreadBrowser(GENERAL)]);
}

#[test]
fn parent_channel_header_opens_and_toggles_thread_browser() {
    use flaxative_ui::Local;
    use flaxative_ui::screens::main;

    let mut app = general(true);
    let mut local = Local::default();
    local.account.threads.browser_anchor = Some(AT);
    let click = || main::Message::Threads(threads::Message::OpenBrowser(GENERAL));

    let actions = main::update(&mut local, click(), &app);
    same(actions.clone(), vec![UserAction::OpenThreadBrowser(GENERAL)]);
    assert_eq!(
        local.account.threads.browser_anchor, None,
        "parent header opens below the header, not at the old crumb"
    );
    apply_all(&mut app, actions);
    assert!(browser::model(&app).is_some());

    let actions = main::update(&mut local, click(), &app);
    same(actions.clone(), vec![UserAction::CloseThreadBrowser]);
    apply_all(&mut app, actions);
    assert!(browser::model(&app).is_none());
    assert_eq!(local.account.threads.browser_anchor, None);

    // The selected channel or its thread support can change before an old click arrives.
    app.chat.threads.enabled.remove(&GUILD);
    assert!(main::update(&mut local, click(), &app).is_empty());
    app.chat.threads.enabled.insert(GUILD);
    user(&mut app, UserAction::OpenThreadFull(THREAD));
    assert_ne!(app.ui.selected_channel, Some(GENERAL));
    assert!(main::update(&mut local, click(), &app).is_empty());
}

#[test]
fn menu_items_match_selector() {
    let mut app = full(true);
    let mut state = threads::State::default();
    threads_update(
        &mut state,
        &mut app,
        threads::Message::Header(crumb::Message::Menu(Point::new(400.0, 20.0))),
    );
    let open = state.menu.expect("the menu");
    assert_eq!(open.position, Point::new(400.0, 20.0));
    let rows = menu::rows(&app, THREAD, menu::Kind::Thread);
    let expected: Vec<ThreadMenuAction> = thread_menu(&app, THREAD)
        .into_iter()
        .map(|item| item.action)
        .collect();
    let shown: Vec<ThreadMenuAction> = rows
        .iter()
        .filter_map(|row| match row {
            menu::Row::Action { action, .. } => Some(*action),
            menu::Row::Levels(level) => Some(ThreadMenuAction::Notifications(*level)),
            menu::Row::Separator => None,
        })
        .collect();
    assert_eq!(shown, expected, "every item of the selector, in order");
    let labels: Vec<&str> = rows
        .iter()
        .filter_map(|row| match row {
            menu::Row::Action { label, .. } => Some(*label),
            _ => None,
        })
        .collect();
    for label in [
        "Mute thread",
        "Edit thread",
        "Close thread",
        "Lock thread",
        "Copy thread ID",
    ] {
        assert!(labels.contains(&label), "{label} in {labels:?}");
    }
    assert!(rows.iter().any(|row| matches!(
        row,
        menu::Row::Action {
            label: "Delete thread",
            danger: true,
            ..
        }
    )));

    // "Close thread" patches the thread.
    let actions = threads_update(
        &mut state,
        &mut app,
        threads::Message::Menu(menu::Message::Item(ThreadMenuAction::Close)),
    );
    same(
        actions,
        vec![UserAction::EditThread {
            thread_id: THREAD,
            edit: ThreadEdit::Close,
        }],
    );
    assert!(state.menu.is_none());

    // "Delete thread" asks first; the confirm's button deletes.
    state.menu = Some(menu::State {
        thread: THREAD,
        kind: menu::Kind::Thread,
        position: Point::ORIGIN,
        submenu: None,
    });
    threads_update(
        &mut state,
        &mut app,
        threads::Message::Menu(menu::Message::Item(ThreadMenuAction::Delete)),
    );
    let confirm = menu::confirm(&app).expect("the delete confirm");
    assert_eq!(confirm.title, "Delete thread");
    assert_eq!(
        confirm.body,
        "Are you sure you want to delete Release checklist? This cannot be undone."
    );
    let actions = threads::update(
        &mut state,
        threads::Message::Menu(menu::Message::Confirm),
        &app,
    );
    same(
        actions,
        vec![UserAction::DeleteThread {
            thread_id: THREAD,
            confirmed: true,
        }],
    );

    // The bell's dropdown: mute and the four levels.
    threads_update(
        &mut state,
        &mut app,
        threads::Message::Header(crumb::Message::Notifications(AT)),
    );
    let rows = menu::rows(&app, THREAD, menu::Kind::Notifications);
    let labels: Vec<&str> = rows
        .iter()
        .filter_map(|row| match row {
            menu::Row::Action { label, .. } => Some(*label),
            _ => None,
        })
        .collect();
    assert_eq!(
        labels,
        vec![
            "Mute thread",
            "Use channel default",
            "All messages",
            "Only @mentions",
            "Nothing"
        ]
    );
}

#[test]
fn settings_modal_emits_edit_thread() {
    let mut app = full(true);
    let mut state = threads::State::default();
    state.menu = Some(menu::State {
        thread: THREAD,
        kind: menu::Kind::Thread,
        position: Point::ORIGIN,
        submenu: None,
    });
    threads_update(
        &mut state,
        &mut app,
        threads::Message::Menu(menu::Message::Item(ThreadMenuAction::Edit)),
    );
    let form = state.settings.clone().expect("the settings modal");
    assert_eq!(form.name, "Release checklist");
    assert!(form.can_rename);
    assert!(form.moderator, "a moderator has slowmode");
    assert!(!form.private, "a public thread has no invitable switch");

    // Nothing changed: "Save" sends nothing.
    let actions = threads::update(
        &mut state,
        threads::Message::Settings(settings::Message::Save),
        &app,
    );
    assert!(actions.is_empty());
    assert!(state.settings.is_none());

    state.settings = Some(form);
    for message in [
        settings::Message::Name("  Release 0.4  ".to_owned()),
        settings::Message::AutoArchive(10_080),
        settings::Message::Slowmode(5),
    ] {
        assert!(threads::update(&mut state, threads::Message::Settings(message), &app).is_empty());
    }
    let actions = threads::update(
        &mut state,
        threads::Message::Settings(settings::Message::Save),
        &app,
    );
    same(
        actions,
        vec![UserAction::EditThread {
            thread_id: THREAD,
            edit: ThreadEdit::Settings(EditThreadRequest {
                name: Some("Release 0.4".to_owned()),
                auto_archive_duration: Some(10_080),
                rate_limit_per_user: Some(60),
                ..EditThreadRequest::default()
            }),
        }],
    );
    assert_eq!(settings::slowmode_label(0), "Off");
    assert_eq!(settings::slowmode_label(60), "1 minute");
    assert_eq!(settings::slowmode_label(21_600), "6 hours");
}

#[test]
fn members_popout_rows() {
    let mut app = full(true);
    let mut state = threads::State::default();
    let actions = threads_update(
        &mut state,
        &mut app,
        threads::Message::Header(crumb::Message::Members(AT)),
    );
    same(actions, vec![UserAction::ThreadMembers(Some(THREAD))]);
    assert_eq!(app.chat.threads.members_open, Some(THREAD));
    assert_eq!(state.members_anchor, Some(AT));
    assert!(crumb::model(&app).expect("the header").members_open);
    assert!(
        members::model(&app, THREAD).is_empty(),
        "until the list comes"
    );

    let mut frame: Value = serde_json::from_str(MEMBER_LIST).expect("member list fixture");
    frame["d"]["guild_id"] = json!(GUILD.to_string());
    frame["d"]["thread_id"] = json!(THREAD.to_string());
    app.apply(gateway("THREAD_MEMBER_LIST_UPDATE", frame["d"].clone()));
    let groups = members::model(&app, THREAD);
    assert_eq!(
        groups
            .iter()
            .map(|group| (group.label, group.rows.len()))
            .collect::<Vec<_>>(),
        vec![("Online", 1), ("Offline", 1)]
    );
    let charles = &groups[0].rows[0];
    assert_eq!(charles.name, "Charles");
    assert!(charles.removable, "a moderator may remove members");
    same(
        threads::update(
            &mut state,
            threads::Message::Members(members::Message::Remove {
                thread: THREAD,
                user: charles.user_id,
            }),
            &app,
        ),
        vec![UserAction::RemoveThreadMember {
            thread_id: THREAD,
            user_id: charles.user_id,
        }],
    );

    // A click outside closes it, and the subscription with it.
    let actions = threads_update(
        &mut state,
        &mut app,
        threads::Message::Members(members::Message::Close),
    );
    same(actions, vec![UserAction::ThreadMembers(None)]);
    assert_eq!(app.chat.threads.members_open, None);
    assert!((members::WIDTH - 264.0).abs() < f32::EPSILON);
    assert!((members::MAX_HEIGHT - 480.0).abs() < f32::EPSILON);
}

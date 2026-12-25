//! Thread administration and personal notes (Text chat plan, Task 40; spec §18.2.5, §18.2.7):
//! the full-view header, the composer notices, the starter message, the welcome section, the
//! thread browser, the thread menu and its actions with the original's permission rules,
//! notification levels, the member list of `THREAD_MEMBER_LIST_UPDATE`, and purging personal
//! notes. Driven only through `App::apply` and the selectors.

use std::time::Duration;

use flaxative_core::chat::thread_admin::{
    BrowserState, MemberRow, StarterModel, THREAD_DELETED, ThreadMenuAction, ThreadNotice,
    purge_toast, thread_browser, thread_composer_notice, thread_header, thread_members,
    thread_menu, thread_starter, thread_welcome,
};
use flaxative_core::chat::{
    ActionBlock, ArchivedBefore, ArchivedKind, BrowserTab, Confirm, MessageAction,
    ThreadBrowserAction, ThreadEdit, ThreadNotifyLevel,
};
use flaxative_core::selectors::members::display_name;
use flaxative_core::selectors::{ChannelIcon, message_actions};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, TimerId, UserAction,
};
use fluxer_proto::models::{
    ArchivedThreads, EditThreadRequest, PurgeResult, ThreadSearchResponse, ThreadSearchResults,
    ThreadSortBy,
};
use fluxer_proto::{
    GatewayEvent, LoginResponse, Message, Snowflake, Timestamp, UserStatus, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MEMBER_LIST: &str = include_str!("../../../fixtures/gateway/thread_member_list_update.json");
const PURGE_NOTES: &str = include_str!("../../../fixtures/rest/purge_notes.json");

const ME: u64 = 1_554_240_000_000_000_001;
const ADA: u64 = 1_554_240_000_000_000_002;
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
const FORUM: Snowflake = Snowflake(1_554_245_923_565_993_990);
const T1: Snowflake = Snowflake(1_554_260_000_000_000_010);
const T2: Snowflake = Snowflake(1_554_260_000_000_000_020);
const T3: Snowflake = Snowflake(1_554_260_000_000_000_030);
const POST: Snowflake = Snowflake(1_554_260_000_000_000_040);
const M1: Snowflake = Snowflake(1_554_260_000_000_000_101);
const M2: Snowflake = Snowflake(1_554_260_000_000_000_102);
const M9: Snowflake = Snowflake(1_554_260_000_000_000_109);

const EVERYONE: u64 = 1_117_184;
const SEND_MESSAGES: u64 = 1 << 11;
const MANAGE_THREADS: u64 = 1 << 34;

/// Who the user is in the guild.
#[derive(Clone, Copy)]
enum Rank {
    /// Owns the guild: every permission.
    Owner,
    /// A member whose moderator role has MANAGE_THREADS.
    Moderator,
    /// A member with `@everyone` only.
    Member,
}

fn ready(rank: Rank, notes: bool) -> Value {
    let mut frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let d = &mut frame["d"];
    let guild = &mut d["guilds"][0];
    if !matches!(rank, Rank::Owner) {
        guild["properties"]["owner_id"] = json!(ADA.to_string());
    }
    for role in guild["roles"].as_array_mut().expect("roles") {
        if role["id"] != json!(GUILD.to_string()) {
            let extra = if matches!(rank, Rank::Moderator) {
                MANAGE_THREADS
            } else {
                0
            };
            role["permissions"] = json!((EVERYONE | extra).to_string());
        }
    }
    if notes {
        d["private_channels"]
            .as_array_mut()
            .expect("private channels")
            .push(json!({"id": ME.to_string(), "type": 999, "last_message_id": null}));
    }
    frame["d"].clone()
}

fn app_with(rank: Rank, notes: bool) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(gateway("READY", ready(rank, notes)));
    app.apply(gateway(
        "CHANNEL_CREATE",
        json!({
            "id": FORUM.to_string(),
            "guild_id": GUILD.to_string(),
            "type": 15,
            "name": "ideas",
            "position": 5,
            "parent_id": null,
            "permission_overwrites": []
        }),
    ));
    app
}

fn app_as(rank: Rank) -> App {
    app_with(rank, false)
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("typed dispatch"))
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

/// What a test thread is like.
#[derive(Clone, Copy, Default)]
struct Shape {
    private: bool,
    archived: bool,
    locked: bool,
    joined: bool,
    muted: bool,
    mine: bool,
}

fn thread_json(id: Snowflake, parent: Snowflake, shape: Shape) -> Value {
    let kind = if shape.private {
        12
    } else if parent == NEWS {
        10
    } else {
        11
    };
    let owner = if shape.mine { ME } else { ADA };
    let mut thread = json!({
        "id": id.to_string(),
        "type": kind,
        "guild_id": GUILD.to_string(),
        "parent_id": parent.to_string(),
        "owner_id": owner.to_string(),
        "name": format!("thread {}", id.0 % 1000),
        "last_message_id": null,
        "rate_limit_per_user": 0,
        "flags": 0,
        "thread_metadata": {
            "archived": shape.archived,
            "auto_archive_duration": 4320,
            "archive_timestamp": format!("2026-11-12T09:{:02}:00.000Z", id.0 % 60),
            "locked": shape.locked,
            "create_timestamp": "2026-11-12T09:00:00.000Z"
        },
        "message_count": 3,
        "total_message_sent": 3,
        "member_count": 2
    });
    if shape.joined {
        thread["member"] = json!({
            "id": id.to_string(),
            "user_id": ME.to_string(),
            "join_timestamp": "2026-11-12T09:40:00.000Z",
            "flags": 0,
            "muted": shape.muted
        });
    }
    thread
}

fn add_thread(app: &mut App, id: Snowflake, parent: Snowflake, shape: Shape) {
    app.apply(gateway("THREAD_CREATE", thread_json(id, parent, shape)));
    assert!(
        app.chat.threads.by_id.contains_key(&id),
        "the thread is in the store"
    );
}

fn message(id: Snowflake, channel: Snowflake, author: u64, extra: Value) -> Message {
    let mut value = json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {"id": author.to_string(), "username": format!("user{author}"), "discriminator": "0000"},
        "type": 0,
        "flags": 0,
        "content": format!("message {}", id.0 % 1000),
        "timestamp": "2026-11-12T10:00:00.000Z",
        "edited_timestamp": null,
        "pinned": false,
        "mention_everyone": false,
        "tts": false,
        "mentions": [],
        "mention_roles": [],
        "embeds": [],
        "attachments": [],
    });
    if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
        for (key, field) in extra {
            base.insert(key.clone(), field.clone());
        }
    }
    serde_json::from_value(value).expect("message")
}

fn load(app: &mut App, channel: Snowflake, items: Vec<Message>) -> Vec<Effect> {
    app.apply(user(UserAction::SelectChannel(channel)));
    let mut items = items;
    items.reverse();
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: channel,
        before: None,
        items,
    }))
}

fn api_requests(effects: &[Effect]) -> Vec<ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req.clone()),
            _ => None,
        })
        .collect()
}

fn only(effects: &[Effect]) -> ApiRequest {
    let requests = api_requests(effects);
    assert_eq!(requests.len(), 1, "one request: {requests:?}");
    requests.into_iter().next().expect("one request")
}

fn archived_requested(
    effects: &[Effect],
    kind: ArchivedKind,
    before: Option<ArchivedBefore>,
) -> bool {
    api_requests(effects).iter().any(|req| {
        matches!(req, ApiRequest::ArchivedThreads { channel_id, kind: k, before: b, limit: 50 }
            if *channel_id == TEXT && *k == kind && *b == before)
    })
}

fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn edits(effects: &[Effect]) -> Vec<EditThreadRequest> {
    api_requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::EditThread { request, .. } => Some(request),
            _ => None,
        })
        .collect()
}

fn menu_actions(app: &App, thread: Snowflake) -> Vec<ThreadMenuAction> {
    thread_menu(app, thread)
        .into_iter()
        .map(|item| item.action)
        .collect()
}

#[test]
fn thread_header_full_view_and_post() {
    let mut app = app_as(Rank::Owner);
    add_thread(
        &mut app,
        T1,
        TEXT,
        Shape {
            joined: true,
            muted: true,
            ..Shape::default()
        },
    );
    add_thread(&mut app, POST, FORUM, Shape::default());

    let header = thread_header(&app, T1).expect("a header");
    assert_eq!(
        header.parent,
        Some((TEXT, "general".to_owned(), ChannelIcon::Text))
    );
    assert_eq!(header.name, "thread 10");
    assert!(header.muted);
    assert!(header.joined);
    assert!(header.browser, "text parents have the thread browser");
    assert!(header.members);
    assert!(!header.is_post);

    let post = thread_header(&app, POST).expect("a header");
    assert_eq!(
        post.parent.as_ref().map(|parent| parent.2),
        Some(ChannelIcon::Forum)
    );
    assert!(post.is_post);
    assert!(!post.browser, "no thread browser for a forum post");
    assert!(!post.muted);

    assert_eq!(thread_header(&app, TEXT), None, "not a thread");
    assert_eq!(thread_header(&app, Snowflake(7)), None);
}

#[test]
fn composer_notice_locked_closed_join() {
    let mut app = app_as(Rank::Owner);
    add_thread(&mut app, T1, TEXT, Shape::default());
    add_thread(
        &mut app,
        T2,
        TEXT,
        Shape {
            joined: true,
            ..Shape::default()
        },
    );
    add_thread(
        &mut app,
        T3,
        TEXT,
        Shape {
            archived: true,
            joined: true,
            ..Shape::default()
        },
    );
    add_thread(&mut app, POST, FORUM, Shape::default());

    let join = thread_composer_notice(&app, T1);
    assert_eq!(join, Some(ThreadNotice::Join));
    assert_eq!(
        join.map(ThreadNotice::text),
        Some("Join this thread to follow it in your channel list and get notifications.")
    );
    assert_eq!(thread_composer_notice(&app, T2), None, "joined");
    let closed = thread_composer_notice(&app, T3);
    assert_eq!(closed, Some(ThreadNotice::Closed));
    assert_eq!(
        closed.map(ThreadNotice::text),
        Some("This thread is closed. Sending a message will open it again.")
    );
    assert!(!ThreadNotice::Closed.hides_composer());
    assert_eq!(
        thread_composer_notice(&app, POST),
        None,
        "no join notice on a post"
    );

    // A moderator writes in a locked thread.
    let locked = Snowflake(T3.0 + 1);
    add_thread(
        &mut app,
        locked,
        TEXT,
        Shape {
            locked: true,
            joined: true,
            ..Shape::default()
        },
    );
    assert_eq!(thread_composer_notice(&app, locked), None);
}

#[test]
fn locked_hides_composer_without_manage_threads() {
    let shape = Shape {
        locked: true,
        joined: true,
        ..Shape::default()
    };
    let mut member = app_as(Rank::Member);
    add_thread(&mut member, T1, TEXT, shape);
    let notice = thread_composer_notice(&member, T1);
    assert_eq!(notice, Some(ThreadNotice::Locked));
    assert!(notice.is_some_and(ThreadNotice::hides_composer));
    assert_eq!(
        notice.map(ThreadNotice::text),
        Some("This thread is locked. Only moderators can send messages.")
    );

    let mut moderator = app_as(Rank::Moderator);
    add_thread(&mut moderator, T1, TEXT, shape);
    assert_eq!(thread_composer_notice(&moderator, T1), None);
}

/// The Edit item of the user's own message in thread `id`: in the compact bar, the expanded
/// bar and the menu, with whether it is enabled and what it says.
fn edit_items(app: &mut App, id: Snowflake) -> [Option<(bool, Option<&'static str>)>; 3] {
    load(app, id, vec![message(M1, id, ME, json!({}))]);
    let state =
        |enabled, reason: Option<ActionBlock>| (enabled, reason.and_then(ActionBlock::text));
    let in_bar = |shift| {
        message_actions(app, id, M1, shift)
            .bar
            .into_iter()
            .find(|item| item.action == MessageAction::Edit)
            .map(|item| state(item.enabled, item.reason))
    };
    let in_menu = message_actions(app, id, M1, false)
        .menu
        .into_iter()
        .flat_map(|group| group.items)
        .find(|item| item.action == MessageAction::Edit)
        .map(|item| state(item.enabled, item.reason));
    [in_bar(false), in_bar(true), in_menu]
}

/// `threadEditDenial`: a closed thread blocks edits for everyone, a locked one for all but its
/// moderators; the compact bar then has Reply instead.
#[test]
fn edit_blocked_in_closed_and_locked_threads() {
    let closed = Shape {
        archived: true,
        joined: true,
        ..Shape::default()
    };
    let locked = Shape {
        locked: true,
        joined: true,
        ..Shape::default()
    };
    let both = Shape {
        archived: true,
        ..locked
    };
    let open = Some((true, None));
    let blocked = |text| [None, Some((false, Some(text))), Some((false, Some(text)))];

    let mut member = app_as(Rank::Member);
    for (index, (parent, shape, expected)) in [
        (TEXT, Shape::default(), [open; 3]),
        (
            TEXT,
            closed,
            blocked("This thread is closed. Reopen it to edit messages."),
        ),
        (TEXT, locked, blocked("This thread is locked.")),
        (TEXT, both, blocked("This thread is locked.")),
        (
            FORUM,
            closed,
            blocked("This post is closed. Reopen it to edit messages."),
        ),
        (FORUM, locked, blocked("This post is locked.")),
    ]
    .into_iter()
    .enumerate()
    {
        let id = Snowflake(T1.0 + index as u64);
        add_thread(&mut member, id, parent, shape);
        assert_eq!(edit_items(&mut member, id), expected, "case {index}");
    }
    assert_eq!(edit_items(&mut member, TEXT), [open; 3], "not a thread");

    let mut moderator = app_as(Rank::Moderator);
    add_thread(&mut moderator, T1, TEXT, locked);
    assert_eq!(edit_items(&mut moderator, T1), [open; 3]);
    add_thread(&mut moderator, T2, TEXT, both);
    assert_eq!(
        edit_items(&mut moderator, T2),
        blocked("This thread is closed. Reopen it to edit messages.")
    );

    // Without SEND_MESSAGES there is no Reply to show: the blocked Edit keeps its place.
    let mut thread = thread_json(T3, TEXT, closed);
    thread["permission_overwrites"] = json!([
        {"id": GUILD.to_string(), "type": 0, "allow": "0", "deny": SEND_MESSAGES.to_string()}
    ]);
    member.apply(gateway("THREAD_CREATE", thread));
    let text = "This thread is closed. Reopen it to edit messages.";
    assert_eq!(
        edit_items(&mut member, T3),
        [Some((false, Some(text))); 3],
        "blocked in the compact bar too"
    );
}

const CLOSED: &str = "This thread is closed. Reopen it to edit messages.";
const LOCKED: &str = "This thread is locked.";

fn open_shape() -> Shape {
    Shape {
        joined: true,
        ..Shape::default()
    }
}

fn closed_shape() -> Shape {
    Shape {
        archived: true,
        ..open_shape()
    }
}

fn locked_shape() -> Shape {
    Shape {
        locked: true,
        ..open_shape()
    }
}

/// `T1` of the given shape is open on screen, with a message of the user's.
fn in_thread(rank: Rank, shape: Shape) -> App {
    let mut app = app_as(rank);
    add_thread(&mut app, T1, TEXT, shape);
    load(&mut app, T1, vec![message(M1, T1, ME, json!({}))]);
    app
}

/// The gateway's word that `T1` changed.
fn reshape(app: &mut App, shape: Shape) {
    app.apply(gateway("THREAD_UPDATE", thread_json(T1, TEXT, shape)));
}

fn start_edit(app: &mut App) -> Vec<Effect> {
    app.apply(user(UserAction::StartEdit {
        channel_id: T1,
        message_id: M1,
    }))
}

fn type_text(app: &mut App, text: &str) {
    app.apply(user(UserAction::ComposerEdited {
        channel_id: T1,
        text: text.to_owned(),
        cursor: text.len(),
    }));
}

fn save_edit(app: &mut App) -> Vec<Effect> {
    app.apply(user(UserAction::SaveEdit(T1)))
}

/// The text of the open edit in `T1`.
fn edit_text(app: &App) -> Option<&str> {
    let draft = app.chat.composer.by_channel.get(&T1)?;
    draft.edit.as_ref().map(|edit| edit.text.as_str())
}

/// The contents of the message edits sent to the server.
fn patched(effects: &[Effect]) -> Vec<Option<String>> {
    api_requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::PatchMessage { request, .. } => Some(request.content),
            _ => None,
        })
        .collect()
}

/// The thread's state is checked in the store, whatever asked for the edit: "Edit" says why
/// not, the Up key does nothing (`handleArrowUpEmpty`), and the draft stays.
#[test]
fn blocked_thread_starts_no_edit() {
    for (rank, shape, reason) in [
        (Rank::Member, closed_shape(), CLOSED),
        (Rank::Member, locked_shape(), LOCKED),
        (Rank::Moderator, closed_shape(), CLOSED),
    ] {
        let mut app = in_thread(rank, shape);
        let toasts = app.chat.thread_admin.toasts;
        let effects = app.apply(user(UserAction::EditLastMessage(T1)));
        assert_eq!(patched(&effects), []);
        assert_eq!(edit_text(&app), None);
        assert_eq!(app.chat.thread_admin.toasts, toasts, "Up says nothing");

        type_text(&mut app, "for later");
        for count in 1..=2 {
            assert_eq!(patched(&start_edit(&mut app)), []);
            assert_eq!(edit_text(&app), None);
            assert_eq!(app.chat.thread_admin.toast.as_deref(), Some(reason));
            assert_eq!(app.chat.thread_admin.toasts, toasts + count);
        }
        assert_eq!(app.chat.composer.by_channel[&T1].text, "for later");
    }
}

#[test]
fn open_thread_and_moderator_edit_as_before() {
    for (rank, shape) in [
        (Rank::Member, open_shape()),
        (Rank::Moderator, locked_shape()),
    ] {
        for up in [false, true] {
            let mut app = in_thread(rank, shape);
            let toasts = app.chat.thread_admin.toasts;
            if up {
                app.apply(user(UserAction::EditLastMessage(T1)));
            } else {
                start_edit(&mut app);
            }
            assert_eq!(edit_text(&app), Some("message 101"));
            type_text(&mut app, "changed");
            assert_eq!(patched(&save_edit(&mut app)), [Some("changed".to_owned())]);
            assert_eq!(edit_text(&app), None);
            assert_eq!(app.chat.thread_admin.toasts, toasts);
        }
    }
}

/// A thread closed or locked under an open edit: saving, and saving again, sends nothing and
/// keeps what was typed, until the thread is open again.
#[test]
fn thread_blocked_before_the_save_keeps_the_edit() {
    for (shape, reason) in [(closed_shape(), CLOSED), (locked_shape(), LOCKED)] {
        let mut app = in_thread(Rank::Member, open_shape());
        type_text(&mut app, "for later");
        start_edit(&mut app);
        type_text(&mut app, "changed");
        reshape(&mut app, shape);
        let toasts = app.chat.thread_admin.toasts;
        for count in 1..=2 {
            assert_eq!(patched(&save_edit(&mut app)), []);
            assert_eq!(edit_text(&app), Some("changed"));
            assert_eq!(app.chat.thread_admin.toast.as_deref(), Some(reason));
            assert_eq!(app.chat.thread_admin.toasts, toasts + count);
        }

        reshape(&mut app, open_shape());
        assert_eq!(patched(&save_edit(&mut app)), [Some("changed".to_owned())]);
        assert_eq!(edit_text(&app), None);
        assert_eq!(app.chat.composer.by_channel[&T1].text, "for later");
    }
}

/// The same under the token warning: accepting it sends nothing, and a blocked edit does not
/// ask.
#[test]
fn thread_blocked_under_the_token_warning_saves_nothing() {
    let token = format!("flx_{}", "A1b2".repeat(9));
    for (shape, reason) in [(closed_shape(), CLOSED), (locked_shape(), LOCKED)] {
        let mut app = in_thread(Rank::Member, open_shape());
        start_edit(&mut app);
        type_text(&mut app, &token);
        assert_eq!(patched(&save_edit(&mut app)), []);
        assert!(matches!(app.chat.confirm, Some(Confirm::AuthToken(_))));
        reshape(&mut app, shape);
        let toasts = app.chat.thread_admin.toasts;
        let effects = app.apply(user(UserAction::ConfirmAuthToken));
        assert_eq!(patched(&effects), []);
        assert_eq!(app.chat.confirm, None);
        assert_eq!(edit_text(&app), Some(token.as_str()));
        assert_eq!(app.chat.thread_admin.toast.as_deref(), Some(reason));
        assert_eq!(app.chat.thread_admin.toasts, toasts + 1);

        assert_eq!(patched(&save_edit(&mut app)), []);
        assert_eq!(app.chat.confirm, None, "blocked before the warning");

        // Open again: the used-up answer does not count, the warning comes back.
        reshape(&mut app, open_shape());
        assert_eq!(patched(&save_edit(&mut app)), []);
        assert!(matches!(app.chat.confirm, Some(Confirm::AuthToken(_))));
        let effects = app.apply(user(UserAction::ConfirmAuthToken));
        assert_eq!(patched(&effects), [Some(token.clone())]);
        assert_eq!(edit_text(&app), None);
    }
}

/// An emptied edit that keeps its attachments is an edit too; one that asks to delete, and an
/// unchanged one, send no edit and go on as before.
#[test]
fn emptied_and_unchanged_edits_in_a_blocked_thread() {
    let file = json!({"attachments": [{
        "id": "1554260000000000500", "filename": "a.png", "size": 3,
        "url": "https://media.example/a.png", "proxy_url": "https://media.example/a.png",
        "content_type": "image/png", "width": 1, "height": 1, "flags": 0
    }]});
    for keep in [true, false] {
        let mut app = app_as(Rank::Member);
        add_thread(&mut app, T1, TEXT, open_shape());
        load(&mut app, T1, vec![message(M1, T1, ME, file.clone())]);
        app.chat.settings.keep_attachments_on_empty_edit = keep;
        start_edit(&mut app);
        type_text(&mut app, "");
        reshape(&mut app, closed_shape());
        let toasts = app.chat.thread_admin.toasts;
        assert_eq!(patched(&save_edit(&mut app)), []);
        assert_eq!(edit_text(&app), Some(""));
        assert_eq!(app.chat.thread_admin.toasts, toasts + u64::from(keep));
        let asks = (!keep).then_some(Confirm::Delete {
            channel_id: T1,
            message_id: M1,
        });
        assert_eq!(app.chat.confirm, asks);
    }

    let mut app = in_thread(Rank::Member, open_shape());
    start_edit(&mut app);
    reshape(&mut app, closed_shape());
    let toasts = app.chat.thread_admin.toasts;
    assert_eq!(patched(&save_edit(&mut app)), []);
    assert_eq!(edit_text(&app), None);
    assert_eq!(app.chat.thread_admin.toasts, toasts);
}

#[test]
fn starter_message_present_deleted_loading() {
    let mut app = app_as(Rank::Owner);
    load(&mut app, TEXT, vec![message(M1, TEXT, ADA, json!({}))]);
    add_thread(&mut app, T1, TEXT, Shape::default());
    let starter = |id: Snowflake, reference: Snowflake, extra: Value| {
        let mut extra = extra;
        extra["type"] = json!(21);
        extra["content"] = json!("");
        extra["message_reference"] = json!({
            "channel_id": TEXT.to_string(),
            "message_id": reference.to_string(),
            "guild_id": GUILD.to_string(),
            "type": 0
        });
        message(id, T1, ADA, extra)
    };
    let present = starter(Snowflake(T1.0 + 1), M1, json!({}));
    let deleted = starter(Snowflake(T1.0 + 2), M2, json!({"referenced_message": null}));
    let absent = starter(Snowflake(T1.0 + 3), M9, json!({}));

    assert_eq!(
        thread_starter(&app, &message(M2, T1, ADA, json!({}))),
        None,
        "not a starter message"
    );

    let effects = load(
        &mut app,
        T1,
        vec![present.clone(), deleted.clone(), absent.clone()],
    );
    match thread_starter(&app, &present) {
        Some(StarterModel::Message(message)) => assert_eq!(message.id, M1),
        other => panic!("the parent's message, got {other:?}"),
    }
    assert_eq!(thread_starter(&app, &deleted), Some(StarterModel::Deleted));
    assert_eq!(thread_starter(&app, &absent), Some(StarterModel::Loading));
    let fetches: Vec<ApiRequest> = api_requests(&effects)
        .into_iter()
        .filter(|req| {
            matches!(
                req,
                ApiRequest::FetchMessages {
                    around: Some(_),
                    ..
                }
            )
        })
        .collect();
    assert_eq!(
        fetches.len(),
        1,
        "only the absent one is fetched: {fetches:?}"
    );
    assert!(matches!(
        fetches[0],
        ApiRequest::FetchMessages { channel_id, around: Some(around), .. }
            if channel_id == TEXT && around == M9
    ));

    // Fetched once only.
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        absent.clone(),
    ))));
    assert!(!api_requests(&effects).iter().any(|req| matches!(
        req,
        ApiRequest::FetchMessages {
            around: Some(_),
            ..
        }
    )));

    app.apply(CoreEvent::Api(ApiResult::MessagesAround {
        channel_id: TEXT,
        around: M9,
        items: vec![message(M9, TEXT, ADA, json!({"content": "the start"}))],
    }));
    match thread_starter(&app, &absent) {
        Some(StarterModel::Message(message)) => assert_eq!(message.content, "the start"),
        other => panic!("the fetched message, got {other:?}"),
    }

    // A message gone on the server: the page comes back without it.
    let gone = starter(Snowflake(T1.0 + 4), Snowflake(M9.0 + 1), json!({}));
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        gone.clone(),
    ))));
    app.apply(CoreEvent::Api(ApiResult::MessagesAround {
        channel_id: TEXT,
        around: Snowflake(M9.0 + 1),
        items: vec![],
    }));
    assert_eq!(thread_starter(&app, &gone), Some(StarterModel::Deleted));
}

#[test]
fn welcome_started_by_not_for_posts() {
    let mut app = app_as(Rank::Owner);
    add_thread(&mut app, T1, TEXT, Shape::default());
    add_thread(&mut app, POST, FORUM, Shape::default());

    let welcome = thread_welcome(&app, T1).expect("a welcome");
    assert_eq!(welcome.icon, ChannelIcon::Thread);
    assert_eq!(welcome.name, "thread 10");
    assert_eq!(
        welcome.started_by,
        Some(display_name(&app, Snowflake(ADA), Some(GUILD)))
    );

    let post = thread_welcome(&app, POST).expect("a welcome");
    assert_eq!(post.icon, ChannelIcon::Forum);
    assert_eq!(post.started_by, None);
}

#[test]
fn browser_tabs_private_only_with_manage_threads() {
    let mut app = app_as(Rank::Owner);
    add_thread(
        &mut app,
        T1,
        TEXT,
        Shape {
            joined: true,
            ..Shape::default()
        },
    );
    add_thread(&mut app, T2, TEXT, Shape::default());
    add_thread(
        &mut app,
        T3,
        TEXT,
        Shape {
            archived: true,
            ..Shape::default()
        },
    );
    app.apply(user(UserAction::OpenThreadBrowser(TEXT)));
    let model = thread_browser(&app).expect("the browser");
    assert_eq!(model.parent, TEXT);
    assert_eq!(
        model.tabs,
        vec![
            BrowserTab::Active,
            BrowserTab::Archived,
            BrowserTab::ArchivedPrivate
        ]
    );
    assert_eq!(model.tab, BrowserTab::Active);
    assert_eq!(
        model
            .joined
            .iter()
            .map(|row| row.thread_id)
            .collect::<Vec<_>>(),
        vec![T1]
    );
    assert_eq!(
        model
            .other
            .iter()
            .map(|row| row.thread_id)
            .collect::<Vec<_>>(),
        vec![T2],
        "active only"
    );
    assert_eq!(model.state, BrowserState::Ready);
    assert!(model.can_create);

    let effects = app.apply(user(UserAction::ThreadBrowser(ThreadBrowserAction::Tab(
        BrowserTab::ArchivedPrivate,
    ))));
    assert!(archived_requested(&effects, ArchivedKind::Private, None));
    assert_eq!(
        thread_browser(&app).map(|model| model.state),
        Some(BrowserState::Loading)
    );

    // An announcement parent has no private threads.
    app.apply(user(UserAction::OpenThreadBrowser(NEWS)));
    assert_eq!(
        thread_browser(&app).map(|model| model.tabs),
        Some(vec![BrowserTab::Active, BrowserTab::Archived])
    );
    // A forum has no thread browser.
    app.apply(user(UserAction::OpenThreadBrowser(FORUM)));
    assert_eq!(thread_browser(&app), None);

    let mut member = app_as(Rank::Member);
    member.apply(user(UserAction::OpenThreadBrowser(TEXT)));
    assert_eq!(
        thread_browser(&member).map(|model| model.tabs),
        Some(vec![BrowserTab::Active, BrowserTab::Archived])
    );
    let effects = member.apply(user(UserAction::ThreadBrowser(ThreadBrowserAction::Tab(
        BrowserTab::ArchivedPrivate,
    ))));
    assert!(api_requests(&effects).is_empty());
    assert_eq!(
        thread_browser(&member).map(|model| model.tab),
        Some(BrowserTab::Active)
    );
    member.apply(user(UserAction::CloseThreadBrowser));
    assert_eq!(thread_browser(&member), None);
}

fn archived_page(threads: Vec<Value>, has_more: bool) -> ArchivedThreads {
    serde_json::from_value(json!({"threads": threads, "members": [], "has_more": has_more}))
        .expect("archived page")
}

fn search_page(threads: Vec<Value>, has_more: bool) -> ThreadSearchResponse {
    let results: ThreadSearchResults = serde_json::from_value(json!({
        "threads": threads,
        "members": [],
        "has_more": has_more,
        "total_results": 30
    }))
    .expect("search page");
    ThreadSearchResponse::Results(results)
}

#[test]
fn browser_search_and_load_more() {
    let mut app = app_as(Rank::Owner);
    app.apply(user(UserAction::OpenThreadBrowser(TEXT)));
    let effects = app.apply(user(UserAction::ThreadBrowser(ThreadBrowserAction::Tab(
        BrowserTab::Archived,
    ))));
    assert!(archived_requested(&effects, ArchivedKind::Public, None));
    let archived = Shape {
        archived: true,
        ..Shape::default()
    };
    let first = thread_json(T1, TEXT, archived);
    let stamp: Timestamp =
        serde_json::from_value(first["thread_metadata"]["archive_timestamp"].clone())
            .expect("timestamp");
    app.apply(CoreEvent::Api(ApiResult::ArchivedThreads {
        channel_id: TEXT,
        kind: ArchivedKind::Public,
        page: archived_page(vec![first], true),
    }));
    let model = thread_browser(&app).expect("the browser");
    assert_eq!(model.state, BrowserState::Ready);
    assert_eq!(
        model
            .other
            .iter()
            .map(|row| row.thread_id)
            .collect::<Vec<_>>(),
        vec![T1]
    );
    assert_eq!(model.other[0].message_count, 3);
    assert!(model.can_load_more);

    let effects = app.apply(user(UserAction::ThreadBrowser(
        ThreadBrowserAction::LoadMore,
    )));
    assert!(archived_requested(
        &effects,
        ArchivedKind::Public,
        Some(ArchivedBefore::Archived(stamp))
    ));
    app.apply(CoreEvent::Api(ApiResult::ArchivedThreads {
        channel_id: TEXT,
        kind: ArchivedKind::Public,
        page: archived_page(vec![thread_json(T2, TEXT, archived)], false),
    }));
    let model = thread_browser(&app).expect("the browser");
    assert_eq!(model.other.len(), 2);
    assert!(!model.can_load_more);

    // Searching is debounced 300 ms, archived threads only on this tab.
    let effects = app.apply(user(UserAction::ThreadBrowser(
        ThreadBrowserAction::Search("feed".to_owned()),
    )));
    assert!(api_requests(&effects).is_empty());
    let scheduled = timers(&effects);
    assert_eq!(scheduled.len(), 1);
    assert_eq!(scheduled[0].1, Duration::from_millis(300));
    assert_eq!(
        thread_browser(&app).map(|model| model.state),
        Some(BrowserState::Loading)
    );
    let effects = app.apply(CoreEvent::Timer(scheduled[0].0));
    let query = api_requests(&effects)
        .into_iter()
        .find_map(|req| match req {
            ApiRequest::SearchThreads { channel_id, query } if channel_id == TEXT => Some(query),
            _ => None,
        })
        .expect("a search");
    assert_eq!(query.name.as_deref(), Some("feed"));
    assert_eq!(query.archived, Some(true));
    assert_eq!(query.sort_by, ThreadSortBy::Relevance);
    assert_eq!(query.limit, 25);
    assert_eq!(query.offset, 0);

    // The index is being built: indexing, then again.
    let effects = app.apply(CoreEvent::Api(ApiResult::ThreadSearch {
        channel_id: TEXT,
        query: query.clone(),
        response: ThreadSearchResponse::NotReady { retry_after_s: 2.0 },
    }));
    assert_eq!(
        thread_browser(&app).map(|model| model.state),
        Some(BrowserState::Indexing)
    );
    let retry = timers(&effects);
    assert_eq!(retry.len(), 1);
    assert_eq!(retry[0].1, Duration::from_secs(2));
    let effects = app.apply(CoreEvent::Timer(retry[0].0));
    assert!(
        api_requests(&effects)
            .iter()
            .any(|req| matches!(req, ApiRequest::SearchThreads { .. }))
    );

    app.apply(CoreEvent::Api(ApiResult::ThreadSearch {
        channel_id: TEXT,
        query: query.clone(),
        response: search_page(vec![thread_json(T3, TEXT, archived)], true),
    }));
    let model = thread_browser(&app).expect("the browser");
    assert_eq!(model.state, BrowserState::Ready);
    assert_eq!(
        model
            .other
            .iter()
            .map(|row| row.thread_id)
            .collect::<Vec<_>>(),
        vec![T3]
    );
    assert!(model.can_load_more);
    let effects = app.apply(user(UserAction::ThreadBrowser(
        ThreadBrowserAction::LoadMore,
    )));
    let next = api_requests(&effects)
        .into_iter()
        .find_map(|req| match req {
            ApiRequest::SearchThreads { query, .. } => Some(query),
            _ => None,
        })
        .expect("the next page");
    assert_eq!(next.offset, 25);
    app.apply(CoreEvent::Api(ApiResult::ThreadSearch {
        channel_id: TEXT,
        query: next,
        response: search_page(vec![], false),
    }));
    let model = thread_browser(&app).expect("the browser");
    assert_eq!(model.other.len(), 1);
    assert!(!model.can_load_more);

    // An answer to an older search is dropped; no match is "EmptySearch".
    app.apply(user(UserAction::ThreadBrowser(
        ThreadBrowserAction::Search("nothing".to_owned()),
    )));
    app.apply(CoreEvent::Api(ApiResult::ThreadSearch {
        channel_id: TEXT,
        query,
        response: search_page(vec![thread_json(T3, TEXT, archived)], false),
    }));
    assert_eq!(
        thread_browser(&app).map(|model| model.state),
        Some(BrowserState::Loading)
    );

    // Clearing the search shows the archived list again.
    app.apply(user(UserAction::ThreadBrowser(
        ThreadBrowserAction::Search(String::new()),
    )));
    let model = thread_browser(&app).expect("the browser");
    assert_eq!(model.other.len(), 2);
    assert_eq!(model.query, "");
}

#[test]
fn menu_items_by_permission() {
    use ThreadMenuAction as A;
    let mut app = app_as(Rank::Owner);
    add_thread(
        &mut app,
        T1,
        TEXT,
        Shape {
            joined: true,
            ..Shape::default()
        },
    );
    let items = menu_actions(&app, T1);
    for expected in [
        A::Open,
        A::OpenFullView,
        A::Mute,
        A::Notifications(None),
        A::Edit,
        A::Close,
        A::Lock,
        A::Leave,
        A::Delete,
        A::CopyLink,
        A::CopyId,
    ] {
        assert!(items.contains(&expected), "{expected:?} in {items:?}");
    }
    assert!(!items.contains(&A::Join));
    assert!(!items.contains(&A::Reopen));
    let menu = thread_menu(&app, T1);
    assert!(
        menu.iter()
            .find(|item| item.action == A::Delete)
            .is_some_and(|item| item.danger)
    );
    assert!(
        menu.iter()
            .find(|item| item.action == A::Leave)
            .is_some_and(|item| !item.danger),
        "leaving a public thread is not red"
    );

    // A member in someone else's thread: join, nothing to manage.
    let mut member = app_as(Rank::Member);
    add_thread(&mut member, T1, TEXT, Shape::default());
    let items = menu_actions(&member, T1);
    assert!(items.contains(&A::Join));
    for absent in [A::Edit, A::Close, A::Lock, A::Delete, A::Mute, A::Leave] {
        assert!(!items.contains(&absent), "{absent:?} not in {items:?}");
    }

    // The thread's owner edits and closes it, but does not lock or delete it.
    add_thread(
        &mut member,
        T2,
        TEXT,
        Shape {
            mine: true,
            joined: true,
            ..Shape::default()
        },
    );
    let items = menu_actions(&member, T2);
    assert!(items.contains(&A::Edit));
    assert!(items.contains(&A::Close));
    assert!(!items.contains(&A::Lock));
    assert!(!items.contains(&A::Delete));

    // Archived and locked, as a moderator: open again and unlock; no leaving.
    add_thread(
        &mut app,
        T3,
        TEXT,
        Shape {
            archived: true,
            locked: true,
            joined: true,
            ..Shape::default()
        },
    );
    let items = menu_actions(&app, T3);
    assert!(items.contains(&A::Reopen));
    assert!(items.contains(&A::Unlock));
    assert!(!items.contains(&A::Leave));
    assert!(!items.contains(&A::Close));

    // The open thread is not offered again.
    app.apply(user(UserAction::SelectChannel(T1)));
    let items = menu_actions(&app, T1);
    assert!(!items.contains(&A::Open));
    assert!(!items.contains(&A::OpenFullView));
}

#[test]
fn close_reopen_lock_unlock_patch() {
    let mut app = app_as(Rank::Owner);
    add_thread(&mut app, T1, TEXT, Shape::default());
    add_thread(
        &mut app,
        T2,
        TEXT,
        Shape {
            archived: true,
            ..Shape::default()
        },
    );
    let edit = |app: &mut App, thread_id, edit| {
        edits(&app.apply(user(UserAction::EditThread { thread_id, edit })))
    };
    assert_eq!(
        edit(&mut app, T1, ThreadEdit::Close),
        vec![EditThreadRequest {
            archived: Some(true),
            ..EditThreadRequest::default()
        }]
    );
    assert_eq!(
        edit(&mut app, T2, ThreadEdit::Reopen),
        vec![EditThreadRequest {
            archived: Some(false),
            ..EditThreadRequest::default()
        }]
    );
    assert_eq!(
        edit(&mut app, T1, ThreadEdit::Lock),
        vec![EditThreadRequest {
            locked: Some(true),
            ..EditThreadRequest::default()
        }]
    );
    assert_eq!(
        edit(&mut app, T2, ThreadEdit::Lock),
        vec![EditThreadRequest {
            archived: Some(false),
            locked: Some(true),
            ..EditThreadRequest::default()
        }],
        "an archived thread is opened again to lock it"
    );
    assert_eq!(edit(&mut app, T1, ThreadEdit::Unlock), vec![], "not locked");
    add_thread(
        &mut app,
        T3,
        TEXT,
        Shape {
            locked: true,
            ..Shape::default()
        },
    );
    assert_eq!(
        edit(&mut app, T3, ThreadEdit::Unlock),
        vec![EditThreadRequest {
            locked: Some(false),
            ..EditThreadRequest::default()
        }]
    );
    assert_eq!(
        edit(&mut app, T1, ThreadEdit::Reopen),
        vec![],
        "not archived"
    );
    assert_eq!(
        edit(
            &mut app,
            T1,
            ThreadEdit::Settings(EditThreadRequest {
                name: Some("renamed".to_owned()),
                invitable: Some(false),
                rate_limit_per_user: Some(10),
                ..EditThreadRequest::default()
            })
        ),
        vec![EditThreadRequest {
            name: Some("renamed".to_owned()),
            rate_limit_per_user: Some(10),
            ..EditThreadRequest::default()
        }],
        "invitable is for private threads only"
    );

    // A member may not close or lock someone else's thread.
    let mut member = app_as(Rank::Member);
    add_thread(&mut member, T1, TEXT, Shape::default());
    assert_eq!(edit(&mut member, T1, ThreadEdit::Close), vec![]);
    assert_eq!(edit(&mut member, T1, ThreadEdit::Lock), vec![]);
    // Their own: yes, but no slowmode.
    add_thread(
        &mut member,
        T2,
        TEXT,
        Shape {
            mine: true,
            ..Shape::default()
        },
    );
    assert_eq!(edit(&mut member, T2, ThreadEdit::Close).len(), 1);
    assert_eq!(
        edit(
            &mut member,
            T2,
            ThreadEdit::Settings(EditThreadRequest {
                rate_limit_per_user: Some(10),
                ..EditThreadRequest::default()
            })
        ),
        vec![]
    );
}

#[test]
fn delete_thread_confirms() {
    let mut app = app_as(Rank::Owner);
    add_thread(&mut app, T1, TEXT, Shape::default());
    let effects = app.apply(user(UserAction::DeleteThread {
        thread_id: T1,
        confirmed: false,
    }));
    assert!(api_requests(&effects).is_empty());
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::DeleteThread { thread_id: T1 })
    );
    app.apply(user(UserAction::CloseConfirm));
    assert_eq!(app.chat.confirm, None);

    let effects = app.apply(user(UserAction::DeleteThread {
        thread_id: T1,
        confirmed: true,
    }));
    assert!(matches!(only(&effects), ApiRequest::DeleteChannel { id } if id == T1));
    let toasts = app.chat.thread_admin.toasts;
    app.apply(CoreEvent::Api(ApiResult::ChannelDeleted { id: T1 }));
    assert_eq!(app.chat.thread_admin.toast.as_deref(), Some(THREAD_DELETED));
    // One toast put up, which the screen shows (#1552).
    assert_eq!(app.chat.thread_admin.toasts, toasts + 1);

    let mut member = app_as(Rank::Member);
    add_thread(
        &mut member,
        T1,
        TEXT,
        Shape {
            mine: true,
            ..Shape::default()
        },
    );
    let effects = member.apply(user(UserAction::DeleteThread {
        thread_id: T1,
        confirmed: true,
    }));
    assert!(api_requests(&effects).is_empty(), "MANAGE_THREADS only");
    assert_eq!(member.chat.confirm, None);
}

#[test]
fn leave_private_confirms() {
    let mut app = app_as(Rank::Owner);
    add_thread(
        &mut app,
        T1,
        TEXT,
        Shape {
            private: true,
            joined: true,
            ..Shape::default()
        },
    );
    add_thread(
        &mut app,
        T2,
        TEXT,
        Shape {
            joined: true,
            ..Shape::default()
        },
    );
    let effects = app.apply(user(UserAction::LeaveThread {
        thread_id: T1,
        confirmed: false,
    }));
    assert!(api_requests(&effects).is_empty());
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::LeaveThread { thread_id: T1 })
    );
    let effects = app.apply(user(UserAction::LeaveThread {
        thread_id: T1,
        confirmed: true,
    }));
    assert!(matches!(only(&effects), ApiRequest::LeaveThread { thread_id } if thread_id == T1));
    assert_eq!(app.chat.confirm, None);
    let menu = thread_menu(&app, T1);
    assert!(
        menu.iter()
            .find(|item| item.action == ThreadMenuAction::Leave)
            .is_some_and(|item| item.danger),
        "leaving a private thread is red"
    );

    // A public thread is left at once.
    let effects = app.apply(user(UserAction::LeaveThread {
        thread_id: T2,
        confirmed: false,
    }));
    assert!(matches!(only(&effects), ApiRequest::LeaveThread { thread_id } if thread_id == T2));
    assert_eq!(app.chat.confirm, None);
}

#[test]
fn archived_thread_cannot_join_or_leave() {
    let mut app = app_as(Rank::Owner);
    add_thread(&mut app, T1, TEXT, Shape::default());
    add_thread(
        &mut app,
        T2,
        TEXT,
        Shape {
            archived: true,
            ..Shape::default()
        },
    );
    add_thread(
        &mut app,
        T3,
        TEXT,
        Shape {
            archived: true,
            joined: true,
            ..Shape::default()
        },
    );
    assert!(matches!(
        only(&app.apply(user(UserAction::JoinThread(T1)))),
        ApiRequest::JoinThread { thread_id } if thread_id == T1
    ));
    assert!(api_requests(&app.apply(user(UserAction::JoinThread(T2)))).is_empty());
    assert!(
        api_requests(&app.apply(user(UserAction::LeaveThread {
            thread_id: T3,
            confirmed: true,
        })))
        .is_empty()
    );
    // Not a member: nothing to leave.
    assert!(
        api_requests(&app.apply(user(UserAction::LeaveThread {
            thread_id: T1,
            confirmed: true,
        })))
        .is_empty()
    );

    // A locked thread is joined by moderators only.
    let mut member = app_as(Rank::Member);
    add_thread(
        &mut member,
        T1,
        TEXT,
        Shape {
            locked: true,
            ..Shape::default()
        },
    );
    assert!(api_requests(&member.apply(user(UserAction::JoinThread(T1)))).is_empty());
}

#[test]
fn notification_level_flags_exactly_one() {
    let mut app = app_as(Rank::Owner);
    add_thread(
        &mut app,
        T1,
        TEXT,
        Shape {
            joined: true,
            ..Shape::default()
        },
    );
    add_thread(&mut app, T2, TEXT, Shape::default());
    for (level, flag) in [
        (ThreadNotifyLevel::AllMessages, 2),
        (ThreadNotifyLevel::OnlyMentions, 4),
        (ThreadNotifyLevel::NoMessages, 8),
    ] {
        let requests = api_requests(&app.apply(user(UserAction::SetThreadNotifications {
            thread_id: T1,
            level,
        })));
        let [ApiRequest::PatchThreadMemberSettings { thread_id, patch }] = requests.as_slice()
        else {
            panic!("one settings patch, got {requests:?}");
        };
        assert_eq!(*thread_id, T1);
        let flags = patch.flags.expect("flags");
        assert_eq!(flags, flag);
        assert_eq!((flags & 0b1110).count_ones(), 1);
        assert_eq!(patch.muted, None);
    }
    assert!(
        api_requests(&app.apply(user(UserAction::SetThreadNotifications {
            thread_id: T2,
            level: ThreadNotifyLevel::AllMessages,
        })))
        .is_empty(),
        "not a member"
    );

    let requests = api_requests(&app.apply(user(UserAction::MuteThread {
        thread_id: T1,
        muted: true,
    })));
    let [ApiRequest::PatchThreadMemberSettings { patch, .. }] = requests.as_slice() else {
        panic!("one settings patch, got {requests:?}");
    };
    assert_eq!(patch.muted, Some(true));
    assert_eq!(patch.mute_config, Some(None));
    assert_eq!(patch.flags, None);
}

#[test]
fn member_list_update_rows() {
    let mut app = app_as(Rank::Owner);
    add_thread(&mut app, T1, TEXT, Shape::default());
    assert!(thread_members(&app, T1).is_empty());

    let mut frame: Value = serde_json::from_str(MEMBER_LIST).expect("member list fixture");
    frame["d"]["guild_id"] = json!(GUILD.to_string());
    frame["d"]["thread_id"] = json!(T1.to_string());
    let charles = Snowflake(1_533_492_756_723_935_786);
    let other = Snowflake(1_533_771_692_336_222_210);
    app.apply(gateway("THREAD_MEMBER_LIST_UPDATE", frame["d"].clone()));
    let rows: Vec<MemberRow> = thread_members(&app, T1);
    assert_eq!(rows.len(), 2);
    let charles_row = rows
        .iter()
        .find(|row| row.user_id == charles)
        .expect("charles");
    assert_eq!(charles_row.name, "Charles");
    assert_eq!(charles_row.status, UserStatus::Online);
    assert!(!charles_row.owner);
    assert!(charles_row.removable, "the guild owner moderates");
    let other_row = rows.iter().find(|row| row.user_id == other).expect("other");
    assert_eq!(other_row.status, UserStatus::Offline);
    let names: Vec<String> = rows.iter().map(|row| row.name.to_lowercase()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted, "by name");

    // A newer list replaces the old one; the thread's deletion forgets it.
    frame["d"]["members"] = json!([frame["d"]["members"][0].clone()]);
    app.apply(gateway("THREAD_MEMBER_LIST_UPDATE", frame["d"].clone()));
    assert_eq!(thread_members(&app, T1).len(), 1);
    app.apply(gateway(
        "THREAD_DELETE",
        json!({"id": T1.to_string(), "guild_id": GUILD.to_string(), "parent_id": TEXT.to_string(), "type": 11}),
    ));
    assert!(thread_members(&app, T1).is_empty());

    // A member cannot remove anyone from a public thread.
    let mut member = app_as(Rank::Member);
    add_thread(&mut member, T1, TEXT, Shape::default());
    member.apply(gateway("THREAD_MEMBER_LIST_UPDATE", frame["d"].clone()));
    assert!(thread_members(&member, T1).iter().all(|row| !row.removable));
    assert!(
        api_requests(&member.apply(user(UserAction::RemoveThreadMember {
            thread_id: T1,
            user_id: charles,
        })))
        .is_empty()
    );
    assert!(matches!(
        only(&app_remove(charles)),
        ApiRequest::RemoveThreadMember { thread_id, user_id } if thread_id == T1 && user_id == charles
    ));
}

fn app_remove(user_id: Snowflake) -> Vec<Effect> {
    let mut app = app_as(Rank::Moderator);
    add_thread(&mut app, T1, TEXT, Shape::default());
    app.apply(user(UserAction::RemoveThreadMember {
        thread_id: T1,
        user_id,
    }))
}

#[test]
fn purge_notes_confirm_and_toast() {
    let mut app = app_with(Rank::Owner, true);
    let effects = app.apply(user(UserAction::PurgeNotes { confirmed: false }));
    assert!(api_requests(&effects).is_empty());
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::PurgeNotes {
            channel_id: Snowflake(ME)
        })
    );
    let effects = app.apply(user(UserAction::PurgeNotes { confirmed: true }));
    assert!(matches!(
        only(&effects),
        ApiRequest::PurgeNotes { channel_id } if channel_id == Snowflake(ME)
    ));
    assert_eq!(app.chat.confirm, None);
    let purged: PurgeResult = serde_json::from_str(PURGE_NOTES).expect("purge fixture");
    app.apply(CoreEvent::Api(ApiResult::NotesPurged(purged)));
    assert_eq!(
        app.chat.thread_admin.toast.as_deref(),
        Some("Purged 14 messages from personal notes")
    );
    assert_eq!(purge_toast(1), "Purged 1 message from personal notes");
    assert_eq!(purge_toast(0), "Personal notes were already empty");
    app.apply(CoreEvent::Api(ApiResult::NotesPurged(PurgeResult {
        deleted_count: 0,
    })));
    assert_eq!(
        app.chat.thread_admin.toast.as_deref(),
        Some("Personal notes were already empty")
    );

    // Without a notes channel there is nothing to purge.
    let mut app = app_as(Rank::Owner);
    let effects = app.apply(user(UserAction::PurgeNotes { confirmed: true }));
    assert!(api_requests(&effects).is_empty());
    assert_eq!(app.chat.confirm, None);
}

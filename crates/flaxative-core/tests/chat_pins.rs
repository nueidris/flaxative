//! The pins popout and the inbox (Text chat plan, Task 15; spec §3.7 and §6.2 "Message
//! actions"): pins paged by `pinned_at`, `CHANNEL_PINS_UPDATE`, the pins ack, bookmarks with
//! their limit, recent mentions.

use std::time::Duration;

use flaxative_core::chat::{InboxRefusal, InboxTab, PINS_PAGE_SIZE, limits};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    UserAction,
};
use fluxer_proto::models::{MentionsQuery, PinsPage, PinsQuery, SavedMessage};
use fluxer_proto::{
    GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, Timestamp, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const PINS_PAGE: &str = include_str!("../../../fixtures/rest/pins_page.json");
const SAVED_MESSAGES: &str = include_str!("../../../fixtures/rest/saved_messages.json");
const MENTIONS: &str = include_str!("../../../fixtures/rest/mentions.json");
const CHANNEL_PINS_UPDATE: &str =
    include_str!("../../../fixtures/gateway/channel_pins_update.json");
const SAVED_MESSAGE_CREATE: &str =
    include_str!("../../../fixtures/gateway/saved_message_create.json");
const SAVED_MESSAGE_DELETE: &str =
    include_str!("../../../fixtures/gateway/saved_message_delete.json");
const RECENT_MENTION_DELETE: &str =
    include_str!("../../../fixtures/gateway/recent_mention_delete.json");

const ME: u64 = 1_554_240_000_000_000_001;
const ADA: u64 = 1_554_240_000_000_000_002;
/// Guild text channel of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// The message of `SAVED_MESSAGE_CREATE` / `SAVED_MESSAGE_DELETE`.
const SAVED: Snowflake = Snowflake(1_554_250_000_000_000_002);

fn ready() -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn app() -> App {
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
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn dispatch(fixture: &str) -> CoreEvent {
    let frame: Value = serde_json::from_str(fixture).expect("gateway fixture");
    let name = frame["t"].as_str().expect("dispatch name");
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("dispatch"))
}

fn message(id: Snowflake, channel: Snowflake, author: u64) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {"id": author.to_string(), "username": "someone", "discriminator": "0000"},
        "type": 0,
        "content": "words",
        "timestamp": "2026-11-12T10:00:00.000Z",
    }))
    .expect("message")
}

fn timestamp(text: &str) -> Timestamp {
    serde_json::from_value(json!(text)).expect("timestamp")
}

/// A page of pins of `TEXT`, `pinned_at` one minute apart counting down from `newest`.
fn pins(first_id: u64, count: u64, newest_minute: u64, has_more: bool) -> PinsPage {
    let items: Vec<Value> = (0..count)
        .map(|n| {
            json!({
                "message": message(Snowflake(first_id + n), TEXT, ADA),
                "pinned_at": format!("2026-11-12T09:{:02}:00.000Z", newest_minute - n),
            })
        })
        .collect();
    serde_json::from_value(json!({"items": items, "has_more": has_more})).expect("pins page")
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

fn fetch_pins(effects: &[Effect]) -> Vec<(Snowflake, PinsQuery)> {
    api_requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::FetchPins { channel_id, query } => Some((channel_id, query)),
            _ => None,
        })
        .collect()
}

#[test]
fn pins_paging_by_timestamp() {
    let mut app = app();
    assert_eq!(PINS_PAGE_SIZE, 25);

    // Opening the popout fetches the newest page.
    let effects = app.apply(user(UserAction::OpenPins(TEXT)));
    assert_eq!(app.chat.pins.open, Some(TEXT));
    assert_eq!(
        fetch_pins(&effects),
        [(
            TEXT,
            PinsQuery {
                limit: 25,
                before: None
            }
        )]
    );
    // Not twice while it is on its way.
    assert!(fetch_pins(&app.apply(user(UserAction::LoadMorePins))).is_empty());

    // The server's page (shaped like `ChannelPinsResponse`).
    let first: PinsPage = serde_json::from_str(PINS_PAGE).expect("pins fixture");
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: TEXT,
        before: None,
        page: first.clone(),
    }));
    let list = &app.chat.pins.by_channel[&TEXT];
    assert_eq!(list.items, first.items);
    assert!(list.has_more);
    assert!(list.loading.is_none());

    // The next page is asked for before the oldest `pinned_at` shown.
    let oldest = first.items.last().expect("a pin").pinned_at;
    let effects = app.apply(user(UserAction::LoadMorePins));
    assert_eq!(
        fetch_pins(&effects),
        [(
            TEXT,
            PinsQuery {
                limit: 25,
                before: Some(oldest)
            }
        )]
    );
    // An answer for another cursor is dropped.
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: TEXT,
        before: Some(timestamp("2020-01-01T00:00:00.000Z")),
        page: pins(1_554_260_000_000_000_900, 1, 1, true),
    }));
    assert_eq!(app.chat.pins.by_channel[&TEXT].items.len(), 1);

    let second = pins(1_554_260_000_000_000_001, 2, 30, false);
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: TEXT,
        before: Some(oldest),
        page: second.clone(),
    }));
    let list = &app.chat.pins.by_channel[&TEXT];
    assert_eq!(list.items.len(), 3);
    assert_eq!(list.items[1..], second.items[..]);
    assert!(!list.has_more);
    // The end: nothing more to load.
    assert!(app.apply(user(UserAction::LoadMorePins)).is_empty());

    // Closing keeps the list; reopening shows it without asking again.
    app.apply(user(UserAction::ClosePins));
    assert!(app.chat.pins.open.is_none());
    assert!(fetch_pins(&app.apply(user(UserAction::OpenPins(TEXT)))).is_empty());
    assert_eq!(app.chat.pins.by_channel[&TEXT].items.len(), 3);

    // A failed page can be asked for again.
    let effects = app.apply(user(UserAction::OpenPins(STAFF)));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::FetchPins { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("fetch");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("down".to_owned()),
    });
    assert!(
        app.chat
            .pins
            .by_channel
            .get(&STAFF)
            .is_none_or(|list| list.loading.is_none())
    );
    app.apply(user(UserAction::ClosePins));
    assert_eq!(
        fetch_pins(&app.apply(user(UserAction::OpenPins(STAFF)))).len(),
        1
    );
}

#[test]
fn pins_update_event() {
    let mut app = app();
    assert_eq!(app.channels.by_id[&TEXT].last_pin_timestamp, None);

    // The channel learns its newest pin.
    let pinned_at = timestamp("2026-11-12T09:41:00.000Z");
    let effects = app.apply(dispatch(CHANNEL_PINS_UPDATE));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(
        app.channels.by_id[&TEXT].last_pin_timestamp,
        Some(pinned_at)
    );

    // Opening the popout fetches and acks the pins (they are newer than the read state's).
    let effects = app.apply(user(UserAction::OpenPins(TEXT)));
    let requests = api_requests(&effects);
    assert!(
        requests
            .iter()
            .any(|req| matches!(req, ApiRequest::AckPins { channel_id } if *channel_id == TEXT)),
        "{requests:?}"
    );
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: TEXT,
        before: None,
        page: pins(1_554_260_000_000_000_001, 2, 40, false),
    }));
    // Acked once.
    app.apply(user(UserAction::ClosePins));
    let effects = app.apply(user(UserAction::OpenPins(TEXT)));
    assert!(
        !api_requests(&effects)
            .iter()
            .any(|req| matches!(req, ApiRequest::AckPins { .. }))
    );

    // While the popout is open an update reloads the newest page.
    let effects = app.apply(dispatch(CHANNEL_PINS_UPDATE));
    assert_eq!(
        fetch_pins(&effects),
        [(
            TEXT,
            PinsQuery {
                limit: 25,
                before: None
            }
        )]
    );
    let fresh = pins(1_554_260_000_000_000_010, 1, 45, false);
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: TEXT,
        before: None,
        page: fresh.clone(),
    }));
    assert_eq!(app.chat.pins.by_channel[&TEXT].items, fresh.items);

    // An unpin answered by the server leaves the list at once.
    app.apply(CoreEvent::Api(ApiResult::Pinned {
        channel_id: TEXT,
        message_id: Snowflake(1_554_260_000_000_000_010),
        pinned: false,
    }));
    assert!(app.chat.pins.by_channel[&TEXT].items.is_empty());

    // Closed: an update drops what was loaded, so the next opening fetches.
    app.apply(user(UserAction::ClosePins));
    assert!(app.apply(dispatch(CHANNEL_PINS_UPDATE)).is_empty());
    assert!(!app.chat.pins.by_channel.contains_key(&TEXT));
    assert_eq!(
        fetch_pins(&app.apply(user(UserAction::OpenPins(TEXT)))).len(),
        1
    );

    // A deleted message leaves the pins too.
    app.apply(CoreEvent::Api(ApiResult::Pins {
        channel_id: TEXT,
        before: None,
        page: pins(1_554_260_000_000_000_020, 2, 50, false),
    }));
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageDelete {
        id: Snowflake(1_554_260_000_000_000_020),
        channel_id: TEXT,
        guild_id: None,
    }));
    assert_eq!(app.chat.pins.by_channel[&TEXT].items.len(), 1);
}

#[test]
fn bookmark_toggle_and_limit() {
    let mut app = app();

    // Not bookmarked: "Bookmark" saves it.
    let effects = app.apply(user(UserAction::ToggleBookmark {
        channel_id: TEXT,
        message_id: SAVED,
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::SaveMessage { channel_id, message_id }] if *channel_id == TEXT && *message_id == SAVED
    ));
    // The server confirms with `SAVED_MESSAGE_CREATE` (its `d` is the message).
    app.apply(dispatch(SAVED_MESSAGE_CREATE));
    assert_eq!(app.chat.inbox.bookmarks.len(), 1);
    assert_eq!(app.chat.inbox.bookmarks[0].message_id, SAVED);
    // The REST answer for the same save adds nothing twice.
    app.apply(CoreEvent::Api(ApiResult::Saved {
        message_id: SAVED,
        saved: true,
    }));
    assert_eq!(app.chat.inbox.bookmarks.len(), 1);

    // Bookmarked: the toggle removes it.
    let effects = app.apply(user(UserAction::ToggleBookmark {
        channel_id: TEXT,
        message_id: SAVED,
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::UnsaveMessage { message_id }] if *message_id == SAVED
    ));
    app.apply(dispatch(SAVED_MESSAGE_DELETE));
    assert!(app.chat.inbox.bookmarks.is_empty());

    // Opening the inbox fetches the bookmarks (pages of 50).
    let effects = app.apply(user(UserAction::OpenInbox(InboxTab::Bookmarks)));
    assert_eq!(app.chat.inbox.open, Some(InboxTab::Bookmarks));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::FetchSavedMessages {
            limit: 50,
            before: None
        }]
    ));
    let fixture: Vec<SavedMessage> = serde_json::from_str(SAVED_MESSAGES).expect("fixture");
    page(&mut app, only_request(&effects).0, fixture.clone());
    assert_eq!(app.chat.inbox.bookmarks, fixture);
    // Opened again: not fetched again.
    app.apply(user(UserAction::CloseInbox));
    assert!(app.chat.inbox.open.is_none());
    assert!(api_requests(&app.apply(user(UserAction::OpenInbox(InboxTab::Bookmarks)))).is_empty());

    // At the limit, a new bookmark is refused before asking the server.
    let max = limits(&app).max_bookmarks;
    let full: Vec<SavedMessage> = (0..u64::from(max))
        .map(|n| {
            SavedMessage::from_message(message(Snowflake(1_554_260_000_000_000_000 + n), TEXT, ADA))
        })
        .collect();
    app.chat.inbox.bookmarks = full;
    let new = Snowflake(1_554_270_000_000_000_000);
    let effects = app.apply(user(UserAction::ToggleBookmark {
        channel_id: TEXT,
        message_id: new,
    }));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(
        app.chat.inbox.refusal,
        Some(InboxRefusal::BookmarkLimit { max })
    );
    // Removing one is still possible, and clears the refusal.
    let effects = app.apply(user(UserAction::ToggleBookmark {
        channel_id: TEXT,
        message_id: Snowflake(1_554_260_000_000_000_000),
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::UnsaveMessage { .. }]
    ));
    assert!(app.chat.inbox.refusal.is_none());

    // The server's own refusal (`MAX_BOOKMARKS`) is shown the same way.
    app.chat.inbox.bookmarks.clear();
    let effects = app.apply(user(UserAction::ToggleBookmark {
        channel_id: TEXT,
        message_id: new,
    }));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::SaveMessage { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("save");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("MAX_BOOKMARKS".to_owned()),
            message: "Maximum number of bookmarks reached".to_owned(),
        },
    });
    assert_eq!(
        app.chat.inbox.refusal,
        Some(InboxRefusal::BookmarkLimit { max })
    );
    app.apply(user(UserAction::CloseInbox));
    assert!(app.chat.inbox.refusal.is_none());
}

#[test]
fn recent_mentions_tab() {
    let mut app = app();
    let effects = app.apply(user(UserAction::OpenInbox(InboxTab::Mentions)));
    assert_eq!(app.chat.inbox.open, Some(InboxTab::Mentions));
    // The original's query: 50, every filter at the server's default.
    assert_eq!(
        api_requests(&effects)
            .into_iter()
            .filter_map(|req| match req {
                ApiRequest::FetchRecentMentions(query) => Some(query),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [MentionsQuery {
            limit: 50,
            before: None,
            roles: None,
            everyone: None,
            guilds: None,
        }]
    );
    let mentions: Vec<Message> = serde_json::from_str(MENTIONS).expect("fixture");
    app.apply(CoreEvent::Api(ApiResult::RecentMentions(mentions.clone())));
    assert_eq!(app.chat.inbox.mentions, mentions);

    // `RECENT_MENTION_DELETE` takes one out.
    let gone = Snowflake(1_554_250_000_000_000_003);
    assert!(mentions.iter().any(|message| message.id == gone));
    app.apply(dispatch(RECENT_MENTION_DELETE));
    assert!(
        app.chat
            .inbox
            .mentions
            .iter()
            .all(|message| message.id != gone)
    );

    // Switching tabs fetches the other list once.
    let effects = app.apply(user(UserAction::OpenInbox(InboxTab::Bookmarks)));
    assert_eq!(api_requests(&effects).len(), 1);
    let effects = app.apply(user(UserAction::OpenInbox(InboxTab::Mentions)));
    assert!(api_requests(&effects).is_empty());

    // Logging out forgets it all.
    let _ = ME;
    app.apply(user(UserAction::Logout));
    assert!(app.chat.inbox.mentions.is_empty());
    assert!(app.chat.inbox.open.is_none());
}

/// The inbox's lists load page after page while the last page was full (`loadMore`, #395),
/// and a mention's X removes it at once and tells the server.
#[test]
fn inbox_pages_and_remove_mention() {
    let mut app = app();
    app.apply(user(UserAction::OpenInbox(InboxTab::Mentions)));
    // A full page of 50 mentions, ids 1..=50 newest first.
    let page = |from: u64| -> Vec<Message> {
        (0..50)
            .map(|at| message(Snowflake(1_554_260_000_000_000_000 - from - at), TEXT, ADA))
            .collect()
    };
    let first = page(0);
    app.apply(CoreEvent::Api(ApiResult::RecentMentions(first.clone())));
    assert!(app.chat.inbox.mentions_more);
    // The next page, before the last mention.
    let effects = app.apply(user(UserAction::LoadMoreInbox));
    let before = api_requests(&effects)
        .into_iter()
        .find_map(|req| match req {
            ApiRequest::FetchRecentMentions(query) => Some(query.before),
            _ => None,
        })
        .expect("a next page");
    assert_eq!(before, Some(first[49].id));
    // Once on its way, not again.
    assert!(api_requests(&app.apply(user(UserAction::LoadMoreInbox))).is_empty());
    let mut second = page(50);
    second.truncate(10);
    app.apply(CoreEvent::Api(ApiResult::RecentMentions(second.clone())));
    assert_eq!(app.chat.inbox.mentions.len(), 60);
    assert_eq!(app.chat.inbox.mentions[50].id, second[0].id);
    // A short page was the last.
    assert!(!app.chat.inbox.mentions_more);
    assert!(api_requests(&app.apply(user(UserAction::LoadMoreInbox))).is_empty());

    // "Remove mention".
    let gone = first[3].id;
    let effects = app.apply(user(UserAction::RemoveRecentMention(gone)));
    assert!(api_requests(&effects).iter().any(
        |req| matches!(req, ApiRequest::DeleteRecentMention { message_id } if *message_id == gone)
    ));
    assert!(
        app.chat
            .inbox
            .mentions
            .iter()
            .all(|message| message.id != gone)
    );
    // Not known: nothing asked.
    assert!(api_requests(&app.apply(user(UserAction::RemoveRecentMention(gone)))).is_empty());

    // Bookmarks: a full page asks for the next before the last bookmark's message.
    let (id, _) = only_request(&app.apply(user(UserAction::OpenInbox(InboxTab::Bookmarks))));
    let saved: Vec<SavedMessage> = (0..50)
        .map(|at| {
            SavedMessage::from_message(message(
                Snowflake(1_554_270_000_000_000_000 - at),
                TEXT,
                ADA,
            ))
        })
        .collect();
    app.apply(CoreEvent::Api(ApiResult::SavedMessages {
        id,
        items: saved.clone(),
    }));
    assert!(app.chat.inbox.bookmarks_more);
    let effects = app.apply(user(UserAction::LoadMoreInbox));
    assert!(api_requests(&effects).iter().any(|req| matches!(
        req,
        ApiRequest::FetchSavedMessages { before: Some(before), .. } if *before == saved[49].message_id
    )));
}

fn refresh(app: &mut App, message_id: Snowflake) -> Vec<Effect> {
    app.apply(user(UserAction::RefreshBookmark {
        channel_id: TEXT,
        message_id,
    }))
}

fn toggle(app: &mut App, message_id: Snowflake) -> Vec<Effect> {
    app.apply(user(UserAction::ToggleBookmark {
        channel_id: TEXT,
        message_id,
    }))
}

/// The one request `effects` make, and its id.
fn only_request(effects: &[Effect]) -> (EffectId, ApiRequest) {
    let requests: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req.clone())),
            _ => None,
        })
        .collect();
    let [request] = requests.as_slice() else {
        panic!("one request expected: {requests:?}");
    };
    request.clone()
}

/// Asks for the state of `SAVED` and returns the request's id.
fn begin_refresh(app: &mut App) -> EffectId {
    let (id, req) = only_request(&refresh(app, SAVED));
    assert!(
        matches!(req, ApiRequest::FetchSavedState { channel_id, message_id } if channel_id == TEXT && message_id == SAVED),
        "{req:?}"
    );
    id
}

fn answer(app: &mut App, id: EffectId, saved: Option<bool>) -> Vec<Effect> {
    app.apply(CoreEvent::Api(ApiResult::SavedState {
        id,
        message_id: SAVED,
        saved,
    }))
}

fn written(app: &mut App, saved: bool) {
    app.apply(CoreEvent::Api(ApiResult::Saved {
        message_id: SAVED,
        saved,
    }));
}

fn fail(app: &mut App, id: EffectId) {
    fail_with(app, id, CoreError::Network("down".to_owned()));
}

fn fail_with(app: &mut App, id: EffectId, error: CoreError) -> Vec<Effect> {
    app.apply(CoreEvent::EffectFailed { id, error })
}

fn refused(status: u16) -> CoreError {
    CoreError::Http {
        status,
        code: None,
        message: "no".to_owned(),
    }
}

/// Answers the bookmarks request `id`.
fn page(app: &mut App, id: EffectId, items: Vec<SavedMessage>) {
    app.apply(CoreEvent::Api(ApiResult::SavedMessages { id, items }));
}

fn bookmark(id: Snowflake) -> SavedMessage {
    SavedMessage::from_message(message(id, TEXT, ADA))
}

fn set_elapsed(app: &mut App, elapsed: Duration) {
    app.notif_settings.set_clock(Clock::Stepped {
        wall: timestamp("2026-11-12T10:00:00.000Z"),
        monotonic: elapsed,
    });
}

/// A bookmark made in an earlier session is known without opening the inbox (#9), and asked
/// for again only when it is stale.
#[test]
fn an_earlier_bookmark_is_asked_for_once_until_stale() {
    let mut app = app();
    set_elapsed(&mut app, Duration::ZERO);
    assert!(!app.chat.inbox.is_saved(SAVED));
    let id = begin_refresh(&mut app);
    // Shown again while the answer is on its way.
    assert!(refresh(&mut app, SAVED).is_empty());
    assert!(answer(&mut app, id, Some(true)).is_empty());
    assert!(app.chat.inbox.is_saved(SAVED));
    // The list is still the server's to give.
    assert!(app.chat.inbox.bookmarks.is_empty());
    assert!(!app.chat.inbox.bookmarks_loaded);

    set_elapsed(&mut app, Duration::from_mins(10));
    assert!(refresh(&mut app, SAVED).is_empty());
    set_elapsed(&mut app, Duration::from_mins(11));
    let id = begin_refresh(&mut app);
    assert!(app.chat.inbox.is_saved(SAVED), "shown while it is checked");
    answer(&mut app, id, Some(false));
    assert!(!app.chat.inbox.is_saved(SAVED));

    // Events may have been missed before a resume.
    assert!(refresh(&mut app, SAVED).is_empty());
    app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    let id = begin_refresh(&mut app);
    answer(&mut app, id, Some(true));

    // The menu's "Remove bookmark" removes it.
    let (_, req) = only_request(&toggle(&mut app, SAVED));
    assert!(matches!(req, ApiRequest::UnsaveMessage { message_id } if message_id == SAVED));
}

/// A read that failed says nothing of the message: what is known stands, the list is not
/// loaded for it, and it is asked for again after a while.
#[test]
fn a_failed_refresh_is_silent_and_put_off() {
    let limited = CoreError::RateLimited {
        retry_after: Duration::from_mins(2),
    };
    for (error, wait) in [
        (CoreError::Network("down".to_owned()), 30),
        (refused(403), 30),
        (refused(503), 30),
        (limited, 120),
    ] {
        let mut app = app();
        set_elapsed(&mut app, Duration::ZERO);
        let id = begin_refresh(&mut app);
        answer(&mut app, id, Some(true));
        app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
        let id = begin_refresh(&mut app);
        let effects = fail_with(&mut app, id, error.clone());
        assert!(api_requests(&effects).is_empty(), "{error}: {effects:?}");
        assert!(app.chat.inbox.is_saved(SAVED), "{error}");
        assert!(app.chat.thread_admin.toast.is_none());
        assert!(app.chat.inbox.refusal.is_none());

        set_elapsed(&mut app, Duration::from_secs(wait - 1));
        assert!(refresh(&mut app, SAVED).is_empty(), "{error}");
        set_elapsed(&mut app, Duration::from_secs(wait));
        let id = begin_refresh(&mut app);

        // Back online: at once.
        fail(&mut app, id);
        app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
        begin_refresh(&mut app);
    }
}

/// A server that refuses the question is not asked again each time; the list tells instead.
#[test]
fn a_refused_refresh_falls_back_to_the_list() {
    for status in [400, 404] {
        let mut app = app();
        set_elapsed(&mut app, Duration::ZERO);
        let id = begin_refresh(&mut app);
        let (list, req) = only_request(&fail_with(&mut app, id, refused(status)));
        assert!(matches!(
            req,
            ApiRequest::FetchSavedMessages { before: None, .. }
        ));
        page(&mut app, list, vec![bookmark(SAVED)]);
        assert!(app.chat.inbox.is_saved(SAVED));
        assert!(app.chat.thread_admin.toast.is_none());

        let other = Snowflake(SAVED.0 + 1);
        let (id, _) = only_request(&refresh(&mut app, other));
        let effects = fail_with(&mut app, id, refused(status));
        assert!(effects.is_empty(), "the list is loaded: {effects:?}");
        set_elapsed(&mut app, Duration::from_mins(10));
        assert!(refresh(&mut app, other).is_empty());
        set_elapsed(&mut app, Duration::from_mins(11));
        only_request(&refresh(&mut app, other));
    }
}

/// A refusal is not an answer: a bookmark known before it stays one.
#[test]
fn a_refused_refresh_keeps_the_known_state() {
    let mut app = app();
    let id = begin_refresh(&mut app);
    answer(&mut app, id, Some(true));
    app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    let id = begin_refresh(&mut app);
    let (list, _) = only_request(&fail_with(&mut app, id, refused(404)));
    page(&mut app, list, Vec::new());
    assert!(app.chat.inbox.is_saved(SAVED));
}

/// A server that does not send `saved`: the newest page of the list is loaded once.
#[test]
fn without_a_saved_state_the_list_tells() {
    let mut app = app();
    let id = begin_refresh(&mut app);
    let (list, req) = only_request(&answer(&mut app, id, None));
    assert!(matches!(
        req,
        ApiRequest::FetchSavedMessages { before: None, .. }
    ));
    page(&mut app, list, vec![bookmark(SAVED)]);
    assert!(app.chat.inbox.is_saved(SAVED));
    // The server is not asked again for what it does not tell.
    assert!(refresh(&mut app, SAVED).is_empty());

    let other = Snowflake(SAVED.0 + 1);
    let (id, _) = only_request(&refresh(&mut app, other));
    let effects = app.apply(CoreEvent::Api(ApiResult::SavedState {
        id,
        message_id: other,
        saved: None,
    }));
    assert!(effects.is_empty(), "the list is loaded: {effects:?}");
    assert!(!app.chat.inbox.is_saved(other));
}

/// An answer older than an event or a change does not undo it.
#[test]
fn a_late_answer_does_not_undo_a_newer_change() {
    let mut app = app();
    let id = begin_refresh(&mut app);
    app.apply(dispatch(SAVED_MESSAGE_CREATE));
    answer(&mut app, id, Some(false));
    assert!(app.chat.inbox.is_saved(SAVED));
    assert_eq!(app.chat.inbox.bookmarks.len(), 1);

    app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    let id = begin_refresh(&mut app);
    toggle(&mut app, SAVED);
    assert!(!app.chat.inbox.is_saved(SAVED), "shown at once");
    written(&mut app, false);
    answer(&mut app, id, Some(true));
    assert!(!app.chat.inbox.is_saved(SAVED));
    assert!(app.chat.inbox.bookmarks.is_empty());

    // Saved here, removed elsewhere before the answer to the save.
    toggle(&mut app, SAVED);
    app.apply(dispatch(SAVED_MESSAGE_DELETE));
    written(&mut app, true);
    assert!(!app.chat.inbox.is_saved(SAVED));
}

/// A change shows at once, is sent once, and is taken back with a toast when it fails.
#[test]
fn a_failed_change_is_taken_back() {
    let mut app = app();
    let (id, _) = only_request(&toggle(&mut app, SAVED));
    assert!(app.chat.inbox.is_saved(SAVED));
    assert!(toggle(&mut app, SAVED).is_empty(), "one change at a time");
    assert!(refresh(&mut app, SAVED).is_empty());
    fail(&mut app, id);
    assert!(!app.chat.inbox.is_saved(SAVED));
    assert_eq!(
        app.chat.thread_admin.toast.as_deref(),
        Some("Couldn't add the bookmark")
    );

    app.apply(dispatch(SAVED_MESSAGE_CREATE));
    let (id, _) = only_request(&toggle(&mut app, SAVED));
    assert!(!app.chat.inbox.is_saved(SAVED));
    fail(&mut app, id);
    assert!(app.chat.inbox.is_saved(SAVED));
    assert_eq!(app.chat.inbox.bookmarks.len(), 1);
    assert_eq!(
        app.chat.thread_admin.toast.as_deref(),
        Some("Couldn't remove the bookmark")
    );
}

/// What changed while the newest page was on its way is kept over the page.
#[test]
fn a_page_keeps_what_changed_since_it_was_asked_for() {
    let gone = Snowflake(SAVED.0 + 1);
    let old = Snowflake(SAVED.0 - 1);
    let mut app = app();
    let (id, _) = only_request(&app.apply(user(UserAction::OpenInbox(InboxTab::Bookmarks))));
    app.apply(dispatch(SAVED_MESSAGE_CREATE));
    app.apply(CoreEvent::Gateway(GatewayEvent::SavedMessageDelete {
        message_id: gone,
    }));
    page(&mut app, id, [gone, old].map(bookmark).into());
    let listed: Vec<_> = app
        .chat
        .inbox
        .bookmarks
        .iter()
        .map(|entry| entry.message_id)
        .collect();
    assert_eq!(listed, [SAVED, old]);
    assert!(app.chat.inbox.is_saved(old));
    assert!(!app.chat.inbox.is_saved(gone));
    assert!(refresh(&mut app, old).is_empty(), "the page told");
}

/// A new session starts over: the open list is loaded again and older answers are dropped.
#[test]
fn a_new_session_forgets_the_states() {
    let mut app = app();
    app.apply(user(UserAction::OpenInbox(InboxTab::Bookmarks)));
    app.apply(dispatch(SAVED_MESSAGE_CREATE));
    app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    let old = begin_refresh(&mut app);

    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    assert!(
        api_requests(&effects)
            .iter()
            .any(|req| matches!(req, ApiRequest::FetchSavedMessages { before: None, .. }))
    );
    assert!(!app.chat.inbox.is_saved(SAVED));
    answer(&mut app, old, Some(true));
    assert!(!app.chat.inbox.is_saved(SAVED));
    begin_refresh(&mut app);
}

/// The page asked for before a new session is not taken for the one asked for after it.
#[test]
fn a_page_of_the_last_session_is_dropped() {
    let mut app = app();
    let (old, _) = only_request(&app.apply(user(UserAction::OpenInbox(InboxTab::Bookmarks))));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    let new = app.chat.inbox.loading.expect("asked again");
    assert_ne!(old, new);

    page(&mut app, old, vec![bookmark(SAVED)]);
    assert!(!app.chat.inbox.is_saved(SAVED));
    assert_eq!(app.chat.inbox.loading, Some(new), "still waited for");
    let kept = Snowflake(SAVED.0 + 1);
    page(&mut app, new, vec![bookmark(kept)]);
    assert!(app.chat.inbox.is_saved(kept));
    assert!(!app.chat.inbox.is_saved(SAVED));
}

/// A page that arrives while a bookmark is being removed does not bring it back.
#[test]
fn a_page_during_a_change_does_not_undo_it() {
    let mut app = app();
    app.apply(dispatch(SAVED_MESSAGE_CREATE));
    let (id, _) = only_request(&app.apply(user(UserAction::OpenInbox(InboxTab::Bookmarks))));
    toggle(&mut app, SAVED);
    page(&mut app, id, vec![bookmark(SAVED)]);
    assert!(!app.chat.inbox.is_saved(SAVED));
    written(&mut app, false);
    assert!(!app.chat.inbox.is_saved(SAVED));
    assert!(app.chat.inbox.bookmarks.is_empty());
}

/// Logged out nothing is asked, and nothing of the last account reaches the next.
#[test]
fn logging_out_forgets_the_states() {
    let mut app = app();
    let id = begin_refresh(&mut app);
    answer(&mut app, id, Some(true));
    app.apply(CoreEvent::Gateway(GatewayEvent::Resumed));
    let late = begin_refresh(&mut app);

    app.apply(user(UserAction::Logout));
    assert!(!app.chat.inbox.is_saved(SAVED));
    assert!(api_requests(&refresh(&mut app, SAVED)).is_empty());
    answer(&mut app, late, Some(true));
    assert!(!app.chat.inbox.is_saved(SAVED));
}

mod favorites {
    use super::*;
    use flaxative_core::chat::favorites::{Action, Reply, Request, Source, copy};
    use fluxer_proto::Permissions;
    use fluxer_proto::models::favorites::{Item, Page, SearchPage};

    fn act(app: &mut App, action: Action) -> Vec<Effect> {
        app.apply(user(UserAction::Favorites(Box::new(action))))
    }

    fn reply(app: &mut App, id: EffectId, reply: Reply) -> Vec<Effect> {
        app.apply(CoreEvent::Api(ApiResult::Favorites {
            id,
            reply: Box::new(reply),
        }))
    }

    fn request(effects: Vec<Effect>) -> (EffectId, Request) {
        let mut requests = effects.into_iter().filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::Favorites(req),
            } => Some((id, *req)),
            _ => None,
        });
        let first = requests.next().expect("one Favorites effect");
        assert!(requests.next().is_none());
        first
    }

    fn open(app: &mut App) -> EffectId {
        let initial = app.apply(user(UserAction::OpenInbox(InboxTab::Bookmarks)));
        assert!(
            !api_requests(&initial)
                .iter()
                .any(|req| matches!(req, ApiRequest::Favorites(_)))
        );
        let (view, check) = request(act(app, Action::Open));
        assert!(matches!(check, Request::Check));
        view
    }

    fn loaded(app: &mut App) -> EffectId {
        let view = open(app);
        let (list, req) = request(reply(app, view, Reply::Ready(true)));
        assert!(matches!(
            req,
            Request::List {
                messages: false,
                cursor: None
            }
        ));
        reply(
            app,
            list,
            Reply::Page(Page {
                items: vec![],
                next_cursor: None,
            }),
        );
        view
    }

    fn item() -> Item {
        serde_json::from_value(
            json!({"id":"123","name":"First","kind":"link","tags":["a,b"],"status":"ready"}),
        )
        .expect("metadata")
    }

    #[test]
    fn unavailable_and_stale_checks_leave_bookmarks_intact() {
        let mut app = app();
        let first = open(&mut app);
        app.apply(user(UserAction::CloseInbox));
        let second = open(&mut app);
        assert!(api_requests(&reply(&mut app, first, Reply::Ready(true))).is_empty());
        assert!(app.chat.inbox.favorites.busy());
        fail_with(&mut app, second, refused(404));
        assert!(!app.chat.inbox.favorites.ready);
        assert!(!app.chat.inbox.favorites.notice.is_empty());
        assert_eq!(app.chat.inbox.open, Some(InboxTab::Bookmarks));
        assert!(api_requests(&act(&mut app, Action::List(true))).is_empty());
    }

    #[test]
    fn clipboard_limits_and_ready_reset_drop_pending_work() {
        let mut app = app();
        let view = loaded(&mut app);
        act(&mut app, Action::Links(view, "x".repeat(65537)));
        assert_eq!(app.chat.inbox.favorites.staged(), 0);
        let links = (0..101)
            .map(|n| format!("https://example.invalid/{n}"))
            .collect::<Vec<_>>()
            .join("\n");
        act(&mut app, Action::Links(view, links));
        assert_eq!(app.chat.inbox.favorites.staged(), 100);
        assert_eq!(app.chat.inbox.favorites.skipped, 1);
        let (id, _) = request(act(&mut app, Action::Import));
        app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
        assert!(app.chat.inbox.favorites.view.is_none());
        let effects = reply(&mut app, id, Reply::Item(item()));
        assert!(api_requests(&effects).is_empty());
        assert!(app.chat.inbox.favorites.items.is_empty());
    }

    #[test]
    fn clipboard_is_reviewed_deduplicated_and_serial_even_after_partial_failure() {
        let mut app = app();
        let view = loaded(&mut app);
        let input = "https://A.invalid https://a.invalid/ file:///tmp https://u:p@x.invalid https://b.invalid https://c.invalid";
        assert!(api_requests(&act(&mut app, Action::Links(view, input.into()))).is_empty());
        assert_eq!(app.chat.inbox.favorites.staged(), 3);
        assert_eq!(app.chat.inbox.favorites.skipped, 3);
        let (first, req) = request(act(&mut app, Action::Import));
        assert!(matches!(req,Request::Add(Source::Link(url)) if url=="https://a.invalid/"));
        assert!(api_requests(&act(&mut app, Action::Import)).is_empty());
        let (second, _) = request(fail_with(&mut app, first, refused(415)));
        act(&mut app, Action::Cancel);
        assert!(api_requests(&reply(&mut app, second, Reply::Item(item()))).is_empty());
        let library = &app.chat.inbox.favorites;
        assert_eq!(
            (
                library.saved,
                library.failed,
                library.skipped,
                library.staged()
            ),
            (1, 1, 4, 0)
        );
    }

    #[test]
    fn file_stage_ignores_stale_picker_and_rejects_duplicates_and_non_media() {
        let mut app = app();
        let old = loaded(&mut app);
        app.apply(user(UserAction::CloseInbox));
        let view = loaded(&mut app);
        let file = |mime: &str| Source::File {
            name: "test.png".into(),
            mime: mime.into(),
            bytes: vec![1, 2, 3].into(),
        };
        act(&mut app, Action::Files(old, vec![file("image/png")], 0));
        assert_eq!(app.chat.inbox.favorites.staged(), 0);
        act(
            &mut app,
            Action::Files(
                view,
                vec![file("image/png"), file("image/png"), file("text/plain")],
                1,
            ),
        );
        assert_eq!(app.chat.inbox.favorites.staged(), 1);
        assert_eq!(app.chat.inbox.favorites.skipped, 3);
        let (id, _) = request(act(&mut app, Action::Import));
        fail_with(&mut app, id, refused(403));
        assert!(!app.chat.inbox.favorites.ready);
    }

    #[test]
    fn invalid_text_link_file_is_reported_without_an_api_write() {
        let mut app = app();
        let view = loaded(&mut app);
        assert!(api_requests(&act(&mut app, Action::InvalidLinkFile(view))).is_empty());
        assert_eq!(
            app.chat.inbox.favorites.notice,
            "Choose a UTF-8 .txt link list up to 64 KiB."
        );
        assert_eq!(app.chat.inbox.favorites.staged(), 0);
    }

    #[test]
    fn message_metadata_is_separate_and_hidden_content_cannot_be_edited() {
        let mut app = app();
        loaded(&mut app);
        let (id, req) = request(act(&mut app, Action::List(true)));
        assert!(matches!(
            req,
            Request::List {
                messages: true,
                cursor: None
            }
        ));
        let mut hidden = item();
        hidden.kind = "message".into();
        hidden.available = Some(true);
        hidden.content_hidden = Some(true);
        reply(
            &mut app,
            id,
            Reply::Page(Page {
                items: vec![item(), hidden],
                next_cursor: None,
            }),
        );
        assert_eq!(app.chat.inbox.favorites.items.len(), 1);
        act(&mut app, Action::Edit(Snowflake(123)));
        assert!(app.chat.inbox.favorites.editor.is_none());
    }

    #[test]
    fn edit_preserves_existing_tag_boundaries_and_requires_delete_confirmation() {
        let mut app = app();
        loaded(&mut app);
        let (id, _) = request(act(&mut app, Action::List(false)));
        let target = Snowflake(123);
        reply(
            &mut app,
            id,
            Reply::Page(Page {
                items: vec![item(), item()],
                next_cursor: Some(target),
            }),
        );
        assert_eq!(app.chat.inbox.favorites.items.len(), 1);
        let (id, req) = request(act(&mut app, Action::More));
        assert!(matches!(req,Request::List{cursor:Some(t),..} if t==target));
        reply(
            &mut app,
            id,
            Reply::Page(Page {
                items: vec![item()],
                next_cursor: Some(target),
            }),
        );
        assert!(!app.chat.inbox.favorites.more());
        act(&mut app, Action::Edit(target));
        act(&mut app, Action::Tag("  test  ".into()));
        act(&mut app, Action::AddTag);
        let (id, req) = request(act(&mut app, Action::Save));
        assert!(matches!(req,Request::Edit{tags,..} if tags==["a,b","test"]));
        fail_with(&mut app, id, refused(400));
        assert!(app.chat.inbox.favorites.editor.is_some());
        assert!(api_requests(&act(&mut app, Action::Remove)).is_empty());
        act(&mut app, Action::ConfirmRemove);
        let (id, req) = request(act(&mut app, Action::Remove));
        assert!(matches!(req,Request::Delete(t) if t==target));
        reply(&mut app, id, Reply::Deleted);
        assert!(app.chat.inbox.favorites.items.is_empty());
    }

    fn named(id: u64, name: &str) -> Item {
        Item {
            id: Snowflake(id),
            name: Some(name.to_owned()),
            ..item()
        }
    }

    fn results(items: Vec<Item>, next_cursor: Option<&str>) -> Reply {
        Reply::Search(SearchPage {
            items,
            next_cursor: next_cursor.map(str::to_owned),
            partial: false,
            scanned: 0,
        })
    }

    fn shown(app: &App) -> Vec<u64> {
        let library = &app.chat.inbox.favorites;
        library.shown().iter().map(|item| item.id.0).collect()
    }

    /// The media library with "First" (123) and "Other" (124) loaded and more to list.
    fn stocked(app: &mut App) {
        loaded(app);
        let (id, _) = request(act(app, Action::List(false)));
        reply(
            app,
            id,
            Reply::Page(Page {
                items: vec![item(), named(124, "Other")],
                next_cursor: Some(Snowflake(124)),
            }),
        );
    }

    fn search(app: &mut App, query: &str) -> EffectId {
        assert!(api_requests(&act(app, Action::Filter(query.into()))).is_empty());
        let (id, req) = request(act(app, Action::Search));
        assert!(matches!(
            req,
            Request::Search { messages: false, query: sent, cursor: None } if sent == query.trim()
        ));
        id
    }

    #[test]
    fn search_is_explicit_merges_with_loaded_items_and_pages_by_its_own_cursor() {
        let mut app = app();
        stocked(&mut app);
        act(&mut app, Action::Filter("  ".into()));
        assert!(api_requests(&act(&mut app, Action::Search)).is_empty());

        let id = search(&mut app, " fir ");
        assert_eq!(shown(&app), [123]);
        reply(
            &mut app,
            id,
            results(vec![item(), named(200, "by alt text")], Some("opaque")),
        );
        assert_eq!(shown(&app), [123, 200]);
        assert_eq!(app.chat.inbox.favorites.items.len(), 2);

        let (id, req) = request(act(&mut app, Action::More));
        assert!(matches!(
            req,
            Request::Search { cursor: Some(cursor), .. } if cursor == "opaque"
        ));
        fail_with(&mut app, id, refused(500));
        assert_eq!(shown(&app), [123, 200]);
        let (id, _) = request(act(&mut app, Action::More));
        reply(
            &mut app,
            id,
            results(vec![named(200, "again"), named(201, "last")], Some("opaque")),
        );
        assert_eq!(shown(&app), [123, 200, 201]);
        assert!(!app.chat.inbox.favorites.more(), "a repeated cursor ends");

        act(&mut app, Action::Filter(String::new()));
        assert_eq!(shown(&app), [123, 124]);
        let (_, req) = request(act(&mut app, Action::More));
        assert!(matches!(
            req,
            Request::List {
                cursor: Some(Snowflake(124)),
                ..
            }
        ));
    }

    #[test]
    fn an_item_known_only_from_search_can_be_edited_and_removed() {
        let mut app = app();
        stocked(&mut app);
        let id = search(&mut app, "alt");
        reply(&mut app, id, results(vec![named(200, "Found")], None));
        let target = Snowflake(200);

        act(&mut app, Action::Edit(target));
        act(&mut app, Action::Name("Renamed".into()));
        let (id, req) = request(act(&mut app, Action::Save));
        assert!(matches!(req, Request::Edit { id, .. } if id == target));
        reply(&mut app, id, Reply::Item(named(200, "Renamed")));
        let library = &app.chat.inbox.favorites;
        let name = library.item(target).and_then(|item| item.name.as_deref());
        assert_eq!(name, Some("Renamed"));

        act(&mut app, Action::Edit(target));
        act(&mut app, Action::ConfirmRemove);
        let (id, _) = request(act(&mut app, Action::Remove));
        reply(&mut app, id, Reply::Deleted);
        assert!(shown(&app).is_empty());
        assert_eq!(app.chat.inbox.favorites.items.len(), 2);
    }

    #[test]
    fn message_search_keeps_hidden_messages_and_media_out() {
        let mut app = app();
        loaded(&mut app);
        let (id, _) = request(act(&mut app, Action::List(true)));
        reply(
            &mut app,
            id,
            Reply::Page(Page {
                items: vec![],
                next_cursor: None,
            }),
        );
        act(&mut app, Action::Filter("word".into()));
        let (id, req) = request(act(&mut app, Action::Search));
        assert!(matches!(req, Request::Search { messages: true, .. }));
        let message = |id, hidden| Item {
            kind: "message".into(),
            available: Some(true),
            content_hidden: Some(hidden),
            ..named(id, "word")
        };
        reply(
            &mut app,
            id,
            Reply::Search(SearchPage {
                items: vec![message(300, false), message(301, true), named(302, "word")],
                next_cursor: None,
                partial: true,
                scanned: 40,
            }),
        );
        assert_eq!(shown(&app), [300]);
        let found = app.chat.inbox.favorites.found.as_ref().expect("results");
        assert_eq!(found.partial, Some(40));
    }

    #[test]
    fn a_closed_view_drops_its_search_answer() {
        let mut app = app();
        stocked(&mut app);
        let id = search(&mut app, "first");
        app.apply(user(UserAction::CloseInbox));
        loaded(&mut app);
        reply(&mut app, id, results(vec![named(200, "late")], None));
        assert!(app.chat.inbox.favorites.found.is_none());
        assert!(app.chat.inbox.favorites.item(Snowflake(200)).is_none());
    }

    #[test]
    fn a_missing_search_route_keeps_the_library_but_a_refusal_closes_it() {
        let mut app = app();
        stocked(&mut app);
        let id = search(&mut app, "first");
        fail_with(&mut app, id, refused(404));
        let library = &app.chat.inbox.favorites;
        assert!(library.ready && !library.can_search());
        assert_eq!(shown(&app), [123]);
        assert!(api_requests(&act(&mut app, Action::Search)).is_empty());

        app.apply(user(UserAction::CloseInbox));
        stocked(&mut app);
        let id = search(&mut app, "first");
        fail_with(&mut app, id, refused(403));
        assert!(!app.chat.inbox.favorites.ready);
        assert!(shown(&app).is_empty());
    }

    const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);

    /// Item `id` as the server sends it: a bookmark of `source` in `TEXT`.
    fn bookmarked(id: u64, source: Snowflake) -> Value {
        json!({
            "id": id.to_string(),
            "kind": "message",
            "name": "Mine",
            "tags": [],
            "available": true,
            "source": {
                "type": "message",
                "guild_id": GUILD.to_string(),
                "channel_id": TEXT.to_string(),
                "message_id": source.to_string(),
            },
            "message": message(source, TEXT, ADA),
        })
    }

    /// The open message library with these items loaded.
    fn messages(app: &mut App, items: &[Value]) {
        loaded(app);
        let (id, _) = request(act(app, Action::List(true)));
        let page = json!({"items": items, "next_cursor": null});
        let page = serde_json::from_value(page).expect("page");
        reply(app, id, Reply::Page(page));
        assert_eq!(shown(app).len(), items.len());
    }

    fn gateway(app: &mut App, name: &str, d: Value) -> Vec<Effect> {
        let event = GatewayEvent::from_dispatch(name, d).expect("dispatch");
        app.apply(CoreEvent::Gateway(event))
    }

    #[test]
    fn a_new_bookmark_is_listed_once_and_only_among_messages() {
        let mut app = app();
        messages(&mut app, &[]);
        let created = json!({"item": bookmarked(900, SAVED)});
        gateway(&mut app, "FAVORITE_ITEM_CREATE", created.clone());
        app.apply(dispatch(SAVED_MESSAGE_CREATE));
        gateway(&mut app, "FAVORITE_ITEM_CREATE", created);
        assert_eq!(shown(&app), [900]);
        assert!(app.chat.inbox.is_saved(SAVED));
        assert_eq!(app.chat.inbox.bookmarks.len(), 1);

        let media = json!({"item": {"id": "901", "kind": "image", "tags": []}});
        gateway(&mut app, "FAVORITE_ITEM_CREATE", media);
        assert_eq!(shown(&app), [900]);

        let (id, _) = request(act(&mut app, Action::List(false)));
        reply(
            &mut app,
            id,
            Reply::Page(Page {
                items: vec![],
                next_cursor: None,
            }),
        );
        let other = Snowflake(SAVED.0 + 1);
        let created = json!({"item": bookmarked(902, other)});
        gateway(&mut app, "FAVORITE_ITEM_CREATE", created);
        assert!(shown(&app).is_empty(), "the media library is open");
        assert!(app.chat.inbox.is_saved(other));
    }

    #[test]
    fn a_copy_goes_with_its_original() {
        let mut hidden = bookmarked(900, SAVED);
        hidden["content_hidden"] = json!(true);
        let channel = app().channels.by_id[&TEXT].clone();
        for gone in [
            GatewayEvent::from_dispatch("FAVORITE_ITEM_UPDATE", json!({"item": hidden}))
                .expect("update"),
            GatewayEvent::MessageDelete {
                id: SAVED,
                channel_id: TEXT,
                guild_id: None,
            },
            GatewayEvent::MessageDeleteBulk {
                channel_id: TEXT,
                ids: vec![SAVED],
                guild_id: None,
            },
            GatewayEvent::ChannelDelete(Box::new(channel)),
            GatewayEvent::GuildDelete {
                id: GUILD,
                unavailable: false,
            },
        ] {
            let mut app = app();
            messages(&mut app, &[bookmarked(900, SAVED)]);
            let id = Snowflake(900);
            // Another message leaves it as it is.
            app.apply(CoreEvent::Gateway(GatewayEvent::MessageDelete {
                id: Snowflake(SAVED.0 + 1),
                channel_id: TEXT,
                guild_id: None,
            }));
            let library = &app.chat.inbox.favorites;
            assert!(library.item(id).expect("listed").message.is_some());
            act(&mut app, Action::Edit(id));
            assert!(app.chat.inbox.favorites.editor.is_some());

            app.apply(CoreEvent::Gateway(gone.clone()));
            let library = &app.chat.inbox.favorites;
            let item = library.item(id).expect("still listed");
            assert!(item.message.is_none(), "{gone:?}");
            assert!(!item.readable() && library.editor.is_none(), "{gone:?}");
            act(&mut app, Action::Edit(id));
            assert!(app.chat.inbox.favorites.editor.is_none(), "{gone:?}");
        }
    }

    #[test]
    fn a_removed_bookmark_leaves_both_lists() {
        let mut app = app();
        messages(&mut app, &[bookmarked(901, SAVED), bookmarked(900, SAVED)]);
        app.apply(dispatch(SAVED_MESSAGE_CREATE));

        // An older copy of a message that stays bookmarked.
        let older = json!({"kind": "message", "item_ids": ["900"], "message_ids": []});
        gateway(&mut app, "FAVORITE_ITEM_DELETE", older);
        assert_eq!(shown(&app), [901]);
        assert!(app.chat.inbox.is_saved(SAVED));

        let last = json!({
            "kind": "message",
            "item_ids": ["901"],
            "message_ids": [SAVED.to_string()],
        });
        gateway(&mut app, "FAVORITE_ITEM_DELETE", last);
        assert!(shown(&app).is_empty());
        assert!(!app.chat.inbox.is_saved(SAVED));
        assert!(app.chat.inbox.bookmarks.is_empty());

        // An instance that tells only of the saved message.
        let created = json!({"item": bookmarked(902, SAVED)});
        gateway(&mut app, "FAVORITE_ITEM_CREATE", created);
        assert_eq!(shown(&app), [902]);
        app.apply(dispatch(SAVED_MESSAGE_DELETE));
        assert!(shown(&app).is_empty());
    }

    #[test]
    fn a_resync_loads_the_open_lists_again() {
        let resync = json!({
            "kind": "message",
            "item_ids": [],
            "message_ids": [],
            "resync": true,
        });
        let refetched = |effects: &[Effect]| {
            api_requests(effects)
                .iter()
                .any(|req| matches!(req, ApiRequest::FetchSavedMessages { before: None, .. }))
        };
        let mut app = app();
        messages(&mut app, &[bookmarked(900, SAVED)]);
        app.apply(dispatch(SAVED_MESSAGE_CREATE));
        let effects = gateway(&mut app, "FAVORITE_ITEM_DELETE", resync.clone());
        assert!(refetched(&effects));
        assert!(!app.chat.inbox.is_saved(SAVED));
        assert!(shown(&app).is_empty());
        let (_, req) = request(effects);
        assert!(matches!(
            req,
            Request::List {
                messages: true,
                cursor: None
            }
        ));

        // The media library is not touched.
        app.apply(user(UserAction::CloseInbox));
        stocked(&mut app);
        let effects = gateway(&mut app, "FAVORITE_ITEM_DELETE", resync);
        assert!(refetched(&effects));
        assert!(
            !api_requests(&effects)
                .iter()
                .any(|req| matches!(req, ApiRequest::Favorites(_)))
        );
        assert_eq!(shown(&app), [123, 124]);
    }

    #[test]
    fn copies_do_not_outlive_the_session() {
        for end in [
            CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))),
            user(UserAction::Logout),
        ] {
            let mut app = app();
            messages(&mut app, &[]);
            let created = json!({"item": bookmarked(900, SAVED)});
            gateway(&mut app, "FAVORITE_ITEM_CREATE", created);
            assert_eq!(shown(&app), [900]);
            app.apply(end);
            assert!(app.chat.inbox.favorites.items.is_empty());
            assert!(app.chat.inbox.favorites.view.is_none());
            assert!(!app.chat.inbox.is_saved(SAVED));
        }
    }

    const MODERATORS: Snowflake = Snowflake(1_554_245_932_155_928_576);

    /// The user as a moderator of a guild that is not theirs: an owner can't lose access.
    fn moderator() -> App {
        let mut app = app();
        let mut guild = app.guilds.by_id[&GUILD].guild.clone();
        guild.owner_id = Snowflake(ADA);
        app.apply(CoreEvent::Gateway(GatewayEvent::GuildUpdate(Box::new(guild))));
        app
    }

    fn bookmarked_in(id: u64, channel: Snowflake) -> Value {
        let mut item = bookmarked(id, SAVED);
        item["source"]["channel_id"] = json!(channel.to_string());
        item
    }

    fn held(app: &App, id: u64) -> &Item {
        let item = app.chat.inbox.favorites.item(Snowflake(id));
        item.expect("still listed")
    }

    fn drawn(app: &App, id: u64) -> bool {
        copy(app, held(app, id)).is_some()
    }

    /// Asks for the message list again, or for a search of it.
    fn ask(app: &mut App, searching: bool) -> EffectId {
        let action = if searching {
            act(app, Action::Filter("mine".into()));
            Action::Search
        } else {
            Action::List(true)
        };
        request(act(app, action)).0
    }

    fn answered(searching: bool, items: &[Value]) -> Reply {
        let items = items
            .iter()
            .map(|item| serde_json::from_value(item.clone()).expect("item"))
            .collect();
        if searching {
            results(items, None)
        } else {
            Reply::Page(Page {
                items,
                next_cursor: None,
            })
        }
    }

    /// What takes a moderator's access to a channel away, with that channel.
    fn losses() -> Vec<(Snowflake, GatewayEvent)> {
        let app = moderator();
        let record = &app.guilds.by_id[&GUILD];
        let mut member = record.members[&Snowflake(ME)].clone();
        member.roles.clear();
        let mut staff = app.channels.by_id[&STAFF].clone();
        staff
            .permission_overwrites
            .retain(|overwrite| overwrite.id != MODERATORS);
        let without = |gone: Permissions| {
            let mut roles: Vec<_> = record.roles.values().cloned().collect();
            for role in &mut roles {
                role.permissions = role.permissions.difference(gone);
            }
            GatewayEvent::GuildRoleUpdateBulk {
                guild_id: GUILD,
                roles,
            }
        };
        vec![
            (
                STAFF,
                GatewayEvent::GuildMemberUpdate {
                    guild_id: GUILD,
                    member: Box::new(member),
                },
            ),
            (
                STAFF,
                GatewayEvent::GuildRoleDelete {
                    guild_id: GUILD,
                    role_id: MODERATORS,
                },
            ),
            (STAFF, GatewayEvent::ChannelUpdate(Box::new(staff))),
            (TEXT, without(Permissions::VIEW_CHANNEL)),
            (TEXT, without(Permissions::READ_MESSAGE_HISTORY)),
        ]
    }

    #[test]
    fn a_copy_goes_when_access_is_lost() {
        for (channel, loss) in losses() {
            let mut app = moderator();
            messages(&mut app, &[bookmarked_in(900, channel)]);
            assert!(drawn(&app, 900));
            act(&mut app, Action::Edit(Snowflake(900)));
            assert!(app.chat.inbox.favorites.editor.is_some());

            app.apply(CoreEvent::Gateway(loss.clone()));
            assert!(app.chat.inbox.favorites.editor.is_none(), "{loss:?}");
            assert!(held(&app, 900).message.is_none(), "{loss:?}");
            assert!(!held(&app, 900).readable(), "{loss:?}");

            // The server may not have caught up.
            let update = json!({"item": bookmarked_in(900, channel)});
            gateway(&mut app, "FAVORITE_ITEM_UPDATE", update);
            let created = json!({"item": bookmarked_in(901, channel)});
            gateway(&mut app, "FAVORITE_ITEM_CREATE", created);
            for id in [900, 901] {
                assert!(held(&app, id).message.is_none(), "{loss:?}");
                assert!(!drawn(&app, id) && !held(&app, id).readable(), "{loss:?}");
            }
        }
    }

    #[test]
    fn a_copy_comes_back_only_with_a_reload() {
        let mut app = moderator();
        let member = app.guilds.by_id[&GUILD].members[&Snowflake(ME)].clone();
        let mut demoted = member.clone();
        demoted.roles.clear();
        messages(&mut app, &[bookmarked_in(900, STAFF)]);
        for member in [demoted, member] {
            app.apply(CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate {
                guild_id: GUILD,
                member: Box::new(member),
            }));
            assert!(!drawn(&app, 900));
        }
        let id = ask(&mut app, false);
        reply(&mut app, id, answered(false, &[bookmarked_in(900, STAFF)]));
        assert!(drawn(&app, 900));
    }

    #[test]
    fn without_known_access_only_the_copy_goes() {
        let left = json!({"guild_id": GUILD.to_string(), "user": {"id": ME.to_string()}});
        for unknown in [
            GatewayEvent::GuildDelete {
                id: GUILD,
                unavailable: true,
            },
            GatewayEvent::from_dispatch("GUILD_MEMBER_REMOVE", left).expect("removal"),
        ] {
            let mut app = moderator();
            messages(&mut app, &[bookmarked(900, SAVED)]);
            assert!(drawn(&app, 900));
            app.apply(CoreEvent::Gateway(unknown.clone()));
            assert!(held(&app, 900).message.is_none(), "{unknown:?}");
            assert!(held(&app, 900).readable(), "{unknown:?}");
            act(&mut app, Action::Edit(Snowflake(900)));
            assert!(app.chat.inbox.favorites.editor.is_some(), "{unknown:?}");
        }

        let mut app = moderator();
        messages(&mut app, &[bookmarked_in(900, Snowflake(1))]);
        assert!(held(&app, 900).message.is_none(), "an unknown channel");
        assert!(held(&app, 900).readable());
    }

    #[test]
    fn a_copy_from_a_private_thread_goes_with_the_membership() {
        let thread = Snowflake(1_554_258_053_061_148_672);
        let mut app = moderator();
        let created = json!({
            "id": thread.to_string(),
            "type": 12,
            "guild_id": GUILD.to_string(),
            "parent_id": TEXT.to_string(),
            "owner_id": ADA.to_string(),
            "name": "A private thread",
            "last_message_id": null,
            "rate_limit_per_user": 0,
            "flags": 0,
            "thread_metadata": {
                "archived": false,
                "auto_archive_duration": 4320,
                "archive_timestamp": "2026-11-12T09:35:00.000Z",
                "locked": false,
                "create_timestamp": "2026-11-12T09:35:00.000Z",
            },
            "member": {
                "id": thread.to_string(),
                "user_id": ME.to_string(),
                "join_timestamp": "2026-11-12T09:40:00.000Z",
                "flags": 0,
            },
        });
        gateway(&mut app, "THREAD_CREATE", created);
        messages(&mut app, &[bookmarked_in(900, thread)]);
        assert!(drawn(&app, 900));

        let removed = json!({
            "id": thread.to_string(),
            "guild_id": GUILD.to_string(),
            "member_count": 1,
            "removed_member_ids": [ME.to_string()],
        });
        gateway(&mut app, "THREAD_MEMBERS_UPDATE", removed);
        assert!(!drawn(&app, 900));
    }

    #[test]
    fn a_late_answer_does_not_bring_a_removed_bookmark_back() {
        let removals = [
            (
                "FAVORITE_ITEM_DELETE",
                json!({"kind": "message", "item_ids": ["900"], "message_ids": []}),
            ),
            (
                "SAVED_MESSAGE_DELETE",
                json!({"message_id": SAVED.to_string()}),
            ),
        ];
        let other = Snowflake(SAVED.0 + 1);
        for (name, removal) in removals {
            for searching in [false, true] {
                let mut app = app();
                messages(&mut app, &[bookmarked(900, SAVED)]);
                let id = ask(&mut app, searching);
                gateway(&mut app, name, removal.clone());
                let late = [bookmarked(900, SAVED), bookmarked(901, other)];
                reply(&mut app, id, answered(searching, &late));
                assert_eq!(shown(&app), [901], "{name}, searching: {searching}");
                assert!(app.chat.inbox.favorites.item(Snowflake(900)).is_none());

                // An answer to a later request is taken as it is.
                let id = ask(&mut app, false);
                reply(&mut app, id, answered(false, &late));
                assert_eq!(shown(&app), [900, 901]);
            }
        }
    }

    #[test]
    fn a_late_answer_does_not_bring_a_withdrawn_copy_back() {
        let mut hidden = bookmarked(900, SAVED);
        hidden["content_hidden"] = json!(true);
        let hidden = GatewayEvent::from_dispatch("FAVORITE_ITEM_UPDATE", json!({"item": hidden}));
        let mut withdrawals = losses();
        withdrawals.push((TEXT, hidden.expect("update")));
        withdrawals.push((
            TEXT,
            GatewayEvent::MessageDelete {
                id: SAVED,
                channel_id: TEXT,
                guild_id: None,
            },
        ));
        for (channel, withdrawal) in withdrawals {
            for searching in [false, true] {
                let mut app = moderator();
                messages(&mut app, &[]);
                let id = ask(&mut app, searching);
                app.apply(CoreEvent::Gateway(withdrawal.clone()));
                let late = answered(searching, &[bookmarked_in(900, channel)]);
                reply(&mut app, id, late);
                assert!(held(&app, 900).message.is_none(), "{withdrawal:?}");
                assert!(!held(&app, 900).readable(), "{withdrawal:?}");
                if searching {
                    assert!(shown(&app).is_empty(), "{withdrawal:?}");
                }
            }
        }
    }

    #[test]
    fn a_late_answer_keeps_a_bookmark_made_again() {
        for searching in [false, true] {
            let mut app = app();
            messages(&mut app, &[bookmarked(900, SAVED)]);
            let id = ask(&mut app, searching);
            app.apply(dispatch(SAVED_MESSAGE_DELETE));
            let created = json!({"item": bookmarked(902, SAVED)});
            gateway(&mut app, "FAVORITE_ITEM_CREATE", created);
            let update = json!({"item": bookmarked(900, SAVED)});
            gateway(&mut app, "FAVORITE_ITEM_UPDATE", update);
            let late = [bookmarked(902, SAVED), bookmarked(900, SAVED)];
            reply(&mut app, id, answered(searching, &late));
            assert_eq!(shown(&app), [902], "searching: {searching}");
            assert!(drawn(&app, 902));
            assert!(app.chat.inbox.is_saved(SAVED));
        }
    }

    #[test]
    fn a_late_edit_answer_does_not_bring_a_copy_back() {
        let mut app = app();
        messages(&mut app, &[bookmarked(900, SAVED)]);
        act(&mut app, Action::Edit(Snowflake(900)));
        let (id, _) = request(act(&mut app, Action::Save));
        app.apply(CoreEvent::Gateway(GatewayEvent::MessageDelete {
            id: SAVED,
            channel_id: TEXT,
            guild_id: None,
        }));
        let edited = serde_json::from_value(bookmarked(900, SAVED)).expect("item");
        reply(&mut app, id, Reply::Item(edited));
        assert!(held(&app, 900).message.is_none());
        assert!(!held(&app, 900).readable());
    }
}

//! Navigation and read markers (Text chat plan, Task 16; spec §6.2 "Navigation and read",
//! #60): acking only what the user is looking at, the new-messages marker and bar, jumping
//! to a message and back to the present, and the cap on loaded history. Driven only through
//! `App::apply`; time passes by feeding `CoreEvent::Timer`.

use std::time::Duration;

use flaxative_core::selectors::{
    NewMessagesBar, TimelineItem, jump_to_present, new_messages_bar, timeline,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, EffectId, TimerId, UserAction,
    unread,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::json;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The logged-in user of the `READY` fixture.
const ME: u64 = 1_554_240_000_000_000_001;
/// Another user ("ada").
const ADA: u64 = 1_554_240_000_000_000_002;
/// Guild text channel of the `READY` fixture: last message `LAST`, read up to `LAST - 1`.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Guild text channel of the `READY` fixture with no messages and no read state.
const QUIET: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// DM of the `READY` fixture, read up to its last message.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// `TEXT`'s last message in the `READY` fixture.
const LAST: u64 = 1_554_250_000_000_000_002;
/// Ids for live messages, newer than anything in the fixtures.
const NEW: u64 = 1_554_260_000_000_000_000;
/// An old message far up `TEXT`'s history.
const OLD: u64 = 1_554_248_000_000_000_000;

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

/// A store that is logged in and has received `READY`.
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
    assert!(app.channels.by_id.contains_key(&TEXT));
    app
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn message(id: u64, channel: Snowflake, author: u64) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {
            "id": author.to_string(),
            "username": format!("user{author}"),
            "discriminator": "0000",
        },
        "type": 0,
        "content": format!("message {id}"),
        "timestamp": "2026-11-11T14:00:00.000Z",
    }))
    .expect("message")
}

/// `count` consecutive messages by ada ending at `newest`, newest first like the REST API.
fn page_ending(channel: Snowflake, newest: u64, count: u64) -> Vec<Message> {
    (newest + 1 - count..=newest)
        .rev()
        .map(|id| message(id, channel, ADA))
        .collect()
}

fn page(channel: Snowflake, before: Option<Snowflake>, items: Vec<Message>) -> CoreEvent {
    CoreEvent::Api(ApiResult::Messages {
        channel_id: channel,
        before,
        items,
    })
}

fn create(message: Message) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(message)))
}

fn at_bottom(channel: Snowflake, at_bottom: bool) -> CoreEvent {
    user(UserAction::ViewportAtBottom {
        channel_id: channel,
        at_bottom,
    })
}

/// The acks in `effects`, as (channel, message).
fn acks(effects: &[Effect]) -> Vec<(Snowflake, Snowflake)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req:
                    ApiRequest::Ack {
                        channel_id,
                        message_id,
                    },
                ..
            } => Some((*channel_id, *message_id)),
            _ => None,
        })
        .collect()
}

/// A history request: (id, channel, before, around, limit).
type Fetch = (
    EffectId,
    Snowflake,
    Option<Snowflake>,
    Option<Snowflake>,
    u8,
);

/// The history requests in `effects`.
fn fetches(effects: &[Effect]) -> Vec<Fetch> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req:
                    ApiRequest::FetchMessages {
                        channel_id,
                        before,
                        around,
                        limit,
                    },
            } => Some((*id, *channel_id, *before, *around, *limit)),
            _ => None,
        })
        .collect()
}

fn schedules(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

/// The ids of `channel`'s loaded messages, oldest first.
fn loaded(app: &App, channel: Snowflake) -> Vec<u64> {
    app.messages
        .by_channel
        .get(&channel)
        .map(|messages| messages.items.keys().map(|id| id.0).collect())
        .unwrap_or_default()
}

/// The highlighted rows and where the new-messages marker sits (the id of the message
/// right after it).
fn marks(app: &App, channel: Snowflake) -> (Vec<u64>, Option<u64>) {
    let items = timeline(app, channel);
    let mut highlighted = Vec::new();
    let mut marker = None;
    let mut marker_pending = false;
    for item in &items {
        match item {
            TimelineItem::NewMessagesMarker => marker_pending = true,
            TimelineItem::Message {
                record,
                highlighted: lit,
                ..
            } => {
                if *lit {
                    highlighted.push(record.message.id.0);
                }
                if marker_pending {
                    marker = Some(record.message.id.0);
                    marker_pending = false;
                }
            }
            TimelineItem::DaySeparator(_) => {}
        }
    }
    (highlighted, marker)
}

/// Selects `TEXT` and loads its newest page: 10 messages ending at `LAST`.
fn open_text(app: &mut App) {
    let effects = app.apply(user(UserAction::SelectChannel(TEXT)));
    assert_eq!(fetches(&effects).len(), 1, "{effects:?}");
    app.apply(page(TEXT, None, page_ending(TEXT, LAST, 10)));
    assert_eq!(loaded(app, TEXT).last(), Some(&LAST));
}

#[test]
fn ack_only_when_bottom_visible_and_focused() {
    let mut app = app();
    open_text(&mut app);
    // Loaded and selected, but the list has not said where it is: nothing is acked.
    assert!(unread(&app, TEXT));
    assert!(acks(&app.apply(user(UserAction::WindowFocus(true)))).is_empty());

    // At the bottom, but the window is not focused.
    app.apply(user(UserAction::WindowFocus(false)));
    assert!(acks(&app.apply(at_bottom(TEXT, true))).is_empty());
    assert!(unread(&app, TEXT));

    // Focus comes back: the newest message is visible, so the channel is acked, once.
    let effects = app.apply(user(UserAction::WindowFocus(true)));
    assert_eq!(acks(&effects), vec![(TEXT, Snowflake(LAST))]);
    assert!(!unread(&app, TEXT));
    assert!(acks(&app.apply(at_bottom(TEXT, true))).is_empty());

    // A message arriving while the user watches the bottom is read at once.
    let effects = app.apply(create(message(NEW, TEXT, ADA)));
    assert_eq!(acks(&effects), vec![(TEXT, Snowflake(NEW))]);

    // Scrolled up: new messages stay unread until the list is back at the bottom.
    app.apply(at_bottom(TEXT, false));
    assert!(acks(&app.apply(create(message(NEW + 1, TEXT, ADA)))).is_empty());
    assert!(unread(&app, TEXT));
    let effects = app.apply(at_bottom(TEXT, true));
    assert_eq!(acks(&effects), vec![(TEXT, Snowflake(NEW + 1))]);
    assert!(!unread(&app, TEXT));
}

#[test]
fn disabled_tabs_keep_acks_for_the_visible_left_channel_even_with_a_saved_split() {
    use flaxative_core::{AccountKey, LocalSettings};
    use std::sync::Arc;
    let mut app = app();
    // The disabled preference must make even a previous live narrow split inert.
    let mut settings = LocalSettings::new(uuid::Uuid::nil(), String::new())
        .split()
        .0;
    let tabs = &mut settings.desktop_tabs;
    let left = tabs.open(AccountKey::FIRST, TEXT).unwrap();
    let right = tabs.open(AccountKey::FIRST, QUIET).unwrap();
    assert!(tabs.open_split(left, right));
    tabs.split_is_narrow = true;
    tabs.split_narrow_right = true;
    assert!(!tabs.enabled);
    Arc::make_mut(&mut app.machine).settings = Some(settings);
    open_text(&mut app);
    app.apply(user(UserAction::WindowFocus(true)));
    assert_eq!(
        acks(&app.apply(at_bottom(TEXT, true))),
        vec![(TEXT, Snowflake(LAST))]
    );
    assert!(!unread(&app, TEXT));
}

#[test]
fn no_ack_for_unselected_channel() {
    let mut app = app();
    open_text(&mut app);
    app.apply(at_bottom(TEXT, true));
    assert!(!unread(&app, TEXT));

    // Another channel is shown: TEXT's list may still say "bottom", but nobody sees it.
    app.apply(user(UserAction::SelectChannel(QUIET)));
    let effects = app.apply(create(message(NEW, TEXT, ADA)));
    assert!(acks(&effects).is_empty(), "{effects:?}");
    assert!(unread(&app, TEXT));
    assert!(acks(&app.apply(at_bottom(TEXT, true))).is_empty());
    assert!(acks(&app.apply(user(UserAction::WindowFocus(true)))).is_empty());
    assert!(unread(&app, TEXT));

    // Nor before its history is there: selecting it again acks only once it is loaded and
    // the list reports the bottom.
    let mut app = self::app();
    app.apply(user(UserAction::SelectChannel(TEXT)));
    assert!(acks(&app.apply(at_bottom(TEXT, true))).is_empty());
    let effects = app.apply(page(TEXT, None, page_ending(TEXT, LAST, 10)));
    assert_eq!(acks(&effects), vec![(TEXT, Snowflake(LAST))]);
}

/// A message by ada in `channel` carrying one picture, so the lightbox can open on it.
fn picture_message(id: u64, channel: Snowflake) -> Message {
    let mut value = serde_json::to_value(message(id, channel, ADA)).expect("message json");
    value["attachments"] = json!([{
        "id": (id + 1).to_string(),
        "filename": "1.png",
        "content_type": "image/png",
        "size": 1000,
        "url": format!("https://media.example/attachments/{id}/1.png"),
        "proxy_url": format!("https://media.example/attachments/{id}/1.png"),
    }]);
    serde_json::from_value(value).expect("picture message")
}

#[test]
fn no_ack_while_settings_or_lightbox_cover_the_list() {
    let mut app = app();
    open_text(&mut app);
    app.apply(user(UserAction::WindowFocus(true)));
    assert_eq!(
        acks(&app.apply(at_bottom(TEXT, true))),
        vec![(TEXT, Snowflake(LAST))]
    );

    // The settings screen replaces the main view: what arrives meanwhile is not seen.
    app.apply(user(UserAction::OpenSettings(None)));
    let effects = app.apply(create(message(NEW, TEXT, ADA)));
    assert!(acks(&effects).is_empty(), "{effects:?}");
    assert!(unread(&app, TEXT));
    assert!(acks(&app.apply(at_bottom(TEXT, true))).is_empty());
    // Closing it shows the bottom of the list again: read.
    let effects = app.apply(user(UserAction::CloseSettings));
    assert_eq!(acks(&effects), vec![(TEXT, Snowflake(NEW))]);

    // The lightbox covers the list the same way.
    let effects = app.apply(create(picture_message(NEW + 10, TEXT)));
    assert_eq!(acks(&effects), vec![(TEXT, Snowflake(NEW + 10))]);
    app.apply(user(UserAction::OpenMedia {
        channel_id: TEXT,
        message_id: Snowflake(NEW + 10),
        index: 0,
    }));
    assert!(app.chat.media.lightbox.is_some());
    let effects = app.apply(create(message(NEW + 20, TEXT, ADA)));
    assert!(acks(&effects).is_empty(), "{effects:?}");
    assert!(unread(&app, TEXT));
    let effects = app.apply(user(UserAction::CloseMedia));
    assert_eq!(acks(&effects), vec![(TEXT, Snowflake(NEW + 20))]);
}

#[test]
fn marker_set_from_read_state_on_open() {
    let mut app = app();
    // READY: TEXT is read up to the message before its last one.
    app.apply(user(UserAction::SelectChannel(TEXT)));
    assert_eq!(app.chat.nav.markers.get(&TEXT), Some(&Snowflake(LAST - 1)));
    app.apply(page(TEXT, None, page_ending(TEXT, LAST, 10)));
    assert_eq!(marks(&app, TEXT), (vec![], Some(LAST)));

    // Reading the channel leaves the marker where it was while it stays open.
    app.apply(at_bottom(TEXT, true));
    assert!(!unread(&app, TEXT));
    assert_eq!(marks(&app, TEXT).1, Some(LAST));

    // Opened again with nothing unread: no marker.
    app.apply(user(UserAction::SelectChannel(QUIET)));
    assert!(!app.chat.nav.markers.contains_key(&QUIET));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    assert!(!app.chat.nav.markers.contains_key(&TEXT));
    assert_eq!(marks(&app, TEXT).1, None);

    // A DM read up to its last message has none either.
    app.apply(user(UserAction::SelectChannel(DM)));
    assert!(!app.chat.nav.markers.contains_key(&DM));
}

#[test]
fn mark_unread_moves_marker() {
    let mut app = app();
    open_text(&mut app);
    app.apply(at_bottom(TEXT, true));
    assert!(!unread(&app, TEXT));

    // "Mark as unread" on the fourth newest message: the marker sits right before it and
    // the channel is unread again, although the user is looking at its bottom.
    let target = LAST - 3;
    let effects = app.apply(user(UserAction::MarkUnread {
        channel_id: TEXT,
        message_id: Snowflake(target),
    }));
    assert!(acks(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.chat.nav.markers.get(&TEXT),
        Some(&Snowflake(target - 1))
    );
    assert_eq!(marks(&app, TEXT).1, Some(target));
    assert!(unread(&app, TEXT));

    // The manual mark holds while the channel stays open.
    assert!(acks(&app.apply(at_bottom(TEXT, true))).is_empty());
    assert!(acks(&app.apply(user(UserAction::WindowFocus(true)))).is_empty());
    assert!(unread(&app, TEXT));

    // Opened again: the marker comes from the read state and the channel is read.
    app.apply(user(UserAction::SelectChannel(QUIET)));
    let effects = app.apply(user(UserAction::SelectChannel(TEXT)));
    assert_eq!(acks(&effects), vec![(TEXT, Snowflake(LAST))]);
    assert_eq!(
        app.chat.nav.markers.get(&TEXT),
        Some(&Snowflake(target - 1))
    );
    assert!(!unread(&app, TEXT));
}

#[test]
fn jump_loads_around_and_highlights_2000ms() {
    let mut app = app();
    open_text(&mut app);
    app.apply(at_bottom(TEXT, true));

    // A message that is not loaded: fetched around, 50.
    let effects = app.apply(user(UserAction::JumpToMessage {
        channel_id: TEXT,
        message_id: Snowflake(OLD),
    }));
    let requests = fetches(&effects);
    assert_eq!(requests.len(), 1, "{effects:?}");
    let (_, channel, before, around, limit) = requests[0];
    assert_eq!(
        (channel, before, around, limit),
        (TEXT, None, Some(Snowflake(OLD)), 50)
    );
    assert!(
        schedules(&effects).is_empty(),
        "highlight starts when it is shown"
    );

    // The page around it replaces what was loaded and lights it up for 2000 ms.
    let around_page = page_ending(TEXT, OLD + 25, 50);
    let effects = app.apply(CoreEvent::Api(ApiResult::MessagesAround {
        channel_id: TEXT,
        around: Snowflake(OLD),
        items: around_page,
    }));
    let timers = schedules(&effects);
    assert_eq!(timers.len(), 1, "{effects:?}");
    let (highlight, after) = timers[0];
    assert_eq!(after, Duration::from_millis(2000));
    assert_eq!(loaded(&app, TEXT).len(), 50);
    assert_eq!(loaded(&app, TEXT).last(), Some(&(OLD + 25)));
    assert_eq!(marks(&app, TEXT).0, vec![OLD]);
    assert!(jump_to_present(&app, TEXT));

    // Away from the present: live messages are not stored and nothing is acked.
    let effects = app.apply(create(message(NEW, TEXT, ADA)));
    assert!(acks(&effects).is_empty());
    assert!(!loaded(&app, TEXT).contains(&NEW));
    assert!(unread(&app, TEXT));

    // The highlight ends with its timer.
    app.apply(CoreEvent::Timer(highlight));
    assert!(marks(&app, TEXT).0.is_empty());

    // A loaded message is highlighted at once, without a request.
    let effects = app.apply(user(UserAction::JumpToMessage {
        channel_id: TEXT,
        message_id: Snowflake(OLD - 10),
    }));
    assert!(fetches(&effects).is_empty(), "{effects:?}");
    assert_eq!(schedules(&effects).len(), 1);
    assert_eq!(marks(&app, TEXT).0, vec![OLD - 10]);

    // An answer nobody waits for any more is dropped.
    app.apply(CoreEvent::Api(ApiResult::MessagesAround {
        channel_id: TEXT,
        around: Snowflake(OLD - 1000),
        items: page_ending(TEXT, OLD - 1000, 5),
    }));
    assert_eq!(loaded(&app, TEXT).len(), 50);
}

#[test]
fn jump_near_newest_keeps_older_history() {
    let mut app = app();
    open_text(&mut app);
    let target = LAST - 20;
    app.apply(user(UserAction::JumpToMessage {
        channel_id: TEXT,
        message_id: Snowflake(target),
    }));
    // A short answer: 24 older, the target, 20 newer up to the newest. Only the newer side
    // is short; the older side is full, so older history can still be loaded.
    app.apply(CoreEvent::Api(ApiResult::MessagesAround {
        channel_id: TEXT,
        around: Snowflake(target),
        items: page_ending(TEXT, LAST, 45),
    }));
    let channel = &app.messages.by_channel[&TEXT];
    assert!(!channel.reached_start);
    assert!(!channel.away_from_present);
    let effects = app.apply(user(UserAction::ScrolledToOldest(TEXT)));
    let requests = fetches(&effects);
    assert_eq!(requests.len(), 1, "{effects:?}");
    assert_eq!(requests[0].2, Some(Snowflake(LAST - 44)));

    // A short older side is the start of the channel.
    let mut app = self::app();
    open_text(&mut app);
    app.apply(user(UserAction::JumpToMessage {
        channel_id: TEXT,
        message_id: Snowflake(target),
    }));
    app.apply(CoreEvent::Api(ApiResult::MessagesAround {
        channel_id: TEXT,
        around: Snowflake(target),
        items: page_ending(TEXT, LAST, 26),
    }));
    assert!(app.messages.by_channel[&TEXT].reached_start);
}

#[test]
fn jump_to_present_reloads_newest() {
    let mut app = app();
    open_text(&mut app);
    // At the present already: nothing to load.
    assert!(!jump_to_present(&app, TEXT));
    assert!(app.apply(user(UserAction::JumpToPresent(TEXT))).is_empty());

    app.apply(user(UserAction::JumpToMessage {
        channel_id: TEXT,
        message_id: Snowflake(OLD),
    }));
    app.apply(CoreEvent::Api(ApiResult::MessagesAround {
        channel_id: TEXT,
        around: Snowflake(OLD),
        items: page_ending(TEXT, OLD + 25, 50),
    }));
    app.apply(create(message(NEW, TEXT, ADA)));
    assert!(jump_to_present(&app, TEXT));

    // Back to the present: the newest page is fetched again.
    let effects = app.apply(user(UserAction::JumpToPresent(TEXT)));
    let requests = fetches(&effects);
    assert_eq!(requests.len(), 1, "{effects:?}");
    let (_, channel, before, around, limit) = requests[0];
    assert_eq!((channel, before, around, limit), (TEXT, None, None, 50));
    assert!(app.chat.nav.jump.is_none());

    let mut newest = page_ending(TEXT, LAST, 9);
    newest.insert(0, message(NEW, TEXT, ADA));
    app.apply(page(TEXT, None, newest));
    assert_eq!(loaded(&app, TEXT).last(), Some(&NEW));
    assert!(!jump_to_present(&app, TEXT));

    // Live messages are stored again.
    app.apply(create(message(NEW + 1, TEXT, ADA)));
    assert_eq!(loaded(&app, TEXT).last(), Some(&(NEW + 1)));
}

#[test]
fn history_capped_at_200_trim_to_100() {
    // Scrolling up: past 200 the newest are dropped, keeping the 100 next to the view.
    let mut app = app();
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(page(TEXT, None, page_ending(TEXT, LAST, 50)));
    let mut oldest = LAST - 49;
    for _ in 0..3 {
        app.apply(user(UserAction::ScrolledToOldest(TEXT)));
        app.apply(page(
            TEXT,
            Some(Snowflake(oldest)),
            page_ending(TEXT, oldest - 1, 50),
        ));
        oldest -= 50;
    }
    assert_eq!(loaded(&app, TEXT).len(), 200);
    assert!(!jump_to_present(&app, TEXT));

    app.apply(user(UserAction::ScrolledToOldest(TEXT)));
    app.apply(page(
        TEXT,
        Some(Snowflake(oldest)),
        page_ending(TEXT, oldest - 1, 50),
    ));
    let ids = loaded(&app, TEXT);
    assert_eq!(ids.len(), 100);
    assert_eq!(ids.first(), Some(&(oldest - 50)));
    assert_eq!(ids.last(), Some(&(oldest + 49)));
    assert!(jump_to_present(&app, TEXT));
    // Older pages still load from the oldest one.
    let effects = app.apply(user(UserAction::ScrolledToOldest(TEXT)));
    let requests = fetches(&effects);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].2, Some(Snowflake(oldest - 50)));

    // At the bottom: live messages past 200 drop the oldest instead.
    let mut app = self::app();
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(page(TEXT, None, page_ending(TEXT, LAST, 50)));
    app.apply(at_bottom(TEXT, true));
    for id in NEW..NEW + 150 {
        app.apply(create(message(id, TEXT, ADA)));
    }
    assert_eq!(loaded(&app, TEXT).len(), 200);
    app.apply(create(message(NEW + 150, TEXT, ADA)));
    let ids = loaded(&app, TEXT);
    assert_eq!(ids.len(), 100);
    assert_eq!(ids.first(), Some(&(NEW + 51)));
    assert_eq!(ids.last(), Some(&(NEW + 150)));
    assert!(!jump_to_present(&app, TEXT));
    let channel = &app.messages.by_channel[&TEXT];
    assert_eq!(channel.oldest_loaded, Some(Snowflake(NEW + 51)));
    assert!(!channel.reached_start);
}

#[test]
fn new_messages_bar_count() {
    let mut app = app();
    open_text(&mut app);
    // One unread message (LAST) after the marker.
    assert_eq!(
        new_messages_bar(&app, TEXT),
        Some(NewMessagesBar {
            count: 1,
            since: message(LAST, TEXT, ADA).timestamp,
        })
    );
    // Three more arrive while the user reads older messages.
    app.apply(at_bottom(TEXT, false));
    for id in NEW..NEW + 3 {
        app.apply(create(message(id, TEXT, ADA)));
    }
    assert_eq!(new_messages_bar(&app, TEXT).map(|bar| bar.count), Some(4));
    // No bar for a channel without a marker.
    assert_eq!(new_messages_bar(&app, QUIET), None);

    // Read: the bar goes, the divider stays.
    app.apply(at_bottom(TEXT, true));
    assert_eq!(new_messages_bar(&app, TEXT), None);
    assert_eq!(marks(&app, TEXT).1, Some(LAST));

    // The user's own message reads the channel too.
    app.apply(at_bottom(TEXT, false));
    app.apply(create(message(NEW + 3, TEXT, ADA)));
    assert!(new_messages_bar(&app, TEXT).is_some());
    app.apply(create(message(NEW + 4, TEXT, ME)));
    assert_eq!(new_messages_bar(&app, TEXT), None);

    // Opened while read, so no marker: a message arriving while scrolled up still shows
    // the bar, as the original's `unreadCount > 0`.
    app.apply(user(UserAction::SelectChannel(QUIET)));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    assert!(!app.chat.nav.markers.contains_key(&TEXT));
    app.apply(at_bottom(TEXT, false));
    app.apply(create(message(NEW + 5, TEXT, ADA)));
    assert_eq!(
        new_messages_bar(&app, TEXT),
        Some(NewMessagesBar {
            count: 1,
            since: message(NEW + 5, TEXT, ADA).timestamp,
        })
    );
}

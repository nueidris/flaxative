//! Messages, typing and read state (Foundation plan, Task 10), driven only through
//! `App::apply`. Nothing here performs I/O or waits: time passes by feeding `CoreEvent::Timer`.
//!
//! Two parts of the store that these reducers read belong to tasks that are built in
//! parallel, so the tests fill them in by hand: the channel map (`app.channels.by_id`,
//! populated from `READY` by Task 9) and the drafts (`app.ui.drafts`, written on
//! `DraftChanged` by Task 11).

use std::time::Duration;

use flaxative_core::selectors::{TimelineItem, timeline, timeline_with_offset};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    MessageState, TimerId, UserAction, mention_count, typing_users, unread,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::json;
use time::UtcOffset;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");
const MESSAGE_UPDATE: &str = include_str!("../../../fixtures/gateway/message_update.json");
const TYPING_START: &str = include_str!("../../../fixtures/gateway/typing_start.json");
const MESSAGES_PAGE: &str = include_str!("../../../fixtures/rest/messages_page.json");

/// The logged-in user of the `READY` fixture.
const ME: u64 = 1_554_240_000_000_000_001;
/// Another user ("ada"), the author of the `MESSAGE_CREATE` fixture.
const ADA: u64 = 1_554_240_000_000_000_002;
const BOB: u64 = 1_554_240_000_000_000_003;
/// Guild text channel of the `READY` fixture: last message `…0002`, read up to `…0001`, one
/// unread mention.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Guild text channel of the `READY` fixture with no messages and no read state.
const QUIET: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// DM of the `READY` fixture: last message `…0003`, read up to `…0003`.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// A channel the client has never heard of.
const UNKNOWN: Snowflake = Snowflake(1_999_999_999_999_999_999);
/// Ids for messages newer than anything in the fixtures.
const NEW: u64 = 1_554_260_000_000_000_000;

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn dispatch(fixture: &str) -> CoreEvent {
    let frame: serde_json::Value = serde_json::from_str(fixture).expect("gateway fixture");
    let name = frame["t"].as_str().expect("dispatch name");
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("dispatch"))
}

/// A store that is logged in, has received `READY`, and knows the fixture's channels.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));

    let ready = ready();
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(
        ready.clone(),
    ))));
    // READY starts the owner-scoped self-assignable role eligibility probe.
    let is_assignment_request = |effect: &Effect| matches!(
        effect,
        Effect::Api {
            req: ApiRequest::FetchExperimentAssignments { owner_id },
            ..
        } if *owner_id == Snowflake(ME)
    );
    assert_eq!(
        effects.iter().filter(|effect| is_assignment_request(effect)).count(),
        1,
        "{effects:?}"
    );
    assert!(
        effects.iter().all(|effect| {
            // The presence of `READY` (Daily use 14, `tests/own_presence.rs`).
            matches!(effect, flaxative_core::Effect::SendGateway(frame)
                if frame.op == fluxer_proto::gateway::Opcode::PresenceUpdate)
                // The app badge (Desktop shell plan, Task 13, `tests/shell_badge.rs`).
                || matches!(effect, flaxative_core::Effect::Shell(
                    flaxative_core::shell::ShellCommand::SetBadge(_)
                ))
                || is_assignment_request(effect)
        }),
        "{effects:?}"
    );
    assert_eq!(app.session.user().map(|user| user.id), Some(Snowflake(ME)));

    // What Task 9's reducer does with `READY`.
    let guild_channels = ready.guilds.into_iter().flat_map(|guild| guild.channels);
    for channel in guild_channels.chain(ready.private_channels) {
        app.channels.by_id.insert(channel.id, channel);
    }
    assert!(app.channels.by_id.contains_key(&TEXT));
    assert!(app.channels.by_id.contains_key(&QUIET));
    assert!(app.channels.by_id.contains_key(&DM));
    app
}

fn message(id: u64, channel: Snowflake, author: u64, timestamp: &str, content: &str) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {
            "id": author.to_string(),
            "username": format!("user{author}"),
            "discriminator": "0000",
        },
        "type": 0,
        "content": content,
        "timestamp": timestamp,
    }))
    .expect("message")
}

/// `count` consecutive messages by ada, oldest id `first`, newest first like the REST API.
fn page(channel: Snowflake, first: u64, count: u64) -> Vec<Message> {
    (first..first + count)
        .rev()
        .map(|id| message(id, channel, ADA, "2026-11-11T14:00:00.000Z", "x"))
        .collect()
}

fn select(channel: Snowflake) -> CoreEvent {
    CoreEvent::User(UserAction::SelectChannel(channel))
}

fn scrolled_to_oldest(channel: Snowflake) -> CoreEvent {
    CoreEvent::User(UserAction::ScrolledToOldest(channel))
}

fn messages(channel: Snowflake, before: Option<Snowflake>, items: Vec<Message>) -> CoreEvent {
    CoreEvent::Api(ApiResult::Messages {
        channel_id: channel,
        before,
        items,
    })
}

fn create(message: Message) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(message)))
}

fn draft_changed(channel: Snowflake, text: &str) -> CoreEvent {
    CoreEvent::User(UserAction::DraftChanged {
        channel_id: channel,
        text: text.to_owned(),
    })
}

fn typing_start(channel: Snowflake, user: u64) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::TypingStart {
        channel_id: channel,
        user_id: Snowflake(user),
        timestamp: 1_794_492_130,
        guild_id: None,
    })
}

/// `effects` without the app badge, which follows the read state (Desktop shell plan,
/// Task 13, `tests/shell_badge.rs`).
fn without_badge(effects: Vec<Effect>) -> Vec<Effect> {
    effects
        .into_iter()
        .filter(|effect| {
            !matches!(
                effect,
                Effect::Shell(flaxative_core::shell::ShellCommand::SetBadge(_))
            )
        })
        .collect()
}

/// The id and request of the only effect in `effects`, which must be an `Effect::Api`.
fn single_api(effects: &[Effect]) -> (EffectId, &ApiRequest) {
    match effects {
        [Effect::Api { id, req }] => (*id, req),
        other => panic!("expected exactly one Api effect, got {other:?}"),
    }
}

/// Asserts `effects` is one `FetchMessages` for `channel` with `before`, 50 at a time.
fn assert_fetch(effects: &[Effect], channel: Snowflake, before: Option<Snowflake>) -> EffectId {
    let (id, req) = single_api(effects);
    match req {
        ApiRequest::FetchMessages {
            channel_id,
            before: asked,
            around: None,
            limit,
        } => {
            assert_eq!(*channel_id, channel);
            assert_eq!(*asked, before);
            assert_eq!(*limit, 50);
        }
        other => panic!("expected FetchMessages, got {other:?}"),
    }
    id
}

/// Asserts `effects` is one `Schedule` of `after` and returns its timer.
fn single_schedule(effects: &[Effect], after: Duration) -> TimerId {
    match effects {
        [Effect::Schedule { id, after: delay }] => {
            assert_eq!(*delay, after);
            *id
        }
        other => panic!("expected exactly one Schedule effect, got {other:?}"),
    }
}

/// Opens `channel` and answers its first page with `items`.
fn load(app: &mut App, channel: Snowflake, items: Vec<Message>) {
    let effects = app.apply(select(channel));
    assert_fetch(&effects, channel, None);
    let effects = app.apply(messages(channel, None, items));
    assert!(effects.is_empty(), "{effects:?}");
}

/// Types `text` into the composer of `channel` and sends it; returns the request's id and
/// nonce. (Storing the draft is Task 11's reducer; here it is written directly.)
fn send(app: &mut App, channel: Snowflake, text: &str) -> (EffectId, String) {
    app.ui.drafts.insert(channel, text.to_owned());
    let effects = app.apply(CoreEvent::User(UserAction::SendDraft(channel)));
    let (id, req) = single_api(&effects);
    match req {
        ApiRequest::SendMessage {
            channel_id,
            content,
            nonce,
        } => {
            assert_eq!(*channel_id, channel);
            assert_eq!(content, text.trim());
            (id, nonce.clone())
        }
        other => panic!("expected SendMessage, got {other:?}"),
    }
}

fn state_of(app: &App, channel: Snowflake, id: Snowflake) -> Option<MessageState> {
    let record = app.messages.by_channel.get(&channel)?.items.get(&id)?;
    Some(record.state)
}

fn ids(app: &App, channel: Snowflake) -> Vec<u64> {
    app.messages.by_channel[&channel]
        .items
        .keys()
        .map(|id| id.0)
        .collect()
}

#[test]
fn select_channel_fetches_first_page_once() {
    let mut app = app();

    let effects = app.apply(select(TEXT));
    let id = assert_fetch(&effects, TEXT, None);
    assert_eq!(app.messages.by_channel[&TEXT].loading, Some(id));

    // Selecting again while the page is on its way, and after it arrived, fetches nothing.
    assert!(app.apply(select(TEXT)).is_empty());
    app.apply(messages(TEXT, None, page(TEXT, NEW, 3)));
    assert_eq!(app.messages.by_channel[&TEXT].loading, None);
    assert_eq!(ids(&app, TEXT), [NEW, NEW + 1, NEW + 2]);
    assert!(app.apply(select(TEXT)).is_empty());
}

#[test]
fn select_channel_with_no_messages_does_not_refetch() {
    let mut app = app();
    load(&mut app, QUIET, Vec::new());
    assert!(app.messages.by_channel[&QUIET].reached_start);
    assert!(app.apply(select(QUIET)).is_empty());
}

#[test]
fn failed_first_page_is_fetched_again_on_the_next_select() {
    let mut app = app();
    let id = assert_fetch(&app.apply(select(TEXT)), TEXT, None);
    let failed = CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("connection reset".to_owned()),
    };
    assert!(app.apply(failed).is_empty());
    assert_eq!(app.messages.by_channel[&TEXT].loading, None);
    assert_fetch(&app.apply(select(TEXT)), TEXT, None);
}

#[test]
fn scroll_to_oldest_pages_with_before() {
    let mut app = app();

    // Nothing to page before the first page is there.
    assert!(app.apply(scrolled_to_oldest(TEXT)).is_empty());
    assert_fetch(&app.apply(select(TEXT)), TEXT, None);
    assert!(app.apply(scrolled_to_oldest(TEXT)).is_empty());

    app.apply(messages(TEXT, None, page(TEXT, NEW + 50, 50)));
    let channel = &app.messages.by_channel[&TEXT];
    assert_eq!(channel.oldest_loaded, Some(Snowflake(NEW + 50)));
    assert!(!channel.reached_start);

    let effects = app.apply(scrolled_to_oldest(TEXT));
    let id = assert_fetch(&effects, TEXT, Some(Snowflake(NEW + 50)));
    assert_eq!(app.messages.by_channel[&TEXT].loading, Some(id));
    // One page at a time.
    assert!(app.apply(scrolled_to_oldest(TEXT)).is_empty());

    app.apply(messages(
        TEXT,
        Some(Snowflake(NEW + 50)),
        page(TEXT, NEW, 50),
    ));
    let channel = &app.messages.by_channel[&TEXT];
    assert_eq!(channel.items.len(), 100);
    assert_eq!(channel.oldest_loaded, Some(Snowflake(NEW)));
    assert_eq!(channel.loading, None);

    let effects = app.apply(scrolled_to_oldest(TEXT));
    assert_fetch(&effects, TEXT, Some(Snowflake(NEW)));
}

#[test]
fn page_that_was_not_asked_for_is_dropped() {
    let mut app = app();
    // No request at all.
    app.apply(messages(TEXT, None, page(TEXT, NEW, 3)));
    assert!(!app.messages.by_channel.contains_key(&TEXT));

    load(&mut app, TEXT, page(TEXT, NEW + 50, 50));
    app.apply(scrolled_to_oldest(TEXT));
    // An answer for another cursor than the one that is loading.
    app.apply(messages(
        TEXT,
        Some(Snowflake(NEW + 70)),
        page(TEXT, NEW, 3),
    ));
    let channel = &app.messages.by_channel[&TEXT];
    assert_eq!(channel.items.len(), 50);
    assert!(channel.loading.is_some());
}

#[test]
fn short_page_marks_reached_start() {
    let mut app = app();
    let fixture: Vec<Message> = serde_json::from_str(MESSAGES_PAGE).expect("messages_page fixture");
    assert_eq!(fixture.len(), 4);
    let channel_id = fixture[0].channel_id;
    let oldest = fixture.iter().map(|message| message.id).min();

    load(&mut app, channel_id, fixture);
    let channel = &app.messages.by_channel[&channel_id];
    assert!(channel.reached_start);
    assert_eq!(channel.items.len(), 4);
    assert_eq!(channel.oldest_loaded, oldest);
    assert!(
        channel
            .items
            .values()
            .all(|record| record.state == MessageState::Sent)
    );

    assert!(app.apply(scrolled_to_oldest(channel_id)).is_empty());
}

/// Review Focus 2.
#[test]
fn message_create_unknown_channel_is_ignored() {
    let mut app = app();
    let channels_before = app.channels.by_id.len();
    let read_states_before = app.read_state.by_channel.len();

    let stray = message(
        NEW,
        UNKNOWN,
        ADA,
        "2026-11-11T14:00:00.000Z",
        "who is this for",
    );
    let effects = app.apply(create(stray));

    assert!(effects.is_empty(), "{effects:?}");
    assert!(!app.messages.by_channel.contains_key(&UNKNOWN));
    assert_eq!(app.channels.by_id.len(), channels_before);
    assert_eq!(app.read_state.by_channel.len(), read_states_before);
    assert!(!unread(&app, UNKNOWN));
    assert_eq!(mention_count(&app, UNKNOWN), 0);
    assert!(timeline(&app, UNKNOWN).is_empty());

    // The rest of the unknown channel's traffic is just as harmless.
    for event in [
        typing_start(UNKNOWN, ADA),
        CoreEvent::Gateway(GatewayEvent::MessageDelete {
            id: Snowflake(NEW),
            channel_id: UNKNOWN,
            guild_id: None,
        }),
        CoreEvent::Gateway(GatewayEvent::MessageDeleteBulk {
            ids: vec![Snowflake(NEW)],
            channel_id: UNKNOWN,
            guild_id: None,
        }),
        CoreEvent::User(UserAction::MarkRead(UNKNOWN)),
        CoreEvent::User(UserAction::SendDraft(UNKNOWN)),
        draft_changed(UNKNOWN, "hello"),
    ] {
        let effects = app.apply(event);
        assert!(effects.is_empty(), "{effects:?}");
    }
    assert!(typing_users(&app, UNKNOWN).is_empty());
    assert!(!app.messages.by_channel.contains_key(&UNKNOWN));
}

#[test]
fn message_create_in_a_channel_that_is_not_loaded_only_moves_the_unread_marker() {
    let mut app = app();
    assert!(!unread(&app, QUIET));

    let effects = app.apply(create(message(
        NEW,
        QUIET,
        ADA,
        "2026-11-11T14:00:00.000Z",
        "hi",
    )));

    // Nothing but its desktop notification (the guild is at all messages, the original's
    // default, Daily use 13).
    assert!(
        effects
            .iter()
            .all(|effect| matches!(effect, Effect::Notify(_))),
        "{effects:?}"
    );
    // Not stored: the history around it is not loaded, and a lone message would look like
    // the whole channel.
    assert!(!app.messages.by_channel.contains_key(&QUIET));
    assert_eq!(
        app.channels.by_id[&QUIET].last_message_id,
        Some(Snowflake(NEW))
    );
    assert!(unread(&app, QUIET));
    assert_fetch(&app.apply(select(QUIET)), QUIET, None);
}

#[test]
fn message_create_while_the_first_page_loads_is_kept() {
    let mut app = app();
    app.apply(select(TEXT));
    app.apply(create(message(
        NEW + 9,
        TEXT,
        ADA,
        "2026-11-11T14:00:00.000Z",
        "just now",
    )));
    // The page was computed before that message existed.
    app.apply(messages(TEXT, None, page(TEXT, NEW, 3)));
    assert_eq!(ids(&app, TEXT), [NEW, NEW + 1, NEW + 2, NEW + 9]);
    assert_eq!(
        app.messages.by_channel[&TEXT].oldest_loaded,
        Some(Snowflake(NEW))
    );
}

#[test]
fn message_update_merges_and_delete_removes() {
    let mut app = app();
    load(&mut app, TEXT, page(TEXT, NEW, 3));

    app.apply(dispatch(MESSAGE_CREATE));
    let id = Snowflake(1_554_250_000_000_000_002);
    app.messages
        .by_channel
        .get_mut(&TEXT)
        .expect("channel")
        .items
        .get_mut(&id)
        .expect("message")
        .message
        .webhook_id = Some(Snowflake(99));
    let record = &app.messages.by_channel[&TEXT].items[&id];
    assert_eq!(record.message.content, "hello from the gateway");
    assert_eq!(record.message.edited_timestamp, None);

    app.apply(dispatch(MESSAGE_UPDATE));
    let record = &app.messages.by_channel[&TEXT].items[&id];
    assert_eq!(record.message.content, "hello from the gateway (edited)");
    assert_eq!(
        record.message.edited_timestamp.map(|at| at.to_string()),
        Some("2026-11-11T14:03:30.004Z".to_owned())
    );
    assert_eq!(record.message.author.username, "ada");
    assert_eq!(record.message.webhook_id, Some(Snowflake(99)), "identity survives full update");

    // A partial update (an embed resolving) leaves text and webhook identity alone.
    let partial = GatewayEvent::from_dispatch(
        "MESSAGE_UPDATE",
        json!({
            "id": id.to_string(),
            "channel_id": TEXT.to_string(),
            "embeds": [{"type": "link", "url": "https://example.org"}],
        }),
    )
    .expect("partial update");
    app.apply(CoreEvent::Gateway(partial));
    let record = &app.messages.by_channel[&TEXT].items[&id];
    assert_eq!(record.message.content, "hello from the gateway (edited)");
    assert_eq!(record.message.embeds.len(), 1);
    assert!(record.message.edited_timestamp.is_some());
    assert_eq!(record.message.webhook_id, Some(Snowflake(99)), "identity survives partial update");

    // An update for a message that is not loaded changes nothing.
    let stray = GatewayEvent::from_dispatch(
        "MESSAGE_UPDATE",
        json!({"id": "5", "channel_id": TEXT.to_string(), "content": "?"}),
    )
    .expect("stray update");
    app.apply(CoreEvent::Gateway(stray));
    assert_eq!(app.messages.by_channel[&TEXT].items.len(), 4);

    app.apply(CoreEvent::Gateway(GatewayEvent::MessageDelete {
        id,
        channel_id: TEXT,
        guild_id: None,
    }));
    assert_eq!(ids(&app, TEXT), [NEW, NEW + 1, NEW + 2]);

    app.apply(CoreEvent::Gateway(GatewayEvent::MessageDeleteBulk {
        ids: vec![Snowflake(NEW), Snowflake(NEW + 2), Snowflake(7)],
        channel_id: TEXT,
        guild_id: None,
    }));
    assert_eq!(ids(&app, TEXT), [NEW + 1]);

    app.apply(CoreEvent::Api(ApiResult::Deleted {
        channel_id: TEXT,
        message_id: Snowflake(NEW + 1),
    }));
    assert!(ids(&app, TEXT).is_empty());
}

#[test]
fn pending_message_replaced_by_create_with_same_nonce() {
    let mut app = app();
    load(&mut app, TEXT, page(TEXT, NEW, 3));

    let (_, nonce) = send(&mut app, TEXT, "  on my way  ");
    let provisional: Snowflake = nonce.parse().expect("the nonce is a u64 in decimal");
    assert!(
        provisional > Snowflake(NEW + 2),
        "the pending message sorts after everything loaded"
    );
    assert!(
        !app.ui.drafts.contains_key(&TEXT),
        "sending takes the draft"
    );

    let channel = &app.messages.by_channel[&TEXT];
    assert_eq!(channel.pending.len(), 1);
    assert_eq!(channel.pending[0].nonce, nonce);
    assert_eq!(channel.pending[0].content, "on my way");
    let record = &channel.items[&provisional];
    assert_eq!(record.state, MessageState::Pending);
    assert_eq!(record.message.content, "on my way");
    assert_eq!(record.message.author.id, Snowflake(ME));
    assert_eq!(record.message.timestamp, channel.pending[0].created_at);
    assert_eq!(channel.items.len(), 4);

    // The gateway echo arrives with the real id and the nonce.
    let real = Snowflake(NEW + 500);
    let mut echo = message(real.0, TEXT, ME, "2026-11-11T14:05:00.000Z", "on my way");
    echo.nonce = Some(nonce.clone());
    let effects = app.apply(create(echo.clone()));
    assert!(effects.is_empty(), "{effects:?}");

    let channel = &app.messages.by_channel[&TEXT];
    assert!(channel.pending.is_empty());
    assert!(!channel.items.contains_key(&provisional));
    assert_eq!(channel.items[&real].state, MessageState::Sent);
    assert_eq!(channel.items.len(), 4);

    // The REST answer for the same send changes nothing more.
    echo.nonce = None;
    let effects = app.apply(CoreEvent::Api(ApiResult::Sent {
        nonce,
        message: Box::new(echo),
    }));
    assert!(effects.is_empty(), "{effects:?}");
    let channel = &app.messages.by_channel[&TEXT];
    assert_eq!(channel.items.len(), 4);
    assert_eq!(channel.items[&real].state, MessageState::Sent);
    // My own message does not make the channel unread.
    assert!(!unread(&app, TEXT));
}

/// #1559: the gateway's echo settles a send, the message is deleted (a purge of the notes,
/// a quick delete), and only then does the REST answer of the send arrive: the server sent
/// them in the other order, but on another connection. The deleted message stays deleted.
#[test]
fn a_message_deleted_after_its_echo_is_not_brought_back_by_the_rest_answer() {
    let mut app = app();
    load(&mut app, TEXT, page(TEXT, NEW, 3));
    let (_, nonce) = send(&mut app, TEXT, "Buy milk");
    let real = Snowflake(NEW + 500);
    let mut echo = message(real.0, TEXT, ME, "2026-11-11T14:05:00.000Z", "Buy milk");
    echo.nonce = Some(nonce.clone());
    app.apply(create(echo.clone()));
    assert_eq!(state_of(&app, TEXT, real), Some(MessageState::Sent));

    app.apply(CoreEvent::Gateway(GatewayEvent::MessageDeleteBulk {
        ids: vec![Snowflake(NEW), Snowflake(NEW + 1), Snowflake(NEW + 2), real],
        channel_id: TEXT,
        guild_id: None,
    }));
    assert!(ids(&app, TEXT).is_empty());

    echo.nonce = None;
    app.apply(CoreEvent::Api(ApiResult::Sent {
        nonce,
        message: Box::new(echo),
    }));
    assert!(ids(&app, TEXT).is_empty(), "the purged message came back");
    assert!(app.messages.by_channel[&TEXT].pending.is_empty());
}

#[test]
fn pending_message_replaced_by_the_rest_answer_alone() {
    let mut app = app();
    load(&mut app, TEXT, page(TEXT, NEW, 3));
    let (_, first) = send(&mut app, TEXT, "one");
    let (_, second) = send(&mut app, TEXT, "two");
    assert_ne!(first, second, "every send gets its own nonce");
    assert!(first.parse::<u64>().expect("nonce") < second.parse::<u64>().expect("nonce"));

    let real = Snowflake(NEW + 500);
    // The REST answer does not echo the nonce in the message itself.
    let answer = message(real.0, TEXT, ME, "2026-11-11T14:05:00.000Z", "one");
    app.apply(CoreEvent::Api(ApiResult::Sent {
        nonce: first,
        message: Box::new(answer),
    }));

    let channel = &app.messages.by_channel[&TEXT];
    assert_eq!(channel.pending.len(), 1);
    assert_eq!(channel.pending[0].nonce, second);
    assert_eq!(channel.items[&real].state, MessageState::Sent);
    assert_eq!(channel.items.len(), 5);
}

#[test]
fn empty_draft_is_not_sent() {
    let mut app = app();
    load(&mut app, TEXT, page(TEXT, NEW, 3));
    assert!(
        app.apply(CoreEvent::User(UserAction::SendDraft(TEXT)))
            .is_empty()
    );
    app.ui.drafts.insert(TEXT, "  \n ".to_owned());
    assert!(
        app.apply(CoreEvent::User(UserAction::SendDraft(TEXT)))
            .is_empty()
    );
    assert!(app.messages.by_channel[&TEXT].pending.is_empty());
}

#[test]
fn send_failure_marks_failed_and_retry_resends() {
    let mut app = app();
    load(&mut app, TEXT, page(TEXT, NEW, 3));
    let (id, nonce) = send(&mut app, TEXT, "is anyone there");
    let provisional: Snowflake = nonce.parse().expect("nonce");
    let retry = CoreEvent::User(UserAction::RetrySend {
        nonce: nonce.clone(),
    });

    // Retrying something that has not failed does nothing.
    assert!(app.apply(retry.clone()).is_empty());

    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("connection reset".to_owned()),
    });
    assert!(effects.is_empty(), "sends are never retried silently");
    assert_eq!(
        state_of(&app, TEXT, provisional),
        Some(MessageState::Failed)
    );
    assert_eq!(app.messages.by_channel[&TEXT].pending.len(), 1);

    let effects = app.apply(retry.clone());
    let (retry_id, req) = single_api(&effects);
    assert_ne!(retry_id, id);
    match req {
        ApiRequest::SendMessage {
            channel_id,
            content,
            nonce: resent,
        } => {
            assert_eq!(*channel_id, TEXT);
            assert_eq!(content, "is anyone there");
            assert_eq!(*resent, nonce);
        }
        other => panic!("expected SendMessage, got {other:?}"),
    }
    assert_eq!(
        state_of(&app, TEXT, provisional),
        Some(MessageState::Pending)
    );
    // A second click while the retry is on its way does not send twice.
    assert!(app.apply(retry).is_empty());

    let real = Snowflake(NEW + 500);
    app.apply(CoreEvent::Api(ApiResult::Sent {
        nonce,
        message: Box::new(message(
            real.0,
            TEXT,
            ME,
            "2026-11-11T14:05:00.000Z",
            "is anyone there",
        )),
    }));
    assert_eq!(state_of(&app, TEXT, provisional), None);
    assert_eq!(state_of(&app, TEXT, real), Some(MessageState::Sent));
    assert!(app.messages.by_channel[&TEXT].pending.is_empty());
}

#[test]
fn typing_throttled_to_8s() {
    let mut app = app();

    let effects = app.apply(draft_changed(TEXT, "h"));
    let timer = match effects.as_slice() {
        [
            Effect::Api {
                req: ApiRequest::Typing { channel_id },
                ..
            },
            Effect::Schedule { id, after },
        ] => {
            assert_eq!(*channel_id, TEXT);
            assert_eq!(*after, Duration::from_secs(8));
            *id
        }
        other => panic!("expected Typing then Schedule, got {other:?}"),
    };

    // More keystrokes inside the window send nothing.
    assert!(app.apply(draft_changed(TEXT, "he")).is_empty());
    assert!(app.apply(draft_changed(TEXT, "hel")).is_empty());
    // Another channel has its own window.
    let effects = app.apply(draft_changed(DM, "x"));
    assert!(matches!(
        effects.as_slice(),
        [Effect::Api { req: ApiRequest::Typing { channel_id }, .. }, Effect::Schedule { .. }]
            if *channel_id == DM
    ));

    // 8 s later the window is over.
    assert!(app.apply(CoreEvent::Timer(timer)).is_empty());
    let effects = app.apply(draft_changed(TEXT, "hell"));
    assert!(matches!(
        effects.as_slice(),
        [Effect::Api { req: ApiRequest::Typing { channel_id }, .. }, Effect::Schedule { .. }]
            if *channel_id == TEXT
    ));
    assert!(app.apply(draft_changed(TEXT, "hello")).is_empty());
}

#[test]
fn clearing_the_draft_or_sending_does_not_announce_typing() {
    let mut app = app();
    assert!(app.apply(draft_changed(TEXT, "")).is_empty());
    assert!(app.apply(draft_changed(TEXT, "   ")).is_empty());

    // After a send the next keystroke announces typing at once.
    load(&mut app, TEXT, page(TEXT, NEW, 3));
    assert_eq!(app.apply(draft_changed(TEXT, "a")).len(), 2);
    send(&mut app, TEXT, "a");
    assert_eq!(app.apply(draft_changed(TEXT, "b")).len(), 2);
}

#[test]
fn typing_indicator_expires_after_10s() {
    let mut app = app();
    assert!(typing_users(&app, TEXT).is_empty());

    let effects = app.apply(dispatch(TYPING_START));
    let first = single_schedule(&effects, Duration::from_secs(10));
    assert_eq!(typing_users(&app, TEXT), [Snowflake(ADA)]);
    assert!(typing_users(&app, DM).is_empty());

    // Still typing 5 s later: the indicator now lasts until 10 s after this event.
    let effects = app.apply(typing_start(TEXT, ADA));
    let second = single_schedule(&effects, Duration::from_secs(10));
    assert_ne!(first, second);
    let effects = app.apply(typing_start(TEXT, BOB));
    let bob = single_schedule(&effects, Duration::from_secs(10));
    assert_eq!(typing_users(&app, TEXT), [Snowflake(ADA), Snowflake(BOB)]);

    assert!(app.apply(CoreEvent::Timer(first)).is_empty());
    assert_eq!(typing_users(&app, TEXT), [Snowflake(ADA), Snowflake(BOB)]);

    assert!(app.apply(CoreEvent::Timer(second)).is_empty());
    assert_eq!(typing_users(&app, TEXT), [Snowflake(BOB)]);

    assert!(app.apply(CoreEvent::Timer(bob)).is_empty());
    assert!(typing_users(&app, TEXT).is_empty());
    assert!(app.typing.by_channel.is_empty());
}

#[test]
fn typing_indicator_ends_with_the_message_and_ignores_myself() {
    let mut app = app();
    app.apply(typing_start(TEXT, ADA));
    assert!(app.apply(typing_start(TEXT, ME)).is_empty());
    assert_eq!(typing_users(&app, TEXT), [Snowflake(ADA)]);

    app.apply(dispatch(MESSAGE_CREATE));
    assert!(typing_users(&app, TEXT).is_empty());
}

#[test]
fn unread_derived_from_last_message_ids() {
    let mut app = app();

    // From `READY`: read up to …0001, the channel's last message is …0002.
    assert!(unread(&app, TEXT));
    assert_eq!(mention_count(&app, TEXT), 1);
    // Read up to the last message.
    assert!(!unread(&app, DM));
    assert_eq!(mention_count(&app, DM), 0);
    // No messages at all.
    assert!(!unread(&app, QUIET));
    assert_eq!(mention_count(&app, QUIET), 0);

    // A message in a channel that is not selected: unread, and a mention of the user (any
    // message of an unmuted DM is one) counts at once, as the original's `recordUnread`
    // (`ReadStates.ts:566-576`; #644): the server sends no read state for it.
    let mut mention = message(NEW, DM, ADA, "2026-11-11T14:00:00.000Z", "@charles look");
    mention.mention_everyone = true;
    let effects = app.apply(create(mention));
    // Nothing but the desktop notification a DM calls for (Task 23), and the app badge
    // that counts the new mention (Desktop shell plan, Task 13).
    assert!(
        matches!(
            effects.as_slice(),
            [
                Effect::Notify(_),
                Effect::Shell(flaxative_core::shell::ShellCommand::SetBadge(
                    flaxative_core::shell::BadgeState::Count(2)
                ))
            ]
        ),
        "{effects:?}"
    );
    assert!(unread(&app, DM));
    assert_eq!(mention_count(&app, DM), 1);

    // A channel that was never read is unread as soon as it has a message.
    app.apply(create(message(
        NEW + 1,
        QUIET,
        ADA,
        "2026-11-11T14:00:01.000Z",
        "first",
    )));
    assert!(unread(&app, QUIET));

    // An older message arriving late does not move the marker back.
    app.apply(create(message(
        NEW - 5,
        DM,
        ADA,
        "2026-11-11T13:00:00.000Z",
        "late",
    )));
    assert_eq!(
        app.channels.by_id[&DM].last_message_id,
        Some(Snowflake(NEW))
    );
}

#[test]
fn own_message_does_not_make_a_channel_unread() {
    let mut app = app();
    assert!(!unread(&app, DM));
    app.apply(create(message(
        NEW,
        DM,
        ME,
        "2026-11-11T14:00:00.000Z",
        "sent from my phone",
    )));
    assert!(!unread(&app, DM));
    assert_eq!(
        app.read_state.by_channel[&DM].last_message_id,
        Some(Snowflake(NEW))
    );
}

#[test]
fn ack_updates_read_state() {
    let mut app = app();
    assert!(unread(&app, TEXT));

    // Read on another device.
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::MessageAck {
        channel_id: TEXT,
        message_id: Snowflake(1_554_250_000_000_000_002),
        mention_count: 0,
    }));
    // Only the app badge, cleared (Desktop shell plan, Task 13).
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Shell(
                flaxative_core::shell::ShellCommand::SetBadge(
                    flaxative_core::shell::BadgeState::None
                )
            )]
        ),
        "{effects:?}"
    );
    assert!(!unread(&app, TEXT));
    assert_eq!(mention_count(&app, TEXT), 0);

    // Nothing to mark.
    assert!(
        app.apply(CoreEvent::User(UserAction::MarkRead(TEXT)))
            .is_empty()
    );

    app.apply(create(message(
        NEW,
        TEXT,
        ADA,
        "2026-11-11T14:00:00.000Z",
        "new",
    )));
    assert!(unread(&app, TEXT));

    // Read here: acknowledged on the server and applied at once.
    let effects = without_badge(app.apply(CoreEvent::User(UserAction::MarkRead(TEXT))));
    match single_api(&effects).1 {
        ApiRequest::Ack {
            channel_id,
            message_id,
        } => {
            assert_eq!(*channel_id, TEXT);
            assert_eq!(*message_id, Snowflake(NEW));
        }
        other => panic!("expected Ack, got {other:?}"),
    }
    assert!(!unread(&app, TEXT));
    assert!(
        app.apply(CoreEvent::User(UserAction::MarkRead(TEXT)))
            .is_empty()
    );
    assert!(app.apply(CoreEvent::Api(ApiResult::AckOk)).is_empty());

    // A channel without a read state gets one.
    app.apply(create(message(
        NEW + 1,
        QUIET,
        ADA,
        "2026-11-11T14:00:01.000Z",
        "first",
    )));
    assert_eq!(
        without_badge(app.apply(CoreEvent::User(UserAction::MarkRead(QUIET)))).len(),
        1
    );
    assert!(!unread(&app, QUIET));

    // The server's count wins, also when it grows.
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageAck {
        channel_id: TEXT,
        message_id: Snowflake(NEW),
        mention_count: 3,
    }));
    assert_eq!(mention_count(&app, TEXT), 3);
}

/// What `timeline` returned, as `"-- 2026-11-10"` for a separator and `"<id>"` or `"<id>+"`
/// (grouped with the previous message) for a message.
fn describe(items: &[TimelineItem<'_>]) -> Vec<String> {
    items
        .iter()
        .map(|item| match item {
            TimelineItem::DaySeparator(date) => format!("-- {date}"),
            TimelineItem::NewMessagesMarker => "-- new".to_owned(),
            TimelineItem::Message {
                record,
                grouped_with_previous,
                ..
            } => format!(
                "{}{}",
                record.message.id.0 - NEW,
                if *grouped_with_previous { "+" } else { "" }
            ),
        })
        .collect()
}

#[test]
fn timeline_groups_and_separates_days() {
    let mut app = app();

    let mut reply = message(NEW + 6, TEXT, BOB, "2026-11-11T00:10:00.000Z", "a reply");
    reply.r#type = fluxer_proto::MessageType::Reply;
    let mut join = message(NEW + 8, TEXT, BOB, "2026-11-11T00:12:00.000Z", "");
    join.r#type = fluxer_proto::MessageType::UserJoin;
    let history = vec![
        message(NEW + 1, TEXT, ADA, "2026-11-10T23:50:00.000Z", "first"),
        // Same author, two minutes later.
        message(NEW + 2, TEXT, ADA, "2026-11-10T23:52:00.000Z", "second"),
        // Another author.
        message(NEW + 3, TEXT, BOB, "2026-11-10T23:53:00.000Z", "hi"),
        // Same author, but the next day.
        message(NEW + 4, TEXT, BOB, "2026-11-11T00:01:00.000Z", "midnight"),
        // Same author, more than seven minutes later.
        message(NEW + 5, TEXT, BOB, "2026-11-11T00:08:00.001Z", "much later"),
        reply,
        // Follows a reply by the same author: a reply is still a user message.
        message(NEW + 7, TEXT, BOB, "2026-11-11T00:11:00.000Z", "and more"),
        join,
        // Follows a system message.
        message(NEW + 9, TEXT, BOB, "2026-11-11T00:13:00.000Z", "welcome"),
        // Exactly seven minutes later still groups.
        message(NEW + 10, TEXT, BOB, "2026-11-11T00:20:00.000Z", "edge"),
    ];
    load(&mut app, TEXT, history.into_iter().rev().collect());

    assert_eq!(
        describe(&timeline(&app, TEXT)),
        [
            "-- 2026-11-10",
            "1",
            "2+",
            "3",
            "-- 2026-11-11",
            "4",
            "5",
            "6",
            "7+",
            "8",
            "9",
            "10+"
        ]
    );

    // Five hours west of UTC all of it happened on the 10th.
    let west = UtcOffset::from_hms(-5, 0, 0).expect("offset");
    assert_eq!(
        describe(&timeline_with_offset(&app, TEXT, west)),
        [
            "-- 2026-11-10",
            "1",
            "2+",
            "3",
            "4",
            "5",
            "6",
            "7+",
            "8",
            "9",
            "10+"
        ]
    );

    // A message being sent is part of the timeline, after everything else.
    let (_, nonce) = send(&mut app, TEXT, "mine");
    let described = describe(&timeline(&app, TEXT));
    assert_eq!(described.len(), 13);
    let provisional: Snowflake = nonce.parse().expect("nonce");
    match timeline(&app, TEXT).last() {
        Some(TimelineItem::Message { record, .. }) => {
            assert_eq!(record.message.id, provisional);
            assert_eq!(record.state, MessageState::Pending);
        }
        other => panic!("expected the pending message last, got {other:?}"),
    }
}

#[test]
fn ready_after_a_reconnect_reloads_open_channels() {
    let mut app = app();
    load(&mut app, TEXT, page(TEXT, NEW, 3));
    load(&mut app, DM, page(DM, NEW + 10, 50));
    app.apply(typing_start(TEXT, ADA));
    let (_, nonce) = send(&mut app, TEXT, "sent while offline");
    let provisional: Snowflake = nonce.parse().expect("nonce");

    // A fresh session (not a resume): events may have been missed.
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    let mut fetched: Vec<Snowflake> = effects
        .iter()
        // Every READY is followed by the own presence's op 3 (#1154).
        .filter(|effect| {
            !matches!(effect, Effect::SendGateway(envelope) if envelope.op == fluxer_proto::gateway::Opcode::PresenceUpdate)
        })
        .map(|effect| match effect {
            Effect::Api {
                req:
                    ApiRequest::FetchMessages {
                        channel_id,
                        before: None,
                        around: None,
                        limit: 50,
                    },
                ..
            } => *channel_id,
            other => panic!("expected a first-page fetch, got {other:?}"),
        })
        .collect();
    fetched.sort();
    assert_eq!(fetched, [TEXT, DM]);

    // History is dropped until the fresh page arrives; the unsent message stays.
    assert_eq!(ids(&app, TEXT), [provisional.0]);
    assert!(ids(&app, DM).is_empty());
    assert!(app.messages.by_channel[&DM].loading.is_some());
    assert!(!app.messages.by_channel[&DM].reached_start);
    assert!(typing_users(&app, TEXT).is_empty());

    app.apply(messages(DM, None, page(DM, NEW + 20, 50)));
    assert_eq!(app.messages.by_channel[&DM].items.len(), 50);
    assert_eq!(
        app.messages.by_channel[&DM].oldest_loaded,
        Some(Snowflake(NEW + 20))
    );
}

#[test]
fn channel_delete_drops_its_messages_typing_and_read_state() {
    let mut app = app();
    load(&mut app, TEXT, page(TEXT, NEW, 3));
    app.apply(typing_start(TEXT, ADA));
    let channel = app.channels.by_id[&TEXT].clone();

    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelDelete(Box::new(
        channel,
    ))));
    // What Task 9's reducer does with `CHANNEL_DELETE`.
    app.channels.by_id.remove(&TEXT);

    assert!(!app.messages.by_channel.contains_key(&TEXT));
    assert!(!app.read_state.by_channel.contains_key(&TEXT));
    assert!(typing_users(&app, TEXT).is_empty());
    assert!(!unread(&app, TEXT));
}

#[test]
fn logout_forgets_messages_typing_and_read_state() {
    let mut app = app();
    load(&mut app, TEXT, page(TEXT, NEW, 3));
    app.apply(typing_start(TEXT, ADA));
    assert!(!app.read_state.by_channel.is_empty());

    app.apply(CoreEvent::User(UserAction::Logout));

    assert!(app.messages.by_channel.is_empty());
    assert!(app.typing.by_channel.is_empty());
    assert!(app.read_state.by_channel.is_empty());
    // Nothing is reduced while logged out.
    assert!(app.apply(select(TEXT)).is_empty());
    assert!(app.messages.by_channel.is_empty());
}

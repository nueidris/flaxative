//! Reactions (Text chat plan, Task 13; spec §6.2 "Reactions"): optimistic toggles, the
//! server's echoes (single and `MESSAGE_REACTION_ADD_MANY`), removal events, failures and
//! 429 retries, the permission and 30-emoji checks, the reactors list, quick reactions, and
//! a property test that any interleaving converges to the server's counts.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

use flaxative_core::chat::{EmojiRef, KNOWN_PRUNE_AT, PickTarget, ReactionRefusal};
use flaxative_core::selectors::{ReactionModel, quick_reactions, reactions};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId, TimerId,
    UserAction,
};
use flaxative_emoji::Frecency;
use fluxer_proto::gateway::{ReactionAddMany, ReactionAddManyEntry, ReactionEvent};
use fluxer_proto::models::{GuildEmoji, ReactionUsersPage};
use fluxer_proto::{
    GatewayEvent, LoginResponse, Message, ReactionEmoji, ReadyPayload, Snowflake, WellKnown,
};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const ADD_MANY: &str = include_str!("../../../fixtures/gateway/message_reaction_add_many.json");
const ADD_GUILD: &str = include_str!("../../../fixtures/gateway/message_reaction_add_guild.json");
const REMOVE: &str = include_str!("../../../fixtures/gateway/message_reaction_remove.json");
const REMOVE_EMOJI: &str =
    include_str!("../../../fixtures/gateway/message_reaction_remove_emoji.json");
const REMOVE_ALL: &str = include_str!("../../../fixtures/gateway/message_reaction_remove_all.json");
const REACTION_USERS: &str = include_str!("../../../fixtures/rest/reaction_users.json");

/// The logged-in user of the fixtures (charlie, owner of the fixture guild).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const BOB: Snowflake = Snowflake(1_554_240_000_000_000_003);
/// Guild text channel of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The message the guild reaction fixtures react to.
const MESSAGE: Snowflake = Snowflake(1_554_250_000_000_000_002);
/// The fixture guild's custom emoji.
const PARTY: Snowflake = Snowflake(1_554_260_000_000_000_010);

fn ready_json() -> Value {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    frame["d"].clone()
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

/// Logged in, `READY` (as `ready` says) received, `TEXT` open with `MESSAGE` carrying
/// `reactions`.
fn app_with(ready: Value, reactions: Value) -> App {
    let mut app = new_app();
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let ready: ReadyPayload = serde_json::from_value(ready).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    assert_eq!(app.session.user().map(|me| me.id), Some(ME));

    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: vec![message(MESSAGE, reactions)],
    }));
    assert!(app.messages.by_channel[&TEXT].items.contains_key(&MESSAGE));
    app
}

fn fresh_app() -> App {
    app_with(ready_json(), json!([]))
}

fn message(id: Snowflake, reactions: Value) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": TEXT.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "hi",
        "timestamp": "2026-11-11T14:00:00.000Z",
        "reactions": reactions,
    }))
    .expect("message")
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn dispatch(fixture: &str) -> CoreEvent {
    let frame: Value = serde_json::from_str(fixture).expect("gateway fixture");
    let name = frame["t"].as_str().expect("dispatch name");
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("dispatch"))
}

fn unicode(name: &str) -> ReactionEmoji {
    ReactionEmoji {
        id: None,
        name: name.to_owned(),
        animated: false,
    }
}

fn party() -> ReactionEmoji {
    ReactionEmoji {
        id: Some(PARTY),
        name: "fluxer_party".to_owned(),
        animated: true,
    }
}

fn toggle(emoji: &ReactionEmoji) -> CoreEvent {
    user(UserAction::ToggleReaction {
        channel_id: TEXT,
        message_id: MESSAGE,
        emoji: emoji.clone(),
    })
}

fn reaction_event(user_id: Snowflake, emoji: &ReactionEmoji) -> ReactionEvent {
    ReactionEvent {
        channel_id: TEXT,
        message_id: MESSAGE,
        guild_id: None,
        user_id,
        emoji: emoji.clone(),
        session_id: None,
        member: None,
    }
}

fn added(user_id: Snowflake, emoji: &ReactionEmoji) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::ReactionAdd(reaction_event(user_id, emoji)))
}

fn removed(user_id: Snowflake, emoji: &ReactionEmoji) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::ReactionRemove(reaction_event(user_id, emoji)))
}

fn added_many(entries: &[(Snowflake, &ReactionEmoji)]) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::ReactionAddMany(ReactionAddMany {
        channel_id: TEXT,
        message_id: MESSAGE,
        guild_id: None,
        reactions: entries
            .iter()
            .map(|(user_id, emoji)| ReactionAddManyEntry {
                user_id: *user_id,
                emoji: (*emoji).clone(),
                member: None,
            })
            .collect(),
    }))
}

fn done() -> CoreEvent {
    CoreEvent::Api(ApiResult::ReactionDone {
        channel_id: TEXT,
        message_id: MESSAGE,
    })
}

fn failed(id: EffectId, error: CoreError) -> CoreEvent {
    CoreEvent::EffectFailed { id, error }
}

fn rate_limited(after: Duration) -> CoreError {
    CoreError::RateLimited { retry_after: after }
}

fn forbidden() -> CoreError {
    CoreError::Http {
        status: 403,
        code: Some("MISSING_PERMISSIONS".to_owned()),
        message: "Missing Permissions".to_owned(),
    }
}

/// The reaction requests among `effects`, with their ids.
fn reaction_requests(effects: &[Effect]) -> Vec<(EffectId, ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => match req {
                ApiRequest::AddReaction { .. }
                | ApiRequest::RemoveOwnReaction { .. }
                | ApiRequest::RemoveUserReaction { .. }
                | ApiRequest::RemoveEmojiReactions { .. }
                | ApiRequest::RemoveAllReactions { .. }
                | ApiRequest::FetchReactionUsers { .. } => Some((*id, req.clone())),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// `ApiRequest` has no `PartialEq`; its `Debug` says everything it carries.
fn assert_req(req: &ApiRequest, expected: ApiRequest) {
    assert_eq!(format!("{req:?}"), format!("{expected:?}"));
}

fn single_request(effects: &[Effect]) -> (EffectId, ApiRequest) {
    let requests = reaction_requests(effects);
    assert_eq!(requests.len(), 1, "{effects:?}");
    requests.into_iter().next().expect("one request")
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

/// `(emoji name, count, me)` as the reactions row shows them.
fn shown(app: &App) -> Vec<(String, u32, bool)> {
    reactions(app, TEXT, MESSAGE)
        .into_iter()
        .map(|model| {
            let name = match &model.emoji {
                EmojiRef::Unicode(name) => name.clone(),
                EmojiRef::Custom { name, .. } => name.clone(),
            };
            (name, model.count, model.me)
        })
        .collect()
}

fn row(name: &str, count: u32, me: bool) -> (String, u32, bool) {
    (name.to_owned(), count, me)
}

#[test]
fn toggle_adds_optimistically_and_sends_put() {
    let mut app = fresh_app();
    let tada = unicode("🎉");
    let effects = app.apply(toggle(&tada));
    let (_, req) = single_request(&effects);
    assert_req(
        &req,
        ApiRequest::AddReaction {
            channel_id: TEXT,
            message_id: MESSAGE,
            emoji: tada.clone(),
        },
    );
    assert_eq!(shown(&app), [row("🎉", 1, true)]);
    assert_eq!(app.chat.reactions.pending.len(), 1);

    // The second click removes it at once; the DELETE waits for the PUT.
    let effects = app.apply(toggle(&tada));
    assert!(reaction_requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(shown(&app), []);
    let effects = app.apply(done());
    let (_, req) = single_request(&effects);
    assert_req(
        &req,
        ApiRequest::RemoveOwnReaction {
            channel_id: TEXT,
            message_id: MESSAGE,
            emoji: tada.clone(),
        },
    );
    // The gateway cancelled the buffered add against the remove: nothing is echoed.
    app.apply(done());
    assert_eq!(shown(&app), []);
    assert!(app.chat.reactions.pending.is_empty());

    // The emoji picker toggles the same way.
    let effects = app.apply(user(UserAction::PickEmoji {
        target: PickTarget::Reaction {
            channel_id: TEXT,
            message_id: MESSAGE,
        },
        emoji: EmojiRef::Unicode("🎉".to_owned()),
        keep_open: false,
    }));
    let (_, req) = single_request(&effects);
    assert!(matches!(req, ApiRequest::AddReaction { .. }), "{req:?}");
    assert_eq!(shown(&app), [row("🎉", 1, true)]);
}

#[test]
fn own_echo_not_double_counted() {
    // Single `MESSAGE_REACTION_ADD`, echo before the 204.
    let mut app = app_with(ready_json(), json!([{"emoji": {"name": "🎉"}, "count": 2}]));
    let tada = unicode("🎉");
    app.apply(toggle(&tada));
    assert_eq!(shown(&app), [row("🎉", 3, true)]);
    app.apply(added(ME, &tada));
    assert_eq!(shown(&app), [row("🎉", 3, true)]);
    app.apply(done());
    assert_eq!(shown(&app), [row("🎉", 3, true)]);
    assert!(app.chat.reactions.pending.is_empty());
    // A late duplicate changes nothing either.
    app.apply(added(ME, &tada));
    assert_eq!(shown(&app), [row("🎉", 3, true)]);

    // `MESSAGE_REACTION_ADD_MANY` with this user's entry among others', after the 204.
    let mut app = fresh_app();
    app.apply(toggle(&tada));
    app.apply(done());
    assert_eq!(shown(&app), [row("🎉", 1, true)]);
    app.apply(added_many(&[(ADA, &tada), (ME, &tada), (BOB, &tada)]));
    assert_eq!(shown(&app), [row("🎉", 3, true)]);
    assert!(app.chat.reactions.pending.is_empty());

    // The removal's echo after the 204.
    app.apply(toggle(&tada));
    assert_eq!(shown(&app), [row("🎉", 2, false)]);
    app.apply(done());
    app.apply(removed(ME, &tada));
    assert_eq!(shown(&app), [row("🎉", 2, false)]);
    assert!(app.chat.reactions.pending.is_empty());
}

#[test]
fn others_add_many_applies_each() {
    let mut app = fresh_app();
    // `fixtures/gateway/message_reaction_add_many.json`: ada 🎉, bob 🎉, bob :fluxer_party:.
    app.apply(dispatch(ADD_MANY));
    assert_eq!(
        shown(&app),
        [row("🎉", 2, false), row("fluxer_party", 1, false)]
    );
    // Single adds of others count too, and a custom emoji matches by id.
    app.apply(dispatch(ADD_GUILD));
    assert_eq!(
        shown(&app),
        [row("🎉", 2, false), row("fluxer_party", 2, false)]
    );
    let models = reactions(&app, TEXT, MESSAGE);
    assert_eq!(
        models[1].emoji,
        EmojiRef::Custom {
            id: PARTY,
            name: "fluxer_party".to_owned(),
            animated: true,
        }
    );
    // Removal of someone else's reaction.
    app.apply(dispatch(REMOVE));
    assert_eq!(
        shown(&app),
        [row("🎉", 1, false), row("fluxer_party", 2, false)]
    );
}

#[test]
fn remove_emoji_and_remove_all() {
    let mut app = app_with(
        ready_json(),
        json!([
            {"emoji": {"name": "🎉"}, "count": 3, "me": true},
            {"emoji": {"id": PARTY.to_string(), "name": "fluxer_party", "animated": true}, "count": 2},
        ]),
    );
    assert_eq!(
        shown(&app),
        [row("🎉", 3, true), row("fluxer_party", 2, false)]
    );
    app.apply(dispatch(REMOVE_EMOJI));
    assert_eq!(shown(&app), [row("🎉", 3, true)]);
    app.apply(dispatch(REMOVE_ALL));
    assert_eq!(shown(&app), []);

    // The moderator actions send their requests; the events do the clearing.
    let mut app = app_with(
        ready_json(),
        json!([{"emoji": {"name": "🎉"}, "count": 3, "me": true}]),
    );
    let effects = app.apply(user(UserAction::RemoveAllReactions {
        channel_id: TEXT,
        message_id: MESSAGE,
        emoji: Some(unicode("🎉")),
    }));
    let (_, req) = single_request(&effects);
    assert_req(
        &req,
        ApiRequest::RemoveEmojiReactions {
            channel_id: TEXT,
            message_id: MESSAGE,
            emoji: unicode("🎉"),
        },
    );
    // One request per message at a time: "remove all" waits for the first.
    let effects = app.apply(user(UserAction::RemoveAllReactions {
        channel_id: TEXT,
        message_id: MESSAGE,
        emoji: None,
    }));
    assert!(reaction_requests(&effects).is_empty(), "{effects:?}");
    let effects = app.apply(done());
    let (_, req) = single_request(&effects);
    assert_req(
        &req,
        ApiRequest::RemoveAllReactions {
            channel_id: TEXT,
            message_id: MESSAGE,
        },
    );
    app.apply(done());
    let effects = app.apply(user(UserAction::RemoveReaction {
        channel_id: TEXT,
        message_id: MESSAGE,
        emoji: unicode("🎉"),
        user_id: Some(ADA),
    }));
    let (_, req) = single_request(&effects);
    assert_req(
        &req,
        ApiRequest::RemoveUserReaction {
            channel_id: TEXT,
            message_id: MESSAGE,
            emoji: unicode("🎉"),
            user_id: ADA,
        },
    );
    app.apply(done());
    // Removing one's own reaction is the optimistic toggle.
    let effects = app.apply(user(UserAction::RemoveReaction {
        channel_id: TEXT,
        message_id: MESSAGE,
        emoji: unicode("🎉"),
        user_id: None,
    }));
    let (_, req) = single_request(&effects);
    assert!(
        matches!(req, ApiRequest::RemoveOwnReaction { .. }),
        "{req:?}"
    );
    assert_eq!(shown(&app), [row("🎉", 2, false)]);
}

#[test]
fn failure_reverts() {
    let mut app = app_with(ready_json(), json!([{"emoji": {"name": "🎉"}, "count": 2}]));
    let tada = unicode("🎉");
    let (id, _) = single_request(&app.apply(toggle(&tada)));
    assert_eq!(shown(&app), [row("🎉", 3, true)]);
    app.apply(failed(id, forbidden()));
    assert_eq!(shown(&app), [row("🎉", 2, false)]);
    assert!(app.chat.reactions.pending.is_empty());

    // A failed removal brings the reaction back.
    let mut app = app_with(
        ready_json(),
        json!([{"emoji": {"name": "🎉"}, "count": 2, "me": true}]),
    );
    let (id, _) = single_request(&app.apply(toggle(&tada)));
    assert_eq!(shown(&app), [row("🎉", 1, false)]);
    app.apply(failed(id, CoreError::Network("reset".to_owned())));
    assert_eq!(shown(&app), [row("🎉", 2, true)]);

    // The server's "too many reactions" answer becomes the refusal the modal shows.
    let mut app = fresh_app();
    let (id, _) = single_request(&app.apply(toggle(&tada)));
    app.apply(failed(
        id,
        CoreError::Http {
            status: 400,
            code: Some("MAX_REACTIONS".to_owned()),
            message: "Maximum number of reactions reached".to_owned(),
        },
    ));
    assert_eq!(shown(&app), []);
    assert_eq!(
        app.chat.reactions.refusal,
        Some(ReactionRefusal::TooMany { max: 30 })
    );
}

#[test]
fn retry_429_backoff_then_revert() {
    let mut app = fresh_app();
    let tada = unicode("🎉");
    let (mut id, _) = single_request(&app.apply(toggle(&tada)));
    // The original's backoff: max(2^n s, retry_after), n = 0, 1, 2; three retries.
    let expected = [
        Duration::from_secs(1),
        Duration::from_secs(5),
        Duration::from_secs(4),
    ];
    let retry_after = [
        Duration::ZERO,
        Duration::from_secs(5),
        Duration::from_millis(300),
    ];
    for (wait, after) in expected.into_iter().zip(retry_after) {
        let effects = app.apply(failed(id, rate_limited(after)));
        assert!(reaction_requests(&effects).is_empty(), "{effects:?}");
        let timers = schedules(&effects);
        assert_eq!(timers.len(), 1, "{effects:?}");
        assert_eq!(timers[0].1, wait);
        // Still shown while waiting.
        assert_eq!(shown(&app), [row("🎉", 1, true)]);
        let effects = app.apply(CoreEvent::Timer(timers[0].0));
        let (next, req) = single_request(&effects);
        assert!(matches!(req, ApiRequest::AddReaction { .. }), "{req:?}");
        id = next;
    }
    // A fourth 429 (here as a plain status) gives up and reverts.
    let effects = app.apply(failed(
        id,
        CoreError::Http {
            status: 429,
            code: None,
            message: "Too Many Requests".to_owned(),
        },
    ));
    assert!(schedules(&effects).is_empty(), "{effects:?}");
    assert_eq!(shown(&app), []);
    assert!(app.chat.reactions.pending.is_empty());
}

/// `READY` where charlie is not the owner and has only `@everyone`, which lacks
/// ADD_REACTIONS and USE_EXTERNAL_EMOJIS.
fn ready_without_reaction_permissions() -> Value {
    let mut ready = ready_json();
    let guild = &mut ready["guilds"][0];
    guild["properties"]["owner_id"] = json!(ADA.to_string());
    for member in guild["members"].as_array_mut().expect("members") {
        if member["user"]["id"] == json!(ME.to_string()) {
            member["roles"] = json!([]);
        }
    }
    ready
}

#[test]
fn new_emoji_needs_add_reactions() {
    let mut app = app_with(ready_without_reaction_permissions(), json!([]));
    let effects = app.apply(toggle(&unicode("🎉")));
    assert!(reaction_requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(shown(&app), []);
    assert_eq!(
        app.chat.reactions.refusal,
        Some(ReactionRefusal::NoPermission)
    );
}

#[test]
fn existing_emoji_does_not() {
    let mut app = app_with(
        ready_without_reaction_permissions(),
        json!([
            {"emoji": {"name": "🎉"}, "count": 1},
            {"emoji": {"id": "1999999999999999999", "name": "elsewhere"}, "count": 1},
        ]),
    );
    let (_, req) = single_request(&app.apply(toggle(&unicode("🎉"))));
    assert!(matches!(req, ApiRequest::AddReaction { .. }), "{req:?}");
    assert_eq!(app.chat.reactions.refusal, None);
    app.apply(done());
    // An emoji of another guild already on the message needs no USE_EXTERNAL_EMOJIS either.
    let elsewhere = ReactionEmoji {
        id: Some(Snowflake(1_999_999_999_999_999_999)),
        name: "elsewhere".to_owned(),
        animated: false,
    };
    let (_, req) = single_request(&app.apply(toggle(&elsewhere)));
    assert!(matches!(req, ApiRequest::AddReaction { .. }), "{req:?}");
    assert_eq!(shown(&app), [row("🎉", 2, true), row("elsewhere", 2, true)]);
}

#[test]
fn thirty_emoji_cap() {
    // Thirty distinct emoji: the default `max_reactions_per_message`.
    let thirty: Vec<Value> = (0..30)
        .map(|n| json!({"emoji": {"id": (1_800_000_000_000_000_000_u64 + n).to_string(), "name": format!("e{n}")}, "count": 1}))
        .collect();
    let mut app = app_with(ready_json(), Value::Array(thirty));
    let effects = app.apply(toggle(&unicode("🎉")));
    assert!(reaction_requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.chat.reactions.refusal,
        Some(ReactionRefusal::TooMany { max: 30 })
    );
    assert_eq!(reactions(&app, TEXT, MESSAGE).len(), 30);
    // One of the thirty can still be added to.
    let existing = ReactionEmoji {
        id: Some(Snowflake(1_800_000_000_000_000_000)),
        name: "e0".to_owned(),
        animated: false,
    };
    let (_, req) = single_request(&app.apply(toggle(&existing)));
    assert!(matches!(req, ApiRequest::AddReaction { .. }), "{req:?}");
    assert_eq!(app.chat.reactions.refusal, None);
}

#[test]
fn reactors_paging() {
    let mut app = app_with(
        ready_json(),
        json!([{"emoji": {"name": "🎉"}, "count": 150}]),
    );
    let tada = unicode("🎉");
    let effects = app.apply(user(UserAction::OpenReactors {
        channel_id: TEXT,
        message_id: MESSAGE,
        emoji: tada.clone(),
    }));
    let (_, req) = single_request(&effects);
    assert_req(
        &req,
        ApiRequest::FetchReactionUsers {
            channel_id: TEXT,
            message_id: MESSAGE,
            emoji: tada.clone(),
            after: None,
            limit: 100,
        },
    );
    // Asking again while the page is on its way sends nothing.
    assert!(reaction_requests(&app.apply(user(UserAction::LoadMoreReactors))).is_empty());

    let page: ReactionUsersPage = serde_json::from_str(REACTION_USERS).expect("fixture");
    app.apply(CoreEvent::Api(ApiResult::ReactionUsers {
        channel_id: TEXT,
        message_id: MESSAGE,
        emoji: tada.clone(),
        after: None,
        limit: 100,
        page: page.clone(),
    }));
    let reactors = app.chat.reactions.reactors.as_ref().expect("open");
    assert_eq!(
        reactors
            .users
            .iter()
            .map(|user| user.id)
            .collect::<Vec<_>>(),
        [ADA, BOB]
    );
    assert!(reactors.has_more);
    assert_eq!(reactors.loading, None);
    // The tooltip names who reacted, as far as the client knows.
    let model: &ReactionModel = &reactions(&app, TEXT, MESSAGE)[0];
    assert_eq!(model.tooltip_names, ["ada", "bob"]);

    let effects = app.apply(user(UserAction::LoadMoreReactors));
    let (_, req) = single_request(&effects);
    assert_req(
        &req,
        ApiRequest::FetchReactionUsers {
            channel_id: TEXT,
            message_id: MESSAGE,
            emoji: tada.clone(),
            after: Some(BOB),
            limit: 100,
        },
    );
    // A stale page (for the first cursor) is dropped.
    app.apply(CoreEvent::Api(ApiResult::ReactionUsers {
        channel_id: TEXT,
        message_id: MESSAGE,
        emoji: tada.clone(),
        after: None,
        limit: 100,
        page: page.clone(),
    }));
    assert_eq!(
        app.chat
            .reactions
            .reactors
            .as_ref()
            .expect("open")
            .users
            .len(),
        2
    );
    app.apply(CoreEvent::Api(ApiResult::ReactionUsers {
        channel_id: TEXT,
        message_id: MESSAGE,
        emoji: tada.clone(),
        after: Some(BOB),
        limit: 100,
        page: ReactionUsersPage {
            items: vec![page.items[0].clone()],
            has_more: false,
            next_after: None,
        },
    }));
    let reactors = app.chat.reactions.reactors.as_ref().expect("open");
    // A user seen twice is listed once.
    assert_eq!(reactors.users.len(), 2);
    assert!(!reactors.has_more);
    assert!(reaction_requests(&app.apply(user(UserAction::LoadMoreReactors))).is_empty());

    // Another emoji's tab starts over.
    let effects = app.apply(user(UserAction::OpenReactors {
        channel_id: TEXT,
        message_id: MESSAGE,
        emoji: party(),
    }));
    let (id, req) = single_request(&effects);
    assert!(
        matches!(req, ApiRequest::FetchReactionUsers { after: None, .. }),
        "{req:?}"
    );
    assert!(
        app.chat
            .reactions
            .reactors
            .as_ref()
            .expect("open")
            .users
            .is_empty()
    );
    // A failed page can be asked for again.
    app.apply(failed(id, CoreError::Network("reset".to_owned())));
    assert_eq!(
        app.chat.reactions.reactors.as_ref().expect("open").loading,
        None
    );
}

fn open_tooltip(emoji: &ReactionEmoji) -> CoreEvent {
    user(UserAction::OpenReactionTooltip {
        channel_id: TEXT,
        message_id: MESSAGE,
        emoji: emoji.clone(),
    })
}

fn tooltip_page(emoji: &ReactionEmoji, page: ReactionUsersPage) -> CoreEvent {
    CoreEvent::Api(ApiResult::ReactionUsers {
        channel_id: TEXT,
        message_id: MESSAGE,
        emoji: emoji.clone(),
        after: None,
        limit: 3,
        page,
    })
}

/// `ReactionTooltip.tsx:69-89`: opening a pill's tooltip asks for the first three reactors
/// (`getReactions(…, {limit: 3})`) of a reaction loaded with the history, once; the names
/// show when the page is in; a new count asks again.
#[test]
fn tooltip_fetches_the_first_three_reactors() {
    let mut app = app_with(ready_json(), json!([{"emoji": {"name": "🎉"}, "count": 5}]));
    let tada = unicode("🎉");
    let model = &reactions(&app, TEXT, MESSAGE)[0];
    assert!(model.tooltip_names.is_empty());
    assert!(!model.tooltip_loading);

    let (_, req) = single_request(&app.apply(open_tooltip(&tada)));
    assert_req(
        &req,
        ApiRequest::FetchReactionUsers {
            channel_id: TEXT,
            message_id: MESSAGE,
            emoji: tada.clone(),
            after: None,
            limit: 3,
        },
    );
    assert!(reactions(&app, TEXT, MESSAGE)[0].tooltip_loading);
    // Open again while it is on its way: nothing more.
    assert!(reaction_requests(&app.apply(open_tooltip(&tada))).is_empty());

    let page: ReactionUsersPage = serde_json::from_str(REACTION_USERS).expect("fixture");
    app.apply(tooltip_page(&tada, page));
    let model = &reactions(&app, TEXT, MESSAGE)[0];
    assert!(!model.tooltip_loading);
    assert_eq!(model.tooltip_names, ["ada", "bob"]);
    // Known for this count: opening again asks nothing.
    assert!(reaction_requests(&app.apply(open_tooltip(&tada))).is_empty());

    // Someone else reacts: the count changes, the next open asks again.
    app.apply(added(Snowflake(1_554_240_000_000_000_009), &tada));
    assert_eq!(reactions(&app, TEXT, MESSAGE)[0].count, 6);
    let (_, req) = single_request(&app.apply(open_tooltip(&tada)));
    assert!(
        matches!(
            req,
            ApiRequest::FetchReactionUsers {
                limit: 3,
                after: None,
                ..
            }
        ),
        "{req:?}"
    );
}

/// A failed tooltip fetch stops loading and is asked again on the next open (the original
/// retries an error once per opening).
#[test]
fn tooltip_fetch_failure_is_retried_on_next_open() {
    let mut app = app_with(ready_json(), json!([{"emoji": {"name": "🎉"}, "count": 2}]));
    let tada = unicode("🎉");
    let (id, _) = single_request(&app.apply(open_tooltip(&tada)));
    app.apply(failed(id, CoreError::Network("reset".to_owned())));
    assert!(!reactions(&app, TEXT, MESSAGE)[0].tooltip_loading);
    let (_, req) = single_request(&app.apply(open_tooltip(&tada)));
    assert!(
        matches!(req, ApiRequest::FetchReactionUsers { limit: 3, .. }),
        "{req:?}"
    );
}

/// The tooltip's three-user page is not the reactors modal's first page, even when both are
/// on their way for the same emoji.
#[test]
fn tooltip_page_does_not_fill_the_reactors_modal() {
    let mut app = app_with(
        ready_json(),
        json!([{"emoji": {"name": "🎉"}, "count": 150}]),
    );
    let tada = unicode("🎉");
    app.apply(user(UserAction::OpenReactors {
        channel_id: TEXT,
        message_id: MESSAGE,
        emoji: tada.clone(),
    }));
    single_request(&app.apply(open_tooltip(&tada)));
    let page: ReactionUsersPage = serde_json::from_str(REACTION_USERS).expect("fixture");
    app.apply(tooltip_page(&tada, page));
    let reactors = app.chat.reactions.reactors.as_ref().expect("open");
    assert!(reactors.users.is_empty());
    assert!(reactors.loading.is_some());
    assert_eq!(
        reactions(&app, TEXT, MESSAGE)[0].tooltip_names,
        ["ada", "bob"]
    );
}

/// A custom emoji's tooltip asks with the emoji as it is (`name:id`).
#[test]
fn tooltip_fetch_for_a_custom_emoji() {
    let mut app = app_with(
        ready_json(),
        json!([{"emoji": {"id": PARTY.to_string(), "name": "fluxer_party", "animated": true}, "count": 1}]),
    );
    let (_, req) = single_request(&app.apply(open_tooltip(&party())));
    assert!(
        matches!(&req, ApiRequest::FetchReactionUsers { emoji, limit: 3, .. } if emoji.id == Some(PARTY)),
        "{req:?}"
    );
}

#[test]
fn quick_reactions_defaults_and_frecency() {
    let mut app = fresh_app();
    // No use yet: the original's defaults, thumbsup, ok_hand, tada, heart.
    assert_eq!(
        quick_reactions(&app, Some(TEXT), 4),
        ["👍", "👌", "🎉", "❤️"]
            .map(|surrogates| EmojiRef::Unicode(surrogates.to_owned()))
            .to_vec()
    );
    assert_eq!(quick_reactions(&app, Some(TEXT), 2).len(), 2);

    // Frecency first, defaults after, no duplicates; a custom emoji the client knows.
    let mut frecency = BTreeMap::new();
    frecency.insert("unicode:fire".to_owned(), (5, 1_000_000));
    frecency.insert("unicode:tada".to_owned(), (2, 900_000));
    frecency.insert(
        format!("custom:{}:{PARTY}", 1_554_245_914_976_059_392_u64),
        (1, 800_000),
    );
    frecency.insert("custom:1:2".to_owned(), (9, 1_000_000));
    app.chat.expressions.frecency = Frecency::load(frecency, 1_000_000);
    app.chat.expressions.guild_emojis.insert(
        Snowflake(1_554_245_914_976_059_392),
        vec![GuildEmoji {
            id: PARTY,
            name: "fluxer_party".to_owned(),
            animated: true,
        }],
    );
    let favorite_key = app
        .chat
        .expressions
        .emoji_key(&EmojiRef::Unicode("❤️".to_owned()));
    app.chat.expressions.favorite_emojis.push(favorite_key);
    let quick = quick_reactions(&app, Some(TEXT), 5);
    assert_eq!(
        quick,
        [
            EmojiRef::Unicode("❤️".to_owned()),
            EmojiRef::Unicode("🔥".to_owned()),
            EmojiRef::Unicode("🎉".to_owned()),
            EmojiRef::Custom {
                id: PARTY,
                name: "fluxer_party".to_owned(),
                animated: true,
            },
            EmojiRef::Unicode("👍".to_owned()),
        ]
    );
}

// ---------------------------------------------------------------------------------------
// Property test: the client and a model of the server, the gateway's 650 ms reaction buffer
// and the network, under any interleaving.

/// The emoji the property test uses: two Unicode, one custom.
fn test_emoji(index: usize) -> ReactionEmoji {
    match index % 3 {
        0 => unicode("🎉"),
        1 => unicode("👍"),
        _ => party(),
    }
}

fn same(a: &ReactionEmoji, b: &ReactionEmoji) -> bool {
    match (a.id, b.id) {
        (Some(x), Some(y)) => x == y,
        (None, None) => a.name == b.name,
        _ => false,
    }
}

const OTHERS: [Snowflake; 2] = [ADA, BOB];

#[derive(Clone, Copy, Debug)]
enum Outcome {
    Ok,
    RateLimited,
    Forbidden,
}

#[derive(Clone, Debug)]
enum Step {
    /// The user clicks the pill (or the picker) of this emoji.
    Toggle(usize),
    /// Someone else adds or removes their reaction.
    Other {
        user: usize,
        emoji: usize,
        add: bool,
    },
    /// A moderator clears one emoji, or everything.
    ClearEmoji(usize),
    ClearAll,
    /// The server handles the oldest request it has not handled.
    Serve(Outcome),
    /// The oldest answer reaches the client.
    Answer,
    /// The gateway's reaction buffer flushes.
    Flush,
    /// The next gateway event reaches the client.
    Deliver,
    /// A timer the client started fires.
    Fire(usize),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        3 => (0..3_usize).prop_map(Step::Toggle),
        2 => (0..2_usize, 0..3_usize, any::<bool>())
            .prop_map(|(user, emoji, add)| Step::Other { user, emoji, add }),
        1 => (0..3_usize).prop_map(Step::ClearEmoji),
        1 => Just(Step::ClearAll),
        3 => prop_oneof![
            4 => Just(Outcome::Ok),
            2 => Just(Outcome::RateLimited),
            1 => Just(Outcome::Forbidden),
        ]
        .prop_map(Step::Serve),
        3 => Just(Step::Answer),
        2 => Just(Step::Flush),
        3 => Just(Step::Deliver),
        2 => (0..4_usize).prop_map(Step::Fire),
    ]
}

/// The server, the gateway session's buffer and the network between them and the client.
#[derive(Default)]
struct World {
    /// Who reacted with what, on the server.
    reactions: Vec<(ReactionEmoji, BTreeSet<Snowflake>)>,
    /// Requests the server has not handled yet.
    requests: VecDeque<(EffectId, ApiRequest)>,
    /// Answers on their way to the client.
    answers: VecDeque<CoreEvent>,
    /// `MESSAGE_REACTION_ADD`s the gateway session holds (`session_dispatch_voice.erl`).
    buffer: Vec<(Snowflake, ReactionEmoji)>,
    /// Gateway events on their way, in order.
    events: VecDeque<CoreEvent>,
    timers: Vec<TimerId>,
}

impl World {
    fn users(&mut self, emoji: &ReactionEmoji) -> &mut BTreeSet<Snowflake> {
        if let Some(index) = self.reactions.iter().position(|(e, _)| same(e, emoji)) {
            &mut self.reactions[index].1
        } else {
            self.reactions.push((emoji.clone(), BTreeSet::new()));
            &mut self.reactions.last_mut().expect("just pushed").1
        }
    }

    /// `MessageReactionService.addReaction`: nothing (and no event) when it exists.
    fn add(&mut self, user_id: Snowflake, emoji: &ReactionEmoji) {
        if self.users(emoji).insert(user_id) {
            self.buffer.push((user_id, emoji.clone()));
        }
    }

    /// `removeReaction`: the event goes out whether or not there was a reaction; it cancels a
    /// matching buffered add instead of being sent.
    fn remove(&mut self, user_id: Snowflake, emoji: &ReactionEmoji) {
        self.users(emoji).remove(&user_id);
        if let Some(index) = self
            .buffer
            .iter()
            .position(|(u, e)| *u == user_id && same(e, emoji))
        {
            self.buffer.remove(index);
        } else {
            self.events.push_back(removed(user_id, emoji));
        }
    }

    /// The buffer goes out: one message, so a single add or one `ADD_MANY`.
    fn flush(&mut self) {
        let buffer = std::mem::take(&mut self.buffer);
        match buffer.as_slice() {
            [] => {}
            [(user_id, emoji)] => self.events.push_back(added(*user_id, emoji)),
            many => {
                let entries: Vec<(Snowflake, &ReactionEmoji)> =
                    many.iter().map(|(u, e)| (*u, e)).collect();
                self.events.push_back(added_many(&entries));
            }
        }
    }

    /// The model assumes the buffer is flushed before a clear goes out. (The real gateway
    /// does not: an add buffered before a clear can arrive after it, for every client;
    /// noted in the Text chat 13 PR.)
    fn clear(&mut self, emoji: Option<&ReactionEmoji>) {
        self.flush();
        match emoji {
            Some(emoji) => {
                self.users(emoji).clear();
                self.events
                    .push_back(CoreEvent::Gateway(GatewayEvent::ReactionRemoveEmoji {
                        channel_id: TEXT,
                        message_id: MESSAGE,
                        guild_id: None,
                        emoji: emoji.clone(),
                    }));
            }
            None => {
                self.reactions.clear();
                self.events
                    .push_back(CoreEvent::Gateway(GatewayEvent::ReactionRemoveAll {
                        channel_id: TEXT,
                        message_id: MESSAGE,
                        guild_id: None,
                    }));
            }
        }
    }

    fn take(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            match effect {
                Effect::Api { id, req } => match req {
                    ApiRequest::AddReaction { .. } | ApiRequest::RemoveOwnReaction { .. } => {
                        self.requests.push_back((id, req));
                    }
                    other => panic!("unexpected request {other:?}"),
                },
                Effect::Schedule { id, .. } => self.timers.push(id),
                _ => {}
            }
        }
    }

    fn serve(&mut self, outcome: Outcome) {
        let Some((id, req)) = self.requests.pop_front() else {
            return;
        };
        let answer = match outcome {
            Outcome::Ok => {
                match &req {
                    ApiRequest::AddReaction { emoji, .. } => self.add(ME, emoji),
                    ApiRequest::RemoveOwnReaction { emoji, .. } => self.remove(ME, emoji),
                    _ => unreachable!(),
                }
                done()
            }
            Outcome::RateLimited => failed(id, rate_limited(Duration::ZERO)),
            Outcome::Forbidden => failed(id, forbidden()),
        };
        self.answers.push_back(answer);
    }

    /// `(name, count, me)` per emoji with reactions, in the server's order.
    fn expected(&self) -> BTreeMap<String, (u32, bool)> {
        self.reactions
            .iter()
            .filter(|(_, users)| !users.is_empty())
            .map(|(emoji, users)| {
                let count = u32::try_from(users.len()).expect("small");
                (emoji.name.clone(), (count, users.contains(&ME)))
            })
            .collect()
    }
}

fn run(app: &mut App, world: &mut World, step: &Step) {
    match step {
        Step::Toggle(emoji) => {
            let effects = app.apply(toggle(&test_emoji(*emoji)));
            world.take(effects);
        }
        Step::Other { user, emoji, add } => {
            let emoji = test_emoji(*emoji);
            let user_id = OTHERS[*user];
            if *add {
                world.add(user_id, &emoji);
            } else if world.users(&emoji).contains(&user_id) {
                world.remove(user_id, &emoji);
            }
        }
        Step::ClearEmoji(emoji) => world.clear(Some(&test_emoji(*emoji))),
        Step::ClearAll => world.clear(None),
        Step::Serve(outcome) => world.serve(*outcome),
        Step::Answer => {
            if let Some(answer) = world.answers.pop_front() {
                let effects = app.apply(answer);
                world.take(effects);
            }
        }
        Step::Flush => world.flush(),
        Step::Deliver => {
            if let Some(event) = world.events.pop_front() {
                let effects = app.apply(event);
                world.take(effects);
            }
        }
        Step::Fire(index) => {
            if !world.timers.is_empty() {
                let timer = world.timers.remove(index % world.timers.len());
                let effects = app.apply(CoreEvent::Timer(timer));
                world.take(effects);
            }
        }
    }
}

/// Lets everything in flight finish: the server handles every request, every answer and
/// event arrives, every timer fires.
fn settle(app: &mut App, world: &mut World) {
    for _ in 0..1000 {
        if !world.requests.is_empty() {
            world.serve(Outcome::Ok);
        } else if let Some(answer) = world.answers.pop_front() {
            let effects = app.apply(answer);
            world.take(effects);
        } else if !world.buffer.is_empty() {
            world.flush();
        } else if let Some(event) = world.events.pop_front() {
            let effects = app.apply(event);
            world.take(effects);
        } else if !world.timers.is_empty() {
            let timer = world.timers.remove(0);
            let effects = app.apply(CoreEvent::Timer(timer));
            world.take(effects);
        } else {
            return;
        }
    }
    panic!("the client never settled");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn any_interleaving_converges_to_server_counts(
        steps in proptest::collection::vec(step(), 0..60),
    ) {
        let mut app = fresh_app();
        let mut world = World::default();
        for step in &steps {
            run(&mut app, &mut world, step);
            // Never a negative or zero pill, never two pills for one emoji.
            let models = reactions(&app, TEXT, MESSAGE);
            for (index, model) in models.iter().enumerate() {
                prop_assert!(model.count >= 1, "{models:?}");
                prop_assert!(
                    models[..index].iter().all(|earlier| earlier.emoji != model.emoji),
                    "{models:?}"
                );
            }
        }
        settle(&mut app, &mut world);
        let got: BTreeMap<String, (u32, bool)> = shown(&app)
            .into_iter()
            .map(|(name, count, me)| (name, (count, me)))
            .collect();
        prop_assert_eq!(got, world.expected(), "after {:?}", steps);
        prop_assert!(app.chat.reactions.pending.is_empty());
    }
}

/// #337: who reacted is recorded only for loaded messages, and past `KNOWN_PRUNE_AT` entries
/// those of messages that are no longer loaded are dropped.
#[test]
fn known_reactors_only_for_loaded_messages() {
    let mut app = fresh_app();
    let tada = unicode("🎉");
    // A message this client never loaded: its reactors are not kept.
    let elsewhere = Snowflake(1_554_250_000_000_000_099);
    let mut event = reaction_event(ADA, &tada);
    event.message_id = elsewhere;
    app.apply(CoreEvent::Gateway(GatewayEvent::ReactionAdd(event)));
    assert!(app.chat.reactions.known.is_empty());
    let mut many = ReactionAddMany {
        channel_id: TEXT,
        message_id: elsewhere,
        guild_id: None,
        reactions: vec![ReactionAddManyEntry {
            user_id: BOB,
            emoji: tada.clone(),
            member: None,
        }],
    };
    app.apply(CoreEvent::Gateway(GatewayEvent::ReactionAddMany(
        many.clone(),
    )));
    assert!(app.chat.reactions.known.is_empty());

    // The loaded one: kept, and named in the tooltip.
    app.apply(added(ADA, &tada));
    many.message_id = MESSAGE;
    app.apply(CoreEvent::Gateway(GatewayEvent::ReactionAddMany(many)));
    assert_eq!(app.chat.reactions.known.len(), 1);
    assert_eq!(
        reactions(&app, TEXT, MESSAGE)[0].tooltip_names,
        ["ada", "relay"],
        "ada, and bob by the name the READY fixture gives him"
    );

    // Entries of messages loaded earlier and trimmed since stay until the bound, then go.
    for n in 0..KNOWN_PRUNE_AT as u64 {
        app.chat.reactions.known.insert(
            (Snowflake(1_554_250_000_000_100_000 + n), "🎉".to_owned()),
            Vec::new(),
        );
    }
    assert!(app.chat.reactions.known.len() > KNOWN_PRUNE_AT);
    app.apply(added(BOB, &unicode("👍")));
    assert_eq!(
        app.chat
            .reactions
            .known
            .keys()
            .map(|(message, _)| *message)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([MESSAGE])
    );
    assert_eq!(app.chat.reactions.known.len(), 2);
    assert_eq!(
        reactions(&app, TEXT, MESSAGE)[0].tooltip_names,
        ["ada", "relay"],
        "ada, and bob by the name the READY fixture gives him"
    );
}

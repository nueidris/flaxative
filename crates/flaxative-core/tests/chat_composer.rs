//! The composer (Text chat plan, Task 11; spec §3.2, §6.2 "Send", "Edit", "Typing"): drafts
//! per channel, replies, inline edits, sends through `SendRichMessage`, the `@everyone`
//! confirm, the character limit, slowmode, typing and the drafts' persistence. Driven only
//! through `App::apply`; time passes by feeding `CoreEvent::Timer`.

use std::time::Duration;

use flaxative_core::chat::{Confirm, StickerRef};
use flaxative_core::selectors::composer;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp,
    PersistResult, TimerId, UserAction,
};
use fluxer_proto::models::{AllowedMentions, MessageReferenceRequest, SendMessageRequest};
use fluxer_proto::{
    GatewayEvent, LoginResponse, Message, Permissions, ReadyPayload, Snowflake, WellKnown,
};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const OLD_MINE: Snowflake = Snowflake(1_554_250_000_000_000_010);
const ADAS: Snowflake = Snowflake(1_554_250_000_000_000_011);
const LAST_MINE: Snowflake = Snowflake(1_554_250_000_000_000_012);
const NEWEST: Snowflake = Snowflake(1_554_250_000_000_000_013);

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn log_in(app: &mut App) {
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
}

/// Logged in, `#general` selected and its history loaded with `history`.
fn app_in(channel: Snowflake, history: Vec<Message>) -> App {
    let mut app = new_app();
    log_in(&mut app);
    if channel == TEXT {
        app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    } else {
        app.apply(user(UserAction::SelectGuild(None)));
    }
    app.apply(user(UserAction::SelectChannel(channel)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: channel,
        before: None,
        items: history,
    }));
    app
}

fn guild_app() -> App {
    app_in(TEXT, history(TEXT))
}

fn message(
    id: Snowflake,
    channel: Snowflake,
    author: Snowflake,
    kind: u16,
    content: &str,
) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {"id": author.to_string(), "username": if author == ME { "charlie" } else { "ada" }, "discriminator": "0000"},
        "type": kind,
        "content": content,
        "timestamp": "2026-11-11T14:02:07.120Z",
        "edited_timestamp": null,
        "pinned": false,
        "mention_everyone": false,
        "tts": false,
        "mentions": [],
        "mention_roles": [],
        "embeds": [],
        "attachments": [],
        "flags": 0
    }))
    .expect("message")
}

/// Newest first, as the server sends a page: a system message of mine is the newest, then
/// my last editable message, ada's, and an older one of mine.
fn history(channel: Snowflake) -> Vec<Message> {
    vec![
        message(NEWEST, channel, ME, 6, ""),
        message(LAST_MINE, channel, ME, 19, "my reply"),
        message(ADAS, channel, ADA, 0, "hi from ada"),
        message(OLD_MINE, channel, ME, 0, "older"),
    ]
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn edit(app: &mut App, channel: Snowflake, text: &str) -> Vec<Effect> {
    app.apply(user(UserAction::ComposerEdited {
        channel_id: channel,
        text: text.to_owned(),
        cursor: text.len(),
    }))
}

fn requests(effects: &[Effect]) -> Vec<&ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req),
            _ => None,
        })
        .collect()
}

fn sent(effects: &[Effect]) -> Option<(Snowflake, SendMessageRequest)> {
    requests(effects).into_iter().find_map(|req| match req {
        ApiRequest::SendRichMessage {
            channel_id,
            request,
        } => Some((*channel_id, (**request).clone())),
        _ => None,
    })
}

fn send(app: &mut App, channel: Snowflake) -> Vec<Effect> {
    app.apply(user(UserAction::SendDraft(channel)))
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

fn typing_sent(effects: &[Effect]) -> bool {
    requests(effects)
        .iter()
        .any(|req| matches!(req, ApiRequest::Typing { .. }))
}

#[test]
fn send_goes_out_as_a_rich_message_and_clears_the_draft() {
    let mut app = guild_app();
    edit(&mut app, TEXT, "  hello :thumbsup:  ");
    let effects = send(&mut app, TEXT);
    let (channel, request) = sent(&effects).expect("a send");
    assert_eq!(channel, TEXT);
    assert_eq!(request.content, "hello 👍");
    assert!(!request.nonce.is_empty());
    assert_eq!(request.allowed_mentions, None);
    assert_eq!(request.message_reference, None);
    assert!(
        app.chat
            .composer
            .by_channel
            .get(&TEXT)
            .is_none_or(|draft| draft.text.is_empty())
    );
    // The message shows at once as pending, under its nonce.
    let pending = &app.messages.by_channel[&TEXT].pending;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].nonce, request.nonce);
    assert_eq!(pending[0].content, "hello 👍");

    // The server's answer settles it as for any send.
    let mut message = message(
        Snowflake(1_554_250_000_000_000_100),
        TEXT,
        ME,
        0,
        "hello 👍",
    );
    message.nonce = Some(request.nonce.clone());
    app.apply(CoreEvent::Api(ApiResult::Sent {
        nonce: request.nonce,
        message: Box::new(message),
    }));
    assert!(app.messages.by_channel[&TEXT].pending.is_empty());
}

#[test]
fn failed_rich_send_retries_the_same_request() {
    let mut app = guild_app();
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: true,
    }));
    edit(&mut app, TEXT, "sure");
    let effects = send(&mut app, TEXT);
    let (id, request) = match effects.iter().find_map(|effect| match effect {
        Effect::Api {
            id,
            req: ApiRequest::SendRichMessage { request, .. },
        } => Some((*id, (**request).clone())),
        _ => None,
    }) {
        Some(found) => found,
        None => panic!("no send in {effects:?}"),
    };
    app.apply(CoreEvent::EffectFailed {
        id,
        error: flaxative_core::CoreError::Network("down".to_owned()),
    });
    let effects = app.apply(user(UserAction::RetrySend {
        nonce: request.nonce.clone(),
    }));
    let (_, again) = sent(&effects).expect("resent");
    assert_eq!(again, request);
}

#[test]
fn reply_mention_default_rules() {
    // Someone else's message in a guild: on unless Shift (mention: false).
    let mut app = guild_app();
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: true,
    }));
    let reply = app.chat.composer.by_channel[&TEXT].reply.expect("replying");
    assert_eq!(reply.message_id, ADAS);
    assert!(reply.mention);
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: false,
    }));
    assert!(
        !app.chat.composer.by_channel[&TEXT]
            .reply
            .expect("replying")
            .mention
    );

    // My own message: off.
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: OLD_MINE,
        mention: true,
    }));
    assert!(
        !app.chat.composer.by_channel[&TEXT]
            .reply
            .expect("replying")
            .mention
    );

    // In a DM: off.
    let mut app = app_in(DM, history(DM));
    app.apply(user(UserAction::StartReply {
        channel_id: DM,
        message_id: ADAS,
        mention: true,
    }));
    assert!(
        !app.chat.composer.by_channel[&DM]
            .reply
            .expect("replying")
            .mention
    );

    // A message that is not loaded: nothing.
    let mut app = guild_app();
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: Snowflake(42),
        mention: true,
    }));
    assert!(
        app.chat
            .composer
            .by_channel
            .get(&TEXT)
            .is_none_or(|d| d.reply.is_none())
    );
}

/// Whether a reply to ada's message starts with the mention on.
fn reply_to_ada(app: &mut App, mention: bool) -> bool {
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention,
    }));
    app.chat.composer.by_channel[&TEXT]
        .reply
        .expect("replying")
        .mention
}

/// `GUILD_MEMBER_UPDATE` for ada, with these mention fields on her user and on the member.
fn ada_updated(user_fields: &serde_json::Value, member_fields: &serde_json::Value) -> CoreEvent {
    member_updated(ADA, user_fields, member_fields)
}

fn member_updated(
    id: Snowflake,
    user_fields: &serde_json::Value,
    member_fields: &serde_json::Value,
) -> CoreEvent {
    let username = if id == ME { "charlie" } else { "ada" };
    let mut user = json!({"id": id.to_string(), "username": username, "discriminator": "0000"});
    user.as_object_mut()
        .expect("user")
        .extend(user_fields.as_object().expect("fields").clone());
    let mut member = json!({
        "guild_id": GUILD.to_string(),
        "user": user,
        "roles": [],
        "joined_at": "2026-11-11T14:02:07.120Z"
    });
    member
        .as_object_mut()
        .expect("member")
        .extend(member_fields.as_object().expect("fields").clone());
    CoreEvent::Gateway(
        GatewayEvent::from_dispatch("GUILD_MEMBER_UPDATE", member).expect("member update"),
    )
}

#[test]
fn webhook_replies_cannot_ping_but_plain_bot_replies_can() {
    let mut app = guild_app();
    app.messages
        .by_channel
        .get_mut(&TEXT)
        .expect("channel")
        .items
        .get_mut(&ADAS)
        .expect("message")
        .message
        .author
        .bot = true;
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: true,
    }));
    let bot_reply = app.chat.composer.by_channel[&TEXT].reply.expect("reply");
    assert!(bot_reply.can_mention, "ordinary bot without webhook_id stays eligible");
    assert!(bot_reply.mention);

    app.apply(user(UserAction::CancelReply(TEXT)));
    app.messages
        .by_channel
        .get_mut(&TEXT)
        .expect("channel")
        .items
        .get_mut(&ADAS)
        .expect("message")
        .message
        .webhook_id = Some(ADA);
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: true,
    }));
    let webhook_reply = app.chat.composer.by_channel[&TEXT].reply.expect("reply");
    assert!(!webhook_reply.can_mention);
    assert!(!webhook_reply.mention, "default is forced off for webhook-authored messages");

    app.apply(user(UserAction::ToggleReplyMention(TEXT)));
    assert!(!mention_on(&app, TEXT), "toggle is rejected");
    app.chat.confirm = asks_about(true);
    app.chat.composer.by_channel.get_mut(&TEXT).unwrap().reply.as_mut().unwrap().mention = true;
    app.apply(user(UserAction::ConfirmReplyMention));
    assert!(!mention_on(&app, TEXT), "stale confirmation is rejected");

    edit(&mut app, TEXT, "reply without ping");
    let (_, request) = sent(&send(&mut app, TEXT)).expect("sent");
    assert_eq!(
        request.allowed_mentions.map(|mentions| mentions.replied_user),
        Some(false),
        "stale mention=true never escapes the eligibility gate",
    );
}

#[test]
fn reply_send_rechecks_late_known_webhook_but_not_history_eviction() {
    for (webhook, evicted, expected) in [
        (false, false, true),
        (true, false, false),
        (false, true, true),
    ] {
        let mut app = guild_app();
        assert!(reply_to_ada(&mut app, true));
        if evicted {
            app.messages.by_channel.get_mut(&TEXT).unwrap().items.remove(&ADAS);
        } else {
            let mut replacement = message(ADAS, TEXT, ADA, 0, "hi from ada");
            replacement.author.bot = true;
            replacement.webhook_id = webhook.then_some(Snowflake(99));
            app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(replacement))));
            assert_eq!(
                app.messages.by_channel[&TEXT].items[&ADAS].message.webhook_id,
                webhook.then_some(Snowflake(99))
            );
            let shown = composer::composer(&app, TEXT).reply.expect("reply is visible");
            assert_eq!(shown.can_mention, expected);
        }
        // No toggle/confirm after replacement: exercise the actual send boundary.
        edit(&mut app, TEXT, "hello");
        let (_, request) = sent(&send(&mut app, TEXT)).expect("sent");
        assert_eq!(request.message_reference.unwrap().message_id, ADAS);
        assert_eq!(request.allowed_mentions.unwrap().replied_user, expected);
    }
}

#[test]
fn late_webhook_identity_rejects_stale_reply_mention_confirmation() {
    let mut app = guild_app();
    app.apply(ada_updated(&json!({"mention_flags": 2}), &json!({})));
    assert!(!reply_to_ada(&mut app, true));
    app.apply(user(UserAction::ToggleReplyMention(TEXT)));
    assert_eq!(app.chat.confirm, asks_about(true));
    let mut replacement = message(ADAS, TEXT, ADA, 0, "hi from ada");
    replacement.webhook_id = Some(Snowflake(99));
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(replacement))));
    app.apply(user(UserAction::ConfirmReplyMention));
    assert_eq!(app.chat.confirm, None);
    let reply = app.chat.composer.by_channel[&TEXT].reply.unwrap();
    assert!(!reply.can_mention && !reply.mention);
    // Eviction must not re-enable a previously ineligible reply.
    app.messages.by_channel.get_mut(&TEXT).unwrap().items.remove(&ADAS);
    edit(&mut app, TEXT, "hello");
    let (_, request) = sent(&send(&mut app, TEXT)).expect("sent");
    assert!(!request.allowed_mentions.unwrap().replied_user);
}

#[test]
fn reply_mention_follows_the_authors_preference() {
    let none = json!({});
    let mut app = guild_app();
    for (account, member, mention) in [
        (&none, &none, true),
        (&json!({"mention_flags": 1}), &none, true),
        (&json!({"mention_flags": 2}), &none, false),
        // The warning changes nothing here.
        (
            &json!({"mention_flags": 2, "mention_reply_flags": 6}),
            &none,
            false,
        ),
        (
            &json!({"mention_flags": 1, "mention_reply_flags": 5}),
            &none,
            true,
        ),
        // An older server's choices.
        (&json!({"mention_flags": 4}), &none, false),
        (&json!({"mention_flags": 3}), &none, true),
        // The community's own preference wins; 0 or nothing means the account's.
        (
            &json!({"mention_flags": 2}),
            &json!({"mention_flags": 1, "mention_reply_flags": 5}),
            true,
        ),
        (&none, &json!({"mention_flags": 2}), false),
        (
            &json!({"mention_flags": 2}),
            &json!({"mention_reply_flags": 0}),
            false,
        ),
        // The next update without the fields clears both.
        (&none, &none, true),
    ] {
        app.apply(ada_updated(account, member));
        assert_eq!(
            reply_to_ada(&mut app, true),
            mention,
            "account {account}, member {member}"
        );
    }
}

/// The mention of the reply being written in `channel`.
fn mention_on(app: &App, channel: Snowflake) -> bool {
    app.chat.composer.by_channel[&channel]
        .reply
        .expect("replying")
        .mention
}

/// The warning before the reply to ada's message is sent with (or without) the mention.
fn asks_about(mention: bool) -> Option<Confirm> {
    Some(Confirm::ReplyMention {
        channel_id: TEXT,
        message_id: ADAS,
        mention,
    })
}

#[test]
fn going_against_a_strict_reply_preference_asks_first() {
    let none = json!({});
    let mut app = guild_app();
    for (account, member, start, asks) in [
        (&none, &none, true, false),
        (&json!({"mention_flags": 1}), &none, true, true),
        (&json!({"mention_flags": 2}), &none, false, true),
        (
            &json!({"mention_flags": 1, "mention_reply_flags": 5}),
            &none,
            true,
            false,
        ),
        (
            &json!({"mention_flags": 2, "mention_reply_flags": 6}),
            &none,
            false,
            false,
        ),
        // An older server's choices with no warning.
        (&json!({"mention_flags": 3}), &none, true, false),
        (&json!({"mention_flags": 4}), &none, false, false),
        // The community's preference decides about the warning too; 0 means the account's.
        (
            &json!({"mention_flags": 2, "mention_reply_flags": 6}),
            &json!({"mention_flags": 1}),
            true,
            true,
        ),
        (
            &json!({"mention_flags": 2}),
            &json!({"mention_flags": 1, "mention_reply_flags": 5}),
            true,
            false,
        ),
        (
            &json!({"mention_flags": 2}),
            &json!({"mention_reply_flags": 0}),
            false,
            true,
        ),
    ] {
        let case = format!("account {account}, member {member}");
        app.apply(ada_updated(account, member));
        assert_eq!(reply_to_ada(&mut app, true), start, "{case}");
        assert_eq!(app.chat.confirm, None, "{case}");

        if asks {
            app.apply(user(UserAction::ToggleReplyMention(TEXT)));
            assert_eq!(app.chat.confirm, asks_about(!start), "{case}");
            assert_eq!(mention_on(&app, TEXT), start, "{case}");
            app.apply(user(UserAction::CloseConfirm));
            assert_eq!(app.chat.confirm, None, "{case}");
            assert_eq!(mention_on(&app, TEXT), start, "{case}");

            app.apply(user(UserAction::ToggleReplyMention(TEXT)));
            let effects = app.apply(user(UserAction::ConfirmReplyMention));
            assert!(requests(&effects).is_empty(), "{case}: {effects:?}");
        } else {
            app.apply(user(UserAction::ToggleReplyMention(TEXT)));
        }
        assert_eq!(app.chat.confirm, None, "{case}");
        assert_eq!(mention_on(&app, TEXT), !start, "{case}");

        // Back to what the author prefers: never a question.
        app.apply(user(UserAction::ToggleReplyMention(TEXT)));
        assert_eq!(app.chat.confirm, None, "{case}");
        assert_eq!(mention_on(&app, TEXT), start, "{case}");
    }
}

/// Shift on Reply is a choice against an author who prefers the mention, as the switch is.
#[test]
fn shift_reply_asks_only_against_a_strict_preference() {
    let none = json!({});
    let mut app = guild_app();
    app.apply(ada_updated(&json!({"mention_flags": 1}), &none));
    for (answer, mention) in [
        (UserAction::CloseConfirm, true),
        (UserAction::ConfirmReplyMention, false),
    ] {
        assert!(reply_to_ada(&mut app, false), "on until answered");
        assert_eq!(app.chat.confirm, asks_about(false));
        app.apply(user(answer));
        assert_eq!(app.chat.confirm, None);
        assert_eq!(mention_on(&app, TEXT), mention);
    }

    for account in [
        json!({"mention_flags": 1, "mention_reply_flags": 5}),
        json!({"mention_flags": 2}),
        none.clone(),
    ] {
        app.apply(ada_updated(&account, &none));
        assert!(!reply_to_ada(&mut app, false), "{account}");
        assert_eq!(app.chat.confirm, None, "{account}");
    }
}

#[test]
fn own_messages_and_dms_never_ask() {
    let none = json!({});
    for flags in [1, 2] {
        let strict = json!({ "mention_flags": flags });
        for (channel, message_id) in [(TEXT, OLD_MINE), (DM, ADAS)] {
            let mut app = app_in(channel, history(channel));
            app.apply(member_updated(ME, &strict, &strict));
            app.apply(ada_updated(&strict, &none));
            app.apply(user(UserAction::StartReply {
                channel_id: channel,
                message_id,
                mention: true,
            }));
            assert!(!mention_on(&app, channel));
            assert!(!app.chat.composer.by_channel[&channel].reply.unwrap().can_mention);
            for _ in 0..2 {
                app.apply(user(UserAction::ToggleReplyMention(channel)));
                assert_eq!(app.chat.confirm, None);
                assert!(!mention_on(&app, channel));
            }
        }
    }
}

/// The question goes with its reply, and an answer that comes after it changes nothing.
#[test]
fn a_stale_reply_mention_answer_changes_nothing() {
    let deleted = GatewayEvent::from_dispatch(
        "MESSAGE_DELETE",
        json!({
            "id": ADAS.to_string(),
            "channel_id": TEXT.to_string(),
            "guild_id": GUILD.to_string()
        }),
    )
    .expect("message delete");
    for gone in [
        user(UserAction::CancelReply(TEXT)),
        user(UserAction::ComposerEscape(TEXT)),
        user(UserAction::StartReply {
            channel_id: TEXT,
            message_id: OLD_MINE,
            mention: true,
        }),
        user(UserAction::SelectChannel(DM)),
        user(UserAction::SelectGuild(None)),
        CoreEvent::Gateway(deleted),
    ] {
        let case = format!("{gone:?}");
        let mut app = guild_app();
        app.apply(ada_updated(&json!({"mention_flags": 2}), &json!({})));
        edit(&mut app, TEXT, "hello");
        reply_to_ada(&mut app, true);
        app.apply(user(UserAction::ToggleReplyMention(TEXT)));
        assert_eq!(app.chat.confirm, asks_about(true), "{case}");

        app.apply(gone);
        assert_eq!(app.chat.confirm, None, "{case}");
        let before = app.chat.composer.by_channel[&TEXT].clone();
        assert_eq!(before.text, "hello", "{case}");
        let effects = app.apply(user(UserAction::ConfirmReplyMention));
        assert!(requests(&effects).is_empty(), "{case}: {effects:?}");
        assert_eq!(app.chat.composer.by_channel[&TEXT], before, "{case}");
    }

    // The author's preference changing under the question is not an answer to it.
    let mut app = guild_app();
    app.apply(ada_updated(&json!({"mention_flags": 2}), &json!({})));
    reply_to_ada(&mut app, true);
    app.apply(user(UserAction::ToggleReplyMention(TEXT)));
    app.apply(ada_updated(&json!({"mention_flags": 1}), &json!({})));
    assert_eq!(app.chat.confirm, asks_about(true));
    assert!(!mention_on(&app, TEXT));
}

/// The warning is about the switch, the token and `@everyone` ones about the send: one at a
/// time, and the send does not ask about the mention again.
#[test]
fn reply_mention_warning_does_not_stack_with_the_send_confirms() {
    let mut app = guild_app();
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .member_count = 120;
    app.apply(ada_updated(&json!({"mention_flags": 2}), &json!({})));
    let token = format!("flx_{}", "A1b2".repeat(9));
    edit(&mut app, TEXT, &format!("@everyone {token}"));
    reply_to_ada(&mut app, true);
    app.apply(user(UserAction::ToggleReplyMention(TEXT)));
    assert_eq!(app.chat.confirm, asks_about(true));
    let effects = app.apply(user(UserAction::ConfirmReplyMention));
    assert!(sent(&effects).is_none(), "{effects:?}");
    assert_eq!(app.chat.confirm, None);

    assert!(sent(&send(&mut app, TEXT)).is_none());
    assert!(matches!(app.chat.confirm, Some(Confirm::AuthToken(_))));
    assert!(sent(&app.apply(user(UserAction::ConfirmAuthToken))).is_none());
    let everyone = Some(Confirm::Everyone { channel_id: TEXT });
    assert_eq!(app.chat.confirm, everyone);

    // The switch turned under the `@everyone` question: that question was about another draft.
    app.apply(user(UserAction::ToggleReplyMention(TEXT)));
    app.apply(user(UserAction::ToggleReplyMention(TEXT)));
    assert_eq!(app.chat.confirm, asks_about(true));
    app.apply(user(UserAction::ConfirmReplyMention));
    let effects = app.apply(user(UserAction::ConfirmEveryone(true)));
    assert!(sent(&effects).is_none(), "{effects:?}");

    send(&mut app, TEXT);
    app.apply(user(UserAction::ConfirmAuthToken));
    assert_eq!(app.chat.confirm, everyone);
    let effects = app.apply(user(UserAction::ConfirmEveryone(true)));
    let (_, request) = sent(&effects).expect("sent");
    assert_eq!(
        request.allowed_mentions,
        Some(AllowedMentions {
            replied_user: true,
            ..AllowedMentions::default()
        })
    );
    assert_eq!(app.chat.confirm, None);
}

/// #621: the reply actions and an emoji picked into a composer name their channel, which
/// need not be the selected one (the thread side panel's composer): they act on that
/// channel's draft and leave the selected channel's alone.
#[test]
fn reply_and_pick_in_a_channel_not_selected() {
    use flaxative_core::chat::{EmojiRef, PickTarget};

    // The DM's messages are loaded (as a panel's would be), then #general is selected.
    let mut app = app_in(DM, history(DM));
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: history(TEXT),
    }));
    assert_eq!(app.ui.selected_channel, Some(TEXT));
    let reply = |app: &App, channel| {
        app.chat
            .composer
            .by_channel
            .get(&channel)
            .and_then(|draft| draft.reply)
    };

    app.apply(user(UserAction::StartReply {
        channel_id: DM,
        message_id: ADAS,
        mention: true,
    }));
    assert_eq!(reply(&app, DM).map(|reply| reply.message_id), Some(ADAS));
    assert_eq!(reply(&app, TEXT), None);
    // A message of another channel is not replied to from this one.
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: Snowflake(42),
        mention: true,
    }));
    assert_eq!(reply(&app, TEXT), None);

    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: true,
    }));
    app.apply(user(UserAction::ToggleReplyMention(DM)));
    // The DM has no mention toggle; a stale/direct event cannot turn it on.
    assert!(!reply(&app, DM).expect("replying in the DM").mention);
    assert!(reply(&app, TEXT).expect("replying in #general").mention);
    app.apply(user(UserAction::CancelReply(DM)));
    assert_eq!(reply(&app, DM), None);
    assert!(reply(&app, TEXT).is_some());

    app.apply(user(UserAction::PickEmoji {
        target: PickTarget::Composer { channel_id: DM },
        emoji: EmojiRef::Unicode("👍".to_owned()),
        keep_open: false,
    }));
    assert_eq!(app.chat.composer.by_channel[&DM].text, "👍");
    assert!(app.chat.composer.by_channel[&TEXT].text.is_empty());
}

#[test]
fn allowed_mentions_follow_toggle() {
    let mut app = guild_app();
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: true,
    }));
    app.apply(user(UserAction::ToggleReplyMention(TEXT)));
    edit(&mut app, TEXT, "quietly");
    let (_, request) = sent(&send(&mut app, TEXT)).expect("a send");
    assert_eq!(
        request.allowed_mentions,
        Some(AllowedMentions {
            replied_user: false,
            ..AllowedMentions::default()
        })
    );
    assert_eq!(
        request.message_reference,
        Some(MessageReferenceRequest {
            message_id: ADAS,
            channel_id: TEXT,
            guild_id: None,
            r#type: 0,
            attachment_ids: Vec::new(),
            embed_indices: Vec::new(),
        })
    );
    // The reply is gone with the send.
    assert!(
        app.chat
            .composer
            .by_channel
            .get(&TEXT)
            .is_none_or(|d| d.reply.is_none())
    );

    let mut app = guild_app();
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: true,
    }));
    edit(&mut app, TEXT, "loudly");
    let (_, request) = sent(&send(&mut app, TEXT)).expect("a send");
    assert_eq!(
        request.allowed_mentions,
        Some(AllowedMentions {
            replied_user: true,
            ..AllowedMentions::default()
        })
    );

    // Cancel reply.
    let mut app = guild_app();
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: true,
    }));
    app.apply(user(UserAction::CancelReply(TEXT)));
    edit(&mut app, TEXT, "plain");
    let (_, request) = sent(&send(&mut app, TEXT)).expect("a send");
    assert_eq!(request.message_reference, None);
}

#[test]
fn over_limit_blocks_send() {
    let mut app = guild_app();
    let limit = flaxative_core::chat::limits(&app).max_message_length as usize;
    // Below 80 %: no counter.
    edit(&mut app, TEXT, &"a".repeat(limit * 8 / 10));
    assert_eq!(composer(&app, TEXT).counter, None);
    // Above 80 %: the counter shows what is left.
    edit(&mut app, TEXT, &"a".repeat(limit - 10));
    let counter = composer(&app, TEXT).counter.expect("counter");
    assert_eq!(counter.remaining, 10);
    assert!(!counter.over);
    // Emoji count two units each, as in the original.
    edit(&mut app, TEXT, &"👍".repeat(limit / 2 + 1));
    let counter = composer(&app, TEXT).counter.expect("counter");
    assert_eq!(counter.remaining, -2);
    assert!(counter.over);
    let effects = send(&mut app, TEXT);
    assert!(sent(&effects).is_none(), "{effects:?}");
    // The draft stays.
    assert!(!app.chat.composer.by_channel[&TEXT].text.is_empty());
}

#[test]
fn blank_not_sent() {
    let mut app = guild_app();
    for text in ["", "   ", "\n\t "] {
        edit(&mut app, TEXT, text);
        assert!(sent(&send(&mut app, TEXT)).is_none(), "{text:?}");
    }
    assert!(app.messages.by_channel[&TEXT].pending.is_empty());
    // A pending sticker alone is sent.
    app.chat
        .composer
        .by_channel
        .entry(TEXT)
        .or_default()
        .sticker = Some(StickerRef {
        id: Snowflake(77),
        name: "wave".to_owned(),
        animated: false,
    });
    let (_, request) = sent(&send(&mut app, TEXT)).expect("sticker send");
    assert_eq!(request.sticker_ids, vec![Snowflake(77)]);
    assert!(request.content.is_empty());
}

/// The composer's own box during an inline edit (#400): `DraftEdited` changes the draft,
/// not the edit, announces no typing and is saved; outside an edit it is `ComposerEdited`.
#[test]
fn draft_edited_during_an_inline_edit_keeps_the_draft() {
    let mut app = guild_app();
    app.apply(user(UserAction::EditLastMessage(TEXT)));
    assert!(app.chat.composer.by_channel[&TEXT].edit.is_some());
    let effects = app.apply(user(UserAction::DraftEdited {
        channel_id: TEXT,
        text: "for later".to_owned(),
        cursor: 9,
    }));
    let draft = &app.chat.composer.by_channel[&TEXT];
    assert_eq!((draft.text.as_str(), draft.cursor), ("for later", 9));
    assert_eq!(
        draft.edit.as_ref().map(|edit| edit.text.as_str()),
        Some("my reply")
    );
    assert!(
        requests(&effects)
            .iter()
            .all(|req| !matches!(req, ApiRequest::Typing { .. })),
        "no typing for the draft under an edit"
    );
    assert!(
        schedules(&effects)
            .iter()
            .any(|(_, after)| *after == Duration::from_millis(400)),
        "the draft is saved"
    );
    // The edit ends: the draft is there.
    app.apply(user(UserAction::CancelEdit(TEXT)));
    assert_eq!(composer(&app, TEXT).text, "for later");
    // Outside an edit it is the draft's change as any.
    app.apply(user(UserAction::DraftEdited {
        channel_id: TEXT,
        text: "for later!".to_owned(),
        cursor: 10,
    }));
    assert_eq!(composer(&app, TEXT).text, "for later!");
}

#[test]
fn up_on_empty_edits_last_own_editable() {
    let mut app = guild_app();
    // Not with text in the composer.
    edit(&mut app, TEXT, "typing");
    app.apply(user(UserAction::EditLastMessage(TEXT)));
    assert!(app.chat.composer.by_channel[&TEXT].edit.is_none());

    edit(&mut app, TEXT, "");
    app.apply(user(UserAction::EditLastMessage(TEXT)));
    let editing = app.chat.composer.by_channel[&TEXT]
        .edit
        .clone()
        .expect("editing");
    // The newest of mine is a system message: the reply before it is the one.
    assert_eq!(editing.message_id, LAST_MINE);
    assert_eq!(editing.text, "my reply");
    assert_eq!(
        composer(&app, TEXT).editing.map(|e| e.message_id),
        Some(LAST_MINE)
    );

    // Saving sends only the content.
    edit(&mut app, TEXT, "my edited reply");
    let effects = app.apply(user(UserAction::SaveEdit(TEXT)));
    let patch = requests(&effects).into_iter().find_map(|req| match req {
        ApiRequest::PatchMessage {
            channel_id,
            message_id,
            request,
        } => Some((*channel_id, *message_id, request.clone())),
        _ => None,
    });
    let (channel, message_id, request) = patch.expect("a patch");
    assert_eq!((channel, message_id), (TEXT, LAST_MINE));
    assert_eq!(request.content.as_deref(), Some("my edited reply"));
    assert_eq!(request.attachments, None);
    assert!(app.chat.composer.by_channel[&TEXT].edit.is_none());

    // Someone else's message cannot be edited.
    app.apply(user(UserAction::StartEdit {
        channel_id: TEXT,
        message_id: ADAS,
    }));
    assert!(app.chat.composer.by_channel[&TEXT].edit.is_none());
    // Typing does not announce while editing.
    app.apply(user(UserAction::StartEdit {
        channel_id: TEXT,
        message_id: OLD_MINE,
    }));
    let effects = edit(&mut app, TEXT, "older, edited");
    assert!(
        schedules(&effects)
            .iter()
            .all(|(_, after)| *after != Duration::from_millis(1500))
    );
    // An unchanged save just closes the edit.
    app.apply(user(UserAction::CancelEdit(TEXT)));
    app.apply(user(UserAction::StartEdit {
        channel_id: TEXT,
        message_id: OLD_MINE,
    }));
    let effects = app.apply(user(UserAction::SaveEdit(TEXT)));
    assert!(requests(&effects).is_empty(), "{effects:?}");
    assert!(app.chat.composer.by_channel[&TEXT].edit.is_none());
}

fn correction_patch(effects: &[Effect]) -> Option<(Snowflake, String)> {
    assert!(
        sent(effects).is_none(),
        "the command itself must never be sent"
    );
    requests(effects).into_iter().find_map(|req| match req {
        ApiRequest::PatchMessage {
            channel_id,
            message_id,
            request,
        } if *channel_id == TEXT => {
            Some((*message_id, request.content.clone().expect("edit text")))
        }
        _ => None,
    })
}

fn cooling_app() -> App {
    let mut app = guild_app();
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .guild
        .owner_id = RELAY;
    app.channels
        .by_id
        .get_mut(&TEXT)
        .expect("channel")
        .rate_limit_per_user = Some(30);
    app.chat.composer.slowmode.insert(TEXT, 10);
    assert!(composer(&app, TEXT).slowmode.expect("cooldown").active);
    app
}

#[test]
fn sed_command_edits_the_latest_eligible_own_message() {
    let mut app = guild_app();
    edit(&mut app, TEXT, "s/y/Y/g");
    assert_eq!(
        correction_patch(&send(&mut app, TEXT)),
        Some((LAST_MINE, "mY replY".to_owned()))
    );
    assert!(app.chat.composer.by_channel[&TEXT].text.is_empty());
    assert!(app.chat.composer.by_channel[&TEXT].edit.is_none());
    edit(&mut app, TEXT, "s/older/new");
    assert!(
        requests(&send(&mut app, TEXT)).is_empty(),
        "never search older messages for a match"
    );
}

#[test]
fn sed_keeps_the_wire_text_literal() {
    let mut app = guild_app();
    edit(&mut app, TEXT, "s/reply/:) $1 /");
    assert_eq!(
        correction_patch(&send(&mut app, TEXT)),
        Some((LAST_MINE, "my :) $1 ".to_owned()))
    );
}

#[test]
fn sed_no_eligible_message_is_consumed() {
    let mut app = app_in(TEXT, vec![message(ADAS, TEXT, ADA, 0, "other")]);
    edit(&mut app, TEXT, "s/other/replaced");
    assert!(requests(&send(&mut app, TEXT)).is_empty());
    assert!(app.chat.composer.by_channel[&TEXT].text.is_empty());
}

#[test]
fn sed_skips_forwarded_and_poll_messages_and_consumes_a_valid_noop() {
    let mut forwarded = message(
        Snowflake(1_554_250_000_000_000_020),
        TEXT,
        ME,
        0,
        "forwarded",
    );
    forwarded.message_snapshots = serde_json::from_value(json!([{
        "content": "original",
        "timestamp": "2026-11-11T14:02:07.120Z",
        "type": 0
    }]))
    .expect("forward snapshot");
    let mut poll = message(Snowflake(1_554_250_000_000_000_021), TEXT, ME, 0, "poll");
    poll.poll = Some(Box::new(
        serde_json::from_value(json!({
            "question": {"text": "question"},
            "answers": [],
            "expiry": "2026-11-11T15:02:07.120Z"
        }))
        .expect("poll"),
    ));
    let mut items = vec![poll, forwarded];
    items.extend(history(TEXT));
    let mut app = app_in(TEXT, items);
    edit(&mut app, TEXT, "s/y/Y/");
    assert_eq!(
        correction_patch(&send(&mut app, TEXT)),
        Some((LAST_MINE, "mY reply".to_owned()))
    );

    edit(&mut app, TEXT, "s/not-present/replacement/");
    let effects = send(&mut app, TEXT);
    assert!(
        requests(&effects).is_empty(),
        "no match is a consumed no-op"
    );
    assert!(app.chat.composer.by_channel[&TEXT].text.is_empty());
}

#[test]
fn malformed_sed_text_sends_normally_but_slowmode_blocks_malformed_and_ordinary_drafts() {
    let mut malformed = guild_app();
    edit(&mut malformed, TEXT, "s/search/replacement/x");
    let effects = send(&mut malformed, TEXT);
    assert_eq!(
        sent(&effects).expect("ordinary send").1.content,
        "s/search/replacement/x"
    );

    for text in ["s/search/replacement/x", "ordinary draft"] {
        let mut cooling = cooling_app();
        edit(&mut cooling, TEXT, text);
        let effects = send(&mut cooling, TEXT);
        assert!(requests(&effects).is_empty(), "{text:?}");
        assert!(sent(&effects).is_none(), "{text:?}");
        assert_eq!(cooling.chat.composer.by_channel[&TEXT].text, text);
    }
}

#[test]
fn valid_sed_correction_bypasses_slowmode_and_consumes_no_match() {
    let mut cooling = cooling_app();
    edit(&mut cooling, TEXT, "  s/y/$1\r\n");
    assert_eq!(
        correction_patch(&send(&mut cooling, TEXT)),
        Some((LAST_MINE, "m$1 reply".to_owned()))
    );
    assert!(cooling.chat.composer.by_channel[&TEXT].text.is_empty());
    assert_eq!(cooling.chat.composer.slowmode[&TEXT], 10);

    // A valid correction is consumed under cooldown even when it has no target match.
    edit(&mut cooling, TEXT, "s/not-present/replacement/");
    let effects = send(&mut cooling, TEXT);
    assert!(requests(&effects).is_empty());
    assert!(sent(&effects).is_none());
    assert!(cooling.chat.composer.by_channel[&TEXT].text.is_empty());
}

#[test]
fn correction_syntax_in_a_reply_cannot_bypass_slowmode() {
    let mut app = cooling_app();
    reply_to_ada(&mut app, false);
    edit(&mut app, TEXT, "s/y/Y/");
    assert!(requests(&send(&mut app, TEXT)).is_empty());
    assert_eq!(app.chat.composer.by_channel[&TEXT].text, "s/y/Y/");
}

#[test]
fn empty_edit_asks_delete_unless_attachments_kept() {
    let mut app = guild_app();
    app.apply(user(UserAction::StartEdit {
        channel_id: TEXT,
        message_id: OLD_MINE,
    }));
    edit(&mut app, TEXT, "   ");
    let effects = app.apply(user(UserAction::SaveEdit(TEXT)));
    assert!(requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::Delete {
            channel_id: TEXT,
            message_id: OLD_MINE,
        })
    );

    // With attachments and the setting on, the empty edit keeps them.
    let mut with_file = message(OLD_MINE, TEXT, ME, 0, "older");
    with_file.attachments = serde_json::from_value(json!([{
        "id": "1554250000000000500", "filename": "a.png", "size": 3,
        "url": "https://media.example/a.png", "proxy_url": "https://media.example/a.png",
        "content_type": "image/png", "width": 1, "height": 1, "flags": 0
    }]))
    .expect("attachments");
    let mut app = app_in(TEXT, vec![with_file.clone()]);
    app.chat.settings.keep_attachments_on_empty_edit = true;
    app.apply(user(UserAction::StartEdit {
        channel_id: TEXT,
        message_id: OLD_MINE,
    }));
    edit(&mut app, TEXT, "");
    let effects = app.apply(user(UserAction::SaveEdit(TEXT)));
    let request = requests(&effects).into_iter().find_map(|req| match req {
        ApiRequest::PatchMessage { request, .. } => Some(request.clone()),
        _ => None,
    });
    assert_eq!(request.expect("a patch").content.as_deref(), Some(""));
    assert_eq!(app.chat.confirm, None);

    // Setting off: it asks to delete even with attachments.
    let mut app = app_in(TEXT, vec![with_file]);
    app.apply(user(UserAction::StartEdit {
        channel_id: TEXT,
        message_id: OLD_MINE,
    }));
    edit(&mut app, TEXT, "");
    app.apply(user(UserAction::SaveEdit(TEXT)));
    assert!(matches!(app.chat.confirm, Some(Confirm::Delete { .. })));
}

#[test]
fn escape_ladder_order() {
    let mut app = guild_app();
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: true,
    }));
    {
        let draft = app.chat.composer.by_channel.get_mut(&TEXT).expect("draft");
        draft.sticker = Some(StickerRef {
            id: Snowflake(77),
            name: "wave".to_owned(),
            animated: false,
        });
    }
    app.apply(user(UserAction::AddFiles {
        channel_id: TEXT,
        files: Vec::new(),
    }));
    app.apply(user(UserAction::StartEdit {
        channel_id: TEXT,
        message_id: OLD_MINE,
    }));
    let escape = |app: &mut App| {
        app.apply(user(UserAction::ComposerEscape(TEXT)));
    };
    let draft = |app: &App| app.chat.composer.by_channel[&TEXT].clone();

    escape(&mut app);
    assert!(draft(&app).edit.is_none(), "1. the inline edit");
    assert!(draft(&app).sticker.is_some());
    escape(&mut app);
    assert!(draft(&app).sticker.is_none(), "2. the pending sticker");
    assert!(draft(&app).reply.is_some());
    // 3. attachments (none here), then 4. the reply.
    escape(&mut app);
    assert!(draft(&app).reply.is_none(), "4. the reply");
    escape(&mut app);
    assert!(draft(&app).reply.is_none());
}

#[test]
fn typing_1500_then_8000_then_idle_16s() {
    let mut app = guild_app();
    let typing_timer = |effects: &[Effect], after: u64| {
        schedules(effects)
            .into_iter()
            .find(|(_, delay)| *delay == Duration::from_millis(after))
            .map(|(id, _)| id)
    };
    let fire = |app: &mut App, timer: TimerId| app.apply(CoreEvent::Timer(timer));

    // The first keystroke schedules the announcement 1500 ms later.
    let effects = edit(&mut app, TEXT, "h");
    assert!(!typing_sent(&effects));
    let send_timer = typing_timer(&effects, 1500).expect("1500 ms delay");
    let window = typing_timer(&effects, 8000).expect("8000 ms window");
    // More keystrokes before it fires change nothing.
    let effects = edit(&mut app, TEXT, "he");
    assert!(!typing_sent(&effects) && typing_timer(&effects, 1500).is_none());
    let effects = fire(&mut app, send_timer);
    assert!(typing_sent(&effects), "{effects:?}");
    // Within the 8000 ms window: throttled.
    let effects = edit(&mut app, TEXT, "hel");
    assert!(!typing_sent(&effects) && typing_timer(&effects, 1500).is_none());
    // The window ends: the next keystroke schedules another delayed announcement.
    let effects = fire(&mut app, window);
    let idle = typing_timer(&effects, 8000).expect("timer up to 16 s");
    let effects = edit(&mut app, TEXT, "hell");
    let send_timer = typing_timer(&effects, 1500).expect("1500 ms again");
    let window = typing_timer(&effects, 8000).expect("new window");
    assert!(typing_sent(&fire(&mut app, send_timer)));
    // A stale idle timer of the earlier cycle does nothing.
    assert!(!typing_sent(&fire(&mut app, idle)));
    // After 16 s idle the next keystroke announces at once.
    let effects = fire(&mut app, window);
    let idle = typing_timer(&effects, 8000).expect("idle timer");
    fire(&mut app, idle);
    let effects = edit(&mut app, TEXT, "hello");
    assert!(typing_sent(&effects), "{effects:?}");

    // Clearing the composer cancels a scheduled announcement.
    let mut app = guild_app();
    let effects = edit(&mut app, TEXT, "x");
    let send_timer = typing_timer(&effects, 1500).expect("delay");
    edit(&mut app, TEXT, "");
    assert!(!typing_sent(&fire(&mut app, send_timer)));

    // Commands and reaction shorthands do not announce.
    let mut app = guild_app();
    assert!(typing_timer(&edit(&mut app, TEXT, "/shrug"), 1500).is_none());
    assert!(typing_timer(&edit(&mut app, TEXT, "+:thumbsup:"), 1500).is_none());
}

#[test]
fn slowmode_cooldown_from_typing_answer() {
    let mut app = guild_app();
    // A slowmode channel; the owner bypasses it, so take the crown.
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .guild
        .owner_id = RELAY;
    app.channels
        .by_id
        .get_mut(&TEXT)
        .expect("channel")
        .rate_limit_per_user = Some(30);
    let slowmode = composer(&app, TEXT).slowmode.expect("slowmode shown");
    assert!(!slowmode.active);

    let effects = app.apply(CoreEvent::Api(ApiResult::TypingCooldown {
        channel_id: TEXT,
        message_send_cooldown_ms: 2500,
    }));
    let tick = schedules(&effects)
        .into_iter()
        .find(|(_, after)| *after == Duration::from_secs(1))
        .map(|(id, _)| id)
        .expect("a one-second tick");
    let slowmode = composer(&app, TEXT).slowmode.expect("slowmode");
    assert!(slowmode.active);
    assert_eq!(slowmode.remaining_s, 3);
    edit(&mut app, TEXT, "too soon");
    assert!(sent(&send(&mut app, TEXT)).is_none());

    let effects = app.apply(CoreEvent::Timer(tick));
    assert_eq!(
        composer(&app, TEXT).slowmode.expect("slowmode").remaining_s,
        2
    );
    let tick = schedules(&effects)[0].0;
    let effects = app.apply(CoreEvent::Timer(tick));
    let tick = schedules(&effects)[0].0;
    let effects = app.apply(CoreEvent::Timer(tick));
    assert!(schedules(&effects).is_empty(), "ticks stop at zero");
    assert!(!composer(&app, TEXT).slowmode.expect("slowmode").active);
    assert!(sent(&send(&mut app, TEXT)).is_some());
    // The send itself starts the channel's cooldown.
    assert_eq!(
        composer(&app, TEXT).slowmode.expect("slowmode").remaining_s,
        30
    );

    // With BYPASS_SLOWMODE nothing is blocked.
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild.roles.get_mut(&GUILD).expect("@everyone").permissions |= Permissions::BYPASS_SLOWMODE;
    edit(&mut app, TEXT, "again");
    assert!(sent(&send(&mut app, TEXT)).is_some());
}

#[test]
fn everyone_mention_asks_first() {
    let mut app = guild_app();
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .member_count = 120;
    edit(&mut app, TEXT, "@everyone dinner");
    assert!(sent(&send(&mut app, TEXT)).is_none());
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::Everyone { channel_id: TEXT })
    );
    assert!(composer(&app, TEXT).everyone_confirm);
    // Back to the draft.
    app.apply(user(UserAction::ConfirmEveryone(false)));
    assert_eq!(app.chat.confirm, None);
    assert_eq!(app.chat.composer.by_channel[&TEXT].text, "@everyone dinner");
    // Confirmed: sent.
    send(&mut app, TEXT);
    let (_, request) = sent(&app.apply(user(UserAction::ConfirmEveryone(true)))).expect("sent");
    assert_eq!(request.content, "@everyone dinner");
    assert_eq!(app.chat.confirm, None);

    // A small guild does not ask (the original's threshold is 50 members).
    let mut app = guild_app();
    edit(&mut app, TEXT, "@everyone dinner");
    assert!(sent(&send(&mut app, TEXT)).is_some());
}

/// Files dropped with Shift go as Enter would send them (#355): the `@everyone` confirm and
/// slowmode apply.
#[test]
fn shift_drop_send_runs_the_composer_checks() {
    use flaxative_core::chat::{FilePurpose, FileRef, FileSource, FilesPicked, UploadCommand};
    let dropped = |id: u64| {
        CoreEvent::Files(FilesPicked {
            purpose: FilePurpose::AttachAndSend { channel_id: TEXT },
            files: vec![FileRef {
                id,
                source: FileSource::Path(std::path::PathBuf::from("/home/someone/a.png")),
                name: "a.png".to_owned(),
                size: 1000,
                content_type: "image/png".to_owned(),
            }],
        })
    };
    let started = |effects: &[Effect]| {
        effects
            .iter()
            .filter(|effect| matches!(effect, Effect::Upload(UploadCommand::Start(_))))
            .count()
    };

    // `@everyone` in a large guild: the drop asks first, the files wait in the tray.
    let mut app = guild_app();
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .member_count = 120;
    edit(&mut app, TEXT, "@everyone look");
    let effects = app.apply(dropped(1));
    assert_eq!(started(&effects), 0, "{effects:?}");
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::Everyone { channel_id: TEXT })
    );
    assert_eq!(app.chat.composer.by_channel[&TEXT].attachments.len(), 1);
    let effects = app.apply(user(UserAction::ConfirmEveryone(true)));
    assert_eq!(started(&effects), 1, "{effects:?}");

    // Slowmode running: nothing is sent, the files stay in the tray.
    let mut app = guild_app();
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .guild
        .owner_id = RELAY;
    let guild = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    guild.roles.get_mut(&GUILD).expect("@everyone").permissions |= Permissions::ATTACH_FILES;
    app.channels
        .by_id
        .get_mut(&TEXT)
        .expect("channel")
        .rate_limit_per_user = Some(30);
    app.apply(CoreEvent::Api(ApiResult::TypingCooldown {
        channel_id: TEXT,
        message_send_cooldown_ms: 2500,
    }));
    let effects = app.apply(dropped(2));
    assert_eq!(started(&effects), 0, "{effects:?}");
    assert_eq!(app.chat.composer.by_channel[&TEXT].attachments.len(), 1);
}

#[test]
fn drafts_persist_debounced() {
    let mut app = new_app();
    let mut settings = LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned());
    settings
        .chat
        .drafts
        .insert(TEXT, "from last time".to_owned());
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    log_in(&mut app);
    // The saved draft is back.
    assert_eq!(composer(&app, TEXT).text, "from last time");

    let after_400 = |effects: &[Effect]| {
        schedules(effects)
            .into_iter()
            .find(|(_, after)| *after == Duration::from_millis(400))
            .map(|(id, _)| id)
    };
    let saves = |effects: &[Effect]| {
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Persist(PersistOp::SaveAccountLocal(settings)) => {
                    Some(settings.drafts.clone())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let first = after_400(&edit(&mut app, TEXT, "a")).expect("400 ms timer");
    let second = after_400(&edit(&mut app, TEXT, "ab")).expect("400 ms timer again");
    assert!(
        saves(&app.apply(CoreEvent::Timer(first))).is_empty(),
        "superseded"
    );
    let written = saves(&app.apply(CoreEvent::Timer(second)));
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].get(&TEXT).map(String::as_str), Some("ab"));

    // A cleared draft is removed from the file.
    let timer = after_400(&edit(&mut app, TEXT, "")).expect("timer");
    let written = saves(&app.apply(CoreEvent::Timer(timer)));
    assert_eq!(written.len(), 1);
    assert!(!written[0].contains_key(&TEXT));
}

#[test]
fn drafts_load_when_the_settings_arrive_after_the_login() {
    let mut app = new_app();
    log_in(&mut app);
    edit(&mut app, DM, "typed meanwhile");
    let mut settings = LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned());
    settings
        .chat
        .drafts
        .insert(TEXT, "from last time".to_owned());
    settings.chat.drafts.insert(DM, "older".to_owned());
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    // The stored draft is back, so the next save keeps it (#347); a draft typed before the
    // file arrived wins over the stored one.
    assert_eq!(composer(&app, TEXT).text, "from last time");
    assert_eq!(composer(&app, DM).text, "typed meanwhile");
}

#[test]
fn plus_react_shorthand_reacts_to_last() {
    let mut app = guild_app();
    edit(&mut app, TEXT, "+:thumbsup:");
    let effects = send(&mut app, TEXT);
    assert!(sent(&effects).is_none());
    let reaction = requests(&effects).into_iter().find_map(|req| match req {
        ApiRequest::AddReaction {
            channel_id,
            message_id,
            emoji,
        } => Some((*channel_id, *message_id, emoji.clone())),
        _ => None,
    });
    let (channel, message, emoji) = reaction.expect("a reaction");
    assert_eq!((channel, message), (TEXT, NEWEST));
    assert_eq!(emoji.name, "👍");
    assert_eq!(emoji.id, None);
    assert!(
        app.chat
            .composer
            .by_channel
            .get(&TEXT)
            .is_none_or(|d| d.text.is_empty())
    );

    // While replying, the reply target gets it.
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: true,
    }));
    edit(&mut app, TEXT, "+:thumbsup:");
    let effects = send(&mut app, TEXT);
    assert!(requests(&effects).iter().any(
        |req| matches!(req, ApiRequest::AddReaction { message_id, .. } if *message_id == ADAS)
    ));
}

#[test]
fn composer_model_placeholders() {
    let app = guild_app();
    let model = composer(&app, TEXT);
    assert_eq!(model.placeholder, "Message #general");
    assert!(model.can_send);
    assert_eq!(model.text, "");
    let app = app_in(DM, history(DM));
    assert_eq!(composer(&app, DM).placeholder, "Message @Ada L.");
}

/// #451: the personal notes (type 999, no name) read as the original's self-DM, not
/// "Message #"; a community channel without a name is "#channel" (`ChannelTextarea.tsx`).
#[test]
fn composer_placeholder_of_personal_notes_and_unnamed_channels() {
    let mut app = guild_app();
    let notes: fluxer_proto::Channel =
        serde_json::from_value(json!({"id": ME.to_string(), "type": 999})).expect("notes channel");
    app.channels.by_id.insert(ME, notes);
    assert_eq!(composer(&app, ME).placeholder, "Message Personal notes");
    let mut unnamed = app.channels.by_id[&TEXT].clone();
    unnamed.name = None;
    app.channels.by_id.insert(TEXT, unnamed);
    assert_eq!(composer(&app, TEXT).placeholder, "Message #channel");
}

#[test]
fn reply_model_names_the_author() {
    let mut app = guild_app();
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: true,
    }));
    let reply = composer(&app, TEXT).reply.expect("reply bar");
    assert_eq!(reply.message_id, ADAS);
    assert_eq!(reply.author_id, ADA);
    assert_eq!(reply.author_name, "ada");
    assert!(reply.mention);
}

// --- `/tts` (read aloud plan Task 14) ----------------------------------------------------

#[test]
fn tts_parse_cases() {
    use flaxative_core::chat::composer::parse_tts;
    assert_eq!(parse_tts("/tts hi"), Some("hi"));
    assert_eq!(parse_tts("  /tts  hi "), Some("hi"));
    assert_eq!(parse_tts("/tts\thi there"), Some("hi there"));
    for not in ["/tts ", "/tts", "/ttsx hi", "tts hi", "hi /tts hi", ""] {
        assert_eq!(parse_tts(not), None, "{not:?}");
    }
}

fn tts_switch(app: &mut App, on: bool) {
    app.apply(user(UserAction::Settings(
        flaxative_core::settings::SettingsAction::WritePrefs(vec![
            flaxative_core::settings::PrefsChange::EnableTtsCommand(on),
        ]),
    )));
}

#[test]
fn tts_on_sends_rest_with_flag() {
    let mut app = guild_app();
    edit(&mut app, TEXT, "/tts hi");
    let (_, request) = sent(&send(&mut app, TEXT)).expect("a send");
    assert_eq!(request.content, "hi");
    assert!(request.tts);
    let wire = serde_json::to_value(&request).unwrap();
    assert_eq!(wire["tts"], json!(true));
}

#[test]
fn tts_off_sends_literal() {
    let mut app = guild_app();
    tts_switch(&mut app, false);
    edit(&mut app, TEXT, "/tts hi");
    let (_, request) = sent(&send(&mut app, TEXT)).expect("a send");
    assert_eq!(request.content, "/tts hi");
    assert!(!request.tts);
    let wire = serde_json::to_value(&request).unwrap();
    assert!(wire.get("tts").is_none(), "absent from the JSON");
}

#[test]
fn tts_runs_mention_confirmation() {
    let mut app = guild_app();
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .member_count = 120;
    edit(&mut app, TEXT, "/tts @everyone x");
    assert!(sent(&send(&mut app, TEXT)).is_none());
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::Everyone { channel_id: TEXT })
    );
    let (_, request) = sent(&app.apply(user(UserAction::ConfirmEveryone(true)))).expect("sent");
    assert_eq!(request.content, "@everyone x");
    assert!(request.tts);
}

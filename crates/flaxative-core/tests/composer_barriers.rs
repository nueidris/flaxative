//! Composer barriers, typing rules and the draft echo race (Daily use 22b, spec §3.9, #400):
//! what replaces or disables the composer (`ChannelTextarea.tsx`, `DMChannelView.tsx:476-495`,
//! `GuildChannelView.tsx:362-445`, `VerificationBarrier.tsx`, `ThreadComposerArea.tsx`,
//! `barriers/BarrierComponents.tsx`), the context the UI builds its composer options from,
//! when a keystroke announces typing (`RollingComposerTypingGate.ts:15-37`) and a stale
//! echo of a sent draft.

use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::composer::{
    Barrier, BarrierAction, CANNOT_SEND_PLACEHOLDER, ComposerContext, composer_barrier,
    composer_context, countdown,
};
use flaxative_core::typing::{TYPING_SEND_DELAY, TypingDecision, composer_typing};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, FriendAction, FriendSurface,
    UserAction,
};
use fluxer_proto::models::Relationship;
use fluxer_proto::{
    Channel, GatewayEvent, LoginResponse, Message, Permissions, ReadyPayload, Snowflake, Timestamp,
    WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The logged-in user of the `READY` fixture (owner of its guild, a Moderator).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// A friend with a DM in the fixture.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// Blocked, with a DM the tests add.
const EVE: Snowflake = Snowflake(1_554_240_000_000_000_013);
/// The system user (`FLUXERBOT_ID`, `packages/constants/src/AppConstants.ts:5`).
const FLUXERBOT: Snowflake = Snowflake(0);
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// `#general`.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// `#news`, an announcement channel.
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
/// The DM with Ada.
const ADA_DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
const EVE_DM: Snowflake = Snowflake(1_554_246_065_299_914_803);
const SYSTEM_DM: Snowflake = Snowflake(1_554_246_065_299_914_806);
/// A thread of `#general` the tests add.
const THREAD: Snowflake = Snowflake(1_554_250_000_000_000_001);
/// A forum and one of its posts, which the tests add.
const FORUM: Snowflake = Snowflake(1_554_250_000_000_000_010);
const POST: Snowflake = Snowflake(1_554_250_000_000_000_011);
const M1: Snowflake = Snowflake(1_554_260_000_000_000_001);

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

fn partial(id: Snowflake, username: &str) -> Value {
    json!({
        "id": id.to_string(),
        "username": username,
        "discriminator": "0042",
        "global_name": null,
        "avatar": null,
        "avatar_color": null,
        "flags": 0
    })
}

/// A relationship as the server sends it (`RelationshipResponse`,
/// `S/user/UserResponseSchemas.ts:492`).
fn relationship(id: Snowflake, kind: u8, username: &str) -> Value {
    json!({
        "id": id.to_string(),
        "type": kind,
        "user": partial(id, username),
        "nickname": null,
        "share_voice_activity": false,
        "friend_shares_voice_activity": false
    })
}

fn channel(value: Value) -> Channel {
    serde_json::from_value(value).expect("channel")
}

fn create_channel(app: &mut App, channel: Channel) {
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        channel,
    ))));
}

/// Logged in at 2026-11-14 18:00 UTC, `READY` in; Ada friend, Eve blocked, with DMs; a DM
/// with the system user.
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
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-14T18:00:00.000Z")));
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    let list: Vec<Relationship> = serde_json::from_value(json!([
        relationship(ADA, 1, "ada"),
        relationship(EVE, 2, "eve"),
    ]))
    .expect("relationships");
    app.apply(CoreEvent::Api(ApiResult::Relationships(list)));
    create_channel(
        &mut app,
        channel(json!({
            "id": EVE_DM.to_string(),
            "type": 1,
            "last_message_id": null,
            "recipients": [partial(EVE, "eve")],
        })),
    );
    let mut system = partial(FLUXERBOT, "Fluxer");
    system["system"] = json!(true);
    create_channel(
        &mut app,
        channel(json!({
            "id": SYSTEM_DM.to_string(),
            "type": 1,
            "last_message_id": null,
            "recipients": [system],
        })),
    );
    app
}

/// The user is no longer the guild's owner: a Moderator, with what `@everyone` and the
/// Moderators role allow.
fn not_owner(app: &mut App) {
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .guild
        .owner_id = Snowflake(42);
}

/// `@everyone` may not send messages in `channel`.
fn deny_send(app: &mut App, channel: Snowflake) {
    let mut value = serde_json::to_value(app.channels.by_id[&channel].clone()).expect("channel");
    value["permission_overwrites"] = json!([{
        "id": GUILD.to_string(),
        "type": 0,
        "allow": "0",
        "deny": Permissions::SEND_MESSAGES.bits().to_string(),
    }]);
    create_channel(app, channel_from(value));
}

fn channel_from(value: Value) -> Channel {
    serde_json::from_value(value).expect("channel")
}

/// The user is timed out in the guild until `until`.
fn time_out(app: &mut App, until: &str) {
    let member = app
        .guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .members
        .get_mut(&ME)
        .expect("my member");
    member.communication_disabled_until = Some(at(until));
}

/// A thread of `#general`, locked when `locked`.
fn add_thread(app: &mut App, locked: bool) {
    let thread = channel(json!({
        "id": THREAD.to_string(),
        "guild_id": GUILD.to_string(),
        "parent_id": TEXT.to_string(),
        "type": 11,
        "name": "plans",
        "owner_id": ADA.to_string(),
        "last_message_id": null,
        "thread_metadata": {
            "archived": false,
            "auto_archive_duration": 1440,
            "archive_timestamp": "2026-11-14T17:00:00.000Z",
            "locked": locked,
        },
    }));
    app.apply(CoreEvent::Gateway(GatewayEvent::ThreadCreate(Box::new(
        thread,
    ))));
}

/// A forum channel and one post in it.
fn add_forum_post(app: &mut App) {
    create_channel(
        app,
        channel(json!({
            "id": FORUM.to_string(),
            "guild_id": GUILD.to_string(),
            "type": 15,
            "name": "ideas",
            "position": 9,
            "last_message_id": null,
        })),
    );
    let post = channel(json!({
        "id": POST.to_string(),
        "guild_id": GUILD.to_string(),
        "parent_id": FORUM.to_string(),
        "type": 11,
        "name": "Dark mode",
        "owner_id": ADA.to_string(),
        "last_message_id": null,
        "thread_metadata": {
            "archived": false,
            "auto_archive_duration": 1440,
            "archive_timestamp": "2026-11-14T17:00:00.000Z",
            "locked": false,
        },
    }));
    app.apply(CoreEvent::Gateway(GatewayEvent::ThreadCreate(Box::new(
        post,
    ))));
}

fn typing_effects(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| match effect {
            Effect::Api {
                req: ApiRequest::Typing { .. },
                ..
            } => true,
            Effect::Schedule { after, .. } => *after == TYPING_SEND_DELAY,
            _ => false,
        })
        .count()
}

fn edit(app: &mut App, channel_id: Snowflake, text: &str) -> Vec<Effect> {
    app.apply(user(UserAction::ComposerEdited {
        channel_id,
        text: text.to_owned(),
        cursor: text.len(),
    }))
}

#[test]
fn barrier_table() {
    let mut app = app();

    // Nothing in an ordinary channel or DM.
    assert_eq!(composer_barrier(&app, TEXT), None);
    assert_eq!(composer_barrier(&app, ADA_DM), None);
    // Unknown channels have none either.
    assert_eq!(composer_barrier(&app, Snowflake(7)), None);

    // A DM with a blocked user (`DMChannelView.tsx:478`).
    let blocked = composer_barrier(&app, EVE_DM).expect("blocked barrier");
    assert_eq!(
        blocked,
        Barrier::BlockedUser {
            user_id: EVE,
            username: "eve".to_owned(),
        }
    );
    assert_eq!(
        blocked.message(),
        "You have blocked eve. Unblock them to send messages."
    );
    assert!(blocked.replaces_composer());
    let action = blocked.action().expect("unblock button");
    assert_eq!(action, BarrierAction::Unblock { user_id: EVE });
    assert_eq!(action.label(), "Unblock");
    // The barrier's button unblocks at once (`unblockUser`, no confirm).
    assert!(matches!(
        action.user_action(),
        UserAction::Friend {
            action: FriendAction::Unblock(EVE),
            surface: FriendSurface::DmWelcome,
            confirmed: true,
        }
    ));

    // The system DM (`isSystemDmChannel`), before the block check.
    let system = composer_barrier(&app, SYSTEM_DM).expect("system barrier");
    assert_eq!(system, Barrier::SystemDm);
    assert_eq!(
        system.message(),
        "System announcements from Fluxer staff. You can't reply here."
    );
    assert_eq!(system.action(), None);

    // Owners may always send; a Moderator without SEND_MESSAGES gets a disabled composer
    // with the original's placeholder.
    not_owner(&mut app);
    assert_eq!(composer_barrier(&app, TEXT), None);
    deny_send(&mut app, TEXT);
    let none = composer_barrier(&app, TEXT).expect("no permission");
    assert_eq!(none, Barrier::NoPermission);
    assert!(!none.replaces_composer());
    assert_eq!(none.message(), CANNOT_SEND_PLACEHOLDER);
    assert_eq!(
        CANNOT_SEND_PLACEHOLDER,
        "You can't send messages in this channel."
    );

    // An announcement channel without SEND_MESSAGES asks to follow it instead.
    deny_send(&mut app, NEWS);
    let follow = composer_barrier(&app, NEWS).expect("follow barrier");
    assert_eq!(follow, Barrier::AnnouncementFollow { channel_id: NEWS });
    assert_eq!(
        follow.message(),
        "Follow to get these announcements in a channel you choose."
    );
    let action = follow.action().expect("follow button");
    assert_eq!(action.label(), "Follow");
    assert!(matches!(
        action.user_action(),
        UserAction::OpenFollowChannel { channel_id: NEWS }
    ));

    // A timeout wins over everything in the guild, with its countdown.
    time_out(&mut app, "2026-11-14T18:01:30.000Z");
    let timed_out = composer_barrier(&app, TEXT).expect("timeout barrier");
    assert_eq!(
        timed_out,
        Barrier::TimedOut {
            until: at("2026-11-14T18:01:30.000Z"),
            remaining_ms: 90_000,
        }
    );
    assert_eq!(
        timed_out.message(),
        "You're timed out. Messaging, reactions, and voice are paused until the timeout expires."
    );
    assert_eq!(timed_out.countdown().as_deref(), Some("1:30"));
    assert_eq!(timed_out.action(), None);
    assert!(timed_out.replaces_composer());
    assert!(matches!(
        composer_barrier(&app, NEWS),
        Some(Barrier::TimedOut { .. })
    ));
    // DMs know no timeout.
    assert_eq!(composer_barrier(&app, ADA_DM), None);
    // An expired timeout is no barrier.
    time_out(&mut app, "2026-11-14T17:59:59.000Z");
    assert_eq!(composer_barrier(&app, NEWS), follow_barrier(NEWS));

    // A locked thread, for someone who is not a moderator (MANAGE_THREADS).
    add_thread(&mut app, true);
    let locked = composer_barrier(&app, THREAD).expect("locked barrier");
    assert_eq!(locked, Barrier::ThreadLocked);
    assert_eq!(
        locked.message(),
        "This thread is locked. Only moderators can send messages."
    );
    // The owner moderates: no barrier.
    let mut owner = app.clone();
    owner
        .guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .guild
        .owner_id = ME;
    assert_eq!(composer_barrier(&owner, THREAD), None);
    // An unlocked thread has none.
    add_thread(&mut app, false);
    assert_eq!(composer_barrier(&app, THREAD), None);
}

fn follow_barrier(channel_id: Snowflake) -> Option<Barrier> {
    Some(Barrier::AnnouncementFollow { channel_id })
}

#[test]
fn countdown_is_minutes_and_seconds_rounded_up() {
    assert_eq!(countdown(0), "0:00");
    assert_eq!(countdown(1), "0:01");
    assert_eq!(countdown(59_001), "1:00");
    assert_eq!(countdown(90_000), "1:30");
    assert_eq!(countdown(3_600_000), "60:00");
}

#[test]
fn composer_context_per_kind() {
    let mut app = app();
    add_thread(&mut app, false);
    add_forum_post(&mut app);

    let plain = composer_context(&app, TEXT);
    assert_eq!(
        plain,
        ComposerContext {
            channel_id: TEXT,
            placeholder: None,
            send_on_enter: true,
            slash_commands: true,
            typing: true,
            thread: false,
            forum_post: false,
            editing: None,
            disabled: false,
        }
    );
    // A thread: the channel composer.
    let thread = composer_context(&app, THREAD);
    assert!(thread.thread);
    assert!(!thread.forum_post);
    assert_eq!(thread.placeholder, None);
    // A forum post: `Send a message in "{name}"` (`ThreadComposerArea.tsx:66`).
    let post = composer_context(&app, POST);
    assert!(post.thread && post.forum_post);
    assert_eq!(
        post.placeholder.as_deref(),
        Some("Send a message in \"Dark mode\"")
    );
    // An inline edit in progress.
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: vec![own_message(M1)],
    }));
    app.apply(user(UserAction::StartEdit {
        channel_id: TEXT,
        message_id: M1,
    }));
    assert_eq!(composer_context(&app, TEXT).editing, Some(M1));
    // Disabled: the placeholder says so; a timeout disables it too.
    not_owner(&mut app);
    deny_send(&mut app, TEXT);
    let disabled = composer_context(&app, TEXT);
    assert!(disabled.disabled);
    assert_eq!(
        disabled.placeholder.as_deref(),
        Some(CANNOT_SEND_PLACEHOLDER)
    );
    let mut timed_out = app.clone();
    time_out(&mut timed_out, "2026-11-14T19:00:00.000Z");
    assert!(composer_context(&timed_out, ADA_DM).typing);
    assert!(composer_context(&timed_out, NEWS).disabled);
    // DMs are never disabled.
    assert!(!composer_context(&app, ADA_DM).disabled);
}

fn own_message(id: Snowflake) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": TEXT.to_string(),
        "guild_id": GUILD.to_string(),
        "author": partial(ME, "charles"),
        "type": 0,
        "content": "hello",
        "timestamp": "2026-11-14T17:00:00.000Z",
    }))
    .expect("message")
}

#[test]
fn typing_decision_as_the_original() {
    use TypingDecision::{None as Nothing, Start, Stop};
    let table: &[(Option<&str>, &str, bool, bool, TypingDecision)] = &[
        (Some(""), "h", false, true, Start),
        (Some("h"), "h", false, true, Nothing),
        (None, "hello", false, true, Nothing),
        (Some("hello"), "hello!", true, true, Nothing),
        (Some("hello"), "hello!", false, false, Nothing),
        (Some("a"), "", false, true, Stop),
        (Some("a"), "   ", false, true, Stop),
        (Some(""), "/", false, true, Nothing),
        (Some("/"), "/shrug", false, true, Nothing),
        (Some(""), "+", false, true, Nothing),
        (Some("+"), "+:", false, true, Nothing),
        (Some("+:"), "+:smile", false, true, Nothing),
        (Some("+:smile"), "+:smile:", false, true, Nothing),
        (Some(""), "  +:smile", false, true, Nothing),
        (Some("+"), "+a", false, true, Start),
        (Some("s/a"), "s/a/", false, true, Nothing),
        (Some("s/a/"), "s/a/b", false, true, Nothing),
        (Some("s/a/b"), "s/a/b/g", false, true, Nothing),
        (Some("s"), "s/", false, true, Start),
        (Some(""), "  s/a/b\r\n", false, true, Nothing),
        (Some(""), r"s/a\/b/c/g", false, true, Nothing),
        (Some(""), "s/a/b/x", false, true, Start),
        (Some("s/"), "s//", false, true, Start),
        (Some("s/a"), "s/a\n/b", false, true, Nothing),
        (Some(""), "\u{85}s/a/b/", false, true, Start),
        (Some(""), "s/a/b/ ", false, true, Start),
    ];
    for (previous, value, editing, enabled, expected) in table {
        assert_eq!(
            composer_typing(*previous, value, *editing, *enabled),
            *expected,
            "{previous:?} -> {value:?} editing={editing} enabled={enabled}"
        );
    }
}

#[test]
fn no_typing_while_editing_or_commands() {
    let mut app = app();
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: vec![own_message(M1)],
    }));

    // Plain text announces (after the rolling delay).
    assert_eq!(typing_effects(&edit(&mut app, TEXT, "h")), 1);
    edit(&mut app, TEXT, "");
    // A replace command, a slash command and a reaction shorthand do not.
    let mut fresh = app.clone();
    for text in ["s/a/", "s/a/b", "/", "/sh", "+", "+:", "+:sm"] {
        assert_eq!(typing_effects(&edit(&mut fresh, TEXT, text)), 0, "{text}");
    }

    // While the inline edit is open, its keystrokes announce nothing.
    let mut editing = app.clone();
    editing.apply(user(UserAction::StartEdit {
        channel_id: TEXT,
        message_id: M1,
    }));
    assert_eq!(typing_effects(&edit(&mut editing, TEXT, "hello there")), 0);

    // Without SEND_MESSAGES nothing is announced (`enabled: !disabled`).
    let mut muted = app.clone();
    not_owner(&mut muted);
    deny_send(&mut muted, TEXT);
    assert_eq!(typing_effects(&edit(&mut muted, TEXT, "hey")), 0);

    // The Foundation path follows the same rule.
    let mut legacy = app.clone();
    let typed = |app: &mut App, text: &str| {
        app.apply(user(UserAction::DraftChanged {
            channel_id: TEXT,
            text: text.to_owned(),
        }))
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::Api {
                    req: ApiRequest::Typing { .. },
                    ..
                }
            )
        })
        .count()
    };
    assert_eq!(typed(&mut legacy, "/shrug"), 0);
    assert_eq!(typed(&mut legacy, "s/a/b"), 0);
    assert_eq!(typed(&mut legacy, "hello"), 1);
}

#[test]
fn stale_draft_echo_ignored() {
    let mut app = app();
    app.apply(user(UserAction::SelectChannel(ADA_DM)));
    edit(&mut app, ADA_DM, "hello");
    let effects = app.apply(user(UserAction::SendDraft(ADA_DM)));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::SendRichMessage { .. },
                ..
            }
        )),
        "{effects:?}"
    );
    assert_eq!(app.chat.composer.by_channel[&ADA_DM].text, "");

    // The box still held the sent text when it told the store of a cursor move: an echo of
    // what was sent, which must not bring the draft back nor announce typing.
    let moved = |app: &mut App, cursor: usize| {
        app.apply(user(UserAction::ComposerEdited {
            channel_id: ADA_DM,
            text: "hello".to_owned(),
            cursor,
        }))
    };
    let effects = moved(&mut app, 4);
    assert_eq!(app.chat.composer.by_channel[&ADA_DM].text, "");
    assert_eq!(typing_effects(&effects), 0);
    // Again, while the box has not caught up.
    moved(&mut app, 0);
    assert_eq!(app.chat.composer.by_channel[&ADA_DM].text, "");

    // Anything else is typing again, and ends the guard.
    edit(&mut app, ADA_DM, "h");
    assert_eq!(app.chat.composer.by_channel[&ADA_DM].text, "h");
    moved(&mut app, 2);
    assert_eq!(app.chat.composer.by_channel[&ADA_DM].text, "hello");

    // The same text with the cursor it was sent with is no echo (the composer tells only
    // changes): it was pasted again.
    let mut again = app.clone();
    edit(&mut again, ADA_DM, "hello");
    again.apply(user(UserAction::SendDraft(ADA_DM)));
    edit(&mut again, ADA_DM, "hello");
    assert_eq!(again.chat.composer.by_channel[&ADA_DM].text, "hello");
    // Nor is anything after another channel was opened.
    let mut away = app.clone();
    edit(&mut away, ADA_DM, "hello");
    away.apply(user(UserAction::SendDraft(ADA_DM)));
    away.apply(user(UserAction::SelectChannel(TEXT)));
    away.apply(user(UserAction::SelectChannel(ADA_DM)));
    moved(&mut away, 1);
    assert_eq!(away.chat.composer.by_channel[&ADA_DM].text, "hello");

    // The Foundation path: a `DraftChanged` with the text just sent does not resurrect it.
    let mut legacy = app.clone();
    legacy.apply(user(UserAction::DraftChanged {
        channel_id: TEXT,
        text: "hi all".to_owned(),
    }));
    legacy.apply(user(UserAction::SendDraft(TEXT)));
    assert_eq!(legacy.ui.draft(TEXT), "");
    let effects = legacy.apply(user(UserAction::DraftChanged {
        channel_id: TEXT,
        text: "hi all".to_owned(),
    }));
    assert_eq!(legacy.ui.draft(TEXT), "");
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::Typing { .. },
                ..
            }
        )),
        "{effects:?}"
    );
    legacy.apply(user(UserAction::DraftChanged {
        channel_id: TEXT,
        text: "hi all again".to_owned(),
    }));
    assert_eq!(legacy.ui.draft(TEXT), "hi all again");

    // A send that did not happen (an empty draft) arms nothing.
    let mut empty = app.clone();
    edit(&mut empty, ADA_DM, "");
    empty.apply(user(UserAction::SendDraft(ADA_DM)));
    edit(&mut empty, ADA_DM, "hello");
    assert_eq!(empty.chat.composer.by_channel[&ADA_DM].text, "hello");
}

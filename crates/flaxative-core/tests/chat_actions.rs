//! Message actions (Text chat plan, Task 15; spec §3.6 and §6.2 "Message actions"): the hover
//! bar and the context menu with the original's items and order, the confirms, delete, pin,
//! suppress embeds, mark unread, copy, forward and `MESSAGE_DELETE_BULK`. Driven only through
//! `App::apply` and the selector.

use flaxative_core::chat::{
    ActionBlock, ActionsModel, ClipboardWrite, Confirm, CopyWhat, MessageAction,
};
use flaxative_core::selectors::message_actions;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    MessageState, UserAction,
};
use fluxer_proto::models::{MessageReferenceRequest, SendMessageRequest};
use fluxer_proto::{
    GatewayEvent, LoginResponse, Message, Permissions, ReadyPayload, Snowflake, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MESSAGE_DELETE_BULK: &str =
    include_str!("../../../fixtures/gateway/message_delete_bulk.json");

/// The logged-in user of the `READY` fixture, owner of its guild.
const ME: u64 = 1_554_240_000_000_000_001;
const ADA: u64 = 1_554_240_000_000_000_002;
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Guild text channel of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Another guild text channel.
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// The DM with ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// Message ids above everything in the fixtures.
const M1: Snowflake = Snowflake(1_554_260_000_000_000_001);
const M2: Snowflake = Snowflake(1_554_260_000_000_000_002);
const M3: Snowflake = Snowflake(1_554_260_000_000_000_003);

/// What the user is in the guild.
#[derive(Clone, Copy)]
enum Rank {
    /// The guild's owner: every permission.
    Owner,
    /// A member with the moderator role (`MANAGE_MESSAGES`, no `PIN_MESSAGES`).
    Moderator,
    /// A member with `@everyone` only.
    Member,
}

fn ready(rank: Rank) -> ReadyPayload {
    let mut frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let guild = &mut frame["d"]["guilds"][0];
    // Since Text chat 18 a snapshot with the `threads` key turns threads on; the tests turn
    // them on themselves.
    guild.as_object_mut().expect("guild").remove("threads");
    if !matches!(rank, Rank::Owner) {
        guild["properties"]["owner_id"] = json!(ADA.to_string());
    }
    if matches!(rank, Rank::Member) {
        for member in guild["members"].as_array_mut().expect("members") {
            if member["user"]["id"] == json!(ME.to_string()) {
                member["roles"] = json!([]);
            }
        }
    }
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

/// A store that is logged in and has received `READY`.
fn app_as(rank: Rank) -> App {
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
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready(
        rank,
    )))));
    assert_eq!(app.session.user().map(|me| me.id), Some(Snowflake(ME)));
    app
}

fn app() -> App {
    app_as(Rank::Owner)
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

/// A message by `author`, with `extra` fields merged in.
fn message(id: Snowflake, channel: Snowflake, author: u64, extra: Value) -> Message {
    let mut value = json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {
            "id": author.to_string(),
            "username": format!("user{author}"),
            "discriminator": "0000",
        },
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

/// Opens `channel` and answers its first page with `items` (oldest first here; the API's
/// newest-first order is restored).
fn load(app: &mut App, channel: Snowflake, items: Vec<Message>) {
    app.apply(user(UserAction::SelectChannel(channel)));
    let mut items = items;
    items.reverse();
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: channel,
        before: None,
        items,
    }));
}

fn bar(model: &ActionsModel) -> Vec<MessageAction> {
    model.bar.iter().map(|item| item.action).collect()
}

fn menu(model: &ActionsModel) -> Vec<Vec<MessageAction>> {
    model
        .menu
        .iter()
        .map(|group| group.items.iter().map(|item| item.action).collect())
        .collect()
}

fn api_requests(effects: &[Effect]) -> Vec<&ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req),
            _ => None,
        })
        .collect()
}

fn embed() -> Value {
    json!([{"type": "rich", "title": "A link preview"}])
}

#[test]
fn bar_items_own_vs_other_and_shift() {
    use MessageAction::{
        AddReaction, Bookmark, CopyId, CopyLink, CreateThread, Delete, Edit, Forward, MarkUnread,
        More, Pin, QuickReactions, RemoveBookmark, Reply,
    };
    let mut app = app();
    load(
        &mut app,
        TEXT,
        vec![
            message(M1, TEXT, ADA, json!({})),
            message(M2, TEXT, ME, json!({})),
            message(M3, TEXT, ADA, json!({"type": 7})),
        ],
    );

    // MessageActionBar.tsx: quick reactions, Add reaction, Edit (own) or Reply, Forward,
    // More.
    let own = message_actions(&app, TEXT, M2, false);
    assert_eq!(
        bar(&own),
        [QuickReactions(3), AddReaction, Edit, Forward, More]
    );
    let other = message_actions(&app, TEXT, M1, false);
    assert_eq!(
        bar(&other),
        [QuickReactions(3), AddReaction, Reply, Forward, More]
    );
    assert!(
        own.bar
            .iter()
            .all(|item| item.enabled && item.reason.is_none())
    );

    // Shift: the quick reactions hide; Copy ID, Copy link, Mark unread, Bookmark, Pin and
    // Reply come first; Delete replaces More.
    let own = message_actions(&app, TEXT, M2, true);
    assert_eq!(
        bar(&own),
        [
            CopyId,
            CopyLink,
            MarkUnread,
            Bookmark,
            Pin,
            Reply,
            AddReaction,
            Edit,
            Forward,
            Delete
        ]
    );
    let other = message_actions(&app, TEXT, M1, true);
    assert_eq!(
        bar(&other),
        [
            CopyId,
            CopyLink,
            MarkUnread,
            Bookmark,
            Pin,
            Reply,
            AddReaction,
            Forward,
            Delete
        ]
    );

    // Threads, once the guild has them: after Pin under Shift and in the menu, not in the
    // compact bar. A saved message offers to remove its bookmark.
    app.chat.threads.enabled.insert(GUILD);
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "SAVED_MESSAGE_CREATE",
            serde_json::to_value(message(M1, TEXT, ADA, json!({}))).expect("json"),
        )
        .expect("saved message create"),
    ));
    let other = message_actions(&app, TEXT, M1, false);
    assert_eq!(
        bar(&other),
        [QuickReactions(3), AddReaction, Reply, Forward, More]
    );
    assert!(menu(&other).concat().contains(&CreateThread));
    assert_eq!(
        bar(&message_actions(&app, TEXT, M1, true)),
        [
            CopyId,
            CopyLink,
            MarkUnread,
            RemoveBookmark,
            Pin,
            CreateThread,
            Reply,
            AddReaction,
            Forward,
            Delete
        ]
    );

    // A message no user wrote has no bookmark, pin, reply, edit or forward.
    assert_eq!(
        bar(&message_actions(&app, TEXT, M3, true)),
        [CopyId, CopyLink, MarkUnread, AddReaction, Delete]
    );

    // Without MANAGE_MESSAGES somebody else's message keeps More under Shift.
    let mut member = app_as(Rank::Member);
    load(&mut member, TEXT, vec![message(M1, TEXT, ADA, json!({}))]);
    let other = message_actions(&member, TEXT, M1, true);
    assert_eq!(bar(&other).last(), Some(&More));
    assert!(!bar(&other).contains(&Delete));
    // No ADD_REACTIONS for `@everyone`: no quick reactions, Add reaction disabled.
    let add = other
        .bar
        .iter()
        .find(|item| item.action == AddReaction)
        .expect("add reaction");
    assert!(!add.enabled);
    assert_eq!(
        add.reason,
        Some(ActionBlock::Permission(Permissions::ADD_REACTIONS))
    );
    assert!(!bar(&message_actions(&member, TEXT, M1, false)).contains(&QuickReactions(3)));
}

#[test]
fn failed_and_pending_messages_have_their_own_actions() {
    let mut app = app();
    load(&mut app, TEXT, Vec::new());
    app.ui.drafts.insert(TEXT, "hello".to_owned());
    let effects = app.apply(user(UserAction::SendDraft(TEXT)));
    let (id, nonce) = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::SendMessage { nonce, .. },
            } => Some((*id, nonce.clone())),
            _ => None,
        })
        .expect("send");
    let provisional: Snowflake = nonce.parse().expect("provisional id");

    // Being sent: nothing to do with it yet.
    let pending = message_actions(&app, TEXT, provisional, false);
    assert!(pending.bar.is_empty() && pending.menu.is_empty());

    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("down".to_owned()),
    });
    let failed = message_actions(&app, TEXT, provisional, false);
    assert_eq!(bar(&failed), [MessageAction::Retry, MessageAction::Delete]);
    assert_eq!(
        menu(&failed),
        [vec![MessageAction::Retry], vec![MessageAction::Delete]]
    );

    // Deleting a failed message forgets it locally, without asking and without the server.
    let effects = app.apply(user(UserAction::DeleteMessage {
        channel_id: TEXT,
        message_id: provisional,
        confirmed: false,
    }));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(app.chat.confirm.is_none());
    assert!(
        !app.messages.by_channel[&TEXT]
            .items
            .contains_key(&provisional)
    );
    assert!(app.messages.by_channel[&TEXT].pending.is_empty());
}

#[test]
fn menu_groups_order() {
    use MessageAction::{
        AddReaction, Bookmark, CopyId, CopyLink, CopyText, Delete, Edit, Forward, MarkUnread, Pin,
        QuickReactions, RemoveAllReactions, RemoveBookmark, RemoveReactions, Reply, ReportMessage,
        SpeakMessage, SuppressEmbeds, Unpin, UnsuppressEmbeds, ViewReactions,
    };
    let mut app = app();
    let reactions = json!([{"emoji": {"id": null, "name": "👍"}, "count": 2, "me": false}]);
    load(
        &mut app,
        TEXT,
        vec![
            message(
                M1,
                TEXT,
                ADA,
                json!({"embeds": embed(), "reactions": reactions, "pinned": true}),
            ),
            message(M2, TEXT, ME, json!({"flags": 4})),
            message(M3, TEXT, ME, json!({"content": ""})),
        ],
    );

    // MessageContextMenu.tsx: reactions; Edit, Reply, Forward, Create thread; Copy text, Pin,
    // Bookmark, Mark unread, Copy link, Suppress embeds; Remove reactions, Remove all,
    // Delete, Report message (Daily use 18); Copy ID.
    let other = message_actions(&app, TEXT, M1, false);
    assert_eq!(
        menu(&other),
        [
            vec![QuickReactions(4), AddReaction, ViewReactions],
            vec![Reply, Forward],
            vec![
                CopyText,
                SpeakMessage,
                Unpin,
                Bookmark,
                MarkUnread,
                CopyLink,
                SuppressEmbeds
            ],
            vec![RemoveReactions, RemoveAllReactions, Delete, ReportMessage],
            vec![CopyId],
        ]
    );
    let danger: Vec<bool> = other.menu[3].iter_danger();
    assert_eq!(danger, [true, true, true, true]);

    // Own message with suppressed embeds; then one without text (no Copy text).
    let own = message_actions(&app, TEXT, M2, false);
    assert_eq!(
        menu(&own),
        [
            vec![QuickReactions(4), AddReaction],
            vec![Edit, Reply, Forward],
            vec![
                CopyText,
                SpeakMessage,
                Pin,
                Bookmark,
                MarkUnread,
                CopyLink,
                UnsuppressEmbeds
            ],
            vec![Delete],
            vec![CopyId],
        ]
    );
    let empty = message_actions(&app, TEXT, M3, false);
    assert_eq!(menu(&empty)[2], [Pin, Bookmark, MarkUnread, CopyLink]);

    // A bookmarked message offers "Remove bookmark".
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "SAVED_MESSAGE_CREATE",
            serde_json::to_value(message(M3, TEXT, ME, json!({"content": ""}))).expect("json"),
        )
        .expect("saved message create"),
    ));
    assert_eq!(
        menu(&message_actions(&app, TEXT, M3, false))[2],
        [Pin, RemoveBookmark, MarkUnread, CopyLink]
    );

    // Nothing for a message the store does not have.
    let none = message_actions(&app, TEXT, Snowflake(42), false);
    assert!(none.bar.is_empty() && none.menu.is_empty());
}

/// The `danger` flags of a menu group.
trait DangerFlags {
    fn iter_danger(&self) -> Vec<bool>;
}

impl DangerFlags for flaxative_core::chat::MenuGroup {
    fn iter_danger(&self) -> Vec<bool> {
        self.items.iter().map(|item| item.danger).collect()
    }
}

#[test]
fn delete_confirms_unless_shift() {
    let mut app = app();
    load(&mut app, TEXT, vec![message(M1, TEXT, ADA, json!({}))]);

    // A click asks first.
    let effects = app.apply(user(UserAction::DeleteMessage {
        channel_id: TEXT,
        message_id: M1,
        confirmed: false,
    }));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::Delete {
            channel_id: TEXT,
            message_id: M1
        })
    );
    // "Cancel".
    assert!(app.apply(user(UserAction::CloseConfirm)).is_empty());
    assert!(app.chat.confirm.is_none());

    // Shift-click (or "Delete" in the confirm) deletes at once.
    app.apply(user(UserAction::DeleteMessage {
        channel_id: TEXT,
        message_id: M1,
        confirmed: false,
    }));
    let effects = app.apply(user(UserAction::DeleteMessage {
        channel_id: TEXT,
        message_id: M1,
        confirmed: true,
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::DeleteMessage { channel_id, message_id }] if *channel_id == TEXT && *message_id == M1
    ));
    assert!(app.chat.confirm.is_none());

    // Somebody else's message without MANAGE_MESSAGES: nothing, not even the confirm.
    let mut member = app_as(Rank::Member);
    load(&mut member, TEXT, vec![message(M1, TEXT, ADA, json!({}))]);
    for confirmed in [false, true] {
        let effects = member.apply(user(UserAction::DeleteMessage {
            channel_id: TEXT,
            message_id: M1,
            confirmed,
        }));
        assert!(effects.is_empty(), "{effects:?}");
        assert!(member.chat.confirm.is_none());
    }
    let delete = message_actions(&member, TEXT, M1, false)
        .menu
        .iter()
        .flat_map(|group| group.items.clone())
        .find(|item| item.action == MessageAction::Delete)
        .expect("delete item");
    assert!(!delete.enabled);
    assert_eq!(
        delete.reason,
        Some(ActionBlock::Permission(Permissions::MANAGE_MESSAGES))
    );

    // Leaving the channel or logging out drops a pending confirm.
    app.apply(user(UserAction::DeleteMessage {
        channel_id: TEXT,
        message_id: M1,
        confirmed: false,
    }));
    app.apply(user(UserAction::SelectChannel(STAFF)));
    assert!(app.chat.confirm.is_none());
}

#[test]
fn pin_requires_pin_messages_in_guild() {
    // The moderator has MANAGE_MESSAGES but not PIN_MESSAGES.
    let mut moderator = app_as(Rank::Moderator);
    load(&mut moderator, TEXT, vec![message(M1, TEXT, ME, json!({}))]);
    for confirmed in [false, true] {
        let effects = moderator.apply(user(UserAction::PinMessage {
            channel_id: TEXT,
            message_id: M1,
            pin: true,
            confirmed,
        }));
        assert!(effects.is_empty(), "{effects:?}");
        assert!(moderator.chat.confirm.is_none());
    }
    let pin = message_actions(&moderator, TEXT, M1, false).menu[2]
        .items
        .iter()
        .find(|item| item.action == MessageAction::Pin)
        .cloned()
        .expect("pin item");
    assert!(!pin.enabled);
    assert_eq!(
        pin.reason,
        Some(ActionBlock::Permission(Permissions::PIN_MESSAGES))
    );

    // The owner: the confirm, then the request; the server's answer sets the flag.
    let mut app = app();
    load(&mut app, TEXT, vec![message(M1, TEXT, ADA, json!({}))]);
    assert!(
        app.apply(user(UserAction::PinMessage {
            channel_id: TEXT,
            message_id: M1,
            pin: true,
            confirmed: false,
        }))
        .is_empty()
    );
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::Pin {
            channel_id: TEXT,
            message_id: M1
        })
    );
    let effects = app.apply(user(UserAction::PinMessage {
        channel_id: TEXT,
        message_id: M1,
        pin: true,
        confirmed: true,
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::Pin { channel_id, message_id }] if *channel_id == TEXT && *message_id == M1
    ));
    assert!(app.chat.confirm.is_none());
    app.apply(CoreEvent::Api(ApiResult::Pinned {
        channel_id: TEXT,
        message_id: M1,
        pinned: true,
    }));
    assert!(app.messages.by_channel[&TEXT].items[&M1].message.pinned);

    // Pinned now: the menu offers Unpin, which confirms with its own dialog.
    assert!(
        message_actions(&app, TEXT, M1, false).menu[2]
            .items
            .iter()
            .any(|item| item.action == MessageAction::Unpin)
    );
    app.apply(user(UserAction::PinMessage {
        channel_id: TEXT,
        message_id: M1,
        pin: false,
        confirmed: false,
    }));
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::Unpin {
            channel_id: TEXT,
            message_id: M1
        })
    );
    let effects = app.apply(user(UserAction::PinMessage {
        channel_id: TEXT,
        message_id: M1,
        pin: false,
        confirmed: true,
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::Unpin { message_id, .. }] if *message_id == M1
    ));
    app.apply(CoreEvent::Api(ApiResult::Pinned {
        channel_id: TEXT,
        message_id: M1,
        pinned: false,
    }));
    assert!(!app.messages.by_channel[&TEXT].items[&M1].message.pinned);

    // In a DM anyone may pin.
    let mut app = app_as(Rank::Member);
    load(&mut app, DM, vec![message(M1, DM, ADA, json!({}))]);
    let effects = app.apply(user(UserAction::PinMessage {
        channel_id: DM,
        message_id: M1,
        pin: true,
        confirmed: true,
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::Pin { .. }]
    ));
}

#[test]
fn only_default_and_reply_pinnable() {
    let mut app = app();
    load(
        &mut app,
        TEXT,
        vec![
            message(M1, TEXT, ADA, json!({"type": 6, "content": ""})),
            message(M2, TEXT, ADA, json!({"type": 19})),
        ],
    );
    // The pin system message (type 6): no Pin, and asking does nothing.
    let system = message_actions(&app, TEXT, M1, false);
    let actions: Vec<MessageAction> = system
        .menu
        .iter()
        .flat_map(|group| group.items.iter().map(|item| item.action))
        .collect();
    assert!(!actions.contains(&MessageAction::Pin), "{actions:?}");
    assert!(!actions.contains(&MessageAction::Reply), "{actions:?}");
    for confirmed in [false, true] {
        let effects = app.apply(user(UserAction::PinMessage {
            channel_id: TEXT,
            message_id: M1,
            pin: true,
            confirmed,
        }));
        assert!(effects.is_empty(), "{effects:?}");
        assert!(app.chat.confirm.is_none());
    }
    // It is still deletable (`MESSAGE_TYPE_DELETABLE`).
    assert!(actions.contains(&MessageAction::Delete));

    // A reply (type 19) is.
    let effects = app.apply(user(UserAction::PinMessage {
        channel_id: TEXT,
        message_id: M2,
        pin: true,
        confirmed: true,
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::Pin { .. }]
    ));
}

#[test]
fn suppress_embeds_author_or_manage_messages() {
    let mut member = app_as(Rank::Member);
    load(
        &mut member,
        TEXT,
        vec![
            message(M1, TEXT, ADA, json!({"embeds": embed()})),
            message(M2, TEXT, ME, json!({"embeds": embed()})),
        ],
    );
    // Somebody else's message without MANAGE_MESSAGES: the item is disabled, the action
    // ignored.
    let item = message_actions(&member, TEXT, M1, false)
        .menu
        .iter()
        .flat_map(|group| group.items.clone())
        .find(|item| item.action == MessageAction::SuppressEmbeds)
        .expect("suppress item");
    assert!(!item.enabled);
    for confirmed in [false, true] {
        assert!(
            member
                .apply(user(UserAction::SuppressEmbeds {
                    channel_id: TEXT,
                    message_id: M1,
                    confirmed,
                }))
                .is_empty()
        );
    }
    // The author may: the confirm (from an embed's X), then the edit with flag 4 added.
    assert!(
        member
            .apply(user(UserAction::SuppressEmbeds {
                channel_id: TEXT,
                message_id: M2,
                confirmed: false,
            }))
            .is_empty()
    );
    assert_eq!(
        member.chat.confirm,
        Some(Confirm::SuppressEmbeds {
            channel_id: TEXT,
            message_id: M2
        })
    );
    let effects = member.apply(user(UserAction::SuppressEmbeds {
        channel_id: TEXT,
        message_id: M2,
        confirmed: true,
    }));
    match api_requests(&effects).as_slice() {
        [
            ApiRequest::PatchMessage {
                channel_id,
                message_id,
                request,
            },
        ] => {
            assert_eq!((*channel_id, *message_id), (TEXT, M2));
            assert_eq!(request.flags, Some(4));
            assert_eq!(request.content, None);
            assert_eq!(request.attachments, None);
        }
        other => panic!("{other:?}"),
    }
    assert!(member.chat.confirm.is_none());

    // A moderator may on anyone's message; unsuppressing never asks and clears the flag.
    let mut moderator = app_as(Rank::Moderator);
    load(
        &mut moderator,
        TEXT,
        vec![message(
            M1,
            TEXT,
            ADA,
            json!({"embeds": embed(), "flags": 4 | 4096}),
        )],
    );
    let effects = moderator.apply(user(UserAction::SuppressEmbeds {
        channel_id: TEXT,
        message_id: M1,
        confirmed: false,
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::PatchMessage { request, .. }] if request.flags == Some(4096)
    ));
    assert!(moderator.chat.confirm.is_none());
}

#[test]
fn mark_unread_manual_ack_previous() {
    let mut app = app();
    load(
        &mut app,
        TEXT,
        vec![
            message(M1, TEXT, ADA, json!({})),
            message(M2, TEXT, ADA, json!({})),
            message(M3, TEXT, ADA, json!({})),
        ],
    );
    // The message before it is acked with `manual: true` (since Daily use 22a through
    // `POST /read-states/ack` with the mentions left, `tests/chat_followups.rs`); the
    // new-messages marker moves there.
    let effects = app.apply(user(UserAction::MarkUnread {
        channel_id: TEXT,
        message_id: M3,
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::AckReadStates(ack)]
            if ack.read_states.len() == 1
                && ack.read_states[0].channel_id == TEXT
                && ack.read_states[0].message_id == M2
                && ack.read_states[0].manual
    ));
    assert_eq!(app.chat.nav.markers.get(&TEXT), Some(&M2));

    // The oldest loaded message: the id one millisecond before it
    // (`atPreviousMillisecond`).
    let effects = app.apply(user(UserAction::MarkUnread {
        channel_id: TEXT,
        message_id: M1,
    }));
    let before = Snowflake(((M1.0 >> 22) - 1) << 22);
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::AckReadStates(ack)] if ack.read_states[0].message_id == before
    ));
    assert_eq!(app.chat.nav.markers.get(&TEXT), Some(&before));

    // A message that is not loaded: nothing (as the original).
    assert!(
        app.apply(user(UserAction::MarkUnread {
            channel_id: TEXT,
            message_id: Snowflake(42),
        }))
        .is_empty()
    );
}

#[test]
fn copy_link_format_guild_and_dm() {
    let mut app = app();
    load(
        &mut app,
        TEXT,
        vec![message(
            M1,
            TEXT,
            ADA,
            json!({"content": "hello **there**"}),
        )],
    );
    load(&mut app, DM, vec![message(M2, DM, ADA, json!({}))]);
    let copied = |app: &mut App, what, channel, message| -> Vec<String> {
        app.apply(user(UserAction::CopyMessage(what, channel, message)))
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::Clipboard(ClipboardWrite::Text(text)) => Some(text),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        copied(&mut app, CopyWhat::Link, TEXT, M1),
        [format!(
            "https://fluxer.forked.io/channels/{GUILD}/{TEXT}/{M1}"
        )]
    );
    assert_eq!(
        copied(&mut app, CopyWhat::Link, DM, M2),
        [format!("https://fluxer.forked.io/channels/@me/{DM}/{M2}")]
    );
    assert_eq!(
        copied(&mut app, CopyWhat::Text, TEXT, M1),
        ["hello **there**"]
    );
    assert_eq!(copied(&mut app, CopyWhat::Id, TEXT, M1), [M1.to_string()]);
    assert_eq!(
        copied(&mut app, CopyWhat::IdPair, TEXT, M1),
        [format!("{TEXT}-{M1}")]
    );

    // A forward has no text of its own: its snapshot's is copied.
    load(
        &mut app,
        STAFF,
        vec![message(
            M3,
            STAFF,
            ADA,
            json!({
                "content": "",
                "message_reference": {"channel_id": TEXT.to_string(), "message_id": M1.to_string(), "type": 1},
                "message_snapshots": [{"content": "forwarded words", "timestamp": "2026-11-12T09:00:00.000Z", "type": 0}],
            }),
        )],
    );
    assert_eq!(
        copied(&mut app, CopyWhat::Text, STAFF, M3),
        ["forwarded words"]
    );
    // Nothing to copy for an empty message or one the store does not have.
    assert!(copied(&mut app, CopyWhat::Text, TEXT, Snowflake(42)).is_empty());
}

fn forward_sends(effects: &[Effect]) -> Vec<(EffectId, Snowflake, SendMessageRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req:
                    ApiRequest::SendRichMessage {
                        channel_id,
                        request,
                    },
            } => Some((*id, *channel_id, (**request).clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn forward_sends_one_per_destination_with_type_1() {
    let mut app = app();
    load(&mut app, TEXT, vec![message(M1, TEXT, ADA, json!({}))]);

    let effects = app.apply(user(UserAction::Forward {
        channel_id: TEXT,
        message_id: M1,
        destinations: vec![STAFF, DM],
        comment: "  look at this ".to_owned(),
    }));
    let sends = forward_sends(&effects);
    assert_eq!(sends.len(), 2, "{effects:?}");
    let reference = MessageReferenceRequest {
        message_id: M1,
        channel_id: TEXT,
        guild_id: Some(GUILD),
        r#type: 1,
        attachment_ids: Vec::new(),
        embed_indices: Vec::new(),
    };
    for ((_, channel, request), destination) in sends.iter().zip([STAFF, DM]) {
        assert_eq!(*channel, destination);
        assert_eq!(request.message_reference, Some(reference.clone()));
        assert_eq!(request.content, "");
        assert_eq!(request.flags, Some(0));
        assert!(request.allowed_mentions.is_none());
        assert!(!request.nonce.is_empty() && request.nonce.len() <= 32);
        // As the original sends it (`MessageCommands.forward`).
        let wire = serde_json::to_value(request).expect("json");
        assert_eq!(
            wire,
            json!({
                "nonce": request.nonce,
                "message_reference": {
                    "message_id": M1.to_string(),
                    "channel_id": TEXT.to_string(),
                    "guild_id": GUILD.to_string(),
                    "type": 1,
                },
                "flags": 0,
            })
        );
    }
    assert_ne!(sends[0].2.nonce, sends[1].2.nonce);

    // The comment follows each forward once it exists, in the same channel.
    let forwarded = message(Snowflake(1_554_260_000_000_000_100), STAFF, ME, json!({}));
    let effects = app.apply(CoreEvent::Api(ApiResult::Sent {
        nonce: sends[0].2.nonce.clone(),
        message: Box::new(forwarded),
    }));
    let comments = forward_sends(&effects);
    assert_eq!(comments.len(), 1, "{effects:?}");
    let (_, channel, comment) = &comments[0];
    assert_eq!(*channel, STAFF);
    assert_eq!(comment.content, "look at this");
    assert_eq!(comment.flags, Some(0));
    assert!(comment.message_reference.is_none());
    // Only once.
    let again = message(Snowflake(1_554_260_000_000_000_101), STAFF, ME, json!({}));
    assert!(
        forward_sends(&app.apply(CoreEvent::Api(ApiResult::Sent {
            nonce: sends[0].2.nonce.clone(),
            message: Box::new(again),
        })))
        .is_empty()
    );
    // A failed forward drops its comment.
    app.apply(CoreEvent::EffectFailed {
        id: sends[1].0,
        error: CoreError::Network("down".to_owned()),
    });
    let late = message(Snowflake(1_554_260_000_000_000_102), DM, ME, json!({}));
    assert!(
        forward_sends(&app.apply(CoreEvent::Api(ApiResult::Sent {
            nonce: sends[1].2.nonce.clone(),
            message: Box::new(late),
        })))
        .is_empty()
    );

    // `@silent` makes both silent (SUPPRESS_NOTIFICATIONS); no comment is left.
    let effects = app.apply(user(UserAction::Forward {
        channel_id: TEXT,
        message_id: M1,
        destinations: vec![STAFF],
        comment: "@silent".to_owned(),
    }));
    let sends = forward_sends(&effects);
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0].2.flags, Some(4096));
    let echo = message(Snowflake(1_554_260_000_000_000_103), STAFF, ME, json!({}));
    assert!(
        forward_sends(&app.apply(CoreEvent::Api(ApiResult::Sent {
            nonce: sends[0].2.nonce.clone(),
            message: Box::new(echo),
        })))
        .is_empty()
    );

    // More than 5 destinations, none, or the same twice: refused or deduplicated.
    let six = vec![
        STAFF,
        DM,
        Snowflake(1),
        Snowflake(2),
        Snowflake(3),
        Snowflake(4),
    ];
    assert!(
        app.apply(user(UserAction::Forward {
            channel_id: TEXT,
            message_id: M1,
            destinations: six,
            comment: String::new(),
        }))
        .is_empty()
    );
    assert!(
        app.apply(user(UserAction::Forward {
            channel_id: TEXT,
            message_id: M1,
            destinations: Vec::new(),
            comment: String::new(),
        }))
        .is_empty()
    );
    let effects = app.apply(user(UserAction::Forward {
        channel_id: TEXT,
        message_id: M1,
        destinations: vec![STAFF, STAFF],
        comment: String::new(),
    }));
    assert_eq!(forward_sends(&effects).len(), 1);
    // A system message cannot be forwarded.
    load(
        &mut app,
        STAFF,
        vec![message(M2, STAFF, ADA, json!({"type": 6, "content": ""}))],
    );
    assert!(
        app.apply(user(UserAction::Forward {
            channel_id: STAFF,
            message_id: M2,
            destinations: vec![TEXT],
            comment: String::new(),
        }))
        .is_empty()
    );
}

#[test]
fn bulk_delete_removes() {
    let mut app = app();
    // The fixture deletes `…0002` and `…0003` of the text channel.
    let gone = [
        Snowflake(1_554_250_000_000_000_002),
        Snowflake(1_554_250_000_000_000_003),
    ];
    let kept = Snowflake(1_554_250_000_000_000_001);
    load(
        &mut app,
        TEXT,
        vec![
            message(kept, TEXT, ADA, json!({})),
            message(gone[0], TEXT, ADA, json!({})),
            message(gone[1], TEXT, ADA, json!({})),
        ],
    );
    // A confirm about one of them goes with it.
    app.apply(user(UserAction::DeleteMessage {
        channel_id: TEXT,
        message_id: gone[0],
        confirmed: false,
    }));
    assert!(app.chat.confirm.is_some());

    let frame: Value = serde_json::from_str(MESSAGE_DELETE_BULK).expect("fixture");
    let event =
        GatewayEvent::from_dispatch("MESSAGE_DELETE_BULK", frame["d"].clone()).expect("dispatch");
    app.apply(CoreEvent::Gateway(event));
    let items = &app.messages.by_channel[&TEXT].items;
    assert!(items.contains_key(&kept));
    assert!(gone.iter().all(|id| !items.contains_key(id)));
    assert_eq!(items[&kept].state, MessageState::Sent);
    assert!(app.chat.confirm.is_none());
}

// --- "Speak message" (read aloud plan Task 14) --------------------------------------------

#[test]
fn speak_after_copy_text_and_not_without_text() {
    let mut app = app();
    load(
        &mut app,
        TEXT,
        vec![
            message(M1, TEXT, ADA, json!({})),
            message(M3, TEXT, ME, json!({"content": "   "})),
        ],
    );
    let utility = &menu(&message_actions(&app, TEXT, M1, false))[2];
    assert_eq!(
        &utility[..2],
        [MessageAction::CopyText, MessageAction::SpeakMessage]
    );
    let blank = &menu(&message_actions(&app, TEXT, M3, false))[2];
    assert!(!blank.contains(&MessageAction::SpeakMessage));
}

#[test]
fn stop_speaking_while_busy_and_the_action() {
    use flaxative_core::read_aloud::machine::ReadAloudAction;
    let mut app = app();
    load(&mut app, TEXT, vec![message(M1, TEXT, ADA, json!({}))]);
    let effects = app.apply(user(UserAction::ReadAloud(ReadAloudAction::SpeakMessage {
        channel_id: TEXT,
        message_id: M1,
    })));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Speech(_)))
    );
    assert!(app.machine.read_aloud.is_busy());
    let utility = &menu(&message_actions(&app, TEXT, M1, false))[2];
    assert_eq!(
        &utility[..2],
        [MessageAction::CopyText, MessageAction::StopSpeaking]
    );
    app.apply(user(UserAction::ReadAloud(ReadAloudAction::StopSpeaking)));
    let utility = &menu(&message_actions(&app, TEXT, M1, false))[2];
    assert_eq!(utility[1], MessageAction::SpeakMessage);
}

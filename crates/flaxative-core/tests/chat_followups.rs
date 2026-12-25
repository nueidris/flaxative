//! Chat follow-ups (Daily use plan, Task 22a; spec §3.9): "Mark as unread" keeps the mention
//! count (#303), the group DM icon checks (#317) and the attachment actions (#376): delete,
//! saved media, copy and forward one attachment. Driven only through `App::apply` and the
//! selectors.

use std::path::PathBuf;

use flaxative_core::chat::attachment_actions::{
    self, ADDED_TO_SAVED_MEDIA, DELETE_ATTACHMENT, DELETE_ATTACHMENT_BODY, LINK_COPIED,
    REMOVED_FROM_SAVED_MEDIA,
};
use flaxative_core::chat::dms::GROUP_UPDATED;
use flaxative_core::chat::{
    ClipboardWrite, Confirm, DmRefusal, FileRef, FileSource, IconRefusal, MediaRef,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, MediaItem, UserAction,
};
use fluxer_proto::models::{FavoriteMeme, ReadStateAckEntry, ReadStatesAck};
use fluxer_proto::{
    Channel, GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const GROUP_DM: &str = include_str!("../../../fixtures/rest/group_dm.json");
const MEMES: &str = include_str!("../../../fixtures/rest/memes.json");
const RELATIONSHIP_ADD: &str = include_str!("../../../fixtures/gateway/relationship_add.json");

/// The logged-in user of the fixtures; in the guild with the Moderators role.
const ME: u64 = 1_554_240_000_000_000_001;
const ADA: u64 = 1_554_240_000_000_000_002;
/// The guild's Moderators role (the user has it).
const MODERATORS: u64 = 1_554_245_932_155_928_576;
/// Guild text channel of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Another guild text channel.
const STAFF: Snowflake = Snowflake(1_554_245_927_860_961_281);
/// The group DM of `group_dm.json` (owned by the user).
const GROUP: Snowflake = Snowflake(1_554_246_065_299_914_760);
/// One snowflake millisecond.
const MS: u64 = 1 << 22;
/// Message ids above everything in the fixtures, one millisecond apart.
const BASE: u64 = 1_554_260_000_000_000_000;
const A1: Snowflake = Snowflake(BASE);
const A2: Snowflake = Snowflake(BASE + MS);
const A3: Snowflake = Snowflake(BASE + 2 * MS);
const A4: Snowflake = Snowflake(BASE + 3 * MS);
const A5: Snowflake = Snowflake(BASE + 4 * MS);
/// An attachment of the user's message.
const FILE: Snowflake = Snowflake(1_554_261_000_000_000_001);
/// The content hash of the saved media item `1300000000000000003` of `memes.json`.
const SAVED_HASH: &str = "b3f1c0";
const SAVED_MEME: Snowflake = Snowflake(1_300_000_000_000_000_003);

fn app_with(well_known: Value) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_value(well_known).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    let group: Channel = serde_json::from_str(GROUP_DM).expect("group_dm fixture");
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        group,
    ))));
    app
}

fn app() -> App {
    app_with(serde_json::from_str(WELL_KNOWN).expect("well_known fixture"))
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

/// Opens `channel` and answers its first page with `items` (oldest first here).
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

fn requests(effects: &[Effect]) -> Vec<&ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req),
            _ => None,
        })
        .collect()
}

fn request_id(effects: &[Effect]) -> flaxative_core::EffectId {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("a request")
}

fn clipboard(effects: &[Effect]) -> Vec<ClipboardWrite> {
    assert_eq!(effects.len(), 1, "{effects:?}");
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Clipboard(write) => Some(write.clone()),
            _ => None,
        })
        .collect()
}

fn me_mention() -> Value {
    json!([{"id": ME.to_string(), "username": "charles", "discriminator": "0000"}])
}

/// The five messages of the mention tests: Ada's plain one, one naming the user, one with
/// `@everyone`, one with the user's role, and the user's own.
fn mention_history() -> Vec<Message> {
    vec![
        message(A1, TEXT, ADA, json!({})),
        message(A2, TEXT, ADA, json!({"mentions": me_mention()})),
        message(A3, TEXT, ADA, json!({"mention_everyone": true})),
        message(
            A4,
            TEXT,
            ADA,
            json!({"mention_roles": [MODERATORS.to_string()]}),
        ),
        message(A5, TEXT, ME, json!({})),
    ]
}

fn manual_ack(effects: &[Effect]) -> ReadStateAckEntry {
    match requests(effects).as_slice() {
        [ApiRequest::AckReadStates(ReadStatesAck { read_states })] if read_states.len() == 1 => {
            read_states[0]
        }
        other => panic!("expected one manual ack, got {other:?}"),
    }
}

#[test]
fn mark_unread_counts_mentions_after() {
    let mut app = app();
    load(&mut app, TEXT, mention_history());

    // Marked unread from the message naming the user: the one before it is acked, and the
    // mentions after the ack are counted (user, @everyone, role), not the plain ones.
    let effects = app.apply(user(UserAction::MarkUnread {
        channel_id: TEXT,
        message_id: A2,
    }));
    let entry = manual_ack(&effects);
    assert_eq!(
        entry,
        ReadStateAckEntry {
            channel_id: TEXT,
            message_id: A1,
            mention_count: Some(3),
            manual: true,
        }
    );
    // The read state takes it at once: unread from A2 on, with the three mentions.
    assert_eq!(flaxative_core::read_state::mention_count(&app, TEXT), 3);
    assert_eq!(
        app.read_state
            .by_channel
            .get(&TEXT)
            .and_then(|state| state.last_message_id),
        Some(A1)
    );
    assert_eq!(app.chat.nav.markers.get(&TEXT), Some(&A1));

    // From the role mention: only it is left.
    let effects = app.apply(user(UserAction::MarkUnread {
        channel_id: TEXT,
        message_id: A4,
    }));
    assert_eq!(manual_ack(&effects).mention_count, Some(1));
    assert_eq!(manual_ack(&effects).message_id, A3);

    // The selector the request is built from.
    let selector =
        flaxative_core::read_state::manual_ack(&app, TEXT, A2).expect("a message to mark unread");
    assert_eq!(selector.message_id, A1);
    assert_eq!(selector.mention_count, 3);

    // A message that is not loaded: nothing, as the original.
    assert!(
        app.apply(user(UserAction::MarkUnread {
            channel_id: TEXT,
            message_id: Snowflake(42),
        }))
        .is_empty()
    );
}

#[test]
fn mark_unread_first_cached_uses_minus_1ms() {
    let mut app = app();
    load(&mut app, TEXT, mention_history());

    // The oldest loaded message: the id one millisecond before it (`atPreviousMillisecond`);
    // it counts itself, being after the ack.
    let effects = app.apply(user(UserAction::MarkUnread {
        channel_id: TEXT,
        message_id: A1,
    }));
    let before = Snowflake(((A1.0 >> 22) - 1) << 22);
    let entry = manual_ack(&effects);
    assert_eq!(entry.message_id, before);
    assert_eq!(entry.mention_count, Some(3));
    assert!(entry.manual);
    assert_eq!(
        app.read_state
            .by_channel
            .get(&TEXT)
            .and_then(|state| state.last_message_id),
        Some(before)
    );
    assert_eq!(flaxative_core::read_state::mention_count(&app, TEXT), 3);

    // Messages within the ack's millisecond are not after it (`snowflakeTimestamp`).
    let mut app = self::app();
    load(
        &mut app,
        STAFF,
        vec![
            message(A1, STAFF, ADA, json!({})),
            message(
                Snowflake(A1.0 + 1),
                STAFF,
                ADA,
                json!({"mentions": me_mention()}),
            ),
            message(A2, STAFF, ADA, json!({"mentions": me_mention()})),
        ],
    );
    let effects = app.apply(user(UserAction::MarkUnread {
        channel_id: STAFF,
        message_id: A2,
    }));
    let entry = manual_ack(&effects);
    assert_eq!(entry.message_id, Snowflake(A1.0 + 1));
    assert_eq!(entry.mention_count, Some(1));
}

#[test]
fn blocked_author_not_counted() {
    let mut app = app();
    // The user blocks Ada.
    let mut frame: Value = serde_json::from_str(RELATIONSHIP_ADD).expect("fixture");
    frame["d"]["id"] = json!(ADA.to_string());
    frame["d"]["type"] = json!(2);
    frame["d"]["user"]["id"] = json!(ADA.to_string());
    let event =
        GatewayEvent::from_dispatch("RELATIONSHIP_ADD", frame["d"].clone()).expect("dispatch");
    app.apply(CoreEvent::Gateway(event));

    const BOB: u64 = 1_554_240_000_000_000_003;
    let mut history = mention_history();
    history.push(message(
        Snowflake(BASE + 5 * MS),
        TEXT,
        BOB,
        json!({"mentions": me_mention()}),
    ));
    load(&mut app, TEXT, history);
    let effects = app.apply(user(UserAction::MarkUnread {
        channel_id: TEXT,
        message_id: A2,
    }));
    // Ada's three mentions are not counted; Bob's is.
    assert_eq!(manual_ack(&effects).mention_count, Some(1));
}

fn icon(name: &str, content_type: &str, size: u64) -> FileRef {
    FileRef {
        id: 41,
        source: FileSource::Path(PathBuf::from(format!("/home/someone/{name}"))),
        name: name.to_owned(),
        size,
        content_type: content_type.to_owned(),
    }
}

fn edit_icon(app: &mut App, file: FileRef) -> Vec<Effect> {
    app.apply(user(UserAction::EditGroupDm {
        channel_id: GROUP,
        name: None,
        icon: Some(Some(file)),
    }))
}

#[test]
fn group_icon_rejects_animated_and_oversized() {
    let mut app = app();

    // GIF and APNG are animated: "Animated icons are not supported".
    for animated in [
        icon("cat.gif", "image/gif", 1000),
        icon("cat.apng", "image/apng", 1000),
    ] {
        assert!(requests(&edit_icon(&mut app, animated)).is_empty());
        assert_eq!(
            app.chat.dms.refusal,
            Some(DmRefusal::Icon(IconRefusal::Animated))
        );
    }
    let refusal = IconRefusal::Animated;
    assert_eq!(refusal.title(), "Animated icons are not supported");
    assert_eq!(
        refusal.message(),
        "Animated icons are not supported. Use a static image."
    );

    // Not an image: "Unsupported icon format".
    assert!(requests(&edit_icon(&mut app, icon("notes.txt", "text/plain", 10))).is_empty());
    assert_eq!(
        app.chat.dms.refusal,
        Some(DmRefusal::Icon(IconRefusal::Unsupported))
    );
    assert_eq!(IconRefusal::Unsupported.title(), "Unsupported icon format");
    assert_eq!(IconRefusal::Unsupported.message(), "Unsupported file type.");

    // Over the avatar limit (10 MiB by default); the size is checked first, as the original.
    let big_gif = icon("big.gif", "image/gif", 10 * 1024 * 1024 + 1);
    assert!(requests(&edit_icon(&mut app, big_gif)).is_empty());
    let too_large = IconRefusal::TooLarge {
        max: 10 * 1024 * 1024,
    };
    assert_eq!(app.chat.dms.refusal, Some(DmRefusal::Icon(too_large)));
    assert_eq!(too_large.title(), "Icon file is too large");
    assert_eq!(
        too_large.message(),
        "Icon file is too large. Choose a file smaller than 10MB."
    );
    assert_eq!(flaxative_core::chat::dms::INVALID_IMAGE, "Invalid image");

    // A static image is sent; the answer toasts "Group updated".
    let effects = edit_icon(&mut app, icon("cat.png", "image/png", 2000));
    assert!(matches!(
        requests(&effects).as_slice(),
        [ApiRequest::EditGroupDmIcon { channel_id, .. }] if *channel_id == GROUP
    ));
    let mut edited: Channel = serde_json::from_str(GROUP_DM).expect("group_dm fixture");
    edited.icon = Some("0f1e2d3c".to_owned());
    app.apply(CoreEvent::Api(ApiResult::ChannelEdited(Box::new(edited))));
    assert_eq!(app.chat.dms.toast.as_deref(), Some(GROUP_UPDATED));

    // The instance's `avatar_max_size` replaces the default.
    let mut well_known: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    well_known["limits"]["rules"][0]["overrides"]["avatar_max_size"] = json!(1024 * 1024);
    let mut app = app_with(well_known);
    assert!(
        requests(&edit_icon(
            &mut app,
            icon("cat.png", "image/png", 1024 * 1024 + 1)
        ))
        .is_empty()
    );
    assert_eq!(
        app.chat.dms.refusal,
        Some(DmRefusal::Icon(IconRefusal::TooLarge { max: 1024 * 1024 }))
    );
    assert_eq!(
        flaxative_core::chat::dms::group_icon_max_size(&app),
        1024 * 1024
    );
}

/// The user's message `A1` in `TEXT` with one attachment, and Ada's `A2` with one.
fn app_with_attachments() -> App {
    let mut app = app();
    let attachment = |id: u64, hash: &str| {
        json!([{
            "id": id.to_string(),
            "filename": "cat_wave.png",
            "content_type": "image/png",
            "size": 1000,
            "url": format!("https://media.example.invalid/attachments/1/{id}/cat_wave.png?ex=1"),
            "proxy_url": format!("https://media.example.invalid/attachments/1/{id}/cat_wave.png?ex=1&width=400&format=webp"),
            "width": 400,
            "height": 300,
            "content_hash": hash,
            "flags": 0,
        }])
    };
    load(
        &mut app,
        TEXT,
        vec![
            message(
                A1,
                TEXT,
                ME,
                json!({"attachments": attachment(FILE.0, "aa11")}),
            ),
            message(
                A2,
                TEXT,
                ADA,
                json!({
                    "attachments": attachment(FILE.0 + 1, SAVED_HASH),
                    "embeds": [{
                        "type": "image",
                        "url": "https://example.com/dog.jpg",
                        "image": {
                            "url": "https://example.com/dog.jpg",
                            "proxy_url": "https://media.example.invalid/external/x/dog.jpg",
                            "width": 100,
                            "height": 100,
                        },
                    }, {
                        "type": "rich",
                        "title": "A document",
                    }],
                }),
            ),
        ],
    );
    let memes: Vec<FavoriteMeme> = serde_json::from_str(MEMES).expect("memes fixture");
    app.apply(CoreEvent::Api(ApiResult::Memes(memes)));
    app
}

fn delete(attachment_id: Snowflake, message_id: Snowflake, confirmed: bool) -> CoreEvent {
    user(UserAction::DeleteAttachment {
        channel_id: TEXT,
        message_id,
        attachment_id,
        confirmed,
    })
}

#[test]
fn delete_attachment_confirm_shift_and_author_only() {
    let mut app = app_with_attachments();
    assert!(attachment_actions::can_delete_attachment(&app, TEXT, A1));
    assert!(!attachment_actions::can_delete_attachment(&app, TEXT, A2));

    // Without Shift it asks first.
    let effects = app.apply(delete(FILE, A1, false));
    assert!(requests(&effects).is_empty());
    let confirm = app.chat.confirm.clone().expect("a confirm");
    assert_eq!(
        confirm,
        Confirm::DeleteAttachment {
            channel_id: TEXT,
            message_id: A1,
            attachment_id: FILE,
        }
    );
    let text = attachment_actions::confirm_text(&confirm).expect("its text");
    assert_eq!(text.title, DELETE_ATTACHMENT);
    assert_eq!(text.body, DELETE_ATTACHMENT_BODY);
    assert_eq!(text.confirm, "Delete attachment");
    assert!(text.danger);
    // Cancel closes it.
    app.apply(user(UserAction::CloseConfirm));
    assert!(app.chat.confirm.is_none());

    // Accepting re-sends the action confirmed: the request goes, the dialog closes.
    app.apply(delete(FILE, A1, false));
    let accept = attachment_actions::confirm_accept(app.chat.confirm.as_ref().expect("confirm"))
        .expect("an accepting action");
    let effects = app.apply(user(accept));
    assert!(matches!(
        requests(&effects).as_slice(),
        [ApiRequest::DeleteAttachment { channel_id, message_id, attachment_id }]
            if *channel_id == TEXT && *message_id == A1 && *attachment_id == FILE
    ));
    assert!(app.chat.confirm.is_none());

    // Shift sends it confirmed at once.
    let effects = app.apply(delete(FILE, A1, true));
    assert_eq!(requests(&effects).len(), 1);

    // Someone else's message, or an attachment the message does not have: nothing.
    assert!(
        app.apply(delete(Snowflake(FILE.0 + 1), A2, false))
            .is_empty()
    );
    assert!(app.chat.confirm.is_none());
    assert!(app.apply(delete(FILE, A2, true)).is_empty());
    assert!(app.apply(delete(Snowflake(7), A1, true)).is_empty());
}

#[test]
fn favorite_and_unfavorite_paths() {
    let mut app = app_with_attachments();
    let mine = MediaItem::Attachment(FILE);
    let saved = MediaItem::Attachment(Snowflake(FILE.0 + 1));

    // Not saved yet: the "Add to saved media" modal with the original's default name.
    assert!(!attachment_actions::is_favorited(&app, TEXT, A1, mine));
    let draft = attachment_actions::saved_media_draft(&app, TEXT, A1, mine).expect("a draft");
    assert_eq!(draft.title, "Add to saved media");
    assert_eq!(draft.name, "cat wave");
    assert_eq!(draft.alt_text, "");
    assert!(!draft.favorited);

    // Saving it: `POST …/memes {attachment_id, name, alt_text, tags}`, toast on the answer.
    let effects = app.apply(user(UserAction::FavoriteAttachment {
        channel_id: TEXT,
        message_id: A1,
        media: mine,
        name: " Cat wave ".to_owned(),
        alt_text: Some("A cat".to_owned()),
        tags: vec!["cat".to_owned()],
    }));
    match requests(&effects).as_slice() {
        [
            ApiRequest::SaveMemeFromMessage {
                channel_id,
                message_id,
                attachment_id,
                embed_index,
                name,
                alt_text,
                tags,
            },
        ] => {
            assert_eq!((*channel_id, *message_id), (TEXT, A1));
            assert_eq!(*attachment_id, Some(FILE));
            assert_eq!(*embed_index, None);
            assert_eq!(name, "Cat wave");
            assert_eq!(alt_text.as_deref(), Some("A cat"));
            assert_eq!(tags, &["cat".to_owned()]);
        }
        other => panic!("expected a save, got {other:?}"),
    }
    let memes: Vec<FavoriteMeme> = serde_json::from_str(MEMES).expect("memes fixture");
    app.apply(CoreEvent::Api(ApiResult::MemeSaved(Box::new(
        memes[1].clone(),
    ))));
    assert_eq!(
        app.chat.attachments.toast.as_deref(),
        Some(ADDED_TO_SAVED_MEDIA)
    );

    // A blank name is not sent.
    let effects = app.apply(user(UserAction::FavoriteAttachment {
        channel_id: TEXT,
        message_id: A1,
        media: mine,
        name: "   ".to_owned(),
        alt_text: None,
        tags: Vec::new(),
    }));
    assert!(requests(&effects).is_empty());

    // An embed is saved by its index.
    let effects = app.apply(user(UserAction::FavoriteAttachment {
        channel_id: TEXT,
        message_id: A2,
        media: MediaItem::Embed(0),
        name: "dog".to_owned(),
        alt_text: None,
        tags: Vec::new(),
    }));
    assert!(matches!(
        requests(&effects).as_slice(),
        [ApiRequest::SaveMemeFromMessage {
            attachment_id: None,
            embed_index: Some(0),
            alt_text: None,
            ..
        }]
    ));
    // An embed without media is not.
    assert!(attachment_actions::saved_media_draft(&app, TEXT, A2, MediaItem::Embed(1)).is_none());

    // Already saved (same content hash): the button removes it, `DELETE /users/@me/memes/{id}`.
    assert!(attachment_actions::is_favorited(&app, TEXT, A2, saved));
    let effects = app.apply(user(UserAction::FavoriteAttachment {
        channel_id: TEXT,
        message_id: A2,
        media: saved,
        name: String::new(),
        alt_text: None,
        tags: Vec::new(),
    }));
    assert!(matches!(
        requests(&effects).as_slice(),
        [ApiRequest::DeleteMeme { meme_id }] if *meme_id == SAVED_MEME
    ));
    app.apply(CoreEvent::Api(ApiResult::MemeDeleted {
        meme_id: SAVED_MEME,
    }));
    assert_eq!(
        app.chat.attachments.toast.as_deref(),
        Some(REMOVED_FROM_SAVED_MEDIA)
    );
    assert!(!attachment_actions::is_favorited(&app, TEXT, A2, saved));

    // A failed save toasts nothing.
    let effects = app.apply(user(UserAction::FavoriteAttachment {
        channel_id: TEXT,
        message_id: A1,
        media: mine,
        name: "again".to_owned(),
        alt_text: None,
        tags: Vec::new(),
    }));
    app.chat.attachments.toast = None;
    app.apply(CoreEvent::EffectFailed {
        id: request_id(&effects),
        error: flaxative_core::CoreError::Network("offline".to_owned()),
    });
    assert!(app.chat.attachments.toast.is_none());
}

#[test]
fn copy_image_url_order() {
    let mut app = app_with_attachments();

    // An image: the proxy as PNG, then the proxy, then the original, its own size
    // parameters dropped (`stripMediaProxyParams`).
    let effects = app.apply(user(UserAction::CopyAttachmentImage {
        channel_id: TEXT,
        message_id: A1,
        media: MediaItem::Attachment(FILE),
    }));
    let expected = MediaRef {
        url: format!(
            "https://media.example.invalid/attachments/1/{}/cat_wave.png?ex=1&format=png",
            FILE.0
        ),
        fallbacks: vec![
            format!(
                "https://media.example.invalid/attachments/1/{}/cat_wave.png?ex=1",
                FILE.0
            ),
            format!(
                "https://media.example.invalid/attachments/1/{}/cat_wave.png?ex=1",
                FILE.0
            ),
        ],
    };
    assert_eq!(clipboard(&effects), vec![ClipboardWrite::Image(expected)]);

    // An embed image: its proxy, then its origin.
    let effects = app.apply(user(UserAction::CopyAttachmentImage {
        channel_id: TEXT,
        message_id: A2,
        media: MediaItem::Embed(0),
    }));
    assert_eq!(
        clipboard(&effects),
        vec![ClipboardWrite::Image(MediaRef {
            url: "https://media.example.invalid/external/x/dog.jpg?format=png".to_owned(),
            fallbacks: vec![
                "https://media.example.invalid/external/x/dog.jpg".to_owned(),
                "https://example.com/dog.jpg".to_owned(),
            ],
        })]
    );

    // A file that is not an image: its link is copied ("Link copied to clipboard").
    let mut app = self::app();
    load(
        &mut app,
        TEXT,
        vec![message(
            A1,
            TEXT,
            ADA,
            json!({"attachments": [{
                "id": FILE.0.to_string(),
                "filename": "notes.pdf",
                "content_type": "application/pdf",
                "size": 10,
                "url": "https://media.example.invalid/attachments/1/2/notes.pdf",
                "proxy_url": "https://media.example.invalid/attachments/1/2/notes.pdf",
                "flags": 0,
            }]}),
        )],
    );
    let effects = app.apply(user(UserAction::CopyAttachmentImage {
        channel_id: TEXT,
        message_id: A1,
        media: MediaItem::Attachment(FILE),
    }));
    assert_eq!(effects.len(), 1);
    assert_eq!(
        clipboard(&effects),
        vec![ClipboardWrite::Text(
            "https://media.example.invalid/attachments/1/2/notes.pdf".to_owned()
        )]
    );
    assert_eq!(app.chat.attachments.toast.as_deref(), Some(LINK_COPIED));

    // Unknown media: nothing.
    assert!(
        app.apply(user(UserAction::CopyAttachmentImage {
            channel_id: TEXT,
            message_id: A1,
            media: MediaItem::Embed(3),
        }))
        .is_empty()
    );
}

#[test]
fn forward_attachment_reference() {
    let mut app = app_with_attachments();
    let forward = |media: MediaItem, comment: &str| {
        user(UserAction::ForwardAttachment {
            channel_id: TEXT,
            message_id: A2,
            media,
            destinations: vec![STAFF],
            comment: comment.to_owned(),
        })
    };

    // One attachment: `message_reference {…, attachment_ids: [id], type: 1}`.
    let effects = app.apply(forward(MediaItem::Attachment(Snowflake(FILE.0 + 1)), ""));
    match requests(&effects).as_slice() {
        [
            ApiRequest::SendRichMessage {
                channel_id,
                request,
            },
        ] => {
            assert_eq!(*channel_id, STAFF);
            let reference = request.message_reference.as_ref().expect("a reference");
            assert_eq!(reference.r#type, 1);
            assert_eq!((reference.channel_id, reference.message_id), (TEXT, A2));
            assert_eq!(reference.attachment_ids, vec![Snowflake(FILE.0 + 1)]);
            assert!(reference.embed_indices.is_empty());
            assert!(request.content.is_empty());
        }
        other => panic!("expected a forward, got {other:?}"),
    }

    // One embed: `embed_indices: [i]`; the comment follows once the forward exists.
    let effects = app.apply(forward(MediaItem::Embed(0), "look"));
    match requests(&effects).as_slice() {
        [ApiRequest::SendRichMessage { request, .. }] => {
            let reference = request.message_reference.as_ref().expect("a reference");
            assert!(reference.attachment_ids.is_empty());
            assert_eq!(reference.embed_indices, vec![0]);
            assert!(request.content.is_empty());
        }
        other => panic!("expected a forward, got {other:?}"),
    }
    assert!(!app.chat.forwards.is_empty());

    // A comment with a token asks first; accepted, it is still the one attachment.
    let token = format!("flx_{}", "A1b2".repeat(9));
    let attachment = Snowflake(FILE.0 + 1);
    let effects = app.apply(forward(MediaItem::Attachment(attachment), &token));
    assert!(requests(&effects).is_empty());
    let effects = app.apply(user(UserAction::ConfirmAuthToken));
    match requests(&effects).as_slice() {
        [ApiRequest::SendRichMessage { request, .. }] => {
            let reference = request.message_reference.as_ref().expect("a reference");
            assert_eq!(reference.attachment_ids, vec![attachment]);
        }
        other => panic!("expected a forward, got {other:?}"),
    }

    // The message's own text does not go with its media, so a token there does not ask.
    let update = json!({
        "id": A2.to_string(),
        "channel_id": TEXT.to_string(),
        "content": token,
    });
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageUpdate(Box::new(
        serde_json::from_value(update).expect("update"),
    ))));
    for media in [MediaItem::Attachment(attachment), MediaItem::Embed(0)] {
        assert_eq!(requests(&app.apply(forward(media, ""))).len(), 1);
        assert_eq!(app.chat.confirm, None);
    }

    // Media the message does not have: nothing.
    assert!(requests(&app.apply(forward(MediaItem::Attachment(Snowflake(9)), ""))).is_empty());
    assert!(requests(&app.apply(forward(MediaItem::Embed(5), ""))).is_empty());
}

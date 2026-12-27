//! The text chat ports (Text chat plan, Task 10): the `app.chat` skeleton, the new actions,
//! effects and events, the file and upload types, the chat limits, the media proxy URLs of
//! message content and the local settings' `chat` section. Behaviour beyond the stubs is
//! tested by the tasks that fill them in.

use std::path::PathBuf;

use flaxative_core::chat::{
    AutocompleteAction, Chat, ChatLimits, ChatSettingChange, ChatSettings, ClipboardWrite,
    CopyWhat, EmojiRef, FileDialog, FilePurpose, FileRef, FileSource, FilesPicked, GifRef, GifView,
    InboxTab, LocalChatSettings, MediaRef, PickTarget, SearchAction, UploadCommand, UploadEvent,
    UploadJobSpec, UploadPath, limits,
};
use flaxative_core::media_urls::{attachment_proxy, embed_proxy, snap_media_size};
use flaxative_core::selectors::content::message_content;
use flaxative_core::{
    ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, LocalSettings, MessageRecord,
    MessageState, PersistResult, UserAction,
};
use flaxative_emoji::SkinTone;
use fluxer_proto::models::{
    Attachment, EmbedMedia, SearchScope, SearchSortBy, SearchSortOrder, SendMessageRequest,
};
use fluxer_proto::{
    GatewayEvent, LoginResponse, Message, ReactionEmoji, ReadyPayload, Snowflake, WellKnown,
};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MESSAGE_ATTACHMENTS: &str = include_str!("../../../fixtures/rest/message_attachments.json");
const MESSAGE_EMBEDS: &str = include_str!("../../../fixtures/rest/message_embeds.json");

/// Guild text channel of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const MESSAGE: Snowflake = Snowflake(1_554_250_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

/// A store that is logged in with `well_known` and has received `READY`.
fn app_with(well_known: WellKnown) -> App {
    let mut app = new_app();
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

fn well_known() -> WellKnown {
    serde_json::from_str(WELL_KNOWN).expect("well_known fixture")
}

fn app() -> App {
    app_with(well_known())
}

fn file(path: &str) -> FileRef {
    FileRef {
        id: 7,
        source: FileSource::Path(PathBuf::from(path)),
        name: "holiday.png".to_owned(),
        size: 1234,
        content_type: "image/png".to_owned(),
    }
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn thumbs_up() -> ReactionEmoji {
    serde_json::from_value(json!({"name": "👍"})).expect("reaction emoji")
}

#[test]
fn chat_state_defaults() {
    let chat = Chat::default();
    assert!(chat.composer.by_channel.is_empty());
    assert!(chat.composer.autocomplete.is_none());
    assert!(chat.uploads.jobs.is_empty());
    assert!(chat.uploads.refusal.is_none());
    assert!(chat.reactions.pending.is_empty());
    assert!(chat.pins.open.is_none());
    assert!(chat.search.results.is_none());
    assert!(chat.nav.jump.is_none());
    assert!(chat.inbox.open.is_none());
    assert!(chat.threads.enabled.is_empty());
    assert!(chat.threads.open_panel.is_none());
    assert!(chat.media.playing.is_none());
    assert!(chat.media.lightbox.is_none());
    assert!(chat.confirm.is_none());
    assert_eq!(chat.expressions.skin_tone, SkinTone::Default);
    assert_eq!(chat.settings, ChatSettings::default());
    // The original's defaults (`Accessibility.ts`, `ChatInputSettings.ts`,
    // `AdvancedSettings.ts`).
    assert!(!chat.settings.convert_emoticons);
    assert!(chat.settings.scroll_to_bottom_on_send);
    assert!(chat.settings.auto_send_gifs);
    assert!(!chat.settings.keep_attachments_on_empty_edit);

    // A fresh store starts with the same.
    let app = app();
    assert!(app.chat.composer.by_channel.is_empty());
    assert!(app.chat.confirm.is_none());
}

/// Every new action, as Text chat 10 lands them: none does anything yet.
fn every_chat_action() -> Vec<UserAction> {
    let emoji = EmojiRef::Unicode("👍".to_owned());
    vec![
        UserAction::ComposerEdited {
            channel_id: TEXT,
            text: "hi".to_owned(),
            cursor: 2,
        },
        UserAction::ComposerAutocomplete(AutocompleteAction::Up),
        UserAction::ComposerAutocomplete(AutocompleteAction::Down),
        UserAction::ComposerAutocomplete(AutocompleteAction::Select(0)),
        UserAction::ComposerAutocomplete(AutocompleteAction::Dismiss),
        UserAction::StartReply {
            channel_id: TEXT,
            message_id: MESSAGE,
            mention: true,
        },
        UserAction::ToggleReplyMention(TEXT),
        UserAction::CancelReply(TEXT),
        UserAction::StartEdit {
            channel_id: TEXT,
            message_id: MESSAGE,
        },
        UserAction::EditLastMessage(TEXT),
        UserAction::SaveEdit(TEXT),
        UserAction::CancelEdit(TEXT),
        UserAction::ConfirmEveryone(true),
        UserAction::ConfirmAuthToken,
        UserAction::ConfirmReplyMention,
        UserAction::AddFiles {
            channel_id: TEXT,
            files: vec![file("/home/someone/holiday.png")],
        },
        UserAction::OpenFileDialog(FileDialog::Attach { channel_id: TEXT }),
        UserAction::RemoveAttachment {
            channel_id: TEXT,
            index: 0,
        },
        UserAction::MoveAttachment {
            channel_id: TEXT,
            from: 0,
            to: 1,
        },
        UserAction::SetAttachmentSpoiler {
            channel_id: TEXT,
            index: 0,
            spoiler: true,
        },
        UserAction::EditAttachment {
            channel_id: TEXT,
            index: 0,
            filename: "a.png".to_owned(),
            description: Some("alt".to_owned()),
            spoiler: false,
        },
        UserAction::PasteLongText { channel_id: TEXT },
        UserAction::DismissUploadRefusal,
        UserAction::CancelUpload {
            nonce: "1".to_owned(),
        },
        UserAction::ToggleReaction {
            channel_id: TEXT,
            message_id: MESSAGE,
            emoji: thumbs_up(),
        },
        UserAction::RemoveReaction {
            channel_id: TEXT,
            message_id: MESSAGE,
            emoji: thumbs_up(),
            user_id: Some(ADA),
        },
        UserAction::RemoveAllReactions {
            channel_id: TEXT,
            message_id: MESSAGE,
            emoji: None,
        },
        UserAction::OpenReactors {
            channel_id: TEXT,
            message_id: MESSAGE,
            emoji: thumbs_up(),
        },
        UserAction::LoadMoreReactors,
        UserAction::OpenReactionTooltip {
            channel_id: TEXT,
            message_id: MESSAGE,
            emoji: thumbs_up(),
        },
        UserAction::PickEmoji {
            target: PickTarget::Composer { channel_id: TEXT },
            emoji: emoji.clone(),
            keep_open: false,
        },
        UserAction::PickEmoji {
            target: PickTarget::Reaction {
                channel_id: TEXT,
                message_id: MESSAGE,
            },
            emoji: emoji.clone(),
            keep_open: true,
        },
        UserAction::PickSticker {
            channel_id: TEXT,
            sticker_id: Snowflake(1),
        },
        UserAction::PickMeme {
            channel_id: TEXT,
            meme_id: Snowflake(2),
        },
        UserAction::PickGif {
            channel_id: TEXT,
            gif_id: "gif-1".to_owned(),
            shift: false,
        },
        UserAction::ToggleFavoriteEmoji(emoji),
        UserAction::ToggleEmojiSection("people".to_owned()),
        UserAction::ToggleStickerSection("frequently-used".to_owned()),
        UserAction::ToggleFavoriteGif(GifRef {
            url: "https://example.org/gif".to_owned(),
            src: "https://example.org/gif.mp4".to_owned(),
            proxy_src: "https://media.example.org/gif.mp4".to_owned(),
            width: 200,
            height: 100,
        }),
        UserAction::SetSkinTone(SkinTone::Medium),
        UserAction::GifSearch("cats".to_owned()),
        UserAction::OpenGifView(GifView::Trending),
        UserAction::DeleteMessage {
            channel_id: TEXT,
            message_id: MESSAGE,
            confirmed: false,
        },
        UserAction::PinMessage {
            channel_id: TEXT,
            message_id: MESSAGE,
            pin: true,
            confirmed: false,
        },
        UserAction::SuppressEmbeds {
            channel_id: TEXT,
            message_id: MESSAGE,
            confirmed: false,
        },
        UserAction::MarkUnread {
            channel_id: TEXT,
            message_id: MESSAGE,
        },
        UserAction::CopyMessage(CopyWhat::Text, TEXT, MESSAGE),
        UserAction::CopyMessage(CopyWhat::Link, TEXT, MESSAGE),
        UserAction::CopyMessage(CopyWhat::Id, TEXT, MESSAGE),
        UserAction::CopyMessage(CopyWhat::IdPair, TEXT, MESSAGE),
        UserAction::ToggleBookmark {
            channel_id: TEXT,
            message_id: MESSAGE,
        },
        UserAction::RefreshBookmark {
            channel_id: TEXT,
            message_id: MESSAGE,
        },
        UserAction::Forward {
            channel_id: TEXT,
            message_id: MESSAGE,
            destinations: vec![TEXT],
            comment: String::new(),
        },
        UserAction::JumpToMessage {
            channel_id: TEXT,
            message_id: MESSAGE,
        },
        UserAction::JumpToPresent(TEXT),
        UserAction::ViewportAtBottom {
            channel_id: TEXT,
            at_bottom: true,
        },
        UserAction::OpenPins(TEXT),
        UserAction::ClosePins,
        UserAction::LoadMorePins,
        UserAction::Search(SearchAction::Edit("from:ada".to_owned())),
        UserAction::Search(SearchAction::Submit),
        UserAction::Search(SearchAction::Page(2)),
        UserAction::Search(SearchAction::Sort(
            SearchSortBy::Relevance,
            SearchSortOrder::Asc,
        )),
        UserAction::Search(SearchAction::Scope(SearchScope::AllGuilds)),
        UserAction::Search(SearchAction::Close),
        UserAction::OpenInbox(InboxTab::Bookmarks),
        UserAction::OpenThread(Snowflake(3)),
        UserAction::CloseThread,
        // `CreateThread` starts a thread since Text chat 18 (`tests/chat_threads.rs`).
        UserAction::CreateDm {
            recipients: vec![ADA],
        },
        UserAction::EditGroupDm {
            channel_id: TEXT,
            name: Some("group".to_owned()),
            icon: Some(None),
        },
        UserAction::AddRecipients {
            channel_id: TEXT,
            users: vec![ADA],
        },
        UserAction::RemoveRecipient {
            channel_id: TEXT,
            user_id: ADA,
        },
        UserAction::CloseDm {
            channel_id: TEXT,
            confirmed: false,
        },
        UserAction::SetChatSetting(ChatSettingChange::ConvertEmoticons(true)),
        UserAction::PlayAttachment {
            message_id: MESSAGE,
            attachment_id: Snowflake(4),
        },
        UserAction::PauseAttachment,
        UserAction::StopAttachment,
        UserAction::SaveAttachment {
            url: "https://example.org/a.png".to_owned(),
            filename: "a.png".to_owned(),
        },
        UserAction::OpenMedia {
            channel_id: TEXT,
            message_id: MESSAGE,
            index: 0,
        },
        UserAction::CloseMedia,
    ]
}

#[test]
fn stubs_emit_nothing() {
    let mut app = app();
    // The composer's actions have their behaviour since Text chat 11 (`tests/chat_composer.rs`).
    let composer = |action: &UserAction| {
        matches!(
            action,
            UserAction::ComposerEdited { .. }
                | UserAction::ComposerAutocomplete(_)
                | UserAction::ComposerEscape(_)
                | UserAction::StartReply { .. }
                | UserAction::ToggleReplyMention(_)
                | UserAction::CancelReply(_)
                | UserAction::StartEdit { .. }
                | UserAction::EditLastMessage(_)
                | UserAction::SaveEdit(_)
                | UserAction::CancelEdit(_)
                | UserAction::ConfirmEveryone(_)
                | UserAction::ConfirmAuthToken
                | UserAction::ConfirmReplyMention
                | UserAction::PickEmoji {
                    target: PickTarget::Composer { .. },
                    ..
                }
        )
    };
    // The reaction actions have their behaviour since Text chat 13 (`tests/chat_reactions.rs`).
    let reaction = |action: &UserAction| {
        matches!(
            action,
            UserAction::ToggleReaction { .. }
                | UserAction::RemoveReaction { .. }
                | UserAction::RemoveAllReactions { .. }
                | UserAction::OpenReactors { .. }
                | UserAction::LoadMoreReactors
                | UserAction::OpenReactionTooltip { .. }
                | UserAction::PickEmoji {
                    target: PickTarget::Reaction { .. },
                    ..
                }
        )
    };
    // Adding files has its behaviour since Text chat 12 (`tests/chat_uploads.rs`).
    let uploads = |action: &UserAction| {
        matches!(
            action,
            UserAction::AddFiles { .. } | UserAction::OpenFileDialog(FileDialog::Attach { .. })
        )
    };
    // Live since Text chat 15 (tested in `chat_actions.rs` and `chat_pins.rs`).
    let actions = |action: &UserAction| {
        matches!(
            action,
            UserAction::CopyMessage(..)
                | UserAction::Forward { .. }
                | UserAction::OpenPins(_)
                | UserAction::OpenInbox(_)
                | UserAction::ToggleBookmark { .. }
                | UserAction::RefreshBookmark { .. }
        )
    };
    // Filled in by Text chat 14 (tests/chat_expressions.rs).
    let expressions = |action: &UserAction| {
        matches!(
            action,
            UserAction::PickEmoji { .. }
                | UserAction::PickSticker { .. }
                | UserAction::PickMeme { .. }
                | UserAction::PickGif { .. }
                | UserAction::ToggleFavoriteEmoji(_)
                | UserAction::ToggleEmojiSection(_)
                | UserAction::ToggleStickerSection(_)
                | UserAction::ToggleFavoriteGif(_)
                | UserAction::SetSkinTone(_)
                | UserAction::GifSearch(_)
                | UserAction::OpenGifView(_)
        )
    };
    // Filled in by Text chat 16 (`tests/chat_navigation.rs`, `tests/chat_media.rs`).
    let navigation = |action: &UserAction| {
        matches!(
            action,
            UserAction::JumpToMessage { .. }
                | UserAction::JumpToPresent(_)
                | UserAction::ViewportAtBottom { .. }
        )
    };
    for action in every_chat_action().into_iter().filter(|action| {
        !composer(action)
            && !uploads(action)
            && !reaction(action)
            && !actions(action)
            && !expressions(action)
            && !navigation(action)
            // Search is filled in (Text chat 17, `chat_search.rs`).
            && !matches!(action, UserAction::Search(_))
            // An unknown thread is fetched to be opened since Text chat 38
            // (`chat_channel_kinds.rs`).
            && !matches!(action, UserAction::OpenThread(_))
            // "Download" opens the save dialog since #1211 (`chat_save_media.rs`).
            && !matches!(action, UserAction::SaveAttachment { .. })
    }) {
        // Live since Text chat 19 (`tests/chat_dms.rs`): the DM with Ada is selected.
        if matches!(action, UserAction::CreateDm { .. }) {
            continue;
        }
        let label = format!("{action:?}");
        let effects = app.apply(user(action));
        assert!(effects.is_empty(), "{label}: {effects:?}");
    }
    // Upload and file events are taken in without effects too.
    let events = [
        CoreEvent::Upload(UploadEvent::Progress {
            nonce: "1".to_owned(),
            sent: 1,
            total: 2,
        }),
        CoreEvent::Files(FilesPicked {
            purpose: FilePurpose::GroupIcon { channel_id: TEXT },
            files: vec![file("/tmp/x.png")],
        }),
    ];
    for event in events {
        let label = format!("{event:?}");
        assert!(app.apply(event).is_empty(), "{label}");
    }
    // The state is untouched.
    assert!(app.chat.composer.by_channel.is_empty());
    assert!(app.chat.confirm.is_none());
    // The composer's actions emit only their timers here (typing, the draft's save): no
    // request, nothing sent.
    let mut app = app_with(well_known());
    for action in every_chat_action()
        .into_iter()
        .filter(|action| composer(action))
    {
        let label = format!("{action:?}");
        let effects = app.apply(user(action));
        assert!(
            effects
                .iter()
                .all(|effect| matches!(effect, Effect::Schedule { .. })),
            "{label}: {effects:?}"
        );
    }
}

#[test]
fn file_ref_debug_hides_path() {
    let reference = file("/home/someone/Private/holiday.png");
    let printed = format!("{reference:?}");
    assert!(!printed.contains("/home/someone"), "{printed}");
    assert!(!printed.contains("Private"), "{printed}");
    // The name says what the file is about: only its length is printed.
    assert!(!printed.contains("holiday"), "{printed}");
    assert!(printed.contains("<11 chars>"), "{printed}");
    assert!(printed.contains("1234"), "{printed}");

    // Pasted text is file content: not printed either.
    let pasted = FileRef {
        id: 8,
        source: FileSource::Text("my secret diary".to_owned()),
        name: "message.txt".to_owned(),
        size: 15,
        content_type: "text/plain".to_owned(),
    };
    let printed = format!("{pasted:?}");
    assert!(!printed.contains("secret diary"), "{printed}");

    let picked = FilesPicked {
        purpose: FilePurpose::Attach { channel_id: TEXT },
        files: vec![file("/home/someone/Private/holiday.png")],
    };
    assert!(!format!("{picked:?}").contains("/home/someone"));
}

#[test]
fn upload_command_debug_hides_nothing_secret() {
    let spec = UploadJobSpec {
        nonce: "1554260000000000000".to_owned(),
        channel_id: TEXT,
        request: SendMessageRequest {
            content: "look".to_owned(),
            nonce: "1554260000000000000".to_owned(),
            ..SendMessageRequest::default()
        },
        files: vec![
            file("/home/someone/Private/holiday.png"),
            FileRef {
                id: 9,
                source: FileSource::Text("pasted secret".to_owned()),
                name: "message.txt".to_owned(),
                size: 13,
                content_type: "text/plain".to_owned(),
            },
        ],
        mode: UploadPath::Multipart,
    };
    let command = UploadCommand::Start(spec.clone());
    let printed = format!("{command:?}");
    assert!(!printed.contains("/home/someone"), "{printed}");
    assert!(!printed.contains("pasted secret"), "{printed}");
    // What a log needs to follow the job is there.
    assert!(printed.contains("1554260000000000000"), "{printed}");
    assert!(printed.contains("Multipart"), "{printed}");

    let effect = Effect::Upload(command);
    assert!(!format!("{effect:?}").contains("/home/someone"));
    let cancel = Effect::Upload(UploadCommand::Cancel {
        nonce: spec.nonce.clone(),
    });
    assert!(format!("{cancel:?}").contains("Cancel"));
    assert_eq!(spec.mode, UploadPath::Multipart);
    assert_ne!(UploadPath::Presigned, UploadPath::Multipart);

    // The other new effects carry no file data either.
    let clipboard = Effect::Clipboard(ClipboardWrite::Image(MediaRef {
        url: "https://media.example.org/a.png".to_owned(),
        fallbacks: Vec::new(),
    }));
    assert!(format!("{clipboard:?}").contains("Image"));
    let dialog = Effect::OpenFileDialog(FileDialog::SaveAttachment {
        url: "https://media.example.org/a.png".to_owned(),
        filename: "a.png".to_owned(),
    });
    assert!(format!("{dialog:?}").contains("SaveAttachment"));
}

#[test]
fn limits_default_and_instance_override() {
    // The fixture's instance overrides none of the chat keys: `LimitDefaults.ts`.
    let app = app();
    assert_eq!(
        limits(&app),
        ChatLimits {
            max_message_length: 2000,
            max_attachment_size: 25 * 1024 * 1024,
            max_attachments: 10,
            max_reactions: 30,
            max_bookmarks: 50,
            max_memes: 50,
            max_group_dm_recipients: 50,
            max_voice_message_duration: 1200,
            max_poll_question: 300,
            max_poll_answers: 10,
            max_poll_answer: 55,
            max_poll_hours: 768,
        }
    );
    assert_eq!(ChatLimits::default(), limits(&app));
    // Before discovery: the same defaults.
    assert_eq!(limits(&new_app()), ChatLimits::default());

    // An instance that raises some of them for everyone, and more for premium.
    let mut raised = well_known();
    raised.limits = Some(Box::new(
        serde_json::from_value(json!({
            "version": 2,
            "traitDefinitions": ["premium"],
            "defaultsHash": "fixture-defaults-hash",
            "rules": [
                {"id": "default", "overrides": {
                    "max_message_length": 3000,
                    "max_attachment_file_size": 104_857_600,
                    "max_bookmarks": 75,
                    "max_poll_answers": 5,
                }},
                {"id": "premium", "filters": {"traits": ["premium"]}, "overrides": {
                    "max_message_length": 4000,
                }},
            ],
        }))
        .expect("limits"),
    ));
    let app = app_with(raised);
    let resolved = limits(&app);
    assert_eq!(resolved.max_message_length, 3000);
    assert_eq!(resolved.max_attachment_size, 104_857_600);
    assert_eq!(resolved.max_bookmarks, 75);
    assert_eq!(resolved.max_attachments, 10);
    assert_eq!(resolved.max_poll_answers, 5);
    assert_eq!(resolved.max_poll_question, 300);
}

fn attachment_message() -> Message {
    serde_json::from_str(MESSAGE_ATTACHMENTS).expect("message_attachments fixture")
}

#[test]
fn media_proxy_url_snaps_to_ladder() {
    // The ladder of `MediaProxyImageSizes.ts`: the smallest rung that covers the size.
    assert_eq!(snap_media_size(1), 16);
    assert_eq!(snap_media_size(16), 16);
    assert_eq!(snap_media_size(17), 20);
    assert_eq!(snap_media_size(97), 100);
    assert_eq!(snap_media_size(350), 480);
    assert_eq!(snap_media_size(550), 600);
    assert_eq!(snap_media_size(2048), 2048);
    assert_eq!(snap_media_size(100_000), 16384);

    let message = attachment_message();
    let attachment: &Attachment = message.attachments.first().expect("an attachment");
    let url = attachment_proxy(attachment, 550, 350, false).expect("proxy URL");
    let query: Vec<(String, String)> = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    assert!(
        url.as_str()
            .starts_with(attachment.proxy_url.split('?').next().unwrap_or_default()),
        "{url}"
    );
    assert!(
        query.contains(&("format".to_owned(), "webp".to_owned())),
        "{url}"
    );
    assert!(
        query.contains(&("width".to_owned(), "600".to_owned())),
        "{url}"
    );
    assert!(
        query.contains(&("height".to_owned(), "480".to_owned())),
        "{url}"
    );
    assert!(!query.iter().any(|(key, _)| key == "animated"), "{url}");

    let animated = attachment_proxy(attachment, 100, 100, true).expect("proxy URL");
    assert!(
        animated
            .query_pairs()
            .any(|(key, value)| key == "animated" && value == "true"),
        "{animated}"
    );

    // Embed media: from its proxy URL; none, no URL.
    let embed_message: Message =
        serde_json::from_str(MESSAGE_EMBEDS).expect("message_embeds fixture");
    let media: &EmbedMedia = embed_message
        .embeds
        .iter()
        .find_map(|embed| embed.image.as_ref().or(embed.thumbnail.as_ref()))
        .filter(|media| media.proxy_url.is_some())
        .expect("embed media with a proxy URL");
    let url = embed_proxy(media, 400, 300, false).expect("embed proxy URL");
    assert!(
        url.query_pairs()
            .any(|(key, value)| key == "width" && value == "400"),
        "{url}"
    );
    let mut bare = media.clone();
    bare.proxy_url = None;
    assert!(embed_proxy(&bare, 400, 300, false).is_none());
}

#[test]
fn content_selector_returns_the_typed_parts() {
    let app = app();
    let message = attachment_message();
    let record = MessageRecord {
        message: message.clone(),
        state: MessageState::Sent,
    };
    let content = message_content(&app, &record);
    assert_eq!(content.text, message.content);
    assert_eq!(content.attachments, message.attachments);
    assert_eq!(content.embeds, message.embeds);
    assert_eq!(content.stickers, message.sticker_items);
    assert_eq!(content.reactions, message.reactions);
    assert_eq!(content.edited, message.edited_timestamp.is_some());
}

/// `tests/messages.rs` runs unchanged next to this file; this one checks that the existing
/// send path is still the one `SendDraft` takes with the chat ports in place.
#[test]
fn existing_message_tests_still_pass() {
    let mut app = app();
    app.ui.drafts.insert(TEXT, "hello".to_owned());
    let effects = app.apply(user(UserAction::SendDraft(TEXT)));
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Api {
                req: flaxative_core::ApiRequest::SendMessage { content, .. },
                ..
            }] if content == "hello"
        ),
        "{effects:?}"
    );
}

#[test]
fn persist_old_files_load_with_chat_section_default() {
    // A settings file from before text chat has no `chat` section: `LocalSettings::new`
    // is what the platform fills in for it.
    let settings = LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned());
    assert_eq!(*settings.chat, LocalChatSettings::default());
    assert!(settings.chat.drafts.is_empty());
    assert_eq!(settings.chat.settings, ChatSettings::default());

    let mut app = new_app();
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: settings.clone(),
        cached_ready: None,
    }));
    assert_eq!(
        app.local_settings().as_ref().map(|s| &*s.chat),
        Some(&*settings.chat)
    );
    assert_eq!(app.chat.settings, ChatSettings::default());

    // A file with a chat section: its settings reach the store.
    let mut saved = settings;
    saved.chat.settings.convert_emoticons = true;
    saved.chat.drafts.insert(TEXT, "half a thought".to_owned());
    let mut app = new_app();
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: saved,
        cached_ready: None,
    }));
    assert!(app.chat.settings.convert_emoticons);
    assert_eq!(
        app.local_settings()
            .as_ref()
            .and_then(|s| s.chat.drafts.get(&TEXT))
            .map(String::as_str),
        Some("half a thought")
    );
}

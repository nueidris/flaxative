//! The warning before a Fluxer token is sent (fluxerapp/fluxer#4879): every way out of the
//! composer asks first, a cancel changes nothing, and an answer counts once, for the draft it
//! was given for. The tokens are made up. Forum posts are in `chat_forums.rs`, forwards of one
//! attachment in `chat_followups.rs`.

use std::path::PathBuf;

use flaxative_core::chat::{
    Confirm, FilePurpose, FileRef, FileSource, FilesPicked, Held, UploadCommand,
    held_forward_is_current,
};
use flaxative_core::{ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::models::SendMessageRequest;
use fluxer_proto::{GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::json;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// Also the id of the user's personal notes.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const ADAS: Snowflake = Snowflake(1_554_250_000_000_000_011);
const MINE: Snowflake = Snowflake(1_554_250_000_000_000_012);

fn token() -> String {
    format!("flx_{}", "A1b2".repeat(9))
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn message(id: Snowflake, channel: Snowflake, author: Snowflake, content: &str) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "author": {"id": author.to_string(), "username": "someone", "discriminator": "0000"},
        "type": 0,
        "content": content,
        "timestamp": "2026-11-11T14:02:07.120Z",
    }))
    .expect("message")
}

/// Logged in, with personal notes, in #general with a message of ada's and one of the user's.
/// The community is large enough for `@everyone` to ask first.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example").expect("instance URL"),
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
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .member_count = 120;
    let notes: fluxer_proto::Channel =
        serde_json::from_value(json!({"id": ME.to_string(), "type": 999})).expect("notes channel");
    app.channels.by_id.insert(ME, notes);
    app.apply(user(UserAction::SelectGuild(Some(GUILD))));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: vec![
            message(MINE, TEXT, ME, "mine"),
            message(ADAS, TEXT, ADA, "hi from ada"),
        ],
    }));
    app
}

fn edit(app: &mut App, channel: Snowflake, text: &str) {
    app.apply(user(UserAction::ComposerEdited {
        channel_id: channel,
        text: text.to_owned(),
        cursor: text.len(),
    }));
}

fn send(app: &mut App, channel: Snowflake) -> Vec<Effect> {
    app.apply(user(UserAction::SendDraft(channel)))
}

fn accept(app: &mut App) -> Vec<Effect> {
    app.apply(user(UserAction::ConfirmAuthToken))
}

fn cancel(app: &mut App) {
    app.apply(user(UserAction::CloseConfirm));
    assert_eq!(app.chat.confirm, None);
}

/// The gateway's word that a message in #general was edited.
fn change_message(app: &mut App, id: Snowflake, content: &str) {
    let update = serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": TEXT.to_string(),
        "content": content,
    }))
    .expect("update");
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageUpdate(Box::new(
        update,
    ))));
}

fn held(app: &App) -> Option<&Held> {
    app.chat.confirm.as_ref().and_then(Confirm::held)
}

fn picture() -> FileRef {
    FileRef {
        id: 1,
        source: FileSource::Path(PathBuf::from("/home/someone/a.png")),
        name: "a.png".to_owned(),
        size: 1000,
        content_type: "image/png".to_owned(),
    }
}

/// The messages that leave without files.
fn sent(effects: &[Effect]) -> Vec<(Snowflake, SendMessageRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req:
                    ApiRequest::SendRichMessage {
                        channel_id,
                        request,
                    },
                ..
            } => Some((*channel_id, (**request).clone())),
            _ => None,
        })
        .collect()
}

fn uploads(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Upload(UploadCommand::Start(_))))
        .count()
}

/// The contents of the saved edits.
fn patched(effects: &[Effect]) -> Vec<(Snowflake, Option<String>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req:
                    ApiRequest::PatchMessage {
                        message_id,
                        request,
                        ..
                    },
                ..
            } => Some((*message_id, request.content.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn accepted_send_goes_out_once() {
    let mut app = app();
    let text = format!("is this it? {}", token());
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: true,
    }));
    edit(&mut app, TEXT, &text);
    assert!(sent(&send(&mut app, TEXT)).is_empty());
    assert!(matches!(held(&app), Some(Held::Send(_))));

    let sends = sent(&accept(&mut app));
    assert_eq!(sends.len(), 1);
    assert_eq!((sends[0].0, sends[0].1.content.as_str()), (TEXT, &*text));
    let reference = sends[0].1.message_reference.as_ref().expect("the reply");
    assert_eq!(reference.message_id, ADAS);
    assert_eq!(app.chat.confirm, None);
    assert!(app.chat.composer.by_channel[&TEXT].text.is_empty());

    // The answer is used up: a second one sends nothing, and the same text asks again.
    assert!(sent(&accept(&mut app)).is_empty());
    edit(&mut app, TEXT, &text);
    assert!(sent(&send(&mut app, TEXT)).is_empty());
    assert!(held(&app).is_some());
}

#[test]
fn ordinary_text_is_not_held() {
    let mut app = app();
    edit(&mut app, TEXT, "what does a flx_ token look like?");
    assert_eq!(sent(&send(&mut app, TEXT)).len(), 1);
    assert_eq!(app.chat.confirm, None);
}

#[test]
fn cancel_keeps_the_draft() {
    let mut app = app();
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: ADAS,
        mention: true,
    }));
    app.apply(user(UserAction::AddFiles {
        channel_id: TEXT,
        files: vec![picture()],
    }));
    edit(&mut app, TEXT, &token());
    let draft = app.chat.composer.by_channel[&TEXT].clone();
    send(&mut app, TEXT);
    assert!(held(&app).is_some());
    cancel(&mut app);
    assert_eq!(app.chat.composer.by_channel[&TEXT], draft);

    // An answer that comes after the cancel does nothing.
    let effects = accept(&mut app);
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(app.chat.composer.by_channel[&TEXT], draft);
}

/// The file starts the draft, before any text.
#[test]
fn upload_waits_for_the_answer() {
    let mut app = app();
    app.apply(user(UserAction::AddFiles {
        channel_id: TEXT,
        files: vec![picture()],
    }));
    edit(&mut app, TEXT, &token());
    assert_eq!(uploads(&send(&mut app, TEXT)), 0);
    assert!(matches!(held(&app), Some(Held::Send(_))));
    assert_eq!(uploads(&accept(&mut app)), 1);
    assert_eq!(app.chat.confirm, None);
}

#[test]
fn shift_drop_asks_first() {
    let mut app = app();
    edit(&mut app, TEXT, &token());
    let effects = app.apply(CoreEvent::Files(FilesPicked {
        purpose: FilePurpose::AttachAndSend { channel_id: TEXT },
        files: vec![picture()],
    }));
    assert_eq!(uploads(&effects), 0);
    assert!(matches!(held(&app), Some(Held::Send(_))));
    assert_eq!(app.chat.composer.by_channel[&TEXT].attachments.len(), 1);
    assert_eq!(uploads(&accept(&mut app)), 1);
}

#[test]
fn edit_asks_first() {
    let mut app = app();
    edit(&mut app, TEXT, "the draft under it");
    app.apply(user(UserAction::StartEdit {
        channel_id: TEXT,
        message_id: MINE,
    }));
    edit(&mut app, TEXT, &token());
    let draft = app.chat.composer.by_channel[&TEXT].clone();
    assert!(draft.edit.is_some());
    assert!(patched(&app.apply(user(UserAction::SaveEdit(TEXT)))).is_empty());
    assert!(matches!(held(&app), Some(Held::Edit(_))));
    cancel(&mut app);
    assert_eq!(app.chat.composer.by_channel[&TEXT], draft);

    app.apply(user(UserAction::SaveEdit(TEXT)));
    assert_eq!(patched(&accept(&mut app)), [(MINE, Some(token()))]);
    let draft = &app.chat.composer.by_channel[&TEXT];
    assert_eq!(draft.edit, None);
    assert_eq!(draft.text, "the draft under it");
    assert!(patched(&accept(&mut app)).is_empty());
}

#[test]
fn sed_correction_uses_the_existing_edit_token_guard() {
    let mut app = app();
    let command = format!("s/mine/{}/", token());
    edit(&mut app, TEXT, &command);
    assert!(patched(&send(&mut app, TEXT)).is_empty());
    assert!(matches!(held(&app), Some(Held::Edit(_))));

    assert_eq!(patched(&accept(&mut app)), [(MINE, Some(token()))]);
    assert!(app.chat.composer.by_channel[&TEXT].edit.is_none());
    assert!(app.chat.composer.by_channel[&TEXT].text.is_empty());
}

/// The answer about an edit that changed since saves nothing, with a token or without one; it
/// takes another "Save".
#[test]
fn answer_for_a_changed_edit_saves_nothing() {
    for (changed, asks) in [
        (format!("{} and more", token()), true),
        ("no token any more".to_owned(), false),
    ] {
        let mut app = app();
        app.apply(user(UserAction::StartEdit {
            channel_id: TEXT,
            message_id: MINE,
        }));
        edit(&mut app, TEXT, &token());
        app.apply(user(UserAction::SaveEdit(TEXT)));
        edit(&mut app, TEXT, &changed);
        assert!(patched(&accept(&mut app)).is_empty());
        assert_eq!(app.chat.confirm, None);
        let open = app.chat.composer.by_channel[&TEXT].edit.as_ref();
        assert_eq!(open.expect("still editing").text, changed);

        let saved = app.apply(user(UserAction::SaveEdit(TEXT)));
        assert_eq!(held(&app).is_some(), asks);
        let saved = if asks { accept(&mut app) } else { saved };
        assert_eq!(patched(&saved), [(MINE, Some(changed))]);
    }
}

/// The same for a draft.
#[test]
fn answer_for_a_changed_draft_sends_nothing() {
    for (changed, asks) in [
        (format!("{} and more", token()), true),
        ("no token any more".to_owned(), false),
    ] {
        let mut app = app();
        edit(&mut app, TEXT, &token());
        send(&mut app, TEXT);
        edit(&mut app, TEXT, &changed);
        assert!(sent(&accept(&mut app)).is_empty());
        assert_eq!(app.chat.confirm, None);
        assert_eq!(app.chat.composer.by_channel[&TEXT].text, changed);

        let effects = send(&mut app, TEXT);
        assert_eq!(held(&app).is_some(), asks);
        let effects = if asks { accept(&mut app) } else { effects };
        let sends = sent(&effects);
        assert_eq!(sends.len(), 1);
        assert_eq!(sends[0].1.content, changed);
    }
}

/// What else the message takes along counts as a change; where the cursor is does not.
#[test]
fn answer_is_for_the_whole_draft() {
    let mut app = app();
    edit(&mut app, TEXT, &token());
    send(&mut app, TEXT);
    app.apply(user(UserAction::AddFiles {
        channel_id: TEXT,
        files: vec![picture()],
    }));
    let effects = accept(&mut app);
    assert!(sent(&effects).is_empty());
    assert_eq!(uploads(&effects), 0);
    assert_eq!(app.chat.confirm, None);

    send(&mut app, TEXT);
    app.apply(user(UserAction::ComposerEdited {
        channel_id: TEXT,
        text: token(),
        cursor: 0,
    }));
    assert_eq!(uploads(&accept(&mut app)), 1);
}

#[test]
fn forward_comment_asks_first() {
    let mut app = app();
    let forward = |destinations: Vec<Snowflake>| {
        user(UserAction::Forward {
            channel_id: TEXT,
            message_id: ADAS,
            destinations,
            comment: token(),
        })
    };
    assert!(sent(&app.apply(forward(vec![DM]))).is_empty());
    assert!(matches!(held(&app), Some(Held::Forward { .. })));
    cancel(&mut app);
    assert!(sent(&accept(&mut app)).is_empty());

    app.apply(forward(vec![DM]));
    let sends = sent(&accept(&mut app));
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0].0, DM);
    assert_eq!(app.chat.confirm, None);
    // The comment follows the forward without another question.
    let comments = sent(&app.apply(CoreEvent::Api(ApiResult::Sent {
        nonce: sends[0].1.nonce.clone(),
        message: Box::new(message(Snowflake(MINE.0 + 1), DM, ME, "")),
    })));
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].1.content, token());

    // Personal notes are exempt, unless the forward goes elsewhere too.
    assert_eq!(sent(&app.apply(forward(vec![ME]))).len(), 1);
    assert_eq!(app.chat.confirm, None);
    assert!(sent(&app.apply(forward(vec![ME, DM]))).is_empty());
    assert!(held(&app).is_some());
}

#[test]
fn forwarded_message_asks_first() {
    let mut app = app();
    let forward = |destinations: Vec<Snowflake>| {
        user(UserAction::Forward {
            channel_id: TEXT,
            message_id: ADAS,
            destinations,
            comment: String::new(),
        })
    };
    change_message(&mut app, ADAS, &token());
    assert_eq!(sent(&app.apply(forward(vec![ME]))).len(), 1);
    assert_eq!(app.chat.confirm, None);
    assert!(sent(&app.apply(forward(vec![ME, DM]))).is_empty());
    assert!(matches!(held(&app), Some(Held::Forward { .. })));
    cancel(&mut app);

    // Its author edits it under the warning: the answer was for what it said before.
    for (changed, asks) in [
        (format!("flx_{}", "B2c3".repeat(9)), true),
        ("no token any more".to_owned(), false),
    ] {
        change_message(&mut app, ADAS, &token());
        app.apply(forward(vec![DM]));
        assert!(held_forward_is_current(&app));
        change_message(&mut app, ADAS, &changed);
        assert!(!held_forward_is_current(&app));
        assert!(sent(&accept(&mut app)).is_empty());
        assert_eq!(app.chat.confirm, None);

        let effects = app.apply(forward(vec![DM]));
        assert_eq!(held(&app).is_some(), asks);
        let effects = if asks { accept(&mut app) } else { effects };
        let sends = sent(&effects);
        assert_eq!(sends.len(), 1);
        assert_eq!(sends[0].0, DM);
        assert_eq!(app.chat.confirm, None);
    }
}

/// A forward asked about over a waiting draft takes its place; its answer sends the forward
/// alone.
#[test]
fn an_answer_is_for_one_action() {
    let mut app = app();
    edit(&mut app, TEXT, &token());
    send(&mut app, TEXT);
    app.apply(user(UserAction::Forward {
        channel_id: TEXT,
        message_id: ADAS,
        destinations: vec![DM],
        comment: token(),
    }));
    assert!(matches!(held(&app), Some(Held::Forward { .. })));
    let sends = sent(&accept(&mut app));
    assert_eq!(sends.len(), 1);
    assert_eq!(sends[0].0, DM);
    assert_eq!(app.chat.composer.by_channel[&TEXT].text, token());
    assert!(sent(&send(&mut app, TEXT)).is_empty());
    assert!(matches!(held(&app), Some(Held::Send(_))));
}

/// Text over the length limit goes as `message.txt`.
#[test]
fn text_sent_as_a_file_asks_first() {
    let mut app = app();
    app.apply(user(UserAction::AddFiles {
        channel_id: TEXT,
        files: vec![FileRef {
            id: 1,
            source: FileSource::Text(format!("a long text with {} in it", token())),
            name: "message.txt".to_owned(),
            size: 100,
            content_type: "text/plain".to_owned(),
        }],
    }));
    assert_eq!(uploads(&send(&mut app, TEXT)), 0);
    assert!(matches!(held(&app), Some(Held::Send(_))));
    assert_eq!(uploads(&accept(&mut app)), 1);
}

#[test]
fn personal_notes_are_exempt() {
    let mut app = app();
    edit(&mut app, ME, &token());
    assert_eq!(sent(&send(&mut app, ME)).len(), 1);
    app.apply(user(UserAction::AddFiles {
        channel_id: ME,
        files: vec![picture()],
    }));
    edit(&mut app, ME, &format!("{} again", token()));
    assert_eq!(uploads(&send(&mut app, ME)), 1);
    assert_eq!(app.chat.confirm, None);
}

#[test]
fn token_warning_comes_before_the_mention_confirm() {
    let mut app = app();
    let everyone = Some(Confirm::Everyone { channel_id: TEXT });
    edit(&mut app, TEXT, &format!("@everyone {}", token()));
    send(&mut app, TEXT);
    assert!(matches!(held(&app), Some(Held::Send(_))));
    // Neither question takes the other's answer.
    let effects = app.apply(user(UserAction::ConfirmEveryone(true)));
    assert!(sent(&effects).is_empty());
    assert!(matches!(held(&app), Some(Held::Send(_))));
    assert!(sent(&accept(&mut app)).is_empty());
    assert_eq!(app.chat.confirm, everyone);
    assert!(sent(&accept(&mut app)).is_empty());
    assert_eq!(app.chat.confirm, everyone);

    // "No" to the mention forgets the answer about the token.
    app.apply(user(UserAction::ConfirmEveryone(false)));
    send(&mut app, TEXT);
    assert!(held(&app).is_some());
    accept(&mut app);
    assert_eq!(app.chat.confirm, everyone);
    let effects = app.apply(user(UserAction::ConfirmEveryone(true)));
    assert_eq!(sent(&effects).len(), 1);
    assert_eq!(app.chat.confirm, None);
}

/// The composer stays open under the mention confirm: "Yes" to a draft that changed since
/// sends nothing, whatever it says now.
#[test]
fn mention_answer_for_a_changed_draft_sends_nothing() {
    let everyone = Some(Confirm::Everyone { channel_id: TEXT });
    for changed in [
        format!("@everyone {}", token()),
        "@everyone something else".to_owned(),
        "nobody in particular".to_owned(),
    ] {
        let mut app = app();
        edit(&mut app, TEXT, "@everyone hi");
        send(&mut app, TEXT);
        assert_eq!(app.chat.confirm, everyone);
        edit(&mut app, TEXT, &changed);
        let effects = app.apply(user(UserAction::ConfirmEveryone(true)));
        assert!(sent(&effects).is_empty());
        assert_eq!(app.chat.confirm, None);
        assert_eq!(app.chat.composer.by_channel[&TEXT].text, changed);
    }
}

#[test]
fn leaving_the_channel_or_the_account_drops_the_question() {
    for leave in [
        UserAction::SelectChannel(DM),
        UserAction::SelectGuild(None),
        UserAction::Logout,
    ] {
        for mention in [false, true] {
            let mut app = app();
            edit(&mut app, TEXT, &format!("@everyone {}", token()));
            send(&mut app, TEXT);
            assert!(held(&app).is_some());
            if mention {
                accept(&mut app);
                assert!(matches!(app.chat.confirm, Some(Confirm::Everyone { .. })));
            }
            app.apply(user(leave.clone()));
            assert_eq!(app.chat.confirm, None);
            assert!(sent(&accept(&mut app)).is_empty());
            let effects = app.apply(user(UserAction::ConfirmEveryone(true)));
            assert!(sent(&effects).is_empty());
        }
    }
}

#[test]
fn debug_of_the_question_leaves_the_token_out() {
    let mut app = app();
    edit(&mut app, TEXT, &token());
    send(&mut app, TEXT);
    let shown = format!("{:?}", app.chat.confirm);
    assert_eq!(shown, "Some(AuthToken(Send(..)))");
}

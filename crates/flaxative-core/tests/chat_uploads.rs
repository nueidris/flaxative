//! Attachments and uploads (Text chat plan, Task 12; spec §6.2 "Uploads"): the upload tray,
//! the refusals the modals show, the send with files as an upload job (multipart or
//! presigned), its progress, outcome, retry and cancel, and text that becomes `message.txt`.

use std::path::PathBuf;

use flaxative_core::chat::{
    Draft, FileDialog, FilePurpose, FileRef, FileSource, FilesPicked, PendingAttachment, ReplyTo,
    UploadCommand, UploadEvent, UploadJobSpec, UploadPath, UploadRefusal, UploadState,
};
use flaxative_core::selectors::{FileKind, TrayItem, upload_progress, upload_tray};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, MessageState,
    UserAction,
};
use fluxer_proto::models::{AttachmentPayloadId, MessageReferenceRequest};
use fluxer_proto::{GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::json;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MESSAGE_ATTACHMENTS: &str = include_str!("../../../fixtures/rest/message_attachments.json");

/// Guild text channel of the `READY` fixture (the user owns the guild).
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// The guild of [`TEXT`].
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The DM of the `READY` fixture.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// A message of [`TEXT`] to reply to.
const REPLIED: Snowflake = Snowflake(1_554_250_000_000_000_001);
/// Somebody else.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const MIB: u64 = 1024 * 1024;

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn well_known() -> WellKnown {
    serde_json::from_str(WELL_KNOWN).expect("well_known fixture")
}

/// A store logged in with `well_known`, past `READY`, with [`TEXT`] open (its history is
/// empty).
fn app_with(well_known: WellKnown) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: Vec::new(),
    }));
    app
}

fn logged_in() -> App {
    app_with(well_known())
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn me(app: &App) -> Snowflake {
    app.session.user().expect("logged in").id
}

fn file(id: u64, name: &str, size: u64, content_type: &str) -> FileRef {
    FileRef {
        id,
        source: FileSource::Path(PathBuf::from(format!("/home/someone/{name}"))),
        name: name.to_owned(),
        size,
        content_type: content_type.to_owned(),
    }
}

fn png(id: u64, name: &str) -> FileRef {
    file(id, name, 1000 + id, "image/png")
}

fn add(app: &mut App, channel_id: Snowflake, files: Vec<FileRef>) -> Vec<Effect> {
    app.apply(user(UserAction::AddFiles { channel_id, files }))
}

fn draft(app: &App, channel_id: Snowflake) -> Draft {
    app.chat
        .composer
        .by_channel
        .get(&channel_id)
        .cloned()
        .unwrap_or_default()
}

fn draft_mut(app: &mut App, channel_id: Snowflake) -> &mut Draft {
    app.chat.composer.by_channel.entry(channel_id).or_default()
}

fn tray_names(app: &App, channel_id: Snowflake) -> Vec<String> {
    upload_tray(app, channel_id)
        .into_iter()
        .map(|item| item.name)
        .collect()
}

fn starts(effects: &[Effect]) -> Vec<UploadJobSpec> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Upload(UploadCommand::Start(spec)) => Some(spec.clone()),
            _ => None,
        })
        .collect()
}

/// Sends the draft of `channel_id` and returns the one upload job it started.
fn send(app: &mut App, channel_id: Snowflake) -> UploadJobSpec {
    let effects = app.apply(user(UserAction::SendDraft(channel_id)));
    let mut jobs = starts(&effects);
    assert_eq!(jobs.len(), 1, "one upload job: {effects:?}");
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::SendMessage { .. },
                ..
            }
        )),
        "a send with files is not a plain send: {effects:?}"
    );
    jobs.remove(0)
}

fn record_state(app: &App, channel_id: Snowflake, nonce: &str) -> Option<MessageState> {
    let id: Snowflake = nonce.parse().expect("nonce is a provisional id");
    app.messages
        .by_channel
        .get(&channel_id)?
        .items
        .get(&id)
        .map(|record| record.state)
}

/// The server's message for an upload job, as `POST /channels/{id}/messages` answers it.
fn created(app: &App, spec: &UploadJobSpec, id: u64) -> Message {
    let mut message: Message =
        serde_json::from_str(MESSAGE_ATTACHMENTS).expect("message_attachments fixture");
    message.id = Snowflake(id);
    message.channel_id = spec.channel_id;
    message.author.id = me(app);
    message.nonce = Some(spec.nonce.clone());
    message
}

fn limits_with(rules: serde_json::Value) -> WellKnown {
    let mut instance = well_known();
    instance.limits = Some(Box::new(
        serde_json::from_value(json!({
            "version": 2,
            "traitDefinitions": ["premium"],
            "defaultsHash": "fixture-defaults-hash",
            "rules": rules,
        }))
        .expect("limits"),
    ));
    instance
}

#[test]
fn size_limit_from_resolved_limits_and_premium() {
    // Nothing set by the instance: 25 MiB (`LimitDefaults.ts`).
    let mut app = logged_in();
    add(
        &mut app,
        TEXT,
        vec![file(1, "big.bin", 25 * MIB, "application/octet-stream")],
    );
    assert_eq!(app.chat.uploads.refusal, None);
    add(
        &mut app,
        TEXT,
        vec![file(
            2,
            "bigger.bin",
            25 * MIB + 1,
            "application/octet-stream",
        )],
    );
    assert_eq!(
        app.chat.uploads.refusal,
        Some(UploadRefusal::TooLarge { max: 25 * MIB })
    );
    assert_eq!(tray_names(&app, TEXT), ["big.bin"]);

    // One file over the limit refuses the whole batch, as the original's `handleFileUpload`.
    add(
        &mut app,
        TEXT,
        vec![
            png(3, "small.png"),
            file(4, "huge.bin", 30 * MIB, "application/octet-stream"),
        ],
    );
    assert_eq!(
        app.chat.uploads.refusal,
        Some(UploadRefusal::TooLarge { max: 25 * MIB })
    );
    assert_eq!(tray_names(&app, TEXT), ["big.bin"]);

    // The instance's resolved limit: raised for everyone, more for premium. The fixture
    // account has no `premium` trait, so the premium rule does not apply: the default rule's
    // 100 MiB is the limit.
    let mut app = app_with(limits_with(json!([
        {"id": "default", "overrides": {"max_attachment_file_size": 104_857_600}},
        {"id": "premium", "filters": {"traits": ["premium"]},
         "overrides": {"max_attachment_file_size": 524_288_000}},
    ])));
    add(
        &mut app,
        TEXT,
        vec![file(5, "video.mp4", 90 * MIB, "video/mp4")],
    );
    assert_eq!(app.chat.uploads.refusal, None);
    add(
        &mut app,
        TEXT,
        vec![file(6, "film.mp4", 200 * MIB, "video/mp4")],
    );
    assert_eq!(
        app.chat.uploads.refusal,
        Some(UploadRefusal::TooLarge { max: 100 * MIB })
    );
    assert_eq!(tray_names(&app, TEXT), ["video.mp4"]);

    // A successful add clears the last refusal.
    add(&mut app, TEXT, vec![png(7, "ok.png")]);
    assert_eq!(app.chat.uploads.refusal, None);
}

#[test]
fn eleventh_file_refused() {
    let mut app = logged_in();
    let ten: Vec<FileRef> = (0..10).map(|i| png(i, &format!("{i}.png"))).collect();
    add(&mut app, TEXT, ten);
    assert_eq!(upload_tray(&app, TEXT).len(), 10);
    assert_eq!(app.chat.uploads.refusal, None);

    add(&mut app, TEXT, vec![png(10, "10.png")]);
    assert_eq!(
        app.chat.uploads.refusal,
        Some(UploadRefusal::TooMany { max: 10 })
    );
    assert_eq!(upload_tray(&app, TEXT).len(), 10);

    // Count before size: nine plus two is refused as too many, not partly added.
    let mut app = logged_in();
    add(&mut app, TEXT, (0..9).map(|i| png(i, "x.png")).collect());
    add(
        &mut app,
        TEXT,
        vec![
            png(9, "a.png"),
            file(10, "b.bin", 99 * MIB, "application/octet-stream"),
        ],
    );
    assert_eq!(
        app.chat.uploads.refusal,
        Some(UploadRefusal::TooMany { max: 10 })
    );
    assert_eq!(upload_tray(&app, TEXT).len(), 9);

    // The instance's `max_attachments_per_message`.
    let mut app = app_with(limits_with(json!([
        {"id": "default", "overrides": {"max_attachments_per_message": 2}},
    ])));
    add(
        &mut app,
        TEXT,
        vec![png(1, "a.png"), png(2, "b.png"), png(3, "c.png")],
    );
    assert_eq!(
        app.chat.uploads.refusal,
        Some(UploadRefusal::TooMany { max: 2 })
    );
    assert!(upload_tray(&app, TEXT).is_empty());
}

/// Closing the refusal's modal (Text chat 26) forgets it; the next refused files bring it
/// back.
#[test]
fn dismissing_the_refusal_clears_it() {
    let mut app = logged_in();
    add(&mut app, TEXT, (0..11).map(|i| png(i, "x.png")).collect());
    assert_eq!(
        app.chat.uploads.refusal,
        Some(UploadRefusal::TooMany { max: 10 })
    );
    app.apply(user(UserAction::DismissUploadRefusal));
    assert_eq!(app.chat.uploads.refusal, None);
    add(&mut app, TEXT, (0..11).map(|i| png(i, "x.png")).collect());
    assert_eq!(
        app.chat.uploads.refusal,
        Some(UploadRefusal::TooMany { max: 10 })
    );
}

#[test]
fn no_attach_permission_refused() {
    let mut app = logged_in();
    // Somebody else owns the guild: `@everyone` of the fixture has no ATTACH_FILES.
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .guild
        .owner_id = ADA;
    add(&mut app, TEXT, vec![png(1, "a.png")]);
    assert_eq!(app.chat.uploads.refusal, Some(UploadRefusal::NoPermission));
    assert!(upload_tray(&app, TEXT).is_empty());

    // Text that would become `message.txt` is refused the same way.
    draft_mut(&mut app, TEXT).text = "x".repeat(3000);
    app.chat.uploads.refusal = None;
    app.apply(user(UserAction::PasteLongText { channel_id: TEXT }));
    assert_eq!(app.chat.uploads.refusal, Some(UploadRefusal::NoPermission));
    assert_eq!(draft(&app, TEXT).text.len(), 3000);
    assert!(upload_tray(&app, TEXT).is_empty());

    // A DM is always allowed (`channel.isPrivate()`).
    add(&mut app, DM, vec![png(2, "b.png")]);
    assert_eq!(app.chat.uploads.refusal, None);
    assert_eq!(tray_names(&app, DM), ["b.png"]);

    // A channel the client does not know: nothing happens.
    add(&mut app, Snowflake(42), vec![png(3, "c.png")]);
    assert!(upload_tray(&app, Snowflake(42)).is_empty());
}

#[test]
fn spoiler_prefix_and_flag() {
    let mut app = logged_in();
    add(
        &mut app,
        TEXT,
        vec![
            png(1, "SPOILER_cat.png"),
            png(2, "dog.png"),
            file(3, "notes.txt", 20, "text/plain"),
        ],
    );
    // A file named `SPOILER_…` arrives as a spoiler (`CloudUpload.createAttachments`); the
    // tray shows it without the prefix.
    let tray = upload_tray(&app, TEXT);
    assert_eq!(tray[0].name, "cat.png");
    assert!(tray[0].spoiler);
    assert!(!tray[1].spoiler);

    app.apply(user(UserAction::SetAttachmentSpoiler {
        channel_id: TEXT,
        index: 1,
        spoiler: true,
    }));
    app.apply(user(UserAction::SetAttachmentSpoiler {
        channel_id: TEXT,
        index: 0,
        spoiler: false,
    }));
    // The edit modal: name, alt text (images and videos only), spoiler.
    app.apply(user(UserAction::EditAttachment {
        channel_id: TEXT,
        index: 2,
        filename: "SPOILER_minutes.txt".to_owned(),
        description: Some("ignored for text".to_owned()),
        spoiler: true,
    }));
    app.apply(user(UserAction::EditAttachment {
        channel_id: TEXT,
        index: 1,
        filename: "  ".to_owned(),
        description: Some("  a good dog  ".to_owned()),
        spoiler: true,
    }));
    let tray = upload_tray(&app, TEXT);
    assert_eq!(
        tray,
        [
            TrayItem {
                name: "cat.png".to_owned(),
                size: 1001,
                kind: FileKind::Image,
                spoiler: false,
                description: None,
            },
            TrayItem {
                name: "dog.png".to_owned(),
                size: 1002,
                kind: FileKind::Image,
                spoiler: true,
                description: Some("a good dog".to_owned()),
            },
            TrayItem {
                name: "minutes.txt".to_owned(),
                size: 20,
                kind: FileKind::Text,
                spoiler: true,
                description: None,
            },
        ]
    );

    let spec = send(&mut app, TEXT);
    let sent: Vec<(&str, Option<&str>, Option<&str>, u32)> = spec
        .request
        .attachments
        .iter()
        .map(|payload| {
            (
                payload.filename.as_str(),
                payload.title.as_deref(),
                payload.description.as_deref(),
                payload.flags,
            )
        })
        .collect();
    assert_eq!(
        sent,
        [
            ("cat.png", Some("cat.png"), None, 0),
            (
                "SPOILER_dog.png",
                Some("SPOILER_dog.png"),
                Some("a good dog"),
                8
            ),
            ("SPOILER_minutes.txt", Some("SPOILER_minutes.txt"), None, 8),
        ]
    );
}

#[test]
fn tray_order_is_send_order() {
    let mut app = logged_in();
    add(&mut app, TEXT, vec![png(1, "a.png"), png(2, "b.png")]);
    add(&mut app, TEXT, vec![png(3, "c.png"), png(4, "d.png")]);
    assert_eq!(tray_names(&app, TEXT), ["a.png", "b.png", "c.png", "d.png"]);

    // Drag `c` to the front, remove `a`, drag `b` past the end (clamped).
    app.apply(user(UserAction::MoveAttachment {
        channel_id: TEXT,
        from: 2,
        to: 0,
    }));
    assert_eq!(tray_names(&app, TEXT), ["c.png", "a.png", "b.png", "d.png"]);
    app.apply(user(UserAction::RemoveAttachment {
        channel_id: TEXT,
        index: 1,
    }));
    app.apply(user(UserAction::MoveAttachment {
        channel_id: TEXT,
        from: 1,
        to: 99,
    }));
    assert_eq!(tray_names(&app, TEXT), ["c.png", "d.png", "b.png"]);
    // Out of range: nothing changes, nothing panics.
    app.apply(user(UserAction::RemoveAttachment {
        channel_id: TEXT,
        index: 7,
    }));
    app.apply(user(UserAction::MoveAttachment {
        channel_id: TEXT,
        from: 9,
        to: 0,
    }));
    assert_eq!(tray_names(&app, TEXT), ["c.png", "d.png", "b.png"]);

    let spec = send(&mut app, TEXT);
    let ids: Vec<u64> = spec.files.iter().map(|file| file.id).collect();
    assert_eq!(ids, [3, 4, 2]);
    let payloads: Vec<(AttachmentPayloadId, &str)> = spec
        .request
        .attachments
        .iter()
        .map(|payload| (payload.id, payload.filename.as_str()))
        .collect();
    assert_eq!(
        payloads,
        [
            (AttachmentPayloadId::Index(0), "c.png"),
            (AttachmentPayloadId::Index(1), "d.png"),
            (AttachmentPayloadId::Index(2), "b.png"),
        ]
    );
}

#[test]
fn send_with_files_emits_upload_job_multipart() {
    let mut app = logged_in();
    add(
        &mut app,
        TEXT,
        vec![png(1, "a.png"), file(2, "b.pdf", 5000, "application/pdf")],
    );
    {
        let draft = draft_mut(&mut app, TEXT);
        draft.text = "  look at these  ".to_owned();
        draft.reply = Some(ReplyTo {
            message_id: REPLIED,
            can_mention: true,
            mention: false,
        });
    }
    let spec = send(&mut app, TEXT);

    assert_eq!(spec.channel_id, TEXT);
    assert_eq!(spec.mode, UploadPath::Multipart);
    assert_eq!(spec.request.nonce, spec.nonce);
    assert_eq!(spec.request.content, "look at these");
    assert_eq!(
        spec.request.message_reference,
        Some(MessageReferenceRequest {
            message_id: REPLIED,
            channel_id: TEXT,
            guild_id: None,
            r#type: 0,
            attachment_ids: Vec::new(),
            embed_indices: Vec::new(),
        })
    );
    assert_eq!(
        spec.request
            .allowed_mentions
            .as_ref()
            .map(|a| a.replied_user),
        Some(false)
    );
    assert_eq!(spec.files.len(), 2);
    // The multipart form: `id` is the index of `files[n]`; no presigned fields.
    let wire = serde_json::to_value(&spec.request).expect("payload_json");
    assert_eq!(
        wire["attachments"],
        json!([
            {"id": "0", "filename": "a.png", "title": "a.png", "flags": 0},
            {"id": "1", "filename": "b.pdf", "title": "b.pdf", "flags": 0},
        ])
    );

    // The draft is empty again; the job and its pending message are there.
    assert_eq!(draft(&app, TEXT), Draft::default());
    let job = app.chat.uploads.jobs.get(&spec.nonce).expect("job");
    assert_eq!(job.state, UploadState::Uploading);
    assert_eq!(job.channel_id, TEXT);
    assert_eq!((job.sent, job.total), (0, 1001 + 5000));
    assert_eq!(job.files, spec.files);
    assert_eq!(
        record_state(&app, TEXT, &spec.nonce),
        Some(MessageState::Pending)
    );
    let record = &app.messages.by_channel[&TEXT].items[&spec.nonce.parse::<Snowflake>().unwrap()];
    assert_eq!(record.message.content, "look at these");
    assert_eq!(record.message.author.id, me(&app));
    assert_eq!(upload_progress(&app, &spec.nonce), Some(0.0));

    // A draft without files is not an upload.
    draft_mut(&mut app, TEXT).text = "plain".to_owned();
    let effects = app.apply(user(UserAction::SendDraft(TEXT)));
    assert!(starts(&effects).is_empty());
    // (Sending text alone is the composer's, Text chat 11.)
    draft_mut(&mut app, TEXT).text.clear();

    // A second job gets its own nonce, after the first.
    add(&mut app, TEXT, vec![png(3, "c.png")]);
    let second = send(&mut app, TEXT);
    assert!(second.nonce.parse::<u64>().unwrap() > spec.nonce.parse::<u64>().unwrap());
    assert!(second.request.content.is_empty());

    // Shift on the drop overlay: attach and send at once.
    let effects = app.apply(CoreEvent::Files(FilesPicked {
        purpose: FilePurpose::AttachAndSend { channel_id: TEXT },
        files: vec![png(4, "dropped.png")],
    }));
    let dropped = starts(&effects);
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].files[0].id, 4);
    assert!(upload_tray(&app, TEXT).is_empty());
}

#[test]
fn presigned_when_instance_says_so() {
    let mut instance = well_known();
    instance.features["presigned_attachment_uploads"] = json!(true);
    let mut app = app_with(instance);
    add(&mut app, TEXT, vec![png(1, "a.png")]);
    let spec = send(&mut app, TEXT);
    assert_eq!(spec.mode, UploadPath::Presigned);
    // The runtime adds `upload_filename` from the presign answer; the rest is known here.
    let payload = &spec.request.attachments[0];
    assert_eq!(payload.id, AttachmentPayloadId::Index(0));
    assert_eq!(payload.file_size, Some(1001));
    assert_eq!(payload.content_type.as_deref(), Some("image/png"));
    assert_eq!(payload.upload_filename, None);

    // The fork instance says false.
    let mut app = logged_in();
    add(&mut app, TEXT, vec![png(1, "a.png")]);
    assert_eq!(send(&mut app, TEXT).mode, UploadPath::Multipart);
}

#[test]
fn progress_updates_pending_message() {
    let mut app = logged_in();
    add(
        &mut app,
        TEXT,
        vec![file(1, "a.bin", 400, "application/octet-stream")],
    );
    let spec = send(&mut app, TEXT);
    let effects = app.apply(CoreEvent::Upload(UploadEvent::Progress {
        nonce: spec.nonce.clone(),
        sent: 100,
        total: 400,
    }));
    assert!(effects.is_empty());
    let job = &app.chat.uploads.jobs[&spec.nonce];
    assert_eq!((job.sent, job.total), (100, 400));
    assert_eq!(upload_progress(&app, &spec.nonce), Some(0.25));
    app.apply(CoreEvent::Upload(UploadEvent::Progress {
        nonce: spec.nonce.clone(),
        sent: 400,
        total: 400,
    }));
    assert_eq!(upload_progress(&app, &spec.nonce), Some(1.0));
    assert_eq!(
        record_state(&app, TEXT, &spec.nonce),
        Some(MessageState::Pending)
    );
    // Nonsense from the runtime is clamped, and an unknown nonce is ignored.
    app.apply(CoreEvent::Upload(UploadEvent::Progress {
        nonce: spec.nonce.clone(),
        sent: 900,
        total: 0,
    }));
    assert_eq!(upload_progress(&app, &spec.nonce), Some(1.0));
    app.apply(CoreEvent::Upload(UploadEvent::Progress {
        nonce: "1".to_owned(),
        sent: 1,
        total: 2,
    }));
    assert_eq!(upload_progress(&app, "1"), None);
}

#[test]
fn done_replaces_pending() {
    let mut app = logged_in();
    add(&mut app, TEXT, vec![png(1, "a.png")]);
    let spec = send(&mut app, TEXT);
    let message = created(&app, &spec, 1_569_900_000_000_000_001);
    app.apply(CoreEvent::Upload(UploadEvent::Done {
        nonce: spec.nonce.clone(),
        message: Box::new(message.clone()),
    }));
    assert!(app.chat.uploads.jobs.is_empty());
    assert_eq!(upload_progress(&app, &spec.nonce), None);
    assert_eq!(record_state(&app, TEXT, &spec.nonce), None);
    let items = &app.messages.by_channel[&TEXT].items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[&message.id].state, MessageState::Sent);
    assert_eq!(
        items[&message.id].message.attachments.len(),
        message.attachments.len()
    );

    // The gateway echo may come first: it settles the job too.
    add(&mut app, TEXT, vec![png(2, "b.png")]);
    let spec = send(&mut app, TEXT);
    let message = created(&app, &spec, 1_569_900_000_000_000_009);
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message.clone(),
    ))));
    assert!(app.chat.uploads.jobs.is_empty());
    assert_eq!(record_state(&app, TEXT, &spec.nonce), None);
    assert_eq!(
        app.messages.by_channel[&TEXT].items[&message.id].state,
        MessageState::Sent
    );
    // The late REST answer changes nothing more.
    app.apply(CoreEvent::Upload(UploadEvent::Done {
        nonce: spec.nonce.clone(),
        message: Box::new(message),
    }));
    assert_eq!(app.messages.by_channel[&TEXT].items.len(), 2);
}

#[test]
fn failure_keeps_files_for_retry() {
    let mut app = logged_in();
    add(&mut app, TEXT, vec![png(1, "a.png"), png(2, "b.png")]);
    draft_mut(&mut app, TEXT).text = "two files".to_owned();
    let spec = send(&mut app, TEXT);
    app.apply(CoreEvent::Upload(UploadEvent::Progress {
        nonce: spec.nonce.clone(),
        sent: 500,
        total: 2003,
    }));
    app.apply(CoreEvent::Upload(UploadEvent::Failed {
        nonce: spec.nonce.clone(),
        error: CoreError::Network("connection reset".to_owned()),
    }));
    let job = &app.chat.uploads.jobs[&spec.nonce];
    assert_eq!(job.state, UploadState::Failed);
    assert_eq!(job.files, spec.files);
    assert_eq!(upload_progress(&app, &spec.nonce), None);
    assert_eq!(
        record_state(&app, TEXT, &spec.nonce),
        Some(MessageState::Failed)
    );

    // "Try again": the same job, same nonce, from the start.
    let effects = app.apply(user(UserAction::RetrySend {
        nonce: spec.nonce.clone(),
    }));
    assert_eq!(starts(&effects), std::slice::from_ref(&spec));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Api { .. })),
        "{effects:?}"
    );
    let job = &app.chat.uploads.jobs[&spec.nonce];
    assert_eq!(job.state, UploadState::Uploading);
    assert_eq!(job.sent, 0);
    assert_eq!(
        record_state(&app, TEXT, &spec.nonce),
        Some(MessageState::Pending)
    );
    // A retry of a job that has not failed does nothing.
    let effects = app.apply(user(UserAction::RetrySend {
        nonce: spec.nonce.clone(),
    }));
    assert!(starts(&effects).is_empty());
}

#[test]
fn cancel_emits_cancel_and_restores_draft() {
    let mut app = logged_in();
    add(
        &mut app,
        TEXT,
        vec![png(1, "SPOILER_a.png"), png(2, "b.png")],
    );
    app.apply(user(UserAction::EditAttachment {
        channel_id: TEXT,
        index: 1,
        filename: "renamed.png".to_owned(),
        description: Some("alt".to_owned()),
        spoiler: false,
    }));
    {
        let draft = draft_mut(&mut app, TEXT);
        draft.text = "caption".to_owned();
        draft.reply = Some(ReplyTo {
            message_id: REPLIED,
            can_mention: true,
            mention: true,
        });
    }
    let before = draft(&app, TEXT);
    let spec = send(&mut app, TEXT);

    let effects = app.apply(user(UserAction::CancelUpload {
        nonce: spec.nonce.clone(),
    }));
    let cancels: Vec<&UploadCommand> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Upload(command) => Some(command),
            _ => None,
        })
        .collect();
    assert_eq!(
        cancels,
        [&UploadCommand::Cancel {
            nonce: spec.nonce.clone()
        }]
    );
    assert!(app.chat.uploads.jobs.is_empty());
    assert_eq!(record_state(&app, TEXT, &spec.nonce), None);
    assert_eq!(draft(&app, TEXT), before);
    assert_eq!(
        draft(&app, TEXT).attachments,
        [
            PendingAttachment {
                file: png(1, "SPOILER_a.png"),
                filename: "a.png".to_owned(),
                description: None,
                spoiler: true,
            },
            PendingAttachment {
                file: png(2, "b.png"),
                filename: "renamed.png".to_owned(),
                description: Some("alt".to_owned()),
                spoiler: false,
            },
        ]
    );

    // Typed meanwhile: the new text stays, the files come back in front of the new ones.
    let spec = send(&mut app, TEXT);
    add(&mut app, TEXT, vec![png(3, "c.png")]);
    draft_mut(&mut app, TEXT).text = "newer".to_owned();
    app.apply(user(UserAction::CancelUpload {
        nonce: spec.nonce.clone(),
    }));
    assert_eq!(draft(&app, TEXT).text, "newer");
    assert_eq!(tray_names(&app, TEXT), ["a.png", "renamed.png", "c.png"]);

    // A failed job is cancelled without telling the runtime (it has stopped already).
    let spec = send(&mut app, TEXT);
    app.apply(CoreEvent::Upload(UploadEvent::Failed {
        nonce: spec.nonce.clone(),
        error: CoreError::Network("connection reset".to_owned()),
    }));
    let effects = app.apply(user(UserAction::CancelUpload {
        nonce: spec.nonce.clone(),
    }));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Upload(_)))
    );
    assert_eq!(upload_tray(&app, TEXT).len(), 3);

    // An unknown nonce: nothing.
    let effects = app.apply(user(UserAction::CancelUpload {
        nonce: "5".to_owned(),
    }));
    assert!(effects.is_empty());
}

/// A cancel that crossed the answer (#336): the message exists, so what the cancel put back
/// leaves the draft again; files added and text typed since stay.
#[test]
fn late_done_after_cancel_takes_back_the_restored_files() {
    let mut app = logged_in();
    add(&mut app, TEXT, vec![png(1, "a.png"), png(2, "b.png")]);
    draft_mut(&mut app, TEXT).text = "caption".to_owned();
    let spec = send(&mut app, TEXT);
    app.apply(user(UserAction::CancelUpload {
        nonce: spec.nonce.clone(),
    }));
    assert_eq!(tray_names(&app, TEXT), ["a.png", "b.png"]);
    assert_eq!(draft(&app, TEXT).text, "caption");
    add(&mut app, TEXT, vec![png(3, "c.png")]);

    // The runtime's answer was already on its way: the message exists.
    let message = created(&app, &spec, 1_569_900_000_000_000_002);
    let effects = app.apply(CoreEvent::Upload(UploadEvent::Done {
        nonce: spec.nonce.clone(),
        message: Box::new(message.clone()),
    }));
    assert_eq!(tray_names(&app, TEXT), ["c.png"], "sent once, not twice");
    assert_eq!(draft(&app, TEXT).text, "");
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Schedule { .. })),
        "the draft is saved: {effects:?}"
    );
    // Its echo changes nothing more.
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message,
    ))));
    assert_eq!(tray_names(&app, TEXT), ["c.png"]);

    // The echo alone also counts; text written since the cancel stays.
    let spec = send(&mut app, TEXT);
    app.apply(user(UserAction::CancelUpload {
        nonce: spec.nonce.clone(),
    }));
    draft_mut(&mut app, TEXT).text = "newer".to_owned();
    let message = created(&app, &spec, 1_569_900_000_000_000_003);
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message,
    ))));
    assert!(tray_names(&app, TEXT).is_empty());
    assert_eq!(draft(&app, TEXT).text, "newer");

    // A late failure: the cancel won, the files stay; a later answer finds nothing to undo.
    add(&mut app, TEXT, vec![png(4, "d.png")]);
    let spec = send(&mut app, TEXT);
    app.apply(user(UserAction::CancelUpload {
        nonce: spec.nonce.clone(),
    }));
    app.apply(CoreEvent::Upload(UploadEvent::Failed {
        nonce: spec.nonce.clone(),
        error: CoreError::Network("aborted".to_owned()),
    }));
    assert_eq!(tray_names(&app, TEXT), ["d.png"]);
}

#[test]
fn long_paste_becomes_message_txt() {
    let mut app = logged_in();
    let long = format!("{}\nend", "é".repeat(2500));
    draft_mut(&mut app, TEXT).text.clone_from(&long);
    let effects = app.apply(user(UserAction::PasteLongText { channel_id: TEXT }));
    // The draft changed: its save is scheduled, as after an edit (#355).
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Schedule { after, .. } if *after == flaxative_core::chat::composer::DRAFT_SAVE_DELAY
        )),
        "{effects:?}"
    );
    assert_eq!(app.chat.uploads.refusal, None);
    let draft = draft(&app, TEXT);
    assert!(draft.text.is_empty());
    assert_eq!(draft.attachments.len(), 1);
    let attachment = &draft.attachments[0];
    assert_eq!(attachment.filename, "message.txt");
    assert_eq!(attachment.file.name, "message.txt");
    assert_eq!(attachment.file.content_type, "text/plain");
    assert_eq!(attachment.file.size, long.len() as u64);
    assert_eq!(attachment.file.source, FileSource::Text(long));
    assert!(!attachment.spoiler);
    assert_eq!(
        upload_tray(&app, TEXT)[0].kind,
        FileKind::Text,
        "shown as a text file"
    );
    // It does not print the text.
    assert!(!format!("{:?}", attachment.file).contains('é'));

    // A second one gets another id; ids of text files never meet the runtime's.
    draft_mut(&mut app, TEXT).text = "second".to_owned();
    app.apply(user(UserAction::PasteLongText { channel_id: TEXT }));
    let draft = self::draft(&app, TEXT);
    assert_ne!(draft.attachments[0].file.id, draft.attachments[1].file.id);
    assert!(draft.attachments.iter().all(|a| a.file.id >= 1 << 63));

    // Blank text is not filed.
    draft_mut(&mut app, TEXT).text = "  \n ".to_owned();
    app.apply(user(UserAction::PasteLongText { channel_id: TEXT }));
    assert_eq!(self::draft(&app, TEXT).attachments.len(), 2);
    assert_eq!(self::draft(&app, TEXT).text, "  \n ");
}

#[test]
fn message_as_file() {
    // "Upload your message as a file": the draft becomes `message.txt` after the files
    // already in the tray, and the send carries it with no text.
    let mut app = logged_in();
    add(&mut app, TEXT, vec![png(1, "a.png")]);
    draft_mut(&mut app, TEXT).text = "my essay".to_owned();
    app.apply(user(UserAction::PasteLongText { channel_id: TEXT }));
    assert_eq!(tray_names(&app, TEXT), ["a.png", "message.txt"]);
    let spec = send(&mut app, TEXT);
    assert!(spec.request.content.is_empty());
    assert_eq!(
        spec.files[1].source,
        FileSource::Text("my essay".to_owned())
    );
    assert_eq!(spec.request.attachments[1].filename, "message.txt");

    // A full tray refuses it and the text stays.
    let mut app = logged_in();
    add(&mut app, TEXT, (0..10).map(|i| png(i, "x.png")).collect());
    draft_mut(&mut app, TEXT).text = "my essay".to_owned();
    app.apply(user(UserAction::PasteLongText { channel_id: TEXT }));
    assert_eq!(
        app.chat.uploads.refusal,
        Some(UploadRefusal::TooMany { max: 10 })
    );
    assert_eq!(draft(&app, TEXT).text, "my essay");
}

#[test]
fn file_dialog_and_picked_files() {
    let mut app = logged_in();
    let effects = app.apply(user(UserAction::OpenFileDialog(FileDialog::Attach {
        channel_id: TEXT,
    })));
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::OpenFileDialog(FileDialog::Attach { channel_id })] if *channel_id == TEXT
        ),
        "{effects:?}"
    );
    app.apply(CoreEvent::Files(FilesPicked {
        purpose: FilePurpose::Attach { channel_id: TEXT },
        files: vec![png(1, "a.png"), file(2, "song.ogg", 10, "audio/ogg")],
    }));
    let kinds: Vec<FileKind> = upload_tray(&app, TEXT)
        .into_iter()
        .map(|item| item.kind)
        .collect();
    assert_eq!(kinds, [FileKind::Image, FileKind::Audio]);
    // Files for something else are not attachments.
    app.apply(CoreEvent::Files(FilesPicked {
        purpose: FilePurpose::GroupIcon { channel_id: DM },
        files: vec![png(3, "icon.png")],
    }));
    assert!(upload_tray(&app, DM).is_empty());
}

#[test]
fn file_kinds_follow_the_original_icons() {
    let mut app = logged_in();
    let files = vec![
        file(1, "a.webp", 1, "image/webp"),
        file(2, "a.mp4", 1, "video/mp4"),
        file(3, "a.mp3", 1, "audio/mpeg"),
        file(4, "a.pdf", 1, "application/pdf"),
        file(5, "README.md", 1, "application/octet-stream"),
        file(6, "a.tar", 1, "application/x-tar"),
        file(7, "main.rs", 1, "application/octet-stream"),
        file(8, "a.bin", 1, "application/octet-stream"),
        file(9, "noext", 1, ""),
    ];
    add(&mut app, TEXT, files);
    let kinds: Vec<FileKind> = upload_tray(&app, TEXT)
        .into_iter()
        .map(|item| item.kind)
        .collect();
    assert_eq!(
        kinds,
        [
            FileKind::Image,
            FileKind::Video,
            FileKind::Audio,
            FileKind::Pdf,
            FileKind::Text,
            FileKind::Archive,
            FileKind::Code,
            FileKind::Other,
            FileKind::Other,
        ]
    );
}

#[test]
fn logout_forgets_jobs_and_tray() {
    let mut app = logged_in();
    add(&mut app, TEXT, vec![png(1, "a.png")]);
    let spec = send(&mut app, TEXT);
    add(&mut app, TEXT, vec![png(2, "b.png")]);
    app.apply(user(UserAction::Logout));
    assert!(app.chat.uploads.jobs.is_empty());
    assert!(upload_tray(&app, TEXT).is_empty());
    assert_eq!(upload_progress(&app, &spec.nonce), None);
}

/// "Send file messages in order" (Settings plan Task 20, spec §12), the synced
/// `sequential_file_send`, turned on through the queue.
fn send_in_order(app: &mut App, on: bool) {
    use flaxative_core::settings::{PrefsChange, SettingsAction};
    app.apply(user(UserAction::Settings(SettingsAction::WritePrefs(
        vec![PrefsChange::SequentialFileSend(on)],
    ))));
}

/// Attaches `file` to `channel_id`'s draft and sends it; the jobs it started at once.
fn send_file(app: &mut App, channel_id: Snowflake, file: FileRef) -> (String, Vec<UploadJobSpec>) {
    add(app, channel_id, vec![file]);
    let effects = app.apply(user(UserAction::SendDraft(channel_id)));
    let nonce = app
        .chat
        .uploads
        .jobs
        .values()
        .filter(|job| job.channel_id == channel_id)
        .map(|job| job.nonce.clone())
        .max_by_key(|nonce| nonce.parse::<u64>().unwrap_or(0))
        .expect("a job");
    (nonce, starts(&effects))
}

fn done(app: &mut App, nonce: &str, channel_id: Snowflake, id: u64) -> Vec<Effect> {
    let spec = app.chat.uploads.jobs[nonce].spec.clone();
    let mut message = created(app, &spec, id);
    message.channel_id = channel_id;
    app.apply(CoreEvent::Upload(UploadEvent::Done {
        nonce: nonce.to_owned(),
        message: Box::new(message),
    }))
}

/// A real loaded fixture target, not a hand-inserted ReplyTo.
fn reply_target(app: &mut App, webhook: bool) {
    let mut target: Message = serde_json::from_str(MESSAGE_ATTACHMENTS).unwrap();
    target.id = REPLIED;
    target.channel_id = TEXT;
    target.author.id = ADA;
    target.author.bot = true;
    target.webhook_id = webhook.then_some(Snowflake(99));
    target.nonce = None;
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(target))));
}

fn start_upload_reply(app: &mut App) {
    reply_target(app, false);
    app.apply(user(UserAction::StartReply {
        channel_id: TEXT,
        message_id: REPLIED,
        mention: true,
    }));
    assert!(app.chat.composer.by_channel[&TEXT].reply.unwrap().mention);
}

#[test]
fn upload_reply_rechecks_late_known_webhook_at_preparation() {
    let mut app = logged_in();
    start_upload_reply(&mut app);
    reply_target(&mut app, true);
    add(&mut app, TEXT, vec![png(1, "a.png")]);
    let spec = send(&mut app, TEXT);
    assert_eq!(spec.request.message_reference.unwrap().message_id, REPLIED);
    assert!(!spec.request.allowed_mentions.unwrap().replied_user);
}

#[test]
fn queued_upload_reply_rechecks_late_known_webhook_at_dispatch() {
    let mut app = logged_in();
    send_in_order(&mut app, true);
    let (first, _) = send_file(&mut app, TEXT, png(1, "a.png"));
    start_upload_reply(&mut app);
    let (second, started) = send_file(&mut app, TEXT, png(2, "b.png"));
    assert!(started.is_empty());
    assert!(app.chat.uploads.jobs[&second].spec.request.allowed_mentions.as_ref().unwrap().replied_user);
    reply_target(&mut app, true);
    let effects = done(&mut app, &first, TEXT, 1_569_900_000_000_000_001);
    let jobs = starts(&effects);
    let [job] = jobs.as_slice() else { panic!("{jobs:?}"); };
    assert_eq!(job.nonce, second);
    assert_eq!(job.request.message_reference.as_ref().unwrap().message_id, REPLIED);
    assert!(!job.request.allowed_mentions.as_ref().unwrap().replied_user);
}

#[test]
fn retried_upload_reply_rechecks_late_known_webhook_at_dispatch() {
    let mut app = logged_in();
    start_upload_reply(&mut app);
    let (nonce, started) = send_file(&mut app, TEXT, png(1, "a.png"));
    assert!(started[0].request.allowed_mentions.as_ref().unwrap().replied_user);
    app.apply(CoreEvent::Upload(UploadEvent::Failed {
        nonce: nonce.clone(),
        error: CoreError::Network("connection reset".to_owned()),
    }));
    reply_target(&mut app, true);
    let effects = app.apply(user(UserAction::RetrySend { nonce: nonce.clone() }));
    let jobs = starts(&effects);
    let [job] = jobs.as_slice() else { panic!("{jobs:?}"); };
    assert_eq!(job.nonce, nonce);
    assert_eq!(job.request.message_reference.as_ref().unwrap().message_id, REPLIED);
    assert!(!job.request.allowed_mentions.as_ref().unwrap().replied_user);
}

#[test]
fn ordered_sends_wait_for_the_previous_to_be_accepted() {
    let mut app = logged_in();
    send_in_order(&mut app, true);
    let (first, started) = send_file(&mut app, TEXT, png(1, "a.png"));
    assert_eq!(started.len(), 1, "the first goes at once");
    let (second, started) = send_file(&mut app, TEXT, png(2, "b.png"));
    assert!(started.is_empty(), "the second waits");
    let (third, started) = send_file(&mut app, TEXT, png(3, "c.png"));
    assert!(started.is_empty(), "the third waits");
    // Every message shows at once, in the order sent.
    assert_eq!(
        record_state(&app, TEXT, &second),
        Some(MessageState::Pending)
    );
    // The first is accepted: the second goes, the third still waits.
    let effects = done(&mut app, &first, TEXT, 1_569_900_000_000_000_001);
    assert_eq!(
        starts(&effects)
            .iter()
            .map(|spec| spec.nonce.clone())
            .collect::<Vec<_>>(),
        [second.as_str()]
    );
    // The gateway echo settles a job as well.
    let spec = app.chat.uploads.jobs[&second].spec.clone();
    let echo = created(&app, &spec, 1_569_900_000_000_000_002);
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        echo,
    ))));
    assert_eq!(
        starts(&effects)
            .iter()
            .map(|spec| spec.nonce.clone())
            .collect::<Vec<_>>(),
        [third.as_str()]
    );

    // Off (the default), each goes at once.
    let mut app = logged_in();
    send_file(&mut app, TEXT, png(1, "a.png"));
    let (_, started) = send_file(&mut app, TEXT, png(2, "b.png"));
    assert_eq!(started.len(), 1);
}

#[test]
fn ordered_sends_are_per_channel() {
    let mut app = logged_in();
    send_in_order(&mut app, true);
    let (_, started) = send_file(&mut app, TEXT, png(1, "a.png"));
    assert_eq!(started.len(), 1);
    let (_, started) = send_file(&mut app, TEXT, png(3, "c.png"));
    assert!(started.is_empty(), "the channel's second waits");
    // Another channel's send does not wait for this one's.
    app.apply(user(UserAction::SelectChannel(DM)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: DM,
        before: None,
        items: Vec::new(),
    }));
    let (_, started) = send_file(&mut app, DM, png(2, "b.png"));
    assert_eq!(started.len(), 1, "the DM's send goes at once");
}

#[test]
fn a_failed_send_does_not_block_the_queue_forever() {
    let mut app = logged_in();
    send_in_order(&mut app, true);
    let (first, _) = send_file(&mut app, TEXT, png(1, "a.png"));
    let (second, _) = send_file(&mut app, TEXT, png(2, "b.png"));
    let (third, _) = send_file(&mut app, TEXT, png(3, "c.png"));
    // The first fails: the next goes (`processSequentialQueue` moves on after any outcome).
    let effects = app.apply(CoreEvent::Upload(UploadEvent::Failed {
        nonce: first.clone(),
        error: CoreError::Network("connection reset".to_owned()),
    }));
    assert_eq!(
        starts(&effects)
            .iter()
            .map(|spec| spec.nonce.clone())
            .collect::<Vec<_>>(),
        [second.as_str()]
    );
    // "Try again" of the failed one waits behind the ones still on their way.
    let effects = app.apply(user(UserAction::RetrySend {
        nonce: first.clone(),
    }));
    assert!(starts(&effects).is_empty());
    // A cancel also lets the next go.
    let effects = app.apply(user(UserAction::CancelUpload {
        nonce: second.clone(),
    }));
    assert_eq!(
        starts(&effects)
            .iter()
            .map(|spec| spec.nonce.clone())
            .collect::<Vec<_>>(),
        [third.as_str()]
    );
    // Turning the switch off lets every waiting send go.
    let effects = {
        use flaxative_core::settings::{PrefsChange, SettingsAction};
        app.apply(user(UserAction::Settings(SettingsAction::WritePrefs(
            vec![PrefsChange::SequentialFileSend(false)],
        ))))
    };
    assert_eq!(
        starts(&effects)
            .iter()
            .map(|spec| spec.nonce.clone())
            .collect::<Vec<_>>(),
        [first.as_str()]
    );
}

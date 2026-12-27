//! The `textchat` scenario (Text chat plan, Task 20): the chat REST endpoints with the server's
//! validation, the events they cause, both upload paths, search, unfurls, group DMs and the
//! media paths. REST goes through plain `reqwest` with the demo token, so each body is checked
//! against the `fluxer-proto` types the client reads; events come through the real gateway
//! client. Nothing here leaves the loopback interface.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use fluxer_api::ApiClient;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer};
use fluxer_gateway::{Compression, Connection, ConnectionEvent, GatewayMachine};
use fluxer_proto::gateway::ClientProperties;
use fluxer_proto::models::{
    FavoriteMeme, GifFeatured, GuildEmoji, GuildSticker, PinsPage, PresignResponse,
    ReactionUsersPage, Relationship, SavedMessage, SearchResponse, UploadMode,
};
use fluxer_proto::{
    Channel, ChannelType, EmbedType, GatewayEvent, LoginRequest, LoginResponse, Message,
    MessageType, ReadyPayload, Snowflake,
};
use reqwest::header::AUTHORIZATION;
use reqwest::{Method, StatusCode};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
const GROUP_DM: Snowflake = Snowflake(1_554_246_065_299_914_760);
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_005);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_007);
/// "Release checklist ..." by ada: mentions the user, pinned.
const RELEASE: Snowflake = Snowflake(1_554_250_503_313_948_672);
/// The one message in #announcements.
const ANNOUNCEMENT: Snowflake = Snowflake(1_554_261_072_960_028_672);
/// The message with reactions, target of the scripted burst.
const REACT: Snowflake = Snowflake(1_554_256_543_111_708_672);
/// The pin system message (type 6).
const PIN_SYSTEM: Snowflake = Snowflake(1_554_256_039_795_228_672);
/// "Build artefacts" by relay: two files.
const FILES: Snowflake = Snowflake(1_554_253_774_871_068_672);
const EMOJI_ANIMATED: Snowflake = Snowflake(1_554_247_000_000_000_002);
const STICKER_STILL: Snowflake = Snowflake(1_554_247_100_000_000_001);
/// "dance", animated.
const STICKER_ANIMATED: Snowflake = Snowflake(1_554_247_100_000_000_002);
/// "Old bikeshed": archived, not joined, so not in READY (Task 41).
const OLD_BIKESHED: Snowflake = Snowflake(1_554_257_298_086_428_672);
const MIB: usize = 1024 * 1024;
const STEP: Duration = Duration::from_secs(15);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A signed-in session on a fresh server: REST with the token, and the gateway after READY.
struct Session {
    server: DevServer,
    http: reqwest::Client,
    token: String,
    gateway: Connection,
    ready: Box<ReadyPayload>,
}

impl Session {
    async fn start(scenario: &str) -> Self {
        let server = DevServer::spawn(&fixtures(), scenario);
        let api = ApiClient::new(server.instance_url.clone(), Uuid::nil());
        let response = api
            .login(&LoginRequest {
                login: DEMO_LOGIN.to_owned(),
                password: DEMO_PASSWORD.to_owned(),
            })
            .await
            .unwrap();
        let LoginResponse::Ok(session) = response else {
            panic!("the demo login asked for MFA");
        };
        let token = session.token;
        let gateway_url = Url::parse(&api.discover().await.unwrap().endpoints.gateway).unwrap();
        let machine = GatewayMachine::new(
            SecretString::from(token.clone()),
            ClientProperties::default(),
        )
        .with_seed(7)
        .with_compression(Compression::ZstdStream);
        let mut gateway = Connection::connect(gateway_url, machine).await.unwrap();
        let ready = loop {
            if let GatewayEvent::Ready(ready) = next_dispatch(&mut gateway).await {
                break ready;
            }
        };
        Self {
            server,
            http: reqwest::Client::new(),
            token,
            gateway,
            ready,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}api/v1{path}", self.server.instance_url)
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, self.url(path))
            .header(AUTHORIZATION, &self.token)
            // As `fluxer-api` sends it: thread routes answer 404 without it.
            .header(
                "X-Fluxer-Features",
                "view_channel_members_permission,channel_threads",
            )
    }

    /// A JSON call: the status and the body (`Null` when empty).
    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = self.request(method, path);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let bytes = response.bytes().await.unwrap();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> T {
        let (status, body) = self.call(Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "GET {path}: {body}");
        serde_json::from_value(body).unwrap_or_else(|error| panic!("GET {path}: {error}"))
    }

    async fn messages(&self, channel: Snowflake, query: &str) -> Vec<Message> {
        self.get(&format!("/channels/{channel}/messages?{query}"))
            .await
    }

    async fn message(&self, channel: Snowflake, id: Snowflake) -> Message {
        self.messages(channel, &format!("around={id}&limit=1"))
            .await
            .into_iter()
            .find(|message| message.id == id)
            .expect("the message is in the history")
    }

    /// A media path (no token, like the CDN): status, content type and body.
    async fn media(&self, url: &str) -> (StatusCode, String, Vec<u8>) {
        let response = self.http.get(url).send().await.unwrap();
        let status = response.status();
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        (
            status,
            content_type,
            response.bytes().await.unwrap().to_vec(),
        )
    }

    /// The next dispatch that `pick` accepts; others are skipped.
    async fn next<T>(&mut self, mut pick: impl FnMut(GatewayEvent) -> Option<T>) -> T {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            let event = tokio::time::timeout_at(deadline, next_dispatch(&mut self.gateway))
                .await
                .expect("the expected dispatch did not arrive");
            if let Some(found) = pick(event) {
                return found;
            }
        }
    }
}

async fn next_dispatch(connection: &mut Connection) -> GatewayEvent {
    loop {
        let event = tokio::time::timeout(STEP, connection.next())
            .await
            .expect("no gateway event in time")
            .expect("the connection stopped");
        if let ConnectionEvent::Dispatch(_, event) = event {
            return event;
        }
    }
}

/// `{code}` of an error body, and the first `errors[].code` when there is one.
fn codes(body: &Value) -> (String, Option<String>) {
    (
        body["code"].as_str().unwrap_or_default().to_owned(),
        body["errors"][0]["code"].as_str().map(str::to_owned),
    )
}

/// A `multipart/form-data` body as browsers and `reqwest` write it.
fn multipart(boundary: &str, payload: &Value, files: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\n\
             Content-Type: application/json\r\n\r\n{payload}\r\n"
        )
        .as_bytes(),
    );
    for (index, (filename, content_type, bytes)) in files.iter().enumerate() {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"files[{index}]\"; \
                 filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

async fn send_multipart(
    session: &Session,
    channel: Snowflake,
    payload: &Value,
    files: &[(&str, &str, &[u8])],
) -> (StatusCode, Value) {
    let boundary = "----fluxer-test-boundary-7d1f";
    let response = session
        .request(Method::POST, &format!("/channels/{channel}/messages"))
        .header(
            reqwest::header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(multipart(boundary, payload, files))
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap())
}

fn png() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(40, 30, image::Rgba([10, 200, 90, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

#[tokio::test]
async fn multipart_send_stores_attachments_and_echoes() {
    let mut session = Session::start("textchat").await;
    let picture = png();
    let notes = b"step one\nstep two\n".to_vec();
    let payload = json!({
        "content": "two files",
        "nonce": "multipart-1",
        "attachments": [
            {"id": "0", "filename": "chart.png", "description": "A green chart"},
            {"id": "1", "filename": "notes.txt"},
        ],
    });
    let (status, body) = send_multipart(
        &session,
        GENERAL,
        &payload,
        &[
            ("chart.png", "image/png", &picture),
            ("notes.txt", "text/plain", &notes),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sent: Message = serde_json::from_value(body).unwrap();
    assert_eq!(sent.content, "two files");
    assert_eq!(sent.attachments.len(), 2);
    let chart = &sent.attachments[0];
    assert_eq!(chart.filename, "chart.png");
    assert_eq!(chart.description.as_deref(), Some("A green chart"));
    assert_eq!(chart.content_type.as_deref(), Some("image/png"));
    assert_eq!(chart.size, picture.len() as u64);
    assert_eq!((chart.width, chart.height), (Some(40), Some(30)));
    let text = &sent.attachments[1];
    assert_eq!(text.filename, "notes.txt");
    assert_eq!(text.content_type.as_deref(), Some("text/plain"));
    assert_eq!(text.size, notes.len() as u64);

    // The file is served back at its URL, on this server, without a token.
    let url = Url::parse(&chart.url).unwrap();
    assert_eq!(url.port(), session.server.instance_url.port());
    assert_eq!(
        url.path(),
        format!("/media/attachments/{GENERAL}/{}/chart.png", chart.id)
    );
    let (status, content_type, bytes) = session.media(&chart.url).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type, "image/png");
    assert_eq!(bytes, picture);
    let (_, _, bytes) = session.media(&text.url).await;
    assert_eq!(bytes, notes);

    // The echo carries the nonce and the attachments.
    let echoed = session
        .next(|event| match event {
            GatewayEvent::MessageCreate(message) if message.id == sent.id => Some(message),
            _ => None,
        })
        .await;
    assert_eq!(echoed.nonce.as_deref(), Some("multipart-1"));
    assert_eq!(echoed.attachments, sent.attachments);

    // And it joined the history.
    let latest = session.messages(GENERAL, "limit=1").await;
    assert_eq!(latest[0].id, sent.id);
}

#[tokio::test]
async fn presigned_flow_put_complete_send() {
    let mut session = Session::start("textchat_presigned").await;
    let (_, well_known) = session
        .call(Method::GET, "/../.well-known/fluxer", None)
        .await;
    assert_eq!(well_known["features"]["presigned_attachment_uploads"], true);

    let small = b"hello".to_vec();
    let big: Vec<u8> = (0..11 * MIB).map(|i| (i % 251) as u8).collect();
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/attachments"),
            Some(json!({"attachments": [
                {"id": 0, "filename": "hello.txt", "file_size": small.len(), "content_type": "text/plain"},
                {"id": 1, "filename": "big.bin", "file_size": big.len(), "content_type": "application/octet-stream"},
            ]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let presigned: PresignResponse = serde_json::from_value(body).unwrap();
    assert_eq!(presigned.attachments.len(), 2);
    let single = &presigned.attachments[0];
    let UploadMode::Singlepart { upload_url } = &single.upload_mode else {
        panic!("a 5-byte file is a single-part upload");
    };
    let multi = &presigned.attachments[1];
    let UploadMode::Multipart {
        upload_id,
        part_size,
        parts,
    } = &multi.upload_mode
    else {
        panic!("an 11 MiB file is a multipart upload");
    };
    assert_eq!(*part_size, 10 * MIB as u64);
    assert_eq!(parts.len(), 2);

    use secrecy::ExposeSecret;
    // The URL is the credential: a PUT that also carries the token is refused, as storage does.
    let refused = session
        .http
        .put(upload_url.expose_secret())
        .header(AUTHORIZATION, &session.token)
        .body(small.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let put = session
        .http
        .put(upload_url.expose_secret())
        .body(small.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::OK);
    let mut etags = Vec::new();
    for (part, chunk) in parts.iter().zip(big.chunks(*part_size as usize)) {
        let put = session
            .http
            .put(part.upload_url.expose_secret())
            .body(chunk.to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(put.status(), StatusCode::OK);
        etags.push(put.headers().get("etag").cloned());
    }
    assert!(etags.iter().all(Option::is_some));

    let attachments = json!([
        {"id": "0", "filename": "hello.txt", "upload_filename": single.upload_filename,
         "file_size": small.len(), "content_type": "text/plain"},
        {"id": "1", "filename": "big.bin", "upload_filename": multi.upload_filename,
         "file_size": big.len(), "content_type": "application/octet-stream"},
    ]);
    // Until the multipart upload is completed, its object does not exist.
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/messages"),
            Some(json!({"nonce": "early", "attachments": attachments})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/attachments/complete"),
            Some(json!({"uploads": [
                {"upload_filename": multi.upload_filename, "upload_id": upload_id},
            ]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/messages"),
            Some(json!({"nonce": "presigned-1", "attachments": attachments})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sent: Message = serde_json::from_value(body).unwrap();
    assert_eq!(sent.attachments.len(), 2);
    assert_eq!(sent.attachments[1].size, big.len() as u64);
    let (_, _, bytes) = session.media(&sent.attachments[1].url).await;
    assert_eq!(bytes.len(), big.len());
    assert!(bytes == big);
    session
        .next(|event| match event {
            GatewayEvent::MessageCreate(message) if message.id == sent.id => Some(()),
            _ => None,
        })
        .await;
}

#[tokio::test]
async fn presign_is_refused_when_the_instance_does_not_offer_it() {
    let session = Session::start("textchat").await;
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/attachments"),
            Some(json!({"attachments": [
                {"id": 0, "filename": "a.txt", "file_size": 1, "content_type": "text/plain"},
            ]})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(codes(&body).0, "FEATURE_TEMPORARILY_DISABLED");
}

#[tokio::test]
async fn attachment_limits_enforced() {
    let session = Session::start("textchat").await;

    // Eleven files: one more than a message may carry.
    let byte = *b"x";
    let files: Vec<(&str, &str, &[u8])> = (0..11)
        .map(|_| ("x.txt", "text/plain", &byte[..]))
        .collect();
    let (status, body) = send_multipart(&session, GENERAL, &json!({"nonce": "n"}), &files).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(
        codes(&body),
        (
            "INVALID_FORM_BODY".to_owned(),
            Some("FILE_INDEX_EXCEEDS_MAXIMUM".to_owned())
        )
    );

    // One byte over 25 MiB.
    let huge = vec![0u8; 25 * MIB + 1];
    let (status, body) = send_multipart(
        &session,
        GENERAL,
        &json!({"nonce": "n"}),
        &[("huge.bin", "application/octet-stream", &huge)],
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(codes(&body).0, "FILE_SIZE_TOO_LARGE");

    // Nothing to send.
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/messages"),
            Some(json!({"content": "", "nonce": "n"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(codes(&body).0, "CANNOT_SEND_EMPTY_MESSAGE");

    // 2001 characters (UTF-16 units, as the server counts them).
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/messages"),
            Some(json!({"content": "é".repeat(2001), "nonce": "n"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        codes(&body),
        (
            "INVALID_FORM_BODY".to_owned(),
            Some("CONTENT_EXCEEDS_MAX_LENGTH".to_owned())
        )
    );

    // #announcements: @everyone may not send there.
    let (status, body) = send_multipart(
        &session,
        ANNOUNCEMENTS,
        &json!({"content": "hi", "nonce": "n"}),
        &[("x.txt", "text/plain", &byte[..])],
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(codes(&body).0, "MISSING_PERMISSIONS");

    // Presigned requests are held to the same size limit (no body needed to find out).
    let session = Session::start("textchat_presigned").await;
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/attachments"),
            Some(json!({"attachments": [
                {"id": 0, "filename": "huge.bin", "file_size": 25 * MIB + 1,
                 "content_type": "application/octet-stream"},
            ]})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(codes(&body).0, "FILE_SIZE_TOO_LARGE");
}

#[tokio::test]
async fn reaction_put_emits_event_and_add_many_script() {
    let mut session = Session::start("textchat").await;
    let thumbs = "%F0%9F%91%8D";
    let path = format!("/channels/{GENERAL}/messages/{RELEASE}/reactions/{thumbs}/@me");
    let (status, _) = session.call(Method::PUT, &path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let added = session
        .next(|event| match event {
            GatewayEvent::ReactionAdd(reaction) => Some(reaction),
            _ => None,
        })
        .await;
    assert_eq!(
        (added.message_id, added.user_id, added.emoji.name.as_str()),
        (RELEASE, ME, "👍")
    );
    assert_eq!(added.guild_id, Some(GUILD));
    let message = session.message(GENERAL, RELEASE).await;
    let reaction = message
        .reactions
        .iter()
        .find(|reaction| reaction.emoji.name == "👍")
        .expect("the reaction is on the message");
    assert_eq!((reaction.count, reaction.me), (1, true));

    let users: ReactionUsersPage = session
        .get(&format!(
            "/channels/{GENERAL}/messages/{RELEASE}/reactions/{thumbs}/users?limit=25"
        ))
        .await;
    assert_eq!(
        users.items.iter().map(|user| user.id).collect::<Vec<_>>(),
        [ME]
    );

    // Not an emoji.
    let (status, body) = session
        .call(
            Method::PUT,
            &format!("/channels/{GENERAL}/messages/{RELEASE}/reactions/abc/@me"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(codes(&body).0, "INVALID_FORM_BODY");

    // The first reaction in #announcements needs ADD_REACTIONS, which @everyone lacks there.
    let (status, body) = session
        .call(
            Method::PUT,
            &format!("/channels/{ANNOUNCEMENTS}/messages/{ANNOUNCEMENT}/reactions/{thumbs}/@me"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(codes(&body).0, "MISSING_PERMISSIONS");

    // At most 30 distinct emoji: the release message has one, 29 more fit, the next does not.
    for offset in 0..29u32 {
        let emoji = char::from_u32(0x1F600 + offset).unwrap().to_string();
        let encoded = url::form_urlencoded::byte_serialize(emoji.as_bytes()).collect::<String>();
        let (status, body) = session
            .call(
                Method::PUT,
                &format!("/channels/{GENERAL}/messages/{RELEASE}/reactions/{encoded}/@me"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{offset}: {body}");
    }
    let (status, body) = session
        .call(
            Method::PUT,
            &format!("/channels/{GENERAL}/messages/{RELEASE}/reactions/%F0%9F%A5%B3/@me"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(codes(&body).0, "MAX_REACTIONS");

    // Removing it is echoed too.
    let (status, _) = session.call(Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    session
        .next(|event| match event {
            GatewayEvent::ReactionRemove(reaction)
                if reaction.message_id == RELEASE && reaction.emoji.name == "👍" =>
            {
                Some(())
            }
            _ => None,
        })
        .await;

    // A reaction of the history names its first reactors for a pill's tooltip
    // (`{limit: 3}`): partyparrot has five.
    let parrot: ReactionUsersPage = session
        .get(&format!(
            "/channels/{GENERAL}/messages/{REACT}/reactions/partyparrot:{EMOJI_ANIMATED}/users?limit=3"
        ))
        .await;
    assert_eq!(
        parrot.items.iter().map(|user| user.id).collect::<Vec<_>>(),
        [ADA, Snowflake(1_554_240_000_000_000_003), GRACE]
    );
    assert!(parrot.has_more);

    // The scripted burst: three members at once, one batched dispatch.
    let before = session.message(GENERAL, REACT).await;
    let rockets = |message: &Message| {
        message
            .reactions
            .iter()
            .find(|reaction| reaction.emoji.name == "🚀")
            .map_or(0, |reaction| reaction.count)
    };
    session
        .server
        .chat_script()
        .trigger("reaction-burst")
        .unwrap();
    let many = session
        .next(|event| match event {
            GatewayEvent::ReactionAddMany(many) => Some(many),
            _ => None,
        })
        .await;
    assert_eq!(many.message_id, REACT);
    assert_eq!(many.guild_id, Some(GUILD));
    assert_eq!(
        many.reactions
            .iter()
            .map(|entry| entry.user_id)
            .collect::<Vec<_>>(),
        [ADA, GRACE, LINUS]
    );
    assert!(many.reactions.iter().all(|entry| entry.emoji.name == "🚀"));
    let after = session.message(GENERAL, REACT).await;
    assert_eq!(rockets(&after), rockets(&before) + 3);
    assert!(
        session
            .server
            .chat_script()
            .trigger("no-such-step")
            .is_err()
    );
}

#[tokio::test]
async fn pin_emits_three_events() {
    let mut session = Session::start("textchat").await;
    let target = session
        .messages(GENERAL, "limit=100")
        .await
        .into_iter()
        .find(|message| message.content.starts_with("Text chat ships"))
        .unwrap()
        .id;
    let (status, body) = session
        .call(
            Method::PUT,
            &format!("/channels/{GENERAL}/pins/{target}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // In the server's order: the channel's pin time, the system message, the message itself.
    let mut seen = Vec::new();
    while seen.len() < 3 {
        let event = session.next(Some).await;
        match event {
            GatewayEvent::ChannelPinsUpdate {
                channel_id,
                last_pin_timestamp,
                ..
            } => {
                assert_eq!(channel_id, GENERAL);
                assert!(last_pin_timestamp.is_some());
                seen.push("CHANNEL_PINS_UPDATE");
            }
            GatewayEvent::MessageCreate(message) => {
                assert_eq!(message.r#type, MessageType::ChannelPinnedMessage);
                assert_eq!(message.author.id, ME);
                assert_eq!(
                    message
                        .message_reference
                        .as_ref()
                        .map(|reference| reference.message_id),
                    Some(Some(target))
                );
                seen.push("MESSAGE_CREATE");
            }
            GatewayEvent::MessageUpdate(message) => {
                assert_eq!(message.id, target);
                assert_eq!(message.pinned, Some(true));
                seen.push("MESSAGE_UPDATE");
            }
            _ => {}
        }
    }
    assert_eq!(
        seen,
        ["CHANNEL_PINS_UPDATE", "MESSAGE_CREATE", "MESSAGE_UPDATE"]
    );

    let pins: PinsPage = session
        .get(&format!("/channels/{GENERAL}/messages/pins?limit=50"))
        .await;
    assert_eq!(pins.items[0].message.id, target);
    assert!(pins.items.iter().any(|pin| pin.message.id == RELEASE));
    assert!(!pins.has_more);

    // System messages cannot be pinned.
    let (status, body) = session
        .call(
            Method::PUT,
            &format!("/channels/{GENERAL}/pins/{PIN_SYSTEM}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(codes(&body).0, "CANNOT_MODIFY_SYSTEM_WEBHOOK");

    // Unpinning: the pin time and the message, no system message.
    let (status, _) = session
        .call(
            Method::DELETE,
            &format!("/channels/{GENERAL}/pins/{target}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    session
        .next(|event| matches!(event, GatewayEvent::ChannelPinsUpdate { .. }).then_some(()))
        .await;
    let updated = session
        .next(|event| match event {
            GatewayEvent::MessageUpdate(message) => Some(message),
            _ => None,
        })
        .await;
    assert_eq!(updated.pinned, Some(false));
    let (status, _) = session
        .call(Method::POST, &format!("/channels/{GENERAL}/pins/ack"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn search_indexing_then_results() {
    let session = Session::start("textchat").await;
    let query =
        json!({"content": "release", "channel_id": [GENERAL.to_string()], "hits_per_page": 25});
    let (status, body) = session
        .call(Method::POST, "/search/messages", Some(query.clone()))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({"indexing": true}));
    let first: SearchResponse = serde_json::from_value(body).unwrap();
    assert!(matches!(first, SearchResponse::Indexing));

    let (status, body) = session
        .call(Method::POST, "/search/messages", Some(query))
        .await;
    assert_eq!(status, StatusCode::OK);
    let SearchResponse::Results(results) = serde_json::from_value(body).unwrap() else {
        panic!("the second search answers");
    };
    assert!(results.total >= 4, "{}", results.total);
    assert_eq!(results.messages.len() as u32, results.total.min(25));
    assert!(results.messages.iter().all(|message| {
        message.channel_id == GENERAL && message.content.to_lowercase().contains("release")
    }));
    // Newest first, as the server sorts by default.
    assert!(
        results
            .messages
            .windows(2)
            .all(|pair| pair[0].id > pair[1].id)
    );
    assert_eq!(results.page, 1);

    // Another channel is indexed on its own first search.
    let (_, body) = session
        .call(
            Method::POST,
            "/search/messages",
            Some(json!({"content": "sun", "channel_id": [GROUP_DM.to_string()]})),
        )
        .await;
    assert_eq!(body, json!({"indexing": true}));
}

#[tokio::test]
async fn unfurl_update_after_link() {
    let mut session = Session::start("textchat").await;
    let started = Instant::now();
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/messages"),
            Some(json!({"content": "see https://example.com/notes for details", "nonce": "u1"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let sent: Message = serde_json::from_value(body).unwrap();
    assert!(sent.embeds.is_empty());
    let updated = session
        .next(|event| match event {
            GatewayEvent::MessageUpdate(message) if message.id == sent.id => Some(message),
            _ => None,
        })
        .await;
    assert!(started.elapsed() >= Duration::from_millis(900));
    // The whole message, as the server sends it after an unfurl.
    assert_eq!(updated.content.as_deref(), Some(sent.content.as_str()));
    let embeds = updated.embeds.expect("the update carries the embeds");
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].r#type, EmbedType::Link);
    assert_eq!(embeds[0].url.as_deref(), Some("https://example.com/notes"));
    // The history agrees.
    let stored = session.message(GENERAL, sent.id).await;
    assert_eq!(stored.embeds, embeds);
}

#[tokio::test]
async fn group_dm_recipient_events() {
    let mut session = Session::start("textchat").await;
    let path = format!("/channels/{GROUP_DM}/recipients/{LINUS}");
    let (status, body) = session.call(Method::PUT, &path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (channel, user) = session
        .next(|event| match event {
            GatewayEvent::ChannelRecipientAdd { channel_id, user } => Some((channel_id, user)),
            _ => None,
        })
        .await;
    assert_eq!((channel, user.id), (GROUP_DM, LINUS));
    let system = session
        .next(|event| match event {
            GatewayEvent::MessageCreate(message) if message.channel_id == GROUP_DM => Some(message),
            _ => None,
        })
        .await;
    assert_eq!(system.r#type, MessageType::RecipientAdd);
    assert_eq!(
        system
            .mentions
            .iter()
            .map(|user| user.id)
            .collect::<Vec<_>>(),
        [LINUS]
    );

    // Only friends can be added.
    let (status, body) = session
        .call(
            Method::PUT,
            &format!("/channels/{GROUP_DM}/recipients/{HEDY}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(codes(&body).0, "NOT_FRIENDS_WITH_USER");

    let (status, _) = session.call(Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (channel, user) = session
        .next(|event| match event {
            GatewayEvent::ChannelRecipientRemove { channel_id, user } => Some((channel_id, user)),
            _ => None,
        })
        .await;
    assert_eq!((channel, user.id), (GROUP_DM, LINUS));
    let system = session
        .next(|event| match event {
            GatewayEvent::MessageCreate(message) if message.channel_id == GROUP_DM => Some(message),
            _ => None,
        })
        .await;
    assert_eq!(system.r#type, MessageType::RecipientRemove);

    // Renaming is a channel update and a system message.
    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/channels/{GROUP_DM}"),
            Some(json!({"name": "Hiking crew"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let renamed = session
        .next(|event| match event {
            GatewayEvent::ChannelUpdate(channel) => Some(channel),
            _ => None,
        })
        .await;
    assert_eq!(renamed.name.as_deref(), Some("Hiking crew"));

    // A new group DM is announced with CHANNEL_CREATE.
    let (status, body) = session
        .call(
            Method::POST,
            "/users/@me/channels",
            Some(json!({"recipients": [ADA.to_string(), GRACE.to_string()]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let created: Channel = serde_json::from_value(body).unwrap();
    assert_eq!(created.r#type, ChannelType::GroupDm);
    assert_eq!(created.owner_id, Some(ME));
    let announced = session
        .next(|event| match event {
            GatewayEvent::ChannelCreate(channel) => Some(channel),
            _ => None,
        })
        .await;
    assert_eq!(announced.id, created.id);
    // It takes messages.
    let (status, _) = session
        .call(
            Method::POST,
            &format!("/channels/{}/messages", created.id),
            Some(json!({"content": "hello both", "nonce": "g"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn twemoji_svg_served() {
    let session = Session::start("textchat").await;
    let api = ApiClient::new(session.server.instance_url.clone(), Uuid::nil());
    let endpoints = api.discover().await.unwrap().endpoints;
    for base in [endpoints.static_cdn.as_str(), endpoints.media.as_str()] {
        let url = format!(
            "{}/emoji/1f469-200d-1f4bb.svg?v=2",
            base.trim_end_matches('/')
        );
        let (status, content_type, body) = session.media(&url).await;
        assert_eq!(status, StatusCode::OK, "{url}");
        assert_eq!(content_type, "image/svg+xml");
        let text = String::from_utf8(body).unwrap();
        assert!(text.starts_with("<svg"), "{text}");
        assert!(text.trim_end().ends_with("</svg>"));
    }
    let (status, _, _) = session
        .media(&format!("{}/emoji/not-hex.svg", endpoints.static_cdn))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // The other media the scenario points at: custom emoji, stickers, attachments, proxied
    // embed images.
    let decoder = |bytes: Vec<u8>| {
        image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(bytes)).unwrap()
    };
    let (status, content_type, body) = session
        .media(&format!(
            "{}/emojis/{EMOJI_ANIMATED}.webp?size=96&animated=true",
            endpoints.media
        ))
        .await;
    assert_eq!(
        (status, content_type.as_str()),
        (StatusCode::OK, "image/webp")
    );
    assert!(decoder(body).has_animation());
    let (_, _, body) = session
        .media(&format!(
            "{}/emojis/{EMOJI_ANIMATED}.webp?size=96",
            endpoints.media
        ))
        .await;
    assert!(!decoder(body).has_animation());
    let (status, _, body) = session
        .media(&format!(
            "{}/stickers/{STICKER_STILL}.webp?size=320",
            endpoints.media
        ))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!decoder(body).has_animation());
    // An animated sticker as the proxy sends one with a GIF original (#1513): a GIF whose
    // later frames are the rectangles that changed.
    let (status, content_type, body) = session
        .media(&format!(
            "{}/stickers/{STICKER_ANIMATED}.webp?size=320&animated=true",
            endpoints.media
        ))
        .await;
    assert_eq!(
        (status, content_type.as_str()),
        (StatusCode::OK, "image/gif")
    );
    let rects = gif_frame_rects(&body);
    let edge = u16::try_from(fluxer_devserver::images::STICKER_EDGE).unwrap();
    assert_eq!(rects.len(), fluxer_devserver::images::ANIMATION_FRAMES);
    assert_eq!(rects[0], (0, 0, edge, edge));
    assert!(
        rects[1..].iter().all(|&(left, top, width, height)| left > 0
            && top > 0
            && width < edge
            && height < edge),
        "{rects:?}"
    );
    let (_, _, body) = session
        .media(&format!(
            "{}/stickers/{STICKER_ANIMATED}.webp?size=320",
            endpoints.media
        ))
        .await;
    assert!(!decoder(body).has_animation());

    let files = session.message(GENERAL, FILES).await;
    for attachment in &files.attachments {
        let (status, content_type, body) = session.media(&attachment.url).await;
        assert_eq!(status, StatusCode::OK, "{}", attachment.url);
        assert_eq!(
            Some(content_type.as_str()),
            attachment.content_type.as_deref()
        );
        assert!(!body.is_empty());
    }
    let mosaic = session
        .messages(GENERAL, "limit=100")
        .await
        .into_iter()
        .find(|message| message.content == "4 images")
        .unwrap();
    for attachment in &mosaic.attachments {
        let (status, _, body) = session.media(&attachment.url).await;
        assert_eq!(status, StatusCode::OK);
        let picture = image::load_from_memory(&body).unwrap();
        let (width, height) = (attachment.width.unwrap(), attachment.height.unwrap());
        // Drawn smaller, with the attachment's aspect ratio.
        let ratio = f64::from(width) / f64::from(height);
        let drawn = f64::from(picture.width()) / f64::from(picture.height());
        assert!((ratio - drawn).abs() < 0.05, "{ratio} vs {drawn}");
    }
    let embeds = session
        .messages(GENERAL, "limit=100")
        .await
        .into_iter()
        .find(|message| message.embeds.len() > 3)
        .unwrap();
    let proxied = embeds
        .embeds
        .iter()
        .filter_map(|embed| embed.thumbnail.as_ref().or(embed.image.as_ref()))
        .filter_map(|media| media.proxy_url.clone())
        .next()
        .expect("an embed with a proxied image");
    assert!(proxied.contains("/media/external/"), "{proxied}");
    let (status, _, body) = session.media(&proxied).await;
    assert_eq!(status, StatusCode::OK);
    assert!(image::load_from_memory(&body).is_ok());
}

#[tokio::test]
async fn scenario_fixtures_parse_with_proto_types() {
    let session = Session::start("textchat").await;
    let ready = &session.ready;
    assert_eq!(ready.user.id, ME);
    let guild = &ready.guilds[0];
    assert_eq!(guild.id, GUILD);
    assert_eq!(guild.emojis.len(), 2);
    assert!(guild.emojis.iter().any(|emoji| emoji.animated));
    assert!(guild.emojis.iter().any(|emoji| !emoji.animated));
    assert_eq!(guild.stickers.len(), 2);
    // Only the active threads the user joined (Task 41): "Release checklist", the private
    // thread and three followed forum posts.
    let threads = guild.threads.as_ref().expect("threads are enabled");
    assert_eq!(threads.len(), 5);
    assert!(threads.iter().all(|thread| thread.member.is_some()));
    let group = ready
        .private_channels
        .iter()
        .find(|channel| channel.id == GROUP_DM)
        .unwrap();
    assert_eq!(group.r#type, ChannelType::GroupDm);
    assert_eq!(group.recipients.len(), 2);
    assert!(!group.nicks.is_empty());
    assert!(ready.relationships.len() >= 4);

    // The history holds every content kind, all readable as `Message`.
    let mut all: Vec<Message> = Vec::new();
    let mut before: Option<Snowflake> = None;
    loop {
        let query = before.map_or("limit=100".to_owned(), |id| {
            format!("limit=100&before={id}")
        });
        let page = session.messages(GENERAL, &query).await;
        let Some(last) = page.last() else { break };
        before = Some(last.id);
        all.extend(page);
    }
    let images = |message: &Message| {
        message
            .attachments
            .iter()
            .filter(|attachment| {
                attachment
                    .content_type
                    .as_deref()
                    .is_some_and(|t| t.starts_with("image/"))
            })
            .count()
    };
    for count in 1..=10 {
        assert!(
            all.iter()
                .any(|message| message.attachments.len() == count && images(message) == count),
            "no mosaic of {count}"
        );
    }
    let attachments: Vec<_> = all
        .iter()
        .flat_map(|message| &message.attachments)
        .collect();
    let typed = |prefix: &str| {
        attachments.iter().any(|attachment| {
            attachment
                .content_type
                .as_deref()
                .is_some_and(|t| t.starts_with(prefix))
        })
    };
    assert!(typed("video/") && typed("audio/") && typed("application/") && typed("text/"));
    assert!(attachments.iter().any(|attachment| attachment.is_spoiler()));
    assert!(
        attachments
            .iter()
            .any(|attachment| attachment.description.is_some())
    );
    assert!(attachments.iter().any(|attachment| attachment.expired));
    let embed_types: Vec<EmbedType> = all
        .iter()
        .flat_map(|message| &message.embeds)
        .map(|embed| embed.r#type.clone())
        .collect();
    for wanted in [
        EmbedType::Rich,
        EmbedType::Article,
        EmbedType::Video,
        EmbedType::Gifv,
        EmbedType::Image,
        EmbedType::Link,
    ] {
        assert!(embed_types.contains(&wanted), "no {wanted:?} embed");
    }
    assert!(all.iter().any(|message| !message.sticker_items.is_empty()));
    assert!(
        all.iter()
            .any(|message| !message.message_snapshots.is_empty())
    );
    assert!(
        all.iter()
            .any(|message| matches!(message.referenced_message, Some(Some(_))))
    );
    assert!(
        all.iter()
            .any(|message| matches!(message.referenced_message, Some(None)))
    );
    assert!(
        all.iter()
            .any(|message| message.r#type == MessageType::ChannelPinnedMessage)
    );
    assert!(
        all.iter()
            .any(|message| message.r#type == MessageType::UserJoin)
    );
    assert!(
        all.iter()
            .any(|message| message.r#type == MessageType::ThreadCreated)
    );
    assert!(all.iter().any(|message| message.thread.is_some()));
    assert!(all.iter().any(|message| message.reactions.len() >= 4));
    // Generated chatter first, then the showcase.
    assert!(all.len() > 80, "{}", all.len());

    // The other chat endpoints answer with the types the client reads.
    let pins: PinsPage = session
        .get(&format!("/channels/{GENERAL}/messages/pins"))
        .await;
    assert_eq!(pins.items.len(), 1);
    let saved: Vec<SavedMessage> = session.get("/users/@me/saved-messages").await;
    assert_eq!(saved.len(), 2);
    assert!(saved.iter().all(|entry| entry.message.is_some()));
    let mentions: Vec<Message> = session.get("/users/@me/mentions?limit=25").await;
    assert!(mentions.iter().any(|message| message.id == RELEASE));
    let memes: Vec<FavoriteMeme> = session.get("/users/@me/memes").await;
    assert!(!memes.is_empty());
    assert!(memes.iter().all(|meme| meme.user_id == ME));
    let relationships: Vec<Relationship> = session.get("/users/@me/relationships").await;
    assert!(
        relationships
            .iter()
            .all(|relationship| relationship.user.is_some())
    );
    let emojis: Vec<GuildEmoji> = session.get(&format!("/guilds/{GUILD}/emojis")).await;
    assert_eq!(emojis.len(), 2);
    let stickers: Vec<GuildSticker> = session.get(&format!("/guilds/{GUILD}/stickers")).await;
    assert_eq!(stickers.len(), 2);
    let featured: GifFeatured = session.get("/gifs/featured?locale=en-US").await;
    assert!(!featured.gifs.is_empty());
    let found: Vec<fluxer_proto::models::Gif> =
        session.get("/gifs/search?q=cat&locale=en-US").await;
    assert!(!found.is_empty());
    let active: Value = session
        .get(&format!("/guilds/{GUILD}/threads/active"))
        .await;
    let active: Vec<Channel> = serde_json::from_value(active["threads"].clone()).unwrap();
    assert!(
        active
            .iter()
            .all(|thread| !thread.thread_metadata.as_ref().unwrap().archived),
        "the archived thread is not active"
    );
    assert!(!active.iter().any(|thread| thread.id == OLD_BIKESHED));
}

#[tokio::test]
async fn edit_delete_save_and_thread_endpoints() {
    let mut session = Session::start("textchat").await;
    let (_, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/messages"),
            Some(json!({"content": "typo hre", "nonce": "e1"})),
        )
        .await;
    let sent: Message = serde_json::from_value(body).unwrap();

    // Edits: the author changes the content; others may only suppress embeds.
    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/channels/{GENERAL}/messages/{}", sent.id),
            Some(json!({"content": "typo here"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let edited: Message = serde_json::from_value(body).unwrap();
    assert_eq!(edited.content, "typo here");
    assert!(edited.edited_timestamp.is_some());
    session
        .next(|event| match event {
            GatewayEvent::MessageUpdate(message) if message.id == sent.id => Some(()),
            _ => None,
        })
        .await;
    let (status, body) = session
        .call(
            Method::PATCH,
            &format!("/channels/{GENERAL}/messages/{RELEASE}"),
            Some(json!({"content": "not mine"})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(codes(&body).0, "CANNOT_EDIT_OTHER_USER_MESSAGE");

    // Bookmarks.
    let (status, _) = session
        .call(
            Method::POST,
            "/users/@me/saved-messages",
            Some(json!({"channel_id": GENERAL.to_string(), "message_id": sent.id.to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    session
        .next(|event| match event {
            GatewayEvent::SavedMessageCreate(saved) if saved.message_id == sent.id => Some(()),
            _ => None,
        })
        .await;
    for (message, query, saved) in [
        (sent.id, "?with_saved=true", json!(true)),
        (FILES, "?with_saved=true", json!(false)),
        (sent.id, "", Value::Null),
    ] {
        let (status, body) = session
            .call(
                Method::GET,
                &format!("/channels/{GENERAL}/messages/{message}{query}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["saved"], saved, "{message}{query}");
    }
    let (status, _) = session
        .call(
            Method::DELETE,
            &format!("/users/@me/saved-messages/{}", sent.id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    session
        .next(|event| matches!(event, GatewayEvent::SavedMessageDelete { .. }).then_some(()))
        .await;

    // A thread from the message.
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/messages/{}/threads", sent.id),
            Some(json!({"name": "Typos", "auto_archive_duration": 1440})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let thread: Channel = serde_json::from_value(body).unwrap();
    assert_eq!(thread.parent_id, Some(GENERAL));
    session
        .next(|event| match event {
            GatewayEvent::ThreadCreate(created) if created.id == thread.id => Some(()),
            _ => None,
        })
        .await;
    let (status, _) = session
        .call(
            Method::POST,
            &format!("/channels/{}/messages", thread.id),
            Some(json!({"content": "in the thread", "nonce": "t"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // Deleting is echoed; the message is gone from the history.
    let (status, _) = session
        .call(
            Method::DELETE,
            &format!("/channels/{GENERAL}/messages/{}", sent.id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    session
        .next(|event| match event {
            GatewayEvent::MessageDelete { id, .. } if id == sent.id => Some(()),
            _ => None,
        })
        .await;
    assert!(
        !session
            .messages(GENERAL, "limit=5")
            .await
            .iter()
            .any(|message| message.id == sent.id)
    );

    // Settings changes come back as USER_SETTINGS_UPDATE.
    let (status, body) = session
        .call(
            Method::PATCH,
            "/users/@me/settings",
            Some(json!({"render_embeds": false})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["render_embeds"], false);
    session
        .next(|event| matches!(event, GatewayEvent::UserSettingsUpdate(_)).then_some(()))
        .await;
}

#[tokio::test]
async fn replies_forwards_stickers_and_saved_media() {
    let mut session = Session::start("textchat").await;
    let send = |body: Value| {
        let session = &session;
        async move {
            let (status, body) = session
                .call(
                    Method::POST,
                    &format!("/channels/{GENERAL}/messages"),
                    Some(body),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
            serde_json::from_value::<Message>(body).unwrap()
        }
    };

    // A reply mentions the target's author unless told not to.
    let reply = send(json!({
        "content": "agreed",
        "nonce": "r1",
        "message_reference": {"message_id": RELEASE.to_string(), "channel_id": GENERAL.to_string(), "type": 0},
    }))
    .await;
    assert_eq!(reply.r#type, MessageType::Reply);
    assert!(matches!(&reply.referenced_message, Some(Some(target)) if target.id == RELEASE));
    assert!(reply.mentions.iter().any(|user| user.id == ADA));
    let quiet = send(json!({
        "content": "quietly",
        "nonce": "r2",
        "message_reference": {"message_id": RELEASE.to_string(), "channel_id": GENERAL.to_string(), "type": 0},
        "allowed_mentions": {"replied_user": false},
    }))
    .await;
    assert!(quiet.mentions.is_empty());

    // A forward copies the message into a snapshot, into another channel.
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GROUP_DM}/messages"),
            Some(json!({
                "nonce": "f1",
                "message_reference": {"message_id": RELEASE.to_string(), "channel_id": GENERAL.to_string(), "guild_id": GUILD.to_string(), "type": 1},
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let forward: Message = serde_json::from_value(body).unwrap();
    assert_eq!(forward.message_snapshots.len(), 1);
    assert!(
        forward.message_snapshots[0]
            .content
            .starts_with("Release checklist")
    );

    // A sticker alone is a message; three at most.
    let sticker = send(json!({"nonce": "s1", "sticker_ids": [STICKER_STILL.to_string()]})).await;
    assert_eq!(sticker.sticker_items.len(), 1);
    assert_eq!(sticker.sticker_items[0].id, STICKER_STILL);

    // Saved media goes out as an attachment.
    let memes: Vec<FavoriteMeme> = session.get("/users/@me/memes").await;
    let meme = send(json!({"nonce": "m1", "favorite_meme_id": memes[0].id.to_string()})).await;
    assert_eq!(meme.attachments.len(), 1);

    // Saving media from a message, and removing it again.
    let files = session.message(GENERAL, FILES).await;
    let (status, body) = session
        .call(
            Method::POST,
            &format!("/channels/{GENERAL}/messages/{FILES}/memes"),
            Some(json!({"name": "notes", "attachment_id": files.attachments[0].id.to_string()})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let saved: FavoriteMeme = serde_json::from_value(body).unwrap();
    session
        .next(|event| match event {
            GatewayEvent::FavoriteMemeCreate(created) if created.id == saved.id => Some(()),
            _ => None,
        })
        .await;
    let (status, _) = session
        .call(
            Method::DELETE,
            &format!("/users/@me/memes/{}", saved.id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Guild channel settings are not served; reactions can be cleared by a moderator.
    let (status, _) = session
        .call(
            Method::PATCH,
            &format!("/channels/{GENERAL}"),
            Some(json!({"name": "x"})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = session
        .call(
            Method::DELETE,
            &format!("/channels/{GENERAL}/messages/{REACT}/reactions"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    session
        .next(|event| matches!(event, GatewayEvent::ReactionRemoveAll { .. }).then_some(()))
        .await;
    assert!(session.message(GENERAL, REACT).await.reactions.is_empty());

    // Joining and leaving the archived thread.
    let thread = OLD_BIKESHED;
    let (status, _) = session
        .call(
            Method::PUT,
            &format!("/channels/{thread}/thread-members/@me"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    session
        .next(|event| matches!(event, GatewayEvent::ThreadMemberUpdate(_)).then_some(()))
        .await;
    let (status, _) = session
        .call(
            Method::DELETE,
            &format!("/channels/{thread}/thread-members/@me"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    session
        .next(|event| matches!(event, GatewayEvent::ThreadMembersUpdate(_)).then_some(()))
        .await;
}

/// `POST /users/@me/preload-messages` (#1259), as the fork answers it
/// (`UserChannelService.ts:257-290`): the newest message of each DM and group DM asked for
/// (`null` for one without), nothing for a guild channel, `null` for a channel that does not
/// exist; more than 100 ids are refused; a token is needed.
#[tokio::test]
async fn preload_messages_answers_the_newest_message_of_each_dm() {
    let session = Session::start("textchat").await;
    let private: Vec<Snowflake> = session
        .ready
        .private_channels
        .iter()
        .filter(|channel| matches!(channel.r#type, ChannelType::Dm | ChannelType::GroupDm))
        .map(|channel| channel.id)
        .collect();
    assert!(private.len() >= 2, "{private:?}");
    let unknown = Snowflake(1_999_999_999_999_999_999);
    let mut asked = private.clone();
    asked.extend([GENERAL, unknown]);
    let (status, body) = session
        .call(
            Method::POST,
            "/users/@me/preload-messages",
            Some(json!({"channels": asked})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let answer: fluxer_proto::models::PreloadedMessages =
        serde_json::from_value(body.clone()).expect("the client reads the answer");
    for channel in &private {
        let newest = session
            .messages(*channel, "limit=1")
            .await
            .into_iter()
            .next();
        assert_eq!(answer.0.get(channel), Some(&newest), "{channel}");
    }
    assert!(
        answer.0.values().any(Option::is_some),
        "a DM of the scenario has messages"
    );
    assert!(
        !answer.0.contains_key(&GENERAL),
        "a guild channel is left out"
    );
    assert_eq!(answer.0.get(&unknown), Some(&None));

    let too_many: Vec<String> = (1..=101u64).map(|id| id.to_string()).collect();
    let (status, body) = session
        .call(
            Method::POST,
            "/users/@me/preload-messages",
            Some(json!({"channels": too_many})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["code"], "INVALID_FORM_BODY");

    let anonymous = session
        .http
        .post(session.url("/users/@me/preload-messages"))
        .json(&json!({"channels": private}))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
}

/// The rectangle (left, top, width, height) of each frame of a GIF, from its image
/// descriptors (GIF89a: blocks after the screen descriptor and its colour table).
fn gif_frame_rects(gif: &[u8]) -> Vec<(u16, u16, u16, u16)> {
    let word = |at: usize| u16::from_le_bytes([gif[at], gif[at + 1]]);
    let table = |flags: u8| {
        if flags & 0x80 != 0 {
            3 << ((flags & 7) + 1)
        } else {
            0
        }
    };
    // Data sub-blocks from `at` to their terminator; the position after it.
    let skip_blocks = |mut at: usize| {
        while gif[at] != 0 {
            at += usize::from(gif[at]) + 1;
        }
        at + 1
    };
    assert_eq!(&gif[..3], b"GIF");
    let mut at = 13 + table(gif[10]);
    let mut rects = Vec::new();
    loop {
        match gif[at] {
            0x21 => at = skip_blocks(at + 2),
            0x2c => {
                rects.push((word(at + 1), word(at + 3), word(at + 5), word(at + 7)));
                at = skip_blocks(at + 10 + table(gif[at + 9]) + 1);
            }
            0x3b => return rects,
            other => panic!("unexpected GIF block {other:#x} at {at}"),
        }
    }
}

/// `tts` is kept only where the sender has `SEND_TTS_MESSAGES` (read aloud, spec §3.2): in
/// Forked no role grants it, so the flag is dropped and the text stays; a group DM has no
/// permissions, so it is kept.
#[tokio::test]
async fn tts_kept_only_with_permission() {
    let session = Session::start("textchat").await;
    for (channel, kept) in [(GENERAL, false), (GROUP_DM, true)] {
        let (status, body) = session
            .call(
                Method::POST,
                &format!("/channels/{channel}/messages"),
                Some(json!({ "content": "read this", "tts": true, "nonce": "1" })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["content"], "read this");
        assert_eq!(
            body["tts"].as_bool() == Some(true),
            kept,
            "{channel}: {body}"
        );
        let stored = session
            .message(
                channel,
                Snowflake(body["id"].as_str().unwrap().parse().unwrap()),
            )
            .await;
        assert_eq!(stored.tts, kept, "{channel}");
    }
}

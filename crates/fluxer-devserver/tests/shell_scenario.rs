//! The `shell` scenario (`fixtures/scenarios/shell.toml`; Desktop shell plan, Task 41): what the
//! desktop shell's acceptance run needs from a server. READY with two communities and a DM; a
//! voice channel with three others, one of them speaking on a script; a mention, an unread
//! message, an incoming friend request and an incoming call at fixed offsets; an invite that
//! resolves; `afk_timeout` through `PATCH /users/@me/settings` and `mention_flags` through
//! `PATCH /users/@me`, validated as the server's schemas do. REST goes through plain `reqwest`
//! with the demo token where `fluxer-api` has no call; events come through the real gateway
//! client. Nothing here leaves the loopback interface.

use std::path::PathBuf;
use std::time::Duration;

use fluxer_api::ApiClient;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, VoiceStep};
use fluxer_gateway::{Compression, Connection, ConnectionEvent, GatewayMachine};
use fluxer_proto::gateway::ClientProperties;
use fluxer_proto::models::{InviteType, RelationshipType, UserSettings};
use fluxer_proto::{
    ChannelType, GatewayEvent, LoginRequest, LoginResponse, ReadyPayload, Snowflake, UserPrivate,
};
use reqwest::header::AUTHORIZATION;
use reqwest::{Method, StatusCode};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

/// The signed-in user (charlie) and the others the scenario names.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_006);
/// "Forked", in READY, and the second community, created 300 ms after it.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const SECOND_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_393);
/// `#general` of Forked, where grace mentions the user.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// `#lounge` of the second community, where ada posts the unread message.
const LOUNGE: Snowflake = Snowflake(1_554_247_000_000_000_001);
/// The voice channel Hangout of Forked.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The DM with ada, where she calls.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The invite that resolves (the link test opens `fluxer://invite/lounge`).
const INVITE: &str = "lounge";
/// Generous: the whole timeline plays in under 7 s.
const STEP: Duration = Duration::from_secs(20);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// A signed-in session on a fresh `shell` server: the API client, REST with the token, and
/// the gateway after READY.
struct Session {
    server: DevServer,
    api: ApiClient,
    http: reqwest::Client,
    token: String,
    gateway: Connection,
    ready: Box<ReadyPayload>,
}

impl Session {
    async fn start() -> Self {
        let server = DevServer::spawn(&fixtures(), "shell");
        let anonymous = ApiClient::new(server.instance_url.clone(), Uuid::nil());
        let response = anonymous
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
        let gateway_url =
            Url::parse(&anonymous.discover().await.unwrap().endpoints.gateway).unwrap();
        let machine = GatewayMachine::new(
            SecretString::from(token.clone()),
            ClientProperties::default(),
        )
        .with_seed(41)
        .with_compression(Compression::None);
        let mut gateway = Connection::connect(gateway_url, machine).await.unwrap();
        let ready = loop {
            if let GatewayEvent::Ready(ready) = next_dispatch(&mut gateway).await {
                break ready;
            }
        };
        Self {
            api: anonymous.with_token(SecretString::from(token.clone())),
            server,
            http: reqwest::Client::new(),
            token,
            gateway,
            ready,
        }
    }

    /// A JSON call: the status and the body (`Null` when empty).
    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut request = self
            .http
            .request(method, format!("{}api/v1{path}", self.server.instance_url))
            .header(AUTHORIZATION, &self.token);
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

/// The field error of a 400 `INVALID_FORM_BODY`: its path and code.
fn field_error(body: &Value) -> (&str, &str) {
    assert_eq!(body["code"], "INVALID_FORM_BODY", "{body}");
    let error = &body["errors"][0];
    (
        error["path"].as_str().unwrap_or_default(),
        error["code"].as_str().unwrap_or_default(),
    )
}

#[tokio::test]
async fn scenario_parses_with_proto_types() {
    // Every fixture of the scenario is checked against the proto types when it loads.
    let server = DevServer::try_spawn(&fixtures(), "shell");
    assert!(server.is_ok(), "{:?}", server.err());
    drop(server);

    let mut session = Session::start().await;
    let ready = session.ready.clone();
    assert_eq!(ready.user.id, ME);

    // Two communities: Forked in READY, the second one arriving as GUILD_CREATE.
    assert!(ready.guilds.iter().any(|guild| guild.id == FORKED));
    assert!(ready.guilds.iter().any(|guild| guild.id == SECOND_GUILD));
    let created = session
        .next(|event| match event {
            GatewayEvent::GuildCreate(guild) if guild.id == SECOND_GUILD => Some(guild),
            _ => None,
        })
        .await;
    assert!(created.channels.iter().any(|channel| channel.id == LOUNGE));

    // A DM with ada.
    let dm = ready
        .private_channels
        .iter()
        .find(|channel| channel.id == DM)
        .expect("the DM with ada");
    assert_eq!(dm.r#type, ChannelType::Dm);

    // Hangout holds three others and not the user.
    let forked = ready
        .guilds
        .iter()
        .find(|guild| guild.id == FORKED)
        .unwrap();
    let mut in_hangout: Vec<Snowflake> = forked
        .voice_states
        .iter()
        .filter(|state| state.channel_id == Some(HANGOUT))
        .map(|state| state.user_id)
        .collect();
    in_hangout.sort_unstable();
    in_hangout.dedup();
    assert_eq!(in_hangout.len(), 3, "{in_hangout:?}");
    assert!(!in_hangout.contains(&ME));
    assert!(in_hangout.contains(&ADA));

    // No incoming request yet: it comes on the timeline.
    assert!(
        !ready
            .relationships
            .iter()
            .any(|relationship| relationship.r#type == RelationshipType::IncomingRequest)
    );
}

#[tokio::test]
async fn scripted_events_arrive_in_order() {
    let mut session = Session::start().await;
    // ada speaks on a script, again and again, while the user is around.
    let mut voice = session.server.voice_script().subscribe();

    #[derive(Debug, PartialEq)]
    enum Seen {
        Mention,
        Unread,
        FriendRequest,
        Call,
    }
    let mut seen = Vec::new();
    while seen.len() < 4 {
        let next = session
            .next(|event| match event {
                GatewayEvent::MessageCreate(message)
                    if message.channel_id == GENERAL
                        && message.mentions.iter().any(|user| user.id == ME) =>
                {
                    assert_eq!(message.author.id, GRACE);
                    Some(Seen::Mention)
                }
                GatewayEvent::MessageCreate(message) if message.channel_id == LOUNGE => {
                    assert!(message.mentions.is_empty());
                    assert!(!message.mention_everyone);
                    Some(Seen::Unread)
                }
                GatewayEvent::RelationshipAdd(relationship) => {
                    assert_eq!(relationship.id, HEDY);
                    assert_eq!(relationship.r#type, RelationshipType::IncomingRequest);
                    assert_eq!(relationship.user.map(|user| user.id), Some(HEDY));
                    Some(Seen::FriendRequest)
                }
                GatewayEvent::CallCreate(call) if call.channel_id == DM => {
                    assert!(call.ringing.contains(&ME));
                    assert!(call.voice_states.iter().any(|state| state.user_id == ADA));
                    Some(Seen::Call)
                }
                _ => None,
            })
            .await;
        seen.push(next);
    }
    assert_eq!(
        seen,
        [Seen::Mention, Seen::Unread, Seen::FriendRequest, Seen::Call]
    );

    // The speaking script repeats: ada starts speaking again within one period.
    let deadline = tokio::time::Instant::now() + STEP;
    loop {
        let step = tokio::time::timeout_at(deadline, voice.recv())
            .await
            .expect("ada did not speak again")
            .unwrap();
        if let VoiceStep::Speak {
            user_id,
            speaking: true,
            ..
        } = step
        {
            assert_eq!(user_id, ADA);
            break;
        }
    }
}

/// A scripted friend request is kept by the server as the gateway plays it, so ignoring it
/// (and accepting the next one) is not refused (#948).
#[tokio::test]
async fn scripted_friend_request_can_be_ignored_and_accepted() {
    let mut session = Session::start().await;
    let path = format!("/users/@me/relationships/{HEDY}");
    session
        .next(|event| match event {
            GatewayEvent::RelationshipAdd(relationship) if relationship.id == HEDY => Some(()),
            _ => None,
        })
        .await;
    let (status, listed) = session
        .call(Method::GET, "/users/@me/relationships", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let kept = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|relationship| relationship["id"] == HEDY.to_string())
        .unwrap_or_else(|| panic!("hedy's request is not listed: {listed}"));
    assert_eq!(kept["type"], 3);
    assert_eq!(kept["user"]["username"], "hedy");

    let (status, body) = session.call(Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    session
        .next(|event| match event {
            GatewayEvent::RelationshipRemove { id, .. } if id == HEDY => Some(()),
            _ => None,
        })
        .await;

    // On a fresh server, accepting the scripted request makes hedy a friend.
    let mut again = Session::start().await;
    again
        .next(|event| match event {
            GatewayEvent::RelationshipAdd(relationship) if relationship.id == HEDY => Some(()),
            _ => None,
        })
        .await;
    let (status, body) = again.call(Method::PUT, &path, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["type"], 1);
}

#[tokio::test]
async fn invite_resolves() {
    let session = Session::start().await;
    let invite = session.api.invite(INVITE).await.unwrap();
    assert_eq!(invite.code, INVITE);
    assert_eq!(invite.r#type, InviteType::Guild);
    let guild = invite
        .guild
        .expect("a community invite names its community");
    assert!(
        !session
            .ready
            .guilds
            .iter()
            .any(|known| known.id == guild.id),
        "the invite joins a community the user is not in yet"
    );
    assert_eq!(invite.inviter.map(|user| user.id), Some(ADA));

    let (status, body) = session.call(Method::GET, "/invites/nope", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "UNKNOWN_INVITE");
}

#[tokio::test]
async fn settings_patch_echoes() {
    let mut session = Session::start().await;

    // `afk_timeout` (`UserSettingsUpdateRequest`: an integer, 60–600).
    let (status, body) = session
        .call(
            Method::PATCH,
            "/users/@me/settings",
            Some(json!({"afk_timeout": 120})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["afk_timeout"], 120);
    assert_eq!(UserSettings::from(body).afk_timeout(), 120);
    let echoed = session
        .next(|event| match event {
            GatewayEvent::UserSettingsUpdate(settings) => Some(settings),
            _ => None,
        })
        .await;
    assert_eq!(echoed.afk_timeout(), 120);
    for refused in [json!(59), json!(601), json!(90.5), json!("120")] {
        let (status, body) = session
            .call(
                Method::PATCH,
                "/users/@me/settings",
                Some(json!({"afk_timeout": refused})),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert_eq!(field_error(&body), ("afk_timeout", "INVALID_FORMAT"));
    }
    let (_, settings) = session.call(Method::GET, "/users/@me/settings", None).await;
    assert_eq!(
        settings["afk_timeout"], 120,
        "a refused patch changes nothing"
    );

    // `mention_flags` (`UserUpdateRequest`, `PATCH /users/@me`: 0, 1, 2, 5 or 6).
    let (status, body) = session
        .call(
            Method::PATCH,
            "/users/@me",
            Some(json!({"mention_flags": 6})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["mention_flags"], 2);
    assert_eq!(body["mention_reply_flags"], 6);
    let user: UserPrivate = serde_json::from_value(body).unwrap();
    assert_eq!(user.id, ME);
    let updated = session
        .next(|event| match event {
            GatewayEvent::UserUpdate(user) => Some(user),
            _ => None,
        })
        .await;
    assert_eq!(updated.id, ME);
    assert_eq!(updated.mention_reply().bits(), 6);
    let (_, me) = session.call(Method::GET, "/users/@me", None).await;
    assert_eq!(me["mention_flags"], 2);
    assert_eq!(me["mention_reply_flags"], 6);
    for refused in [
        json!(3),
        json!(4),
        json!(7),
        json!(8),
        json!(-1),
        json!("2"),
    ] {
        let (status, body) = session
            .call(
                Method::PATCH,
                "/users/@me",
                Some(json!({"mention_flags": refused})),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert_eq!(field_error(&body), ("mention_flags", "INVALID_FORMAT"));
    }
    // Back to "no preference": the server omits both fields (`mapUserToPartialResponse`).
    let (status, body) = session
        .call(
            Method::PATCH,
            "/users/@me",
            Some(json!({"mention_flags": 0})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.get("mention_flags").is_none(), "{body}");
    assert!(body.get("mention_reply_flags").is_none(), "{body}");
}

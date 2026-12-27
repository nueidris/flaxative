//! The community profile on the devserver (Community profiles plan, Task 3; spec §3.5, §9.4):
//! `PATCH /guilds/{g}/members/@me` with the profile members, the profile answer and the media
//! routes that reflect it, the events it causes and the `[community_profile]` scenarios.
//! Requests are plain `reqwest` calls so that every refusal's code and path can be checked;
//! events come through the real gateway client. Nothing leaves the loopback interface.

use std::path::PathBuf;
use std::time::Duration;

use fluxer_api::ApiClient;
use fluxer_devserver::images::{Kind, encode, frames};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer};
use fluxer_gateway::{Compression, Connection, ConnectionEvent, GatewayMachine};
use fluxer_proto::gateway::ClientProperties;
use fluxer_proto::limits::FEATURE_PER_GUILD_PROFILES;
use fluxer_proto::{
    GatewayEvent, GuildMember, LoginRequest, LoginResponse, MEMBER_AVATAR_UNSET,
    MEMBER_BANNER_UNSET, Snowflake,
};
use reqwest::header::AUTHORIZATION;
use reqwest::{Method, StatusCode};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

/// The signed-in user (charlie) and the two communities of the scenario.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// Where the user may change their nickname.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Where they may not.
const BIG: Snowflake = Snowflake(1_554_245_914_976_059_400);
const STEP: Duration = Duration::from_secs(20);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

struct Session {
    server: DevServer,
    http: reqwest::Client,
    token: String,
    gateway: Connection,
}

impl Session {
    async fn start(scenario: &str) -> Self {
        let server = DevServer::spawn(&fixtures(), scenario);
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
        .with_seed(7)
        .with_compression(Compression::None);
        let mut gateway = Connection::connect(gateway_url, machine).await.unwrap();
        loop {
            if let GatewayEvent::Ready(_) = next_dispatch(&mut gateway).await {
                break;
            }
        }
        Self {
            server,
            http: reqwest::Client::new(),
            token,
            gateway,
        }
    }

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

    /// `PATCH /guilds/{guild}/members/@me`.
    async fn patch(&self, guild: Snowflake, body: Value) -> (StatusCode, Value) {
        self.call(
            Method::PATCH,
            &format!("/guilds/{guild}/members/@me"),
            Some(body),
        )
        .await
    }

    /// A patch that must pass: the member answer.
    async fn save(&self, guild: Snowflake, body: Value) -> Value {
        let (status, answer) = self.patch(guild, body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        // The answer is a member, with its full user.
        let member: GuildMember = serde_json::from_value(answer.clone()).unwrap();
        assert_eq!(member.user.id(), ME);
        answer
    }

    /// `GET /users/{me}/profile?guild_id=`.
    async fn profile(&self, guild: Snowflake) -> Value {
        let (status, body) = self
            .call(
                Method::GET,
                &format!("/users/{ME}/profile?guild_id={guild}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn well_known(&self) -> Value {
        let response = self
            .http
            .get(format!(
                "{}api/.well-known/fluxer",
                self.server.instance_url
            ))
            .send()
            .await
            .unwrap();
        response.json().await.unwrap()
    }

    /// `GET /media/{path}`: the status, the content type and the bytes.
    async fn media(&self, path: &str) -> (StatusCode, String, Vec<u8>) {
        let response = self
            .http
            .get(format!("{}media/{path}", self.server.instance_url))
            .send()
            .await
            .unwrap();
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

    /// The next `GUILD_MEMBER_UPDATE` of the user.
    async fn member_update(&mut self) -> (Snowflake, Box<GuildMember>) {
        let deadline = tokio::time::Instant::now() + STEP;
        loop {
            let event = tokio::time::timeout_at(deadline, next_dispatch(&mut self.gateway))
                .await
                .expect("no GUILD_MEMBER_UPDATE in time");
            if let GatewayEvent::GuildMemberUpdate { guild_id, member } = event
                && member.user.id() == ME
            {
                return (guild_id, member);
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
fn field_error(body: &Value) -> (String, String) {
    assert_eq!(body["code"], "INVALID_FORM_BODY", "{body}");
    let error = &body["errors"][0];
    (
        error["path"].as_str().unwrap_or_default().to_owned(),
        error["code"].as_str().unwrap_or_default().to_owned(),
    )
}

fn refused_on(body: &Value, path: &str, code: &str) {
    assert_eq!(
        field_error(body),
        (path.to_owned(), code.to_owned()),
        "{body}"
    );
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[((n >> shift) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A picture of `seed` in `content_type`, as a `data:` URI, and its bytes.
fn picture(seed: &str, content_type: &str) -> (String, Vec<u8>) {
    let image = frames(Kind::Avatar, seed, false).remove(0);
    let (written, bytes) = encode(&image, content_type);
    (format!("data:{written};base64,{}", base64(&bytes)), bytes)
}

/// The shared image helper's hash (`admin.rs`): FNV-1a of the bytes, `a_` for a GIF.
fn helper_hash(bytes: &[u8], gif: bool) -> String {
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{}{hash:016x}", if gif { "a_" } else { "" })
}

/// The profile answer's member and member profile agree with a member answer.
async fn assert_profile_agrees(session: &Session, guild: Snowflake, member: &Value) {
    let profile = session.profile(guild).await;
    for key in ["nick", "avatar", "banner", "accent_color", "profile_flags"] {
        assert_eq!(
            profile["guild_member"].get(key).unwrap_or(&Value::Null),
            member.get(key).unwrap_or(&Value::Null),
            "{key}: {profile}"
        );
    }
    for key in ["banner", "accent_color"] {
        assert_eq!(
            profile["guild_member_profile"][key],
            *member.get(key).unwrap_or(&Value::Null),
            "{key}: {profile}"
        );
    }
}

#[tokio::test]
async fn sets_and_clears_every_member() {
    let session = Session::start("community_profile").await;
    let member = session
        .save(
            FORKED,
            json!({
                "nick": "Chuck",
                "pronouns": "they/them",
                "bio": "Here for the voice channels.",
                "accent_color": 0x00ab_cdef,
            }),
        )
        .await;
    assert_eq!(member["nick"], "Chuck");
    assert_eq!(member["accent_color"], 0x00ab_cdef);
    assert_profile_agrees(&session, FORKED, &member).await;
    let profile = session.profile(FORKED).await;
    assert_eq!(profile["guild_member_profile"]["pronouns"], "they/them");
    assert_eq!(
        profile["guild_member_profile"]["bio"],
        "Here for the voice channels."
    );
    // The other community is untouched.
    let other = session.profile(BIG).await;
    assert_eq!(other["guild_member_profile"]["bio"], Value::Null);
    assert_eq!(other["guild_member"].get("nick"), None);

    for key in ["nick", "pronouns", "bio", "accent_color"] {
        let member = session.save(FORKED, json!({ key: null })).await;
        assert_eq!(
            member.get(key).unwrap_or(&Value::Null),
            &Value::Null,
            "{key}"
        );
        assert_profile_agrees(&session, FORKED, &member).await;
        let profile = session.profile(FORKED).await;
        if matches!(key, "bio" | "pronouns") {
            assert_eq!(profile["guild_member_profile"][key], Value::Null, "{key}");
        }
    }
    // A blank nickname is `null`.
    session.save(FORKED, json!({"nick": "Again"})).await;
    let member = session.save(FORKED, json!({"nick": "   "})).await;
    assert_eq!(member["nick"], Value::Null);
}

#[tokio::test]
async fn schema_limits() {
    let session = Session::start("community_profile").await;
    let cases = [
        (
            json!({"nick": "n".repeat(33)}),
            "nick",
            "STRING_LENGTH_INVALID",
        ),
        (
            json!({"pronouns": "p".repeat(41)}),
            "pronouns",
            "STRING_LENGTH_INVALID",
        ),
        // 321 UTF-16 units: an emoji counts two.
        (
            json!({"bio": format!("{}b", "😀".repeat(160))}),
            "bio",
            "STRING_LENGTH_INVALID",
        ),
        (
            json!({"accent_color": 0x0100_0000}),
            "accent_color",
            "COLOR_VALUE_TOO_HIGH",
        ),
        (
            json!({"accent_color": -1}),
            "accent_color",
            "COLOR_VALUE_TOO_LOW",
        ),
        (
            json!({"profile_flags": "3"}),
            "profile_flags",
            "INVALID_FORMAT",
        ),
        (json!({"bio": 5}), "bio", "INVALID_FORMAT"),
    ];
    for (body, path, code) in cases {
        let (status, answer) = session.patch(FORKED, body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        refused_on(&answer, path, code);
    }
    // At the limits, everything passes.
    session
        .save(
            FORKED,
            json!({
                "nick": "n".repeat(32),
                "pronouns": "p".repeat(40),
                "bio": "😀".repeat(160),
                "accent_color": 0x00ff_ffff,
            }),
        )
        .await;
    // A refusal applies nothing, even what came before the refused member.
    let (status, _) = session
        .patch(FORKED, json!({"nick": "Not kept", "bio": "b".repeat(321)}))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        session.profile(FORKED).await["guild_member"]["nick"],
        "n".repeat(32)
    );
}

#[tokio::test]
async fn discovery_says_whether_the_instance_has_them() {
    for (scenario, expected) in [("community_profile", 1), ("community_profile_off", 0)] {
        let session = Session::start(scenario).await;
        let rules = session.well_known().await["limits"]["rules"].clone();
        let default = rules
            .as_array()
            .unwrap()
            .iter()
            .find(|rule| rule["id"] == "default")
            .unwrap();
        assert_eq!(
            default["overrides"][FEATURE_PER_GUILD_PROFILES], expected,
            "{scenario}"
        );
    }
}

#[tokio::test]
async fn feature_off_drops_three_members_silently() {
    let session = Session::start("community_profile_off").await;
    let (avatar, avatar_bytes) = picture("off-avatar", "image/png");
    let (banner, _) = picture("off-banner", "image/png");
    let member = session
        .save(
            FORKED,
            json!({
                "nick": "Chuck",
                "avatar": avatar,
                "banner": banner,
                "bio": "Dropped.",
                "pronouns": "they/them",
                "accent_color": 0x0012_3456,
                "profile_flags": MEMBER_BANNER_UNSET,
            }),
        )
        .await;
    assert_eq!(member["nick"], "Chuck");
    assert_eq!(member["profile_flags"], MEMBER_BANNER_UNSET);
    assert_eq!(member["avatar"], helper_hash(&avatar_bytes, false));
    assert_eq!(member.get("banner").unwrap_or(&Value::Null), &Value::Null);
    assert_eq!(
        member.get("accent_color").unwrap_or(&Value::Null),
        &Value::Null
    );
    let profile = session.profile(FORKED).await;
    assert_eq!(profile["guild_member_profile"]["pronouns"], "they/them");
    assert_eq!(profile["guild_member_profile"]["bio"], Value::Null);
    assert_eq!(profile["guild_member_profile"]["accent_color"], Value::Null);
    assert_profile_agrees(&session, FORKED, &member).await;
    let member = session.save(FORKED, json!({"avatar": null})).await;
    assert_eq!(member.get("avatar").unwrap_or(&Value::Null), &Value::Null);
}

#[tokio::test]
async fn an_older_instance_drops_the_avatar_too() {
    let session = Session::start("community_profile_old").await;
    let (avatar, _) = picture("old-avatar", "image/png");
    let member = session
        .save(FORKED, json!({"avatar": avatar, "pronouns": "they/them"}))
        .await;
    assert_eq!(member.get("avatar").unwrap_or(&Value::Null), &Value::Null);
    let profile = session.profile(FORKED).await;
    assert_eq!(profile["guild_member_profile"]["pronouns"], "they/them");
    assert_profile_agrees(&session, FORKED, &member).await;
}

#[tokio::test]
async fn an_unverified_account_may_only_remove_its_avatar() {
    let session = Session::start("community_profile_unverified_enforced").await;
    assert_eq!(
        session.well_known().await["features"]["interaction_tier"],
        "enforced"
    );
    let (avatar, _) = picture("unverified-avatar", "image/png");
    let (status, answer) = session
        .patch(FORKED, json!({"avatar": avatar, "pronouns": "they/them"}))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(answer["code"], "PROFILE_EMAIL_VERIFICATION_REQUIRED");
    assert_eq!(
        session.profile(FORKED).await["guild_member_profile"]["pronouns"],
        Value::Null,
        "nothing of the refused patch is kept"
    );
    session
        .save(
            FORKED,
            json!({"avatar": null, "profile_flags": MEMBER_AVATAR_UNSET}),
        )
        .await;
    session.save(FORKED, json!({"pronouns": "they/them"})).await;
}

#[tokio::test]
async fn nick_without_permission_is_dropped() {
    let mut session = Session::start("community_profile").await;
    // Big: no CHANGE_NICKNAME. The nickname is dropped, the rest is taken, 200.
    let member = session
        .save(BIG, json!({"nick": "Chuck", "pronouns": "he/him"}))
        .await;
    assert_eq!(member.get("nick").unwrap_or(&Value::Null), &Value::Null);
    let profile = session.profile(BIG).await;
    assert_eq!(profile["guild_member"].get("nick"), None);
    assert_eq!(profile["guild_member_profile"]["pronouns"], "he/him");
    let (guild, event) = session.member_update().await;
    assert_eq!((guild, event.nick.as_deref()), (BIG, None));
    // A nickname alone: 200, nothing changed.
    let member = session.save(BIG, json!({"nick": "Chuck"})).await;
    assert_eq!(member.get("nick").unwrap_or(&Value::Null), &Value::Null);
}

#[tokio::test]
async fn nick_while_timed_out_is_refused() {
    let session = Session::start("community_profile_timed_out").await;
    let (status, body) = session
        .patch(FORKED, json!({"nick": "Chuck", "bio": "Not kept."}))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "COMMUNICATION_DISABLED");
    assert_eq!(
        session.profile(FORKED).await["guild_member_profile"]["bio"],
        Value::Null
    );
    // Without the nickname, the same member passes.
    session.save(FORKED, json!({"bio": "Kept."})).await;
    assert_eq!(
        session.profile(FORKED).await["guild_member_profile"]["bio"],
        "Kept."
    );
}

#[tokio::test]
async fn pictures() {
    let session = Session::start("community_profile").await;
    let (png, png_bytes) = picture("member-avatar", "image/png");
    let (gif, gif_bytes) = picture("member-banner", "image/gif");
    let member = session
        .save(FORKED, json!({"avatar": png, "banner": gif}))
        .await;
    let avatar = member["avatar"].as_str().unwrap().to_owned();
    let banner = member["banner"].as_str().unwrap().to_owned();
    assert_eq!(avatar, helper_hash(&png_bytes, false));
    assert_eq!(banner, helper_hash(&gif_bytes, true));
    assert!(banner.starts_with("a_"), "{banner}");
    assert_profile_agrees(&session, FORKED, &member).await;
    let (status, content_type, served) = session
        .media(&format!("guilds/{FORKED}/users/{ME}/avatars/{avatar}.webp"))
        .await;
    assert_eq!(
        (status, content_type.as_str()),
        (StatusCode::OK, "image/png")
    );
    assert_eq!(served, png_bytes, "sent byte for byte");
    let (status, content_type, served) = session
        .media(&format!("guilds/{FORKED}/users/{ME}/banners/{banner}.webp"))
        .await;
    assert_eq!(
        (status, content_type.as_str()),
        (StatusCode::OK, "image/gif")
    );
    assert_eq!(served, gif_bytes);
    // Another community does not serve them as uploaded.
    let (_, _, elsewhere) = session
        .media(&format!("guilds/{BIG}/users/{ME}/avatars/{avatar}.webp"))
        .await;
    assert_ne!(elsewhere, png_bytes);

    // `null` removes.
    let member = session
        .save(FORKED, json!({"avatar": null, "banner": null}))
        .await;
    assert_eq!(member.get("avatar").unwrap_or(&Value::Null), &Value::Null);
    assert_eq!(member.get("banner").unwrap_or(&Value::Null), &Value::Null);
    assert_profile_agrees(&session, FORKED, &member).await;

    // Unreadable bytes.
    let junk = format!("data:image/png;base64,{}", base64(b"not a picture at all"));
    let (status, body) = session.patch(FORKED, json!({"avatar": junk})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    refused_on(&body, "avatar", "INVALID_IMAGE_FORMAT");
}

#[tokio::test]
async fn only_an_animated_avatar_needs_a_grant_and_the_size_limit_stays() {
    // `[profile]` without the GIF avatar and banner grants, 64 KiB pictures.
    let session = Session::start("community_profile_restricted").await;
    let (gif, _) = picture("member-gif", "image/gif");
    let (status, body) = session.patch(FORKED, json!({"avatar": gif})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    refused_on(&body, "avatar", "ANIMATED_AVATARS_REQUIRE_PREMIUM");
    let (avatar, avatar_bytes) = picture("member-avatar", "image/png");
    let (banner, _) = picture("member-banner", "image/png");
    let member = session
        .save(FORKED, json!({"avatar": avatar, "banner": banner}))
        .await;
    assert_eq!(member["avatar"], helper_hash(&avatar_bytes, false));
    assert!(member["banner"].is_string(), "{member}");
    // Noise does not compress: well over 64 KiB as a PNG.
    let mut state = 0x1234_5678_u32;
    let image = image::RgbaImage::from_fn(256, 256, |_, _| {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        image::Rgba(state.to_le_bytes())
    });
    let (written, bytes) = encode(&image, "image/png");
    assert!(bytes.len() > 65536);
    let big = format!("data:{written};base64,{}", base64(&bytes));
    let (status, body) = session.patch(FORKED, json!({"banner": big})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    refused_on(&body, "banner", "IMAGE_SIZE_EXCEEDS_LIMIT");
}

#[tokio::test]
async fn flags_are_stored() {
    let session = Session::start("community_profile").await;
    let both = MEMBER_AVATAR_UNSET | MEMBER_BANNER_UNSET;
    let member = session.save(FORKED, json!({"profile_flags": both})).await;
    assert_eq!(member["profile_flags"], both);
    assert_profile_agrees(&session, FORKED, &member).await;
    let member = session.save(FORKED, json!({"profile_flags": null})).await;
    // The server leaves the member's flags out when they are zero.
    assert_eq!(member.get("profile_flags"), None);
    assert_eq!(
        session.profile(FORKED).await["guild_member"].get("profile_flags"),
        None
    );
}

#[tokio::test]
async fn rate_limits() {
    let session = Session::start("community_profile").await;
    // 25 changes of the bio in the window; the 26th is refused on `bio`.
    for n in 0..25 {
        session
            .save(FORKED, json!({"bio": format!("bio {n}")}))
            .await;
    }
    // An unchanged value does not count.
    session.save(FORKED, json!({"bio": "bio 24"})).await;
    let (status, body) = session.patch(FORKED, json!({"bio": "bio 25"})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    refused_on(&body, "bio", "BIO_CHANGED_TOO_MANY_TIMES");
    // Counted per community.
    session.save(BIG, json!({"bio": "elsewhere"})).await;

    for n in 0..25_u32 {
        session
            .save(
                FORKED,
                json!({"pronouns": format!("p{n}"), "accent_color": n + 1}),
            )
            .await;
    }
    for (body, path, code) in [
        (
            json!({"pronouns": "p25"}),
            "pronouns",
            "PRONOUNS_CHANGED_TOO_MANY_TIMES",
        ),
        (
            json!({"accent_color": 100}),
            "accent_color",
            "ACCENT_COLOR_CHANGED_TOO_MANY_TIMES",
        ),
    ] {
        let (status, answer) = session.patch(FORKED, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        refused_on(&answer, path, code);
    }

    // The avatar and the banner count every time they are sent, a removal too.
    for _ in 0..25 {
        session
            .save(FORKED, json!({"avatar": null, "banner": null}))
            .await;
    }
    for (body, path, code) in [
        (
            json!({"avatar": null}),
            "avatar",
            "AVATAR_CHANGED_TOO_MANY_TIMES",
        ),
        (
            json!({"banner": null}),
            "banner",
            "BANNER_CHANGED_TOO_MANY_TIMES",
        ),
    ] {
        let (status, answer) = session.patch(FORKED, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        refused_on(&answer, path, code);
    }
}

#[tokio::test]
async fn locked_accounts_are_refused() {
    for (scenario, code) in [
        (
            "community_profile_unverified",
            "PROFILE_EMAIL_VERIFICATION_REQUIRED",
        ),
        ("community_profile_limited", "ACCOUNT_LIMITED"),
    ] {
        let session = Session::start(scenario).await;
        for body in [json!({"pronouns": "they/them"}), json!({"nick": "Chuck"})] {
            let (status, answer) = session.patch(FORKED, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{scenario}: {answer}");
            assert_eq!(answer["code"], code, "{scenario}");
        }
        // The account says so to the client.
        let (_, me) = session.call(Method::GET, "/users/@me", None).await;
        match scenario {
            "community_profile_unverified" => assert_eq!(me["account_tier"], "unverified"),
            _ => assert_eq!(me["account_limited"], true),
        }
        // A nickname where it would be dropped is no profile change.
        let (status, answer) = session.patch(BIG, json!({"nick": "Chuck"})).await;
        assert_eq!(status, StatusCode::OK, "{scenario}: {answer}");
    }
}

#[tokio::test]
async fn event() {
    let mut session = Session::start("community_profile").await;
    let (avatar, _) = picture("event-avatar", "image/png");
    let saved = session
        .save(FORKED, json!({"nick": "Chuck", "avatar": avatar}))
        .await;
    let (guild, member) = session.member_update().await;
    assert_eq!(guild, FORKED);
    assert_eq!(member.nick.as_deref(), Some("Chuck"));
    assert_eq!(member.avatar.as_deref(), saved["avatar"].as_str());
    // The full user, not `{id}` alone.
    let user = serde_json::to_value(&member.user).unwrap();
    assert!(user["username"].is_string(), "{user}");
    // A bio only lives in the profile, but it is a change.
    session.save(FORKED, json!({"bio": "New bio."})).await;
    let (guild, _) = session.member_update().await;
    assert_eq!(guild, FORKED);
    // Nothing changed: no event. The next one is the next change's.
    session
        .save(FORKED, json!({"nick": "Chuck", "bio": "New bio."}))
        .await;
    session.save(FORKED, json!({"nick": "Chuckie"})).await;
    let (_, member) = session.member_update().await;
    assert_eq!(member.nick.as_deref(), Some("Chuckie"));
}

#[tokio::test]
async fn moderation_patches_still_work() {
    let mut session = Session::start("community_profile").await;
    // The member menu's nickname, alone.
    let (status, answer) = session
        .patch(
            FORKED,
            serde_json::to_value(fluxer_proto::models::MemberUpdateRequest::nick("Chuck")).unwrap(),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let member: GuildMember = serde_json::from_value(answer).unwrap();
    assert_eq!(member.nick.as_deref(), Some("Chuck"));
    let (_, event) = session.member_update().await;
    assert_eq!(event.nick.as_deref(), Some("Chuck"));
    // A timeout of oneself stays moderation's refusal.
    let (status, answer) = session
        .patch(
            FORKED,
            json!({"communication_disabled_until": "2099-01-01T00:00:00.000Z"}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(answer["code"], "MISSING_PERMISSIONS");
}

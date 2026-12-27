//! Member moderation, bans, member search and the community's invites against `wiremock`
//! (Server administration spec §3.5).
//!
//! Routes as `api/guild/controllers/GuildMemberController.ts` (member PATCH 200 with the
//! member, role PUT/DELETE, kick and unban 204, ban PUT 204, ban list),
//! `GuildMemberSearchController.ts` (`POST /guilds/:guild_id/members-search`) and
//! `api/invite/InviteController.ts` (`GET /guilds/:guild_id/invites`, `DELETE
//! /invites/:invite_code` 204) serve them; bodies are the fixtures of `fluxer-proto`, shaped
//! like `S/guild/GuildRequestSchemas.ts` and `GuildMemberSearchSchemas.ts`.

use fluxer_api::{ApiClient, ApiError};
use std::time::Duration;

use fluxer_proto::models::{
    BanCreateRequest, MEMBER_BANNER_UNSET, MemberProfilePatch, MemberSearchRequest,
    MemberUpdateRequest,
};
use fluxer_proto::{Snowflake, Timestamp, errors};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const MEMBER: &str = include_str!("../../../fixtures/rest/member.json");
const NICK: &str = include_str!("../../../fixtures/rest/member_update_nick.json");
const TIMEOUTS: &str = include_str!("../../../fixtures/rest/member_update_timeout.json");
const BAN_CREATE: &str = include_str!("../../../fixtures/rest/ban_create.json");
const BANS: &str = include_str!("../../../fixtures/rest/bans.json");
const SEARCH_REQUEST: &str = include_str!("../../../fixtures/rest/member_search_request.json");
const SEARCH_RESPONSE: &str = include_str!("../../../fixtures/rest/member_search_response.json");
const SEARCH_INDEXING: &str = include_str!("../../../fixtures/rest/member_search_indexing.json");
const METADATA: &str = include_str!("../../../fixtures/rest/invite_metadata.json");
const NOT_BANNED: &str = include_str!("../../../fixtures/errors/user_is_not_banned.json");
const TIMEOUT_TOO_LONG: &str =
    include_str!("../../../fixtures/errors/timeout_cannot_exceed_365_days.json");
const NO_PERMISSION: &str = include_str!("../../../fixtures/errors/missing_permissions.json");
const PROFILE_PATCH: &str =
    include_str!("../../../fixtures/rest/member_profile_patch_request.json");
const PROFILE_SAVED: &str =
    include_str!("../../../fixtures/rest/member_profile_patch_response.json");
const BIO_TOO_LONG: &str = include_str!("../../../fixtures/errors/profile_bio_too_long.json");
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
/// Maya, the member of `member.json`.
const MAYA: Snowflake = Snowflake(1_533_771_692_336_222_210);
/// The role `member.json` has.
const ROLE: Snowflake = Snowflake(1_533_504_967_690_694_662);
/// The banned user of `bans.json`.
const SPAMMER: Snowflake = Snowflake(1_554_240_000_000_000_004);
const MEMBER_PATH: &str = "/api/v1/guilds/1533494601170563073/members/1533771692336222210";
const ME_PATH: &str = "/api/v1/guilds/1533494601170563073/members/@me";
const BAN_PATH: &str = "/api/v1/guilds/1533494601170563073/bans/1554240000000000004";
const ROLE_PATH: &str =
    "/api/v1/guilds/1533494601170563073/members/1533771692336222210/roles/1533504967690694662";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn json_body(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.to_owned(), "application/json")
}

fn error_body(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).expect("fixture is JSON")
}

/// The request carries no body at all.
fn no_body(request: &Request) -> bool {
    request.body.is_empty()
}

/// Change nickname of someone else: `{nick}` to `…/members/{u}`, the member answered is read.
#[tokio::test]
async fn update_member_nick_body_and_answer() {
    let server = MockServer::start().await;
    let bodies = fixture(NICK);
    Mock::given(method("PATCH"))
        .and(path(MEMBER_PATH))
        .and(body_json(&bodies[0]))
        .respond_with(json_body(MEMBER))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(MEMBER_PATH))
        .and(body_json(&bodies[1]))
        .respond_with(json_body(MEMBER))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let member = api
        .update_member(GUILD, MAYA, &MemberUpdateRequest::nick("Ada"))
        .await
        .expect("renamed");
    assert_eq!(member.user.id(), MAYA);
    api.update_member(GUILD, MAYA, &MemberUpdateRequest::nick("  "))
        .await
        .expect("nickname cleared");
}

/// Change nickname of oneself goes to `…/members/@me`.
#[tokio::test]
async fn own_member_goes_to_me() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(ME_PATH))
        .and(body_json(json!({"nick": "Ada"})))
        .respond_with(json_body(MEMBER))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .update_own_member(GUILD, &MemberUpdateRequest::nick("Ada"))
        .await
        .expect("renamed");
}

/// The community profile (#1092): the patch's JSON to `PATCH …/members/@me`, the member answered
/// is read.
#[tokio::test]
async fn own_member_profile_patch_path_and_body() {
    let server = MockServer::start().await;
    let body = fixture(PROFILE_PATCH);
    Mock::given(method("PATCH"))
        .and(path(ME_PATH))
        .and(body_json(&body))
        .respond_with(json_body(PROFILE_SAVED))
        .expect(1)
        .mount(&server)
        .await;

    let patch: MemberProfilePatch = serde_json::from_value(body).expect("patch fixture");
    let member = client(&server)
        .update_own_member_profile(GUILD, &patch)
        .await
        .expect("saved");
    assert_eq!(member.user.id(), Snowflake(1_533_492_756_723_935_786));
    assert_eq!(member.profile_flags, Some(MEMBER_BANNER_UNSET));
    assert_eq!(member.accent_color, Some(4_604_377));
}

/// A validation refusal naming fields is `ApiError::Invalid` with their paths, so the form can
/// show them under its fields.
#[tokio::test]
async fn own_member_profile_refusal_keeps_field_paths() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(ME_PATH))
        .respond_with(error_body(400, BIO_TOO_LONG))
        .expect(1)
        .mount(&server)
        .await;

    let patch = MemberProfilePatch {
        bio: Some(Some("x".repeat(400))),
        ..MemberProfilePatch::default()
    };
    let error = client(&server)
        .update_own_member_profile(GUILD, &patch)
        .await
        .expect_err("refused");
    let ApiError::Invalid { message, fields } = error else {
        panic!("expected field errors, got {error:?}");
    };
    assert_eq!(message, fixture(BIO_TOO_LONG)["errors"][0]["message"]);
    let paths: Vec<&str> = fields.iter().map(|field| field.path.as_str()).collect();
    assert_eq!(paths, ["bio"]);
}

/// A save is never sent twice: a 500 and a short 429 are reported after one request each.
#[tokio::test]
async fn own_member_profile_is_never_repeated() {
    let patch = MemberProfilePatch {
        pronouns: Some(Some("they/them".into())),
        ..MemberProfilePatch::default()
    };

    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(ME_PATH))
        .respond_with(error_body(
            500,
            r#"{"code":"GENERAL_ERROR","message":"Internal Server Error"}"#,
        ))
        .expect(1)
        .mount(&server)
        .await;
    let error = client(&server)
        .update_own_member_profile(GUILD, &patch)
        .await
        .expect_err("server error");
    assert!(
        matches!(error, ApiError::Http { status: 500, .. }),
        "{error:?}"
    );

    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(ME_PATH))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "1")
                .set_body_raw(
                    r#"{"code":"RATE_LIMITED","message":"You are being rate limited.","retry_after":1,"global":false}"#,
                    "application/json",
                ),
        )
        .expect(1)
        .mount(&server)
        .await;
    let error = client(&server)
        .update_own_member_profile(GUILD, &patch)
        .await
        .expect_err("rate limited");
    assert!(
        matches!(error, ApiError::RateLimited { retry_after } if retry_after == Duration::from_secs(1)),
        "{error:?}"
    );
}

/// Timeout with and without a reason, and "Remove timeout", as the fixtures hold them.
#[tokio::test]
async fn timeout_and_remove_timeout_bodies() {
    let server = MockServer::start().await;
    let bodies = fixture(TIMEOUTS);
    for body in bodies.as_array().expect("array") {
        Mock::given(method("PATCH"))
            .and(path(MEMBER_PATH))
            .and(body_json(body))
            .respond_with(json_body(MEMBER))
            .expect(1)
            .mount(&server)
            .await;
    }

    let api = client(&server);
    let hour: Timestamp = "2026-11-15T13:00:00.000Z".parse().expect("timestamp");
    let minute: Timestamp = "2026-11-15T12:01:00.000Z".parse().expect("timestamp");
    api.update_member(
        GUILD,
        MAYA,
        &MemberUpdateRequest::timeout(hour, Some("Flooding #general".into())),
    )
    .await
    .expect("timed out with a reason");
    api.update_member(GUILD, MAYA, &MemberUpdateRequest::timeout(minute, None))
        .await
        .expect("timed out");
    api.update_member(GUILD, MAYA, &MemberUpdateRequest::remove_timeout())
        .await
        .expect("timeout removed");
}

/// The roles submenu: `PUT` / `DELETE …/members/{u}/roles/{r}`, no body, 204.
#[tokio::test]
async fn add_and_remove_member_role_204() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(ROLE_PATH))
        .and(no_body)
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(ROLE_PATH))
        .and(no_body)
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    api.add_member_role(GUILD, MAYA, ROLE).await.expect("added");
    api.remove_member_role(GUILD, MAYA, ROLE)
        .await
        .expect("removed");
}

/// Self-service role selection uses the distinct authenticated `@me` route (204).
#[tokio::test]
async fn add_and_remove_own_member_role_204() {
    let server = MockServer::start().await;
    let role_path = format!("/api/v1/guilds/{GUILD}/members/@me/roles/{ROLE}");
    Mock::given(method("PUT"))
        .and(path(role_path.clone()))
        .and(no_body)
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(role_path))
        .and(no_body)
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    api.add_own_member_role(GUILD, ROLE).await.expect("added");
    api.remove_own_member_role(GUILD, ROLE)
        .await
        .expect("removed");
}

/// Kick (`DELETE …/members/{u}`, no reason) and revoke ban (`DELETE …/bans/{u}`): 204.
#[tokio::test]
async fn kick_and_unban_204() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(MEMBER_PATH))
        .and(no_body)
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(BAN_PATH))
        .and(no_body)
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    api.kick_member(GUILD, MAYA).await.expect("kicked");
    api.unban_member(GUILD, SPAMMER).await.expect("unbanned");
}

/// Ban: `PUT …/bans/{u}` with all three fields, as `banMemberRequest` builds them; 204.
#[tokio::test]
async fn ban_member_put_body_204() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(BAN_PATH))
        .and(body_json(fixture(BAN_CREATE)))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let req: BanCreateRequest = serde_json::from_str(BAN_CREATE).expect("fixture parses");
    client(&server)
        .ban_member(GUILD, SPAMMER, &req)
        .await
        .expect("banned");
}

/// The Bans tab: the whole list, with and without an expiry.
#[tokio::test]
async fn list_bans_get() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/guilds/1533494601170563073/bans"))
        .respond_with(json_body(BANS))
        .expect(1)
        .mount(&server)
        .await;

    let bans = client(&server).list_bans(GUILD).await.expect("bans");
    assert_eq!(bans.len(), 2);
    assert_eq!(bans[0].user.id, SPAMMER);
    assert!(bans[0].expires_at.is_none());
    assert!(bans[1].expires_at.is_some());
}

/// A ban the client cannot read is dropped; the others are kept.
#[tokio::test]
async fn list_bans_drops_unreadable_entries() {
    let server = MockServer::start().await;
    let mut bans = fixture(BANS);
    bans.as_array_mut()
        .expect("array")
        .push(json!({"user": "not a user", "banned_at": 7}));
    Mock::given(method("GET"))
        .and(path("/api/v1/guilds/1533494601170563073/bans"))
        .respond_with(json_body(&bans.to_string()))
        .expect(1)
        .mount(&server)
        .await;

    let bans = client(&server).list_bans(GUILD).await.expect("bans");
    assert_eq!(bans.len(), 2);
}

/// The members page: `POST …/members-search` with the request as `buildMemberSearchParams`
/// builds it; the page answered is read.
#[tokio::test]
async fn member_search_post_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/guilds/1533494601170563073/members-search"))
        .and(body_json(fixture(SEARCH_REQUEST)))
        .respond_with(json_body(SEARCH_RESPONSE))
        .expect(1)
        .mount(&server)
        .await;

    let req: MemberSearchRequest = serde_json::from_str(SEARCH_REQUEST).expect("fixture parses");
    let page = client(&server)
        .search_members(GUILD, &req)
        .await
        .expect("searched");
    assert_eq!(page.guild_id, GUILD);
    assert!(!page.indexing);
    assert!(!page.members.is_empty());
}

/// While the server indexes, the answer is `indexing: true` with no members, not an error.
#[tokio::test]
async fn member_search_indexing() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/guilds/1533494601170563073/members-search"))
        .and(body_json(json!({
            "limit": 25,
            "offset": 0,
            "sort_by": "joinedAt",
            "sort_order": "desc"
        })))
        .respond_with(json_body(SEARCH_INDEXING))
        .expect(1)
        .mount(&server)
        .await;

    let page = client(&server)
        .search_members(GUILD, &MemberSearchRequest::default())
        .await
        .expect("indexing");
    assert!(page.indexing);
    assert!(page.members.is_empty());
}

/// The Invites tab: `GET /guilds/{id}/invites`.
#[tokio::test]
async fn list_guild_invites_get() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/guilds/1533494601170563073/invites"))
        .respond_with(json_body(&format!("[{METADATA}]")))
        .expect(1)
        .mount(&server)
        .await;

    let invites = client(&server)
        .list_guild_invites(GUILD)
        .await
        .expect("invites");
    assert_eq!(invites.len(), 1);
    assert_eq!(invites[0].invite.code, "Xk3mQ9aB");
}

/// "Revoke invite": `DELETE /invites/{code}`, the code one path segment; 204.
#[tokio::test]
async fn delete_invite_204() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/api/v1/invites/Xk3mQ9aB"))
        .and(no_body)
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/v1/invites/a%2Fb"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    api.delete_invite("Xk3mQ9aB").await.expect("revoked");
    api.delete_invite("a/b")
        .await
        .expect("a code with a slash stays one segment");
}

/// Revoking a ban that is gone: the nested validation code comes back as the error's code.
#[tokio::test]
async fn user_is_not_banned_error() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(BAN_PATH))
        .respond_with(error_body(400, NOT_BANNED))
        .expect(1)
        .mount(&server)
        .await;

    let err = client(&server)
        .unban_member(GUILD, SPAMMER)
        .await
        .expect_err("not banned");
    let ApiError::Http {
        status,
        code,
        message,
    } = err
    else {
        panic!("expected Http, got {err:?}");
    };
    assert_eq!(status, 400);
    assert_eq!(
        code.as_deref(),
        Some(errors::validation::USER_IS_NOT_BANNED)
    );
    assert_eq!(message, "This user isn't banned.");
}

/// A timeout more than 365 days away: the nested validation code comes back as the code.
#[tokio::test]
async fn timeout_too_long_error() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(MEMBER_PATH))
        .respond_with(error_body(400, TIMEOUT_TOO_LONG))
        .expect(1)
        .mount(&server)
        .await;

    let until: Timestamp = "2028-11-15T12:00:00.000Z".parse().expect("timestamp");
    let err = client(&server)
        .update_member(GUILD, MAYA, &MemberUpdateRequest::timeout(until, None))
        .await
        .expect_err("too long");
    let ApiError::Http { status, code, .. } = err else {
        panic!("expected Http, got {err:?}");
    };
    assert_eq!(status, 400);
    assert_eq!(
        code.as_deref(),
        Some(errors::validation::TIMEOUT_CANNOT_EXCEED_365_DAYS)
    );
}

/// Without the permission, a moderation call keeps the server's code.
#[tokio::test]
async fn kick_missing_permissions_typed() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(MEMBER_PATH))
        .respond_with(error_body(403, NO_PERMISSION))
        .expect(1)
        .mount(&server)
        .await;

    let err = client(&server)
        .kick_member(GUILD, MAYA)
        .await
        .expect_err("refused");
    let ApiError::Http { status, code, .. } = err else {
        panic!("expected Http, got {err:?}");
    };
    assert_eq!(status, 403);
    assert_eq!(code.as_deref(), Some(errors::MISSING_PERMISSIONS));
}

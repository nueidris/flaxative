//! Discovery, login, logout and the headers every request carries, against `wiremock`
//! (Foundation plan, Task 6). Nothing here talks to a real instance; the token is the
//! scrubbed one from `fixtures/rest/login_ok.json`.

use std::time::Duration;

use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::{LoginRequest, LoginResponse, MfaTotpRequest, Snowflake};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const LOGIN_MFA: &str = include_str!("../../../fixtures/rest/login_mfa.json");
const USER_ME: &str = include_str!("../../../fixtures/rest/user_me.json");

const FIXTURE_TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const INSTALLATION_ID: &str = "7b0c1f0e-58a4-4c55-9d3e-2f6f1f0a9b11";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::parse_str(INSTALLATION_ID).expect("installation id"),
    )
}

fn json_body(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

fn login_request() -> LoginRequest {
    LoginRequest {
        login: "charles@example.com".to_owned(),
        password: "correct horse".to_owned(),
    }
}

#[tokio::test]
async fn discover_reads_well_known_outside_the_versioned_api() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/.well-known/fluxer"))
        .respond_with(json_body(200, WELL_KNOWN))
        .expect(1)
        .mount(&server)
        .await;

    let well_known = client(&server).discover().await.expect("discover");

    assert_eq!(well_known.api_code_version, "1");
    assert_eq!(
        well_known.endpoints.gateway,
        "wss://fluxer.forked.io/gateway"
    );
}

#[tokio::test]
async fn login_sends_raw_token_header_on_next_call() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/login"))
        .and(body_json(
            json!({"login": "charles@example.com", "password": "correct horse"}),
        ))
        .respond_with(json_body(200, LOGIN_OK))
        .expect(1)
        .mount(&server)
        .await;
    // No `Bearer ` or `Bot ` prefix: the header value is the token itself.
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me"))
        .and(header("authorization", FIXTURE_TOKEN))
        .respond_with(json_body(200, USER_ME))
        .expect(1)
        .mount(&server)
        .await;

    let anonymous = client(&server);
    let LoginResponse::Ok(session) = anonymous.login(&login_request()).await.expect("login") else {
        panic!("expected a session, got an MFA challenge");
    };
    assert_eq!(session.token, FIXTURE_TOKEN);

    let authed = anonymous.with_token(SecretString::from(session.token));
    let me = authed.me().await.expect("me");
    assert_eq!(me.id, session.user_id);

    let requests = server.received_requests().await.expect("recording is on");
    let login = requests
        .iter()
        .find(|r| r.url.path() == "/api/v1/auth/login")
        .expect("login request");
    assert!(
        !login.headers.contains_key("authorization"),
        "an anonymous client must not send an Authorization header"
    );
}

#[tokio::test]
async fn login_mfa_response_parses() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/login"))
        .respond_with(json_body(200, LOGIN_MFA))
        .mount(&server)
        .await;

    let response = client(&server)
        .login(&login_request())
        .await
        .expect("login");

    let LoginResponse::Mfa {
        mfa, ticket, totp, ..
    } = response
    else {
        panic!("expected an MFA challenge");
    };
    assert!(mfa);
    assert!(totp);
    assert_eq!(ticket, "fixture-mfa-ticket-0001");
}

#[tokio::test]
async fn login_totp_posts_code_and_ticket() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/login/mfa/totp"))
        .and(body_json(
            json!({"code": "123456", "ticket": "fixture-mfa-ticket-0001"}),
        ))
        .respond_with(json_body(200, LOGIN_OK))
        .expect(1)
        .mount(&server)
        .await;

    let session = client(&server)
        .login_totp(&MfaTotpRequest {
            code: "123456".to_owned(),
            ticket: "fixture-mfa-ticket-0001".to_owned(),
        })
        .await
        .expect("login_totp");

    assert_eq!(session.token, FIXTURE_TOKEN);
    assert_eq!(session.user_id, Snowflake(1_533_492_756_723_935_786));
}

/// Review focus 3: an instance with captcha enabled answers 400 `CAPTCHA_REQUIRED` with an
/// ALTCHA challenge (`fork:fluxer_api/src/api/middleware/CaptchaMiddleware.ts`). The client
/// solves a v2 challenge itself (`tests/captcha.rs`); one it cannot solve, like this old v1
/// shape, must be its own error, not a generic HTTP failure, and is not retried.
#[tokio::test]
async fn login_captcha_required_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/login"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "code": "CAPTCHA_REQUIRED",
            "message": "CAPTCHA_REQUIRED",
            "captcha_provider": "altcha",
            "altcha_challenge": {"algorithm": "SHA-256", "challenge": "c0ffee", "salt": "s"}
        })))
        .expect(1)
        .mount(&server)
        .await;

    let err = client(&server)
        .login(&login_request())
        .await
        .expect_err("captcha");

    assert!(
        matches!(err, ApiError::CaptchaRequired { site_key: None }),
        "got {err:?}"
    );
}

#[tokio::test]
async fn captcha_required_carries_site_key_when_the_server_sends_one() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/login"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "code": "CAPTCHA_REQUIRED",
            "message": "CAPTCHA_REQUIRED",
            "site_key": "fixture-site-key"
        })))
        .mount(&server)
        .await;

    let err = client(&server)
        .login(&login_request())
        .await
        .expect_err("captcha");

    assert!(
        matches!(&err, ApiError::CaptchaRequired { site_key: Some(key) } if key == "fixture-site-key"),
        "got {err:?}"
    );
}

#[tokio::test]
async fn login_ip_authorization_required_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/login"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "code": "IP_AUTHORIZATION_REQUIRED",
            "message": "IP_AUTHORIZATION_REQUIRED",
            "ip_authorization_required": true,
            "ticket": "fixture-ip-ticket",
            "email": "c***@example.com",
            "resend_available_in": 30
        })))
        .mount(&server)
        .await;

    let err = client(&server)
        .login(&login_request())
        .await
        .expect_err("ip authorization");

    assert!(
        matches!(err, ApiError::IpAuthorizationRequired),
        "got {err:?}"
    );
}

#[tokio::test]
async fn status_401_is_unauthorized() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_body_json(json!({"code": "UNAUTHORIZED", "message": "Unauthorized"})),
        )
        .mount(&server)
        .await;

    let err = client(&server)
        .with_token(SecretString::from("flx_expired"))
        .me()
        .await
        .expect_err("401");

    assert!(matches!(err, ApiError::Unauthorized), "got {err:?}");
}

#[tokio::test]
async fn logout_accepts_204_without_a_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/logout"))
        .and(header("authorization", FIXTURE_TOKEN))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .with_token(SecretString::from(FIXTURE_TOKEN))
        .logout()
        .await
        .expect("logout");
}

#[tokio::test]
async fn extra_fluxer_headers_present() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me"))
        .respond_with(json_body(200, USER_ME))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/.well-known/fluxer"))
        .respond_with(json_body(200, WELL_KNOWN))
        .mount(&server)
        .await;

    // Sent before login too.
    let anonymous = client(&server);
    anonymous.discover().await.expect("discover");
    anonymous
        .with_token(SecretString::from(FIXTURE_TOKEN))
        .me()
        .await
        .expect("me");

    // Read the raw header values: wiremock's `header` matcher splits on commas.
    let requests = server.received_requests().await.expect("recording is on");
    assert_eq!(requests.len(), 2);
    for request in &requests {
        let value = |name: &str| {
            request
                .headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_else(|| panic!("{name} missing on {}", request.url))
        };
        assert_eq!(
            value("x-fluxer-features"),
            "view_channel_members_permission,channel_threads,polls"
        );
        assert_eq!(value("x-fluxer-capabilities"), "guild_visits");
        assert_eq!(value("x-fluxer-client-installation-id"), INSTALLATION_ID);
    }
}

#[tokio::test]
async fn token_that_is_not_a_legal_header_value_is_an_error_not_a_panic() {
    let client = ApiClient::new(Url::parse("http://127.0.0.1:9").expect("url"), Uuid::nil())
        .with_token(SecretString::from("flx_bad\ntoken"));

    let err = client.me().await.expect_err("invalid header value");

    assert!(matches!(err, ApiError::Transport(_)), "got {err:?}");
    assert!(!format!("{err:?} {err}").contains("flx_bad"));
}

#[tokio::test]
async fn instance_url_with_trailing_slash_or_path_is_joined_cleanly() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me"))
        .respond_with(json_body(200, USER_ME))
        .expect(1)
        .mount(&server)
        .await;

    let instance = Url::parse(&format!("{}/", server.uri())).expect("url");
    ApiClient::new(instance, Uuid::nil())
        .with_token(SecretString::from(FIXTURE_TOKEN))
        .me()
        .await
        .expect("me");
}

#[test]
fn debug_output_redacts_the_token() {
    let client = ApiClient::new(
        Url::parse("https://fluxer.forked.io").expect("url"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(FIXTURE_TOKEN));

    let debug = format!("{client:?}");

    assert!(!debug.contains(FIXTURE_TOKEN), "token leaked: {debug}");
    assert!(debug.contains("fluxer.forked.io"), "{debug}");
}

#[tokio::test]
async fn unreachable_instance_is_a_transport_error() {
    // Port 9 (discard) on loopback: nothing listens there.
    let client = ApiClient::new(Url::parse("http://127.0.0.1:9").expect("url"), Uuid::nil());

    let err = tokio::time::timeout(Duration::from_secs(20), client.discover())
        .await
        .expect("no hang")
        .expect_err("connection refused");

    assert!(matches!(err, ApiError::Transport(_)), "got {err:?}");
}

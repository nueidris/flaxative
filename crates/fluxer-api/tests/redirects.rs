//! Redirects: the client follows one only to the origin (scheme, host, port) of the request
//! (#1400). On a cross-origin 307 or 308 reqwest's default policy drops only `Authorization`
//! and `Cookie`: the body (a password, a TOTP code), `X-Fluxer-Sudo-Mode-JWT`,
//! `X-Captcha-Token` and the installation id would go to the other origin, and a redirect
//! that changes only the scheme would keep the token. A refused redirect is an
//! [`ApiError::Http`] with the redirect's status, never [`ApiError::Unauthorized`]: the session
//! is not expired and the stored token is kept.

use fluxer_api::{ApiClient, ApiError, REDIRECT_NOT_FOLLOWED, SUDO_MODE_HEADER, SudoToken};
use fluxer_proto::models::{GuildDeleteRequest, LoginRequest, Secret, SudoVerification};
use fluxer_proto::{Snowflake, UserProfileQuery};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_string_contains, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");
const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const SUDO_JWT: &str = "eyJhbGciOiJIUzI1NiJ9.FIXTURE-sudo-token.not-a-real-signature";
const PASSWORD: &str = "fixture-password-not-real";
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
const DELETE_PATH: &str = "/api/v1/guilds/1533494601170563073/delete";
const USER: Snowflake = Snowflake(1_554_240_000_000_000_002);
const PROFILE_PATH: &str = "/api/v1/users/1554240000000000002/profile";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn redirect(status: u16, location: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).insert_header("location", location)
}

/// The error of a redirect the client did not follow.
fn assert_refused(error: &ApiError, expected: u16) {
    assert!(
        matches!(
            error,
            ApiError::Http { status, code: None, message }
                if *status == expected && message == REDIRECT_NOT_FOLLOWED
        ),
        "a refused redirect is an HTTP error with its status, got {error:?}"
    );
    assert!(
        !matches!(error, ApiError::Unauthorized),
        "a refused redirect must not read as an expired session"
    );
}

#[tokio::test]
async fn cross_origin_307_of_a_sudo_post_is_not_followed() {
    let instance = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(DELETE_PATH))
        .and(header(SUDO_MODE_HEADER, SUDO_JWT))
        .and(body_string_contains(PASSWORD))
        .respond_with(redirect(307, &format!("{}{DELETE_PATH}", elsewhere.uri())))
        .expect(1)
        .mount(&instance)
        .await;
    // Anything at all reaching the other origin is a leak.
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&elsewhere)
        .await;

    let error = client(&instance)
        .with_sudo_token(SudoToken::new(SUDO_JWT))
        .delete_guild(
            GUILD,
            &GuildDeleteRequest {
                sudo: SudoVerification::password(Secret::new(PASSWORD)),
            },
        )
        .await
        .expect_err("the redirect is not followed");

    assert_refused(&error, 307);
    let seen = elsewhere.received_requests().await.expect("recording");
    assert!(
        seen.is_empty(),
        "the other origin got {} requests",
        seen.len()
    );
}

#[tokio::test]
async fn cross_origin_308_of_a_login_is_not_followed() {
    let instance = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/auth/login"))
        .and(body_string_contains(PASSWORD))
        .respond_with(redirect(
            308,
            &format!("{}/api/v1/auth/login", elsewhere.uri()),
        ))
        .expect(1)
        .mount(&instance)
        .await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&elsewhere)
        .await;

    let error = ApiClient::new(Url::parse(&instance.uri()).expect("URL"), Uuid::nil())
        .login(&LoginRequest {
            login: "fixture@example.invalid".to_owned(),
            password: PASSWORD.to_owned(),
        })
        .await
        .expect_err("the redirect is not followed");

    assert_refused(&error, 308);
    let seen = elsewhere.received_requests().await.expect("recording");
    assert!(
        seen.is_empty(),
        "the other origin got {} requests",
        seen.len()
    );
}

#[tokio::test]
async fn same_origin_redirect_is_followed_with_its_headers() {
    let instance = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(PROFILE_PATH))
        .respond_with(redirect(307, "/api/v1/moved/profile"))
        .expect(1)
        .mount(&instance)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/moved/profile"))
        .and(header("authorization", TOKEN))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(PROFILE.to_owned(), "application/json"),
        )
        .expect(1)
        .mount(&instance)
        .await;

    client(&instance)
        .user_profile(USER, &UserProfileQuery::default())
        .await
        .expect("a redirect on the same origin is followed, with the token");
}

#[tokio::test]
async fn same_origin_307_keeps_the_body_and_the_sudo_header() {
    let instance = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(DELETE_PATH))
        .respond_with(redirect(307, "/api/v1/moved/delete"))
        .expect(1)
        .mount(&instance)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/moved/delete"))
        .and(header(SUDO_MODE_HEADER, SUDO_JWT))
        .and(header("authorization", TOKEN))
        .and(body_string_contains(PASSWORD))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&instance)
        .await;

    client(&instance)
        .with_sudo_token(SudoToken::new(SUDO_JWT))
        .delete_guild(
            GUILD,
            &GuildDeleteRequest {
                sudo: SudoVerification::password(Secret::new(PASSWORD)),
            },
        )
        .await
        .expect("a 307 on the same origin is followed with the same request");
}

/// A download carries nothing of the account, so storage may redirect it to another origin.
#[tokio::test]
async fn a_download_follows_a_cross_origin_redirect_without_the_account() {
    let media = MockServer::start().await;
    let storage = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/file.zip"))
        .respond_with(redirect(302, &format!("{}/stored.zip", storage.uri())))
        .expect(1)
        .mount(&media)
        .await;
    Mock::given(method("GET"))
        .and(path("/stored.zip"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"zip".to_vec()))
        .expect(1)
        .mount(&storage)
        .await;

    let mut download = client(&media)
        .with_sudo_token(SudoToken::new(SUDO_JWT))
        .download_media(&format!("{}/file.zip", media.uri()))
        .await
        .expect("the redirect is followed");
    let mut body = Vec::new();
    while let Some(chunk) = download.chunk().await.expect("a chunk") {
        body.extend_from_slice(&chunk);
    }
    assert_eq!(body, b"zip");

    for server in [&media, &storage] {
        for request in server.received_requests().await.expect("recording") {
            assert!(
                request.headers.keys().all(|name| {
                    name != "authorization" && !name.as_str().starts_with("x-fluxer-")
                }),
                "{:?}",
                request.headers
            );
        }
    }
}

/// `http://h:p` to `https://h:p`: the same host and port, another scheme, so another origin.
/// The reverse (`https` to `http`, which reqwest would follow with the token in clear text)
/// cannot be served by `wiremock`, which speaks plain HTTP only; the policy compares whole
/// origins and treats both directions alike. Had the client followed this one, the TLS
/// handshake against the plain server would have failed as a transport error instead.
#[tokio::test]
async fn redirect_changing_only_the_scheme_is_refused() {
    let instance = MockServer::start().await;
    let address = instance.address();
    Mock::given(method("GET"))
        .and(path(PROFILE_PATH))
        .respond_with(redirect(307, &format!("https://{address}{PROFILE_PATH}")))
        .expect(1)
        .mount(&instance)
        .await;

    let error = client(&instance)
        .user_profile(USER, &UserProfileQuery::default())
        .await
        .expect_err("the redirect is not followed");

    assert_refused(&error, 307);
}

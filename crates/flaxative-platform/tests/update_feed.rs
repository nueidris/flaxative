//! `UpdateHttp::fetch_manifest` against a local wiremock server (Text chat 72, update §5.1).

use flaxative_platform::update::{FeedError, MAX_MANIFEST_BYTES, UpdateHttp};
use fluxer_proto::update::{Channel, ManifestError, PlatformKey};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const NIGHTLY: &str = include_str!("../../../fixtures/update/nightly_v1.json");

/// The nightly fixture with its URLs moved onto `server` (a loopback `http` origin, which the
/// manifest rules allow).
fn nightly_on(server: &MockServer) -> String {
    NIGHTLY.replace("https://git.forked.io", &server.uri())
}

fn feed_base(server: &MockServer) -> Url {
    Url::parse(&format!(
        "{}/charles/fluxer-native/releases/download/update-feed",
        server.uri()
    ))
    .expect("feed base")
}

const FEED_PATH: &str = "/charles/fluxer-native/releases/download/update-feed/nightly.json";

fn http() -> UpdateHttp {
    UpdateHttp::new("Flaxative/test")
}

#[tokio::test]
async fn fetches_and_parses_the_channel_manifest() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(FEED_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_string(nightly_on(&server)))
        .expect(1)
        .mount(&server)
        .await;

    let manifest = http()
        .fetch_manifest(&feed_base(&server), Channel::Nightly)
        .await
        .expect("manifest");
    assert_eq!(manifest.channel, Channel::Nightly);
    assert_eq!(manifest.version.to_string(), "2026.1113.412");
    let linux = manifest
        .asset_for(&PlatformKey::LinuxX86_64)
        .expect("linux asset");
    assert_eq!(linux.size, 187_654_321);
    assert!(linux.url.as_str().starts_with(&server.uri()));
}

#[tokio::test]
async fn a_slow_manifest_times_out_in_all() {
    // #744: the check before an install is bounded however the server dribbles.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(FEED_PATH))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(nightly_on(&server))
                .set_delay(std::time::Duration::from_secs(120)),
        )
        .mount(&server)
        .await;
    let started = std::time::Instant::now();
    let result = http()
        .with_manifest_timeout(std::time::Duration::from_millis(300))
        .fetch_manifest(&feed_base(&server), Channel::Nightly)
        .await;
    assert!(matches!(result, Err(FeedError::Network)), "{result:?}");
    // Far under the server's delay, generous for a loaded or parallel CI runner.
    assert!(started.elapsed() < std::time::Duration::from_secs(30));
    assert_eq!(
        flaxative_platform::update::MANIFEST_TIMEOUT,
        std::time::Duration::from_secs(10)
    );
}

#[tokio::test]
async fn not_found_is_not_published() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let error = http()
        .fetch_manifest(&feed_base(&server), Channel::Stable)
        .await
        .expect_err("404");
    assert_eq!(error, FeedError::NotPublished);

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let error = http()
        .fetch_manifest(&feed_base(&server), Channel::Nightly)
        .await
        .expect_err("503");
    assert_eq!(error, FeedError::Http(503));
}

#[tokio::test]
async fn oversize_manifest_is_refused() {
    let server = MockServer::start().await;
    // Valid JSON, padded past the limit with whitespace.
    let mut body = nightly_on(&server);
    body.push_str(&" ".repeat(MAX_MANIFEST_BYTES));
    Mock::given(method("GET"))
        .and(path(FEED_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;
    let error = http()
        .fetch_manifest(&feed_base(&server), Channel::Nightly)
        .await
        .expect_err("too large");
    assert_eq!(error, FeedError::TooLarge);
}

#[tokio::test]
async fn redirect_off_origin_is_refused() {
    let elsewhere = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(nightly_on(&elsewhere)))
        .expect(0)
        .mount(&elsewhere)
        .await;

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(FEED_PATH))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("Location", format!("{}/elsewhere.json", elsewhere.uri())),
        )
        .mount(&server)
        .await;
    let error = http()
        .fetch_manifest(&feed_base(&server), Channel::Nightly)
        .await
        .expect_err("off-origin redirect");
    assert_eq!(error, FeedError::Http(302));

    // Within the origin (Forgejo's `/attachments/<uuid>`) it is followed.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(FEED_PATH))
        .respond_with(ResponseTemplate::new(302).insert_header("Location", "/attachments/abc"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/attachments/abc"))
        .respond_with(ResponseTemplate::new(200).set_body_string(nightly_on(&server)))
        .mount(&server)
        .await;
    http()
        .fetch_manifest(&feed_base(&server), Channel::Nightly)
        .await
        .expect("same-origin redirect is followed");
}

#[tokio::test]
async fn no_auth_header_is_sent() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(FEED_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_string(nightly_on(&server)))
        .mount(&server)
        .await;
    http()
        .fetch_manifest(&feed_base(&server), Channel::Nightly)
        .await
        .expect("manifest");
    let requests: Vec<Request> = server.received_requests().await.expect("recording");
    assert_eq!(requests.len(), 1);
    let headers = &requests[0].headers;
    assert!(headers.get("authorization").is_none());
    assert!(headers.get("cookie").is_none());
    assert_eq!(
        headers.get("user-agent").and_then(|v| v.to_str().ok()),
        Some("Flaxative/test")
    );
}

#[tokio::test]
async fn a_manifest_for_another_channel_is_a_manifest_error() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_string(nightly_on(&server)))
        .mount(&server)
        .await;
    let error = http()
        .fetch_manifest(&feed_base(&server), Channel::Stable)
        .await
        .expect_err("channel mismatch");
    assert_eq!(error, FeedError::Manifest(ManifestError::ChannelMismatch));
}

#[test]
fn feed_base_is_the_disabled_aurora_sentinel() {
    assert_eq!(
        flaxative_platform::update::FEED_BASE,
        "http://127.0.0.1:0/updates-unconfigured"
    );
}

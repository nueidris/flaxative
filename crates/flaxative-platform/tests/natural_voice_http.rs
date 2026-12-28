//! The natural voice's download client (read aloud plan Task 7, Decision 6): a host
//! allow-list for `UpdateHttp`, against local wiremock servers (`127.0.0.1` as the origin,
//! `localhost` playing the CDN). No test leaves loopback.

use std::sync::{Arc, Mutex};

use flaxative_platform::disk::free_bytes;
use flaxative_platform::paths::Paths;
use flaxative_platform::update::{
    DownloadError, Downloader, HostPolicy, NATURAL_VOICE_HOSTS, UpdateHttp,
};
use fluxer_proto::update::{Asset, AssetKind};
use sha2::{Digest, Sha256};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const LOCAL: HostPolicy = HostPolicy {
    hosts: &["127.0.0.1"],
    https_only: false,
};
const LOCAL_AND_CDN: HostPolicy = HostPolicy {
    hosts: &["127.0.0.1", "localhost"],
    https_only: false,
};

fn body() -> Vec<u8> {
    (0..200_000u32).map(|i| (i % 251) as u8).collect()
}

fn asset(url: Url, bytes: &[u8]) -> Asset {
    Asset {
        name: "model.onnx".to_owned(),
        url,
        sha256: Sha256::digest(bytes).into(),
        size: bytes.len() as u64,
        kind: AssetKind::AppImage,
        velopack: None,
    }
}

/// `localhost:<port>` of `server` (the "CDN").
fn on_localhost(server: &MockServer, file: &str) -> String {
    format!("http://localhost:{}{file}", server.address().port())
}

/// The headers of each request a server saw.
type Seen = Arc<Mutex<Vec<Vec<(String, String)>>>>;

/// Records the headers of every request.
struct Recorder {
    seen: Seen,
    reply: ResponseTemplate,
}

impl Respond for Recorder {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        self.seen.lock().unwrap().push(
            request
                .headers
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_str().unwrap_or("").to_owned()))
                .collect(),
        );
        self.reply.clone()
    }
}

async fn origin_redirecting_to(target: &str) -> MockServer {
    let origin = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/resolve/model.onnx"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", target)
                .insert_header("set-cookie", "session=abc; Path=/"),
        )
        .mount(&origin)
        .await;
    origin
}

#[tokio::test]
async fn allowed_redirect_is_followed() {
    let bytes = body();
    let cdn = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/blob"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
        .mount(&cdn)
        .await;
    let origin = origin_redirecting_to(&on_localhost(&cdn, "/blob")).await;
    let url = Url::parse(&format!("{}/resolve/model.onnx", origin.uri())).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let downloader = Downloader::new(UpdateHttp::with_hosts("Flaxative/test", LOCAL_AND_CDN));
    let staged = downloader
        .download(&asset(url, &bytes), dir.path(), |_, _| {})
        .await
        .expect("the listed CDN serves the file");
    assert_eq!(std::fs::read(staged.path).unwrap(), bytes);
}

#[tokio::test]
async fn redirect_off_the_list_is_refused() {
    let bytes = body();
    let cdn = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
        .mount(&cdn)
        .await;
    let origin = origin_redirecting_to(&on_localhost(&cdn, "/blob")).await;
    let url = Url::parse(&format!("{}/resolve/model.onnx", origin.uri())).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let downloader = Downloader::new(UpdateHttp::with_hosts("Flaxative/test", LOCAL));
    let result = downloader
        .download(&asset(url, &bytes), dir.path(), |_, _| {})
        .await;
    assert!(result.is_err(), "{result:?}");
    assert!(
        cdn.received_requests().await.unwrap().is_empty(),
        "the unlisted host sees no request"
    );
}

#[tokio::test]
async fn first_url_off_the_list_is_refused() {
    let bytes = body();
    let server = MockServer::start().await;
    let url = Url::parse(&on_localhost(&server, "/model.onnx")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let downloader = Downloader::new(UpdateHttp::with_hosts("Flaxative/test", LOCAL));
    let result = downloader
        .download(&asset(url, &bytes), dir.path(), |_, _| {})
        .await;
    assert_eq!(result.unwrap_err(), DownloadError::HostRefused);
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn plain_http_is_refused() {
    let bytes = body();
    let server = MockServer::start().await;
    let url = Url::parse(&format!("{}/model.onnx", server.uri())).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let https_only = HostPolicy {
        hosts: &["127.0.0.1"],
        https_only: true,
    };
    let downloader = Downloader::new(UpdateHttp::with_hosts("Flaxative/test", https_only));
    let result = downloader
        .download(&asset(url, &bytes), dir.path(), |_, _| {})
        .await;
    assert_eq!(result.unwrap_err(), DownloadError::HostRefused);
    assert!(server.received_requests().await.unwrap().is_empty());
    let plain = Url::parse("http://huggingface.co/x").unwrap();
    assert!(!UpdateHttp::with_hosts("t", NATURAL_VOICE_HOSTS).allows(&plain));
}

#[tokio::test]
async fn no_cookie_or_referer_sent() {
    let bytes = body();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let cdn = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(Recorder {
            seen: Arc::clone(&seen),
            reply: ResponseTemplate::new(200).set_body_bytes(bytes.clone()),
        })
        .mount(&cdn)
        .await;
    let origin = origin_redirecting_to(&on_localhost(&cdn, "/blob")).await;
    let url = Url::parse(&format!("{}/resolve/model.onnx", origin.uri())).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let downloader = Downloader::new(UpdateHttp::with_hosts("Flaxative/test", LOCAL_AND_CDN));
    downloader
        .download(&asset(url, &bytes), dir.path(), |_, _| {})
        .await
        .expect("downloaded");
    let seen = seen.lock().unwrap();
    assert!(!seen.is_empty());
    for headers in seen.iter() {
        for (name, _) in headers {
            assert!(name != "cookie" && name != "referer", "sent {name}");
        }
    }
}

#[tokio::test]
async fn updater_policy_unchanged() {
    // `UpdateHttp::new` still follows only same-origin redirects: a 302 to another port is
    // not followed (the existing rule of `tests/update_download.rs`).
    let bytes = body();
    let cdn = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
        .mount(&cdn)
        .await;
    let origin = origin_redirecting_to(&format!("{}/blob", cdn.uri())).await;
    let url = Url::parse(&format!("{}/resolve/model.onnx", origin.uri())).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let downloader = Downloader::new(UpdateHttp::new("Flaxative/test"));
    assert!(
        downloader
            .download(&asset(url, &bytes), dir.path(), |_, _| {})
            .await
            .is_err()
    );
    assert!(cdn.received_requests().await.unwrap().is_empty());
}

#[test]
fn natural_voice_hosts_are_hugging_face() {
    let http = UpdateHttp::with_hosts("t", NATURAL_VOICE_HOSTS);
    for allowed in [
        "https://huggingface.co/onnx-community/x",
        "https://us.aws.cdn.hf.co/xet-bridge-us/1/2",
        "https://cas-bridge.xethub.hf.co/a",
    ] {
        assert!(http.allows(&Url::parse(allowed).unwrap()), "{allowed}");
    }
    for refused in [
        "https://evil.example/huggingface.co",
        "https://huggingface.co.evil.example/",
        "https://nothf.co/",
        "https://hf.co.evil.example/",
        "https://fluxer.forked.io/",
    ] {
        assert!(!http.allows(&Url::parse(refused).unwrap()), "{refused}");
    }
    // The updater's client has no list: it allows any first URL (its own origin rule holds).
    assert!(UpdateHttp::new("t").allows(&Url::parse("https://git.forked.io/x").unwrap()));
}

#[test]
fn natural_voice_dir_is_under_data() {
    let root = tempfile::tempdir().unwrap();
    let paths = Paths::under(root.path());
    assert_eq!(
        paths.natural_voice_dir(),
        paths.data_dir.join("natural-voice")
    );
}

#[test]
fn free_bytes_of_a_missing_dir_reads_its_parent() {
    let root = tempfile::tempdir().unwrap();
    let missing = root.path().join("a").join("b").join("natural-voice");
    let free = free_bytes(&missing).expect("the nearest existing ancestor is measured");
    assert!(free > 0);
    assert_eq!(
        free_bytes(root.path()).unwrap() / (1 << 20),
        free / (1 << 20)
    );
}

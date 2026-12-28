//! `Downloader`: resumable, verified downloads against a local wiremock server (Text chat 72,
//! update §5.1). No test touches the network beyond loopback.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use flaxative_platform::update::{
    CancelToken, DownloadError, Downloader, PROGRESS_INTERVAL, UpdateHttp,
};
use fluxer_proto::update::{Asset, AssetKind};
use sha2::{Digest, Sha256};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const NAME: &str = "Flaxative-2026.1113.412-linux-x86_64.AppImage";
const ASSET_PATH: &str = "/charles/fluxer-native/releases/download/native-2026.1113.412/asset";

/// A body large enough to arrive in several chunks.
fn body(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| u8::try_from((i * 31 + i / 7) % 251).expect("< 256"))
        .collect()
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn asset_on(server: &MockServer, bytes: &[u8]) -> Asset {
    Asset {
        name: NAME.to_owned(),
        url: Url::parse(&format!("{}{ASSET_PATH}", server.uri())).expect("url"),
        sha256: sha256(bytes),
        size: u64::try_from(bytes.len()).expect("size"),
        kind: AssetKind::AppImage,
        velopack: None,
    }
}

fn downloader() -> Downloader {
    Downloader::new(UpdateHttp::new("Flaxative/test"))
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("read dir")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn part(dir: &Path) -> PathBuf {
    dir.join(format!("{NAME}.part"))
}

/// A static file server that answers `Range: bytes=N-` with `206` when `If-Range` (if sent)
/// matches its ETag, as Forgejo's attachment store does.
struct Ranged {
    body: Vec<u8>,
    etag: &'static str,
    honour_range: bool,
}

impl Respond for Ranged {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let header = |name: &str| {
            request
                .headers
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        let start = header("range").and_then(|range| {
            range
                .strip_prefix("bytes=")?
                .strip_suffix('-')?
                .parse::<usize>()
                .ok()
        });
        let if_range_ok = header("if-range").is_none_or(|value| value == self.etag);
        match start {
            Some(start) if self.honour_range && if_range_ok => {
                if start >= self.body.len() {
                    return ResponseTemplate::new(416);
                }
                ResponseTemplate::new(206)
                    .insert_header("ETag", self.etag)
                    .insert_header(
                        "Content-Range",
                        format!("bytes {start}-{}/{}", self.body.len() - 1, self.body.len())
                            .as_str(),
                    )
                    .set_body_bytes(self.body[start..].to_vec())
            }
            _ => ResponseTemplate::new(200)
                .insert_header("ETag", self.etag)
                .set_body_bytes(self.body.clone()),
        }
    }
}

async fn serve(server: &MockServer, ranged: Ranged) {
    Mock::given(method("GET"))
        .and(path(ASSET_PATH))
        .respond_with(ranged)
        .mount(server)
        .await;
}

/// Starts a download and cancels it after the first progress report: leaves a `.part`.
async fn interrupted(downloader: &Downloader, asset: &Asset, dir: &Path) -> u64 {
    let token = downloader.cancel.clone();
    let result = downloader
        .download(asset, dir, move |_, _| token.cancel())
        .await;
    assert_eq!(result.expect_err("cancelled"), DownloadError::Cancelled);
    let len = fs::metadata(part(dir)).expect("part file kept").len();
    assert!(len > 0 && len < asset.size, "{len}");
    len
}

#[tokio::test]
async fn downloads_verifies_and_renames() {
    let server = MockServer::start().await;
    let bytes = body(300_000);
    serve(
        &server,
        Ranged {
            body: bytes.clone(),
            etag: "\"v1\"",
            honour_range: true,
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let staged = downloader()
        .download(&asset_on(&server, &bytes), dir.path(), |_, _| {})
        .await
        .expect("download");
    assert_eq!(staged.path, dir.path().join(NAME));
    assert_eq!(fs::read(&staged.path).expect("read"), bytes);
    assert_eq!(files_in(dir.path()), vec![NAME.to_owned()]);
}

#[tokio::test]
async fn an_existing_verified_file_is_not_downloaded_again() {
    let server = MockServer::start().await;
    let bytes = body(1000);
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().expect("temp dir");
    fs::write(dir.path().join(NAME), &bytes).expect("write");
    let staged = downloader()
        .download(&asset_on(&server, &bytes), dir.path(), |_, _| {})
        .await
        .expect("already there");
    assert_eq!(staged.path, dir.path().join(NAME));
}

#[tokio::test]
async fn resumes_with_range_and_if_range() {
    let server = MockServer::start().await;
    let bytes = body(4 << 20);
    serve(
        &server,
        Ranged {
            body: bytes.clone(),
            etag: "\"v1\"",
            honour_range: true,
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let asset = asset_on(&server, &bytes);
    let have = interrupted(&downloader(), &asset, dir.path()).await;

    let staged = downloader()
        .download(&asset, dir.path(), |_, _| {})
        .await
        .expect("resumed");
    assert_eq!(fs::read(&staged.path).expect("read"), bytes);
    assert_eq!(files_in(dir.path()), vec![NAME.to_owned()]);

    let requests = server.received_requests().await.expect("recording");
    let last = requests.last().expect("second request");
    assert_eq!(
        last.headers.get("range").and_then(|v| v.to_str().ok()),
        Some(format!("bytes={have}-").as_str())
    );
    assert_eq!(
        last.headers.get("if-range").and_then(|v| v.to_str().ok()),
        Some("\"v1\"")
    );
}

#[tokio::test]
async fn changed_etag_restarts_from_zero() {
    let server = MockServer::start().await;
    let old = body(4 << 20);
    serve(
        &server,
        Ranged {
            body: old.clone(),
            etag: "\"v1\"",
            honour_range: true,
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    // Same name, size and hash on both sides: only the validator changed (a re-upload).
    let asset = asset_on(&server, &old);
    interrupted(&downloader(), &asset, dir.path()).await;

    server.reset().await;
    serve(
        &server,
        Ranged {
            body: old.clone(),
            etag: "\"v2\"",
            honour_range: true,
        },
    )
    .await;
    let staged = downloader()
        .download(&asset, dir.path(), |_, _| {})
        .await
        .expect("restarted");
    assert_eq!(fs::read(&staged.path).expect("read"), old);
}

#[tokio::test]
async fn full_body_instead_of_partial_restarts() {
    let server = MockServer::start().await;
    let bytes = body(4 << 20);
    serve(
        &server,
        Ranged {
            body: bytes.clone(),
            etag: "\"v1\"",
            honour_range: true,
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let asset = asset_on(&server, &bytes);
    interrupted(&downloader(), &asset, dir.path()).await;

    server.reset().await;
    serve(
        &server,
        Ranged {
            body: bytes.clone(),
            etag: "\"v1\"",
            honour_range: false,
        },
    )
    .await;
    let staged = downloader()
        .download(&asset, dir.path(), |_, _| {})
        .await
        .expect("restarted");
    assert_eq!(fs::read(&staged.path).expect("read"), bytes);
}

#[tokio::test]
async fn size_mismatch_deletes_the_file() {
    let server = MockServer::start().await;
    let bytes = body(1000);
    serve(
        &server,
        Ranged {
            body: bytes[..600].to_vec(),
            etag: "\"v1\"",
            honour_range: true,
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let error = downloader()
        .download(&asset_on(&server, &bytes), dir.path(), |_, _| {})
        .await
        .expect_err("short");
    assert_eq!(error, DownloadError::SizeMismatch);
    assert!(
        files_in(dir.path()).is_empty(),
        "{:?}",
        files_in(dir.path())
    );
}

#[tokio::test]
async fn sha256_mismatch_deletes_the_file() {
    let server = MockServer::start().await;
    let bytes = body(1000);
    serve(
        &server,
        Ranged {
            body: bytes.clone(),
            etag: "\"v1\"",
            honour_range: true,
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let mut asset = asset_on(&server, &bytes);
    asset.sha256 = [0; 32];
    let error = downloader()
        .download(&asset, dir.path(), |_, _| {})
        .await
        .expect_err("bad hash");
    assert_eq!(error, DownloadError::Sha256Mismatch);
    assert!(
        files_in(dir.path()).is_empty(),
        "{:?}",
        files_in(dir.path())
    );
}

#[tokio::test]
async fn never_writes_past_the_manifest_size() {
    let server = MockServer::start().await;
    let bytes = body(1 << 20);
    serve(
        &server,
        Ranged {
            body: bytes.clone(),
            etag: "\"v1\"",
            honour_range: true,
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    // The manifest says 1000 bytes; the server sends a megabyte.
    let mut asset = asset_on(&server, &bytes[..1000]);
    asset.size = 1000;
    let largest = Arc::new(Mutex::new(0_u64));
    let seen = Arc::clone(&largest);
    let error = downloader()
        .download(&asset, dir.path(), move |received, _| {
            let mut seen = seen.lock().expect("lock");
            *seen = (*seen).max(received);
        })
        .await
        .expect_err("too large");
    assert_eq!(error, DownloadError::TooLarge);
    assert!(*largest.lock().expect("lock") <= 1000);
    assert!(
        files_in(dir.path()).is_empty(),
        "{:?}",
        files_in(dir.path())
    );
}

#[tokio::test]
async fn cancel_keeps_the_part_file_for_resume() {
    let server = MockServer::start().await;
    let bytes = body(4 << 20);
    serve(
        &server,
        Ranged {
            body: bytes.clone(),
            etag: "\"v1\"",
            honour_range: true,
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let asset = asset_on(&server, &bytes);
    interrupted(&downloader(), &asset, dir.path()).await;
    let names = files_in(dir.path());
    assert_eq!(
        names,
        vec![format!("{NAME}.part"), format!("{NAME}.part.meta")]
    );

    // A token cancelled before the start stops at once and keeps what is there.
    let cancelled = downloader();
    cancelled.cancel.cancel();
    assert!(cancelled.cancel.is_cancelled());
    // A fresh token is not cancelled.
    assert!(!CancelToken::new().is_cancelled());
    let error = cancelled
        .download(&asset, dir.path(), |_, _| {})
        .await
        .expect_err("cancelled");
    assert_eq!(error, DownloadError::Cancelled);
    assert_eq!(files_in(dir.path()), names);
}

#[tokio::test]
async fn progress_is_reported_and_throttled() {
    let server = MockServer::start().await;
    let bytes = body(8 << 20);
    serve(
        &server,
        Ranged {
            body: bytes.clone(),
            etag: "\"v1\"",
            honour_range: true,
        },
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let reports = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&reports);
    let started = Instant::now();
    downloader()
        .download(
            &asset_on(&server, &bytes),
            dir.path(),
            move |received, total| {
                sink.lock().expect("lock").push((received, total));
            },
        )
        .await
        .expect("download");
    let elapsed = started.elapsed();
    let reports = reports.lock().expect("lock").clone();
    let total = u64::try_from(bytes.len()).expect("size");
    assert_eq!(reports.last(), Some(&(total, total)));
    assert!(reports.iter().all(|(_, t)| *t == total));
    assert!(reports.windows(2).all(|w| w[0].0 <= w[1].0));
    // At most one report per interval, plus the first and the last.
    let allowed = elapsed.as_millis() / PROGRESS_INTERVAL.as_millis() + 2;
    assert!(
        reports.len() as u128 <= allowed,
        "{} reports in {elapsed:?}",
        reports.len()
    );
}

#[tokio::test]
async fn errors_never_contain_the_url() {
    // A refused connection: nothing listens on a port that was just released (wiremock keeps
    // its servers in a pool, so a dropped one still answers).
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port();
    let bytes = body(1000);
    let mut asset = asset_on(&MockServer::start().await, &bytes);
    asset.url = Url::parse(&format!("http://127.0.0.1:{port}{ASSET_PATH}")).expect("url");
    let dir = tempfile::tempdir().expect("temp dir");
    let error = downloader()
        .download(&asset, dir.path(), |_, _| {})
        .await
        .expect_err("no server");
    assert_eq!(error, DownloadError::Network);

    let all = [
        error,
        DownloadError::Http(404),
        DownloadError::TooLarge,
        DownloadError::SizeMismatch,
        DownloadError::Sha256Mismatch,
        DownloadError::NoSpace,
        DownloadError::ReadOnly,
        DownloadError::Io("permission denied".into()),
        DownloadError::FeedsDisagree,
        DownloadError::Cancelled,
    ];
    let host = asset.url.host_str().expect("host").to_owned();
    for error in all {
        let text = error.to_string();
        assert!(!text.is_empty());
        for needle in ["http", "://", host.as_str(), ASSET_PATH, NAME] {
            assert!(!text.contains(needle), "{text:?} contains {needle:?}");
        }
    }
}

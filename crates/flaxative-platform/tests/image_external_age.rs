//! External proxy pictures age out (#1526, fix 4): a URL under `.../external/...` on a media host
//! (embed images, link previews, video posters, GIF picker previews) names a remote address,
//! not a picture, so a copy fetched more than `EXTERNAL_MAX_AGE` (7 days) ago is not served: it
//! is fetched again. The fetch time is kept with the file (not its modification time, which is
//! the last read), so it survives restarts. A refresh that fails keeps showing the old copy,
//! except a 404 or 410, which drops it; time metadata that cannot be read is treated as expired.
//! Every other URL family never expires.
//!
//! Every server here is local (wiremock on `127.0.0.1`); the clock is the test's.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use flaxative_platform::images::{
    ATTACHMENT_MAX_AGE, DEFAULT_MAX_MEM_BYTES, EXTERNAL_MAX_AGE, ImageCache, ImageCacheError,
};
use flaxative_platform::media_source::MediaHttp;
use flaxative_ui::images::{ImageLoader, LoadedImage};
use image::{ImageFormat, Rgba, RgbaImage};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PREVIEW: &str = "/media/external/c2lnbmF0dXJl/https/news.example/og.png";
const ATTACHMENT: &str = "/media/attachments/1445/1560/cat.png";
const DAY: u64 = 24 * 60 * 60;
/// The tests' first fetch: 2027-01-15.
const T0: u64 = 1_800_000_000;

fn picture(blue: u8) -> RgbaImage {
    RgbaImage::from_fn(10, 10, |x, y| {
        #[allow(clippy::cast_possible_truncation)]
        Rgba([x as u8, y as u8, blue, 255])
    })
}

fn png(image: &RgbaImage) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, ImageFormat::Png)
        .expect("encode");
    bytes.into_inner()
}

async fn answer(server: &MockServer, route: &str, response: ResponseTemplate) {
    server.reset().await;
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(response)
        .mount(server)
        .await;
}

async fn serve(server: &MockServer, route: &str, image: &RgbaImage) {
    answer(
        server,
        route,
        ResponseTemplate::new(200).set_body_raw(png(image), "image/png"),
    )
    .await;
}

/// Requests the server saw since its last reset.
async fn hits(server: &MockServer) -> usize {
    server.received_requests().await.unwrap_or_default().len()
}

/// The test's clock, in seconds since the Unix epoch.
#[derive(Clone)]
struct Clock(Arc<AtomicU64>);

impl Clock {
    fn at(seconds: u64) -> Self {
        Self(Arc::new(AtomicU64::new(seconds)))
    }

    fn set(&self, seconds: u64) {
        self.0.store(seconds, Ordering::SeqCst);
    }
}

/// A cache on `dir` whose media host is `media` and whose clock is `clock`.
fn cache_for(dir: &Path, media: &MockServer, clock: &Clock) -> ImageCache {
    let http = MediaHttp::new();
    let time = Arc::clone(&clock.0);
    let cache = ImageCache::with_http(dir, DEFAULT_MAX_MEM_BYTES, &http)
        .with_clock(move || UNIX_EPOCH + Duration::from_secs(time.load(Ordering::SeqCst)));
    http.set_media_hosts([&Url::parse(&format!("{}/media/", media.uri())).expect("url")]);
    cache
}

fn url(server: &MockServer, route: &str) -> Url {
    // An `ex` far ahead (2106): an attachment's URL is always one that may refresh it.
    Url::parse(&format!(
        "{}{route}?width=400&height=209&ex=ffffffff",
        server.uri()
    ))
    .expect("url")
}

fn files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir.join("images"))
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

#[test]
fn the_age_is_seven_days() {
    assert_eq!(EXTERNAL_MAX_AGE, Duration::from_secs(7 * DAY));
}

#[tokio::test]
async fn within_seven_days_no_request() {
    let media = MockServer::start().await;
    serve(&media, PREVIEW, &picture(10)).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Clock::at(T0);
    let cache = cache_for(dir.path(), &media, &clock);
    let preview = url(&media, PREVIEW);
    cache.get(&preview).await.expect("first");
    clock.set(T0 + 7 * DAY - 60);
    cache.get(&preview).await.expect("from memory");
    // A restart reads the fetch time from the file, whatever its modification time says.
    let next_run = cache_for(dir.path(), &media, &clock);
    assert_eq!(
        next_run.get(&preview).await.expect("from disk"),
        LoadedImage::Still(picture(10))
    );
    assert_eq!(hits(&media).await, 1);
}

#[tokio::test]
async fn after_seven_days_one_request_and_the_new_picture() {
    let media = MockServer::start().await;
    serve(&media, PREVIEW, &picture(10)).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Clock::at(T0);
    let cache = cache_for(dir.path(), &media, &clock);
    let preview = url(&media, PREVIEW);
    cache.get(&preview).await.expect("first");
    // The site changed its picture.
    serve(&media, PREVIEW, &picture(220)).await;
    clock.set(T0 + 7 * DAY + 1);
    assert_eq!(
        cache.get(&preview).await.expect("refreshed in memory"),
        LoadedImage::Still(picture(220))
    );
    assert_eq!(hits(&media).await, 1);
    // Expired on disk too, for a new run: one request.
    serve(&media, PREVIEW, &picture(120)).await;
    clock.set(T0 + 15 * DAY);
    let next_run = cache_for(dir.path(), &media, &clock);
    assert_eq!(
        next_run.get(&preview).await.expect("refreshed from disk"),
        LoadedImage::Still(picture(120))
    );
    assert_eq!(hits(&media).await, 1);
    // The refresh's own fetch time is kept: a day later, no request.
    clock.set(T0 + 16 * DAY);
    let later_run = cache_for(dir.path(), &media, &clock);
    assert_eq!(
        later_run.get(&preview).await.expect("from disk"),
        LoadedImage::Still(picture(120))
    );
    assert_eq!(hits(&media).await, 1);
    assert_eq!(files(dir.path()).len(), 1, "replaced in place");
}

/// A refresh that fails (the server erring, or not answering at all) shows the old picture,
/// and the next load tries again.
#[tokio::test]
async fn a_failed_refresh_keeps_the_old_picture() {
    let media = MockServer::start().await;
    serve(&media, PREVIEW, &picture(10)).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Clock::at(T0);
    let preview = url(&media, PREVIEW);
    cache_for(dir.path(), &media, &clock)
        .get(&preview)
        .await
        .expect("first");
    clock.set(T0 + 8 * DAY);
    answer(&media, PREVIEW, ResponseTemplate::new(503)).await;
    let cache = cache_for(dir.path(), &media, &clock);
    for _ in 0..2 {
        assert_eq!(
            cache.get(&preview).await.expect("the old copy"),
            LoadedImage::Still(picture(10))
        );
    }
    assert_eq!(hits(&media).await, 2, "each load tried the server");
    assert_eq!(files(dir.path()).len(), 1);

    // No server at all at that address.
    // Not from wiremock's pool: dropped, it stops listening.
    let gone = MockServer::builder().start().await;
    let address = url(&gone, PREVIEW);
    serve(&gone, PREVIEW, &picture(40)).await;
    let gone_dir = tempfile::tempdir().expect("tempdir");
    let gone_cache = cache_for(gone_dir.path(), &gone, &clock);
    gone_cache.get(&address).await.expect("first");
    let http = MediaHttp::new();
    let time = Arc::clone(&clock.0);
    let restarted = ImageCache::with_http(gone_dir.path(), DEFAULT_MAX_MEM_BYTES, &http)
        .with_clock(move || UNIX_EPOCH + Duration::from_secs(time.load(Ordering::SeqCst)));
    http.set_media_hosts([&address]);
    let address_of = *gone.address();
    drop(gone);
    for _ in 0..200 {
        if std::net::TcpStream::connect(address_of).is_err() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    clock.set(T0 + 16 * DAY);
    assert_eq!(
        restarted
            .get(&address)
            .await
            .expect("the old copy, offline"),
        LoadedImage::Still(picture(40))
    );
}

/// A 404 or 410 says the picture is gone: the old copy is dropped.
#[tokio::test]
async fn a_missing_picture_is_dropped() {
    for status in [404, 410] {
        let media = MockServer::start().await;
        serve(&media, PREVIEW, &picture(10)).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let clock = Clock::at(T0);
        let preview = url(&media, PREVIEW);
        let cache = cache_for(dir.path(), &media, &clock);
        cache.get(&preview).await.expect("first");
        clock.set(T0 + 8 * DAY);
        answer(&media, PREVIEW, ResponseTemplate::new(status)).await;
        let error = cache.get(&preview).await.expect_err("gone");
        assert!(
            matches!(error, ImageCacheError::Status(code) if code == status),
            "{error:?}"
        );
        assert!(files(dir.path()).is_empty(), "{status}: the file is gone");
        assert!(!cache.is_in_memory(&preview));
    }
}

/// Time metadata that cannot be read, a file cut short or a fetch time far in the future: the
/// copy is treated as expired (one request), never a crash.
#[tokio::test]
async fn unreadable_time_metadata_is_expired() {
    for route in [PREVIEW, ATTACHMENT] {
        unreadable_time_metadata_is_expired_at(route).await;
    }
}

async fn unreadable_time_metadata_is_expired_at(route: &str) {
    let media = MockServer::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Clock::at(T0);
    let preview = url(&media, route);
    serve(&media, route, &picture(10)).await;
    cache_for(dir.path(), &media, &clock)
        .get(&preview)
        .await
        .expect("first");
    let [file] = files(dir.path()).try_into().expect("one file");
    let original = std::fs::read(&file).expect("read");
    let far_future = (T0 + 365 * DAY).to_le_bytes();
    let corruptions: Vec<Vec<u8>> = vec![
        Vec::new(),
        original[..5].to_vec(),
        original[..16].to_vec(),
        [b"XXXXXXXX".as_slice(), &original[8..]].concat(),
        [
            &original[..8],
            u64::MAX.to_le_bytes().as_slice(),
            &original[16..],
        ]
        .concat(),
        [&original[..8], far_future.as_slice(), &original[16..]].concat(),
        [&original[..16], b"not a picture".as_slice()].concat(),
        // The body alone, as a build without the header wrote it.
        original[16..].to_vec(),
    ];
    for (n, corrupt) in corruptions.into_iter().enumerate() {
        std::fs::write(&file, &corrupt).expect("corrupt");
        serve(&media, route, &picture(10)).await;
        let cache = cache_for(dir.path(), &media, &clock);
        assert_eq!(
            cache.get(&preview).await.expect("fetched again"),
            LoadedImage::Still(picture(10)),
            "{route}: corruption {n}"
        );
        assert_eq!(hits(&media).await, 1, "{route}: corruption {n}");
        assert_eq!(
            std::fs::read(&file).expect("rewritten"),
            original,
            "{route}: corruption {n}"
        );
    }
}

/// Avatars, stickers and emoji are never refreshed by age; `/external/` and `/attachments/`
/// off the media hosts are not loaded at all (#1497).
#[tokio::test]
async fn other_url_families_never_expire() {
    let media = MockServer::start().await;
    let stranger = MockServer::start().await;
    let routes = [
        "/media/avatars/1/abc.png",
        "/media/stickers/9.webp",
        "/media/emojis/123.webp",
    ];
    for route in routes {
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_raw(png(&picture(5)), "image/png"))
            .mount(&media)
            .await;
    }
    serve(&stranger, PREVIEW, &picture(5)).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Clock::at(T0);
    let urls: Vec<Url> = routes.iter().map(|route| url(&media, route)).collect();
    let cache = cache_for(dir.path(), &media, &clock);
    for stranger in [url(&stranger, PREVIEW), url(&stranger, ATTACHMENT)] {
        assert!(matches!(
            cache.get(&stranger).await,
            Err(ImageCacheError::NotAllowed)
        ));
    }
    for target in &urls {
        cache.get(target).await.expect("first");
    }
    clock.set(T0 + 400 * DAY);
    for target in &urls {
        cache.get(target).await.expect("from memory");
    }
    let next_run = cache_for(dir.path(), &media, &clock);
    for target in &urls {
        next_run.get(target).await.expect("from disk");
    }
    assert_eq!(hits(&media).await, routes.len());
    assert_eq!(hits(&stranger).await, 0);
}

/// The fetch time is not the modification time: a file read every day (its modification time
/// refreshed each read) still ages from its fetch.
#[tokio::test]
async fn reading_does_not_renew_the_fetch_time() {
    let media = MockServer::start().await;
    serve(&media, PREVIEW, &picture(10)).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Clock::at(T0);
    let preview = url(&media, PREVIEW);
    for day in 0..7 {
        clock.set(T0 + day * DAY);
        cache_for(dir.path(), &media, &clock)
            .get(&preview)
            .await
            .expect("load");
        let [file] = files(dir.path()).try_into().expect("one file");
        // As if a whole day passed since that read.
        std::fs::File::options()
            .write(true)
            .open(&file)
            .and_then(|handle| handle.set_modified(SystemTime::now()))
            .expect("touch");
    }
    assert_eq!(hits(&media).await, 1);
    clock.set(T0 + 7 * DAY + 1);
    cache_for(dir.path(), &media, &clock)
        .get(&preview)
        .await
        .expect("load");
    assert_eq!(hits(&media).await, 2);
}

/// Whether a refresh of the expired copy at `route`, answered `status`, keeps it: loads it at
/// `T0`, answers `status` `max_age` later and returns whether the old picture was shown and its
/// file kept (and checks the two agree).
async fn refresh_keeps_the_copy(route: &str, max_age: u64, status: u16) -> bool {
    let media = MockServer::start().await;
    serve(&media, route, &picture(10)).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Clock::at(T0);
    let target = url(&media, route);
    let cache = cache_for(dir.path(), &media, &clock);
    cache.get(&target).await.expect("first");
    clock.set(T0 + max_age + 1);
    answer(&media, route, ResponseTemplate::new(status)).await;
    let shown = match cache.get(&target).await {
        Ok(image) => {
            assert_eq!(image, LoadedImage::Still(picture(10)), "{status}");
            true
        }
        Err(error) => {
            assert!(
                matches!(error, ImageCacheError::Status(code) if code == status),
                "{status}: {error:?}"
            );
            false
        }
    };
    let kept = !files(dir.path()).is_empty();
    assert_eq!(shown, kept, "{status}: shown and kept agree");
    assert!(
        !cache.is_in_memory(&target),
        "{status}: never back in memory"
    );
    shown
}

/// The media proxy passes the origin's 4xx through (a deleted picture is often 403; a URL it
/// newly refuses is 400, a signature that no longer verifies 401): any of them but 408 and 429
/// drops the copy. Transport-like failures (5xx, the proxy's 502, 408, 429) keep it.
#[tokio::test]
async fn a_client_error_drops_the_copy_a_server_error_keeps_it() {
    for status in [400, 401, 403, 404, 410, 451] {
        assert!(
            !refresh_keeps_the_copy(PREVIEW, 7 * DAY, status).await,
            "{status} drops"
        );
    }
    for status in [408, 429, 500, 502, 503] {
        assert!(
            refresh_keeps_the_copy(PREVIEW, 7 * DAY, status).await,
            "{status} keeps"
        );
    }
}

/// Refreshing one entry again and again replaces its file: the disk tally stays the
/// directory's real size (an overwrite counts its new size less the old one's).
#[tokio::test]
async fn refreshes_keep_the_disk_tally_true() {
    let media = MockServer::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Clock::at(T0);
    let preview = url(&media, PREVIEW);
    let cache = cache_for(dir.path(), &media, &clock);
    for round in 0..10u8 {
        clock.set(T0 + u64::from(round) * 8 * DAY);
        // Each time another picture, of another size.
        let image = RgbaImage::from_fn(10 + u32::from(round), 10, |x, y| {
            #[allow(clippy::cast_possible_truncation)]
            Rgba([x as u8 * round, y as u8, round, 255])
        });
        serve(&media, PREVIEW, &image).await;
        assert_eq!(
            cache.get(&preview).await.expect("refreshed"),
            LoadedImage::Still(image)
        );
        assert_eq!(hits(&media).await, 1, "round {round}");
        let real: u64 = files(dir.path())
            .iter()
            .map(|file| std::fs::metadata(file).expect("metadata").len())
            .sum();
        assert_eq!(cache.disk_bytes(), Some(real), "round {round}");
    }
}

#[test]
fn attachments_age_in_thirty_days() {
    assert_eq!(ATTACHMENT_MAX_AGE, Duration::from_secs(30 * DAY));
}

/// A message attachment is keyed without its signature (fix 3), so nothing else ever asks the
/// server again: past 30 days since its fetch it is fetched again with the URL in hand.
#[tokio::test]
async fn attachments_are_fetched_again_after_thirty_days() {
    let media = MockServer::start().await;
    serve(&media, ATTACHMENT, &picture(10)).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Clock::at(T0);
    let signed =
        |query: &str| Url::parse(&format!("{}{ATTACHMENT}?{query}", media.uri())).expect("url");
    let first = signed("ex=ffffff01&is=2&hm=3&width=320");
    let cache = cache_for(dir.path(), &media, &clock);
    cache.get(&first).await.expect("first");
    clock.set(T0 + 30 * DAY - 60);
    let later = signed("ex=ffffff05&is=6&hm=7&width=320");
    cache.get(&later).await.expect("from memory");
    cache_for(dir.path(), &media, &clock)
        .get(&later)
        .await
        .expect("from disk");
    assert_eq!(hits(&media).await, 1);

    serve(&media, ATTACHMENT, &picture(99)).await;
    clock.set(T0 + 30 * DAY + 1);
    let current = signed("ex=ffffff09&is=8&hm=7&width=320");
    assert_eq!(
        cache.get(&current).await.expect("refreshed"),
        LoadedImage::Still(picture(99))
    );
    let asked: Vec<String> = media
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .map(|request| request.url.query().unwrap_or("").to_owned())
        .collect();
    assert_eq!(
        asked,
        vec!["ex=ffffff09&is=8&hm=7&width=320".to_owned()],
        "the URL in hand"
    );
    assert_eq!(files(dir.path()).len(), 1);
}

/// As for external pictures: a client error but 408 and 429 drops an expired attachment (a
/// takedown), anything else keeps it.
#[tokio::test]
async fn an_attachment_refresh_drops_on_a_client_error_only() {
    for status in [400, 401, 403, 404, 410] {
        assert!(
            !refresh_keeps_the_copy(ATTACHMENT, 30 * DAY, status).await,
            "{status} drops"
        );
    }
    for status in [408, 429, 500, 502, 503] {
        assert!(
            refresh_keeps_the_copy(ATTACHMENT, 30 * DAY, status).await,
            "{status} keeps"
        );
    }
}

/// `is_in_memory` agrees with `get`: an entry past its age is not answered from memory.
#[tokio::test]
async fn an_expired_entry_is_not_in_memory() {
    for (route, max_age) in [(PREVIEW, 7 * DAY), (ATTACHMENT, 30 * DAY)] {
        let media = MockServer::start().await;
        serve(&media, route, &picture(10)).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let clock = Clock::at(T0);
        let target = url(&media, route);
        let cache = cache_for(dir.path(), &media, &clock);
        cache.get(&target).await.expect("first");
        clock.set(T0 + max_age - 1);
        assert!(cache.is_in_memory(&target), "{route}: still fresh");
        clock.set(T0 + max_age);
        assert!(!cache.is_in_memory(&target), "{route}: past its age");
    }
}

fn hex(text: &str) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// An external URL's entry has a key of its own: a headered file under its plain versioned key
/// is never read as its entry, and a headered file under an ordinary URL's key is never read
/// as a picture.
#[tokio::test]
async fn headered_and_plain_files_are_never_read_for_each_other() {
    let media = MockServer::start().await;
    let avatar = "/media/avatars/1/abc.png";
    serve(&media, PREVIEW, &picture(10)).await;
    Mock::given(method("GET"))
        .and(path(avatar))
        .respond_with(ResponseTemplate::new(200).set_body_raw(png(&picture(10)), "image/png"))
        .mount(&media)
        .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let images = dir.path().join("images");
    std::fs::create_dir_all(&images).expect("dir");
    let preview = url(&media, PREVIEW);
    let avatar_url = url(&media, avatar);
    let version = flaxative_platform::images::IMAGE_CACHE_VERSION;
    // A headered file of another picture, fetched now, under the plain key of the external
    // URL: what its entry would be if the two families shared keys.
    let mut headered = b"FLXEXT\x00\x01".to_vec();
    headered.extend_from_slice(&T0.to_le_bytes());
    headered.extend_from_slice(&png(&picture(200)));
    std::fs::write(
        images.join(hex(&format!("v{version}:{preview}"))),
        &headered,
    )
    .expect("plant");
    // The same under the avatar's plain key: not a picture to an ordinary load.
    std::fs::write(
        images.join(hex(&format!("v{version}:{avatar_url}"))),
        &headered,
    )
    .expect("plant");

    let clock = Clock::at(T0);
    let cache = cache_for(dir.path(), &media, &clock);
    assert_eq!(
        cache.get(&preview).await.expect("external"),
        LoadedImage::Still(picture(10))
    );
    assert_eq!(
        cache.get(&avatar_url).await.expect("avatar"),
        LoadedImage::Still(picture(10))
    );
    assert_eq!(hits(&media).await, 2, "both from the server");
}

/// A signed attachment URL at `ATTACHMENT` whose `ex` is `expires` (hex Unix seconds, as the
/// media proxy writes it).
fn signed_at(server: &MockServer, expires: &str) -> Url {
    Url::parse(&format!(
        "{}{ATTACHMENT}?ex={expires}&is=6a000000&hm=0123abcd&width=320",
        server.uri()
    ))
    .expect("url")
}

/// An attachment cached at `T0` (fetched with a URL valid then), now `30 days + 1 s` old.
async fn expired_attachment_copy() -> (MockServer, tempfile::TempDir, Clock, ImageCache) {
    let media = MockServer::start().await;
    serve(&media, ATTACHMENT, &picture(10)).await;
    let dir = tempfile::tempdir().expect("tempdir");
    let clock = Clock::at(T0);
    let cache = cache_for(dir.path(), &media, &clock);
    cache
        .get(&signed_at(&media, &format!("{:x}", T0 + DAY)))
        .await
        .expect("first");
    clock.set(T0 + 30 * DAY + 1);
    media.reset().await;
    (media, dir, clock, cache)
}

/// The URL in hand is stale (its `ex` passed): a refresh would only learn that, so nothing is
/// asked and the old copy is shown and kept; the same attachment under a current signature then
/// refreshes it.
#[tokio::test]
async fn an_expired_signature_does_not_refresh_an_old_attachment() {
    let (media, dir, clock, cache) = expired_attachment_copy().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&media)
        .await;
    let now = T0 + 30 * DAY + 1;
    let stale_url = signed_at(&media, &format!("{:x}", now - 3600));
    for _ in 0..2 {
        assert_eq!(
            cache.get(&stale_url).await.expect("the old copy"),
            LoadedImage::Still(picture(10))
        );
    }
    assert_eq!(hits(&media).await, 0, "nothing asked with a stale URL");
    assert_eq!(files(dir.path()).len(), 1, "the copy is kept");
    assert!(
        !cache.is_in_memory(&stale_url),
        "not kept in memory as fresh"
    );

    // Under a signature valid for another day: one request, the new picture.
    serve(&media, ATTACHMENT, &picture(99)).await;
    let fresh_url = signed_at(&media, &format!("{:x}", now + DAY));
    assert_eq!(
        cache.get(&fresh_url).await.expect("refreshed"),
        LoadedImage::Still(picture(99))
    );
    assert_eq!(hits(&media).await, 1);
    let _ = clock;
}

/// The same through `load_shared`: the old copy is not kept in memory, and a view still holding
/// it does not keep the next load from getting the refreshed picture.
#[tokio::test]
async fn a_shared_stale_attachment_is_replaced_by_its_refresh() {
    let (media, _dir, _clock, cache) = expired_attachment_copy().await;
    let now = T0 + 30 * DAY + 1;
    let stale_url = signed_at(&media, &format!("{:x}", now - 3600));
    let old = cache
        .load_shared(stale_url.clone())
        .await
        .expect("the old copy");
    assert_eq!(*old, LoadedImage::Still(picture(10)));
    assert_eq!(hits(&media).await, 0);
    assert!(!cache.is_in_memory(&stale_url));

    serve(&media, ATTACHMENT, &picture(99)).await;
    let fresh_url = signed_at(&media, &format!("{:x}", now + DAY));
    let fresh = cache.load_shared(fresh_url).await.expect("refreshed");
    assert_eq!(*fresh, LoadedImage::Still(picture(99)));
    assert_eq!(*old, LoadedImage::Still(picture(10)));
}

/// With a current signature the server's 4xx is authoritative: the copy is dropped.
#[tokio::test]
async fn a_current_signature_answered_404_drops_the_old_attachment() {
    let (media, dir, _clock, cache) = expired_attachment_copy().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&media)
        .await;
    let now = T0 + 30 * DAY + 1;
    let error = cache
        .get(&signed_at(&media, &format!("{:x}", now + DAY)))
        .await
        .expect_err("gone");
    assert!(matches!(error, ImageCacheError::Status(404)), "{error:?}");
    assert!(files(dir.path()).is_empty());
}

/// An `ex` that is missing or does not parse cannot say the URL is valid: kept, no request.
#[tokio::test]
async fn an_unreadable_expiry_keeps_the_old_attachment_without_a_request() {
    let (media, dir, _clock, cache) = expired_attachment_copy().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&media)
        .await;
    let unreadable = [
        signed_at(&media, "zz-not-hex"),
        signed_at(&media, ""),
        signed_at(&media, "1ffffffffffffffff"),
        Url::parse(&format!("{}{ATTACHMENT}?width=320", media.uri())).expect("url"),
    ];
    for url in &unreadable {
        assert_eq!(
            cache.get(url).await.expect("the old copy"),
            LoadedImage::Still(picture(10)),
            "{}",
            url.query().unwrap_or("")
        );
    }
    assert_eq!(hits(&media).await, 0);
    assert_eq!(files(dir.path()).len(), 1);
}

/// The clock may be a little ahead of the server's: an `ex` within 60 s of now is treated as
/// already passed; past the margin, the URL is used.
#[tokio::test]
async fn the_expiry_has_a_skew_margin() {
    let (media, _dir, _clock, cache) = expired_attachment_copy().await;
    serve(&media, ATTACHMENT, &picture(99)).await;
    let now = T0 + 30 * DAY + 1;
    assert_eq!(
        cache
            .get(&signed_at(&media, &format!("{:x}", now + 60)))
            .await
            .expect("old copy"),
        LoadedImage::Still(picture(10))
    );
    assert_eq!(hits(&media).await, 0, "within the margin: not asked");
    assert_eq!(
        cache
            .get(&signed_at(&media, &format!("{:x}", now + 61)))
            .await
            .expect("refreshed"),
        LoadedImage::Still(picture(99))
    );
    assert_eq!(hits(&media).await, 1);
}

/// A data-package URL (`uc=dp`, `ex=0`) does not expire: it is used to refresh.
#[tokio::test]
async fn a_data_package_url_refreshes() {
    let (media, _dir, _clock, cache) = expired_attachment_copy().await;
    serve(&media, ATTACHMENT, &picture(99)).await;
    let package = Url::parse(&format!(
        "{}{ATTACHMENT}?ex=0&is=0&hm=0123abcd&uc=dp&width=320",
        media.uri()
    ))
    .expect("url");
    assert_eq!(
        cache.get(&package).await.expect("refreshed"),
        LoadedImage::Still(picture(99))
    );
    assert_eq!(hits(&media).await, 1);
}

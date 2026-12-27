//! `Cache-Control: no-store` (#1526, fix 2): the media proxy, when it is overloaded, answers with
//! the untransformed original and `no-store` (also in `CDN-Cache-Control`). Such a picture is
//! returned for the view that asked, but kept neither on disk nor in the cache's memory tier:
//! the next load asks the server again, as does every new run. A `no-store` answer to a
//! restricted load passes that kind's checks all the same. Ordinary answers are cached as before.
//!
//! Every server here is local (wiremock on `127.0.0.1`).

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flaxative_platform::images::{DEFAULT_MAX_MEM_BYTES, ImageCache, ImageCacheError};
use flaxative_platform::media_source::MediaHttp;
use flaxative_ui::images::{ImageLoader, LoadedImage, RestrictedBytes, RestrictedKind};
use image::{ImageFormat, Rgba, RgbaImage};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn picture(edge: u32) -> RgbaImage {
    RgbaImage::from_fn(edge, edge, |x, y| {
        #[allow(clippy::cast_possible_truncation)]
        Rgba([x as u8, y as u8, 90, 255])
    })
}

fn encode(image: &RgbaImage, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).expect("encode");
    bytes.into_inner()
}

/// Serves `body` at `route` with the headers `headers` (name, value; repeated names are sent
/// as repeated headers).
async fn serve(
    server: &MockServer,
    route: &str,
    body: Vec<u8>,
    mime: &str,
    headers: &[(&str, &str)],
) {
    let mut response = ResponseTemplate::new(200).set_body_raw(body, mime);
    for (name, value) in headers {
        response = response.append_header(*name, *value);
    }
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(response)
        .mount(server)
        .await;
}

async fn hits(server: &MockServer) -> usize {
    server.received_requests().await.unwrap_or_default().len()
}

fn files(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir.join("images"))
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

fn cache_for(dir: &Path, media: &MockServer) -> ImageCache {
    let http = MediaHttp::new();
    let cache = ImageCache::with_http(dir, DEFAULT_MAX_MEM_BYTES, &http);
    http.set_media_hosts([&Url::parse(&format!("{}/media/", media.uri())).expect("url")]);
    cache
}

/// Loads `route` twice with one cache, then once with a new one (a new run), and returns how
/// often the server was asked and whether anything was written to disk.
async fn load_three_times(headers: &[(&str, &str)]) -> (usize, usize) {
    let media = MockServer::start().await;
    let route = "/media/avatars/1/abc.webp";
    let image = picture(16);
    serve(
        &media,
        route,
        encode(&image, ImageFormat::Png),
        "image/png",
        headers,
    )
    .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let url = Url::parse(&format!("{}{route}?size=64", media.uri())).expect("url");
    let cache = cache_for(dir.path(), &media);
    assert_eq!(
        cache.get(&url).await.expect("first"),
        LoadedImage::Still(image.clone())
    );
    let written = files(dir.path()).len();
    assert_eq!(
        cache.get(&url).await.expect("second"),
        LoadedImage::Still(image.clone())
    );
    let next_run = cache_for(dir.path(), &media);
    assert_eq!(
        next_run.get(&url).await.expect("next run"),
        LoadedImage::Still(image)
    );
    (hits(&media).await, written)
}

#[tokio::test]
async fn a_no_store_answer_is_shown_but_kept_nowhere() {
    let (requests, written) = load_three_times(&[("cache-control", "no-store")]).await;
    assert_eq!(written, 0, "nothing on disk");
    assert_eq!(requests, 3, "every load asks the server again");
}

#[tokio::test]
async fn a_shared_no_store_answer_is_kept_nowhere() {
    let media = MockServer::start().await;
    let route = "/media/avatars/1/abc.webp";
    serve(
        &media,
        route,
        encode(&picture(16), ImageFormat::Png),
        "image/png",
        &[("cache-control", "no-store")],
    )
    .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let url = Url::parse(&format!("{}{route}?size=64", media.uri())).expect("url");
    let cache = cache_for(dir.path(), &media);
    let first = cache.load_shared(url.clone()).await.expect("first");
    let second = cache.load_shared(url).await.expect("second");
    assert!(!Arc::ptr_eq(&first, &second));
    assert_eq!(Arc::strong_count(&first), 1, "only the caller holds it");
    assert_eq!(cache.mem_bytes(), 0);
    assert!(files(dir.path()).is_empty());
    assert_eq!(hits(&media).await, 2);
}

#[tokio::test]
async fn an_ordinary_answer_is_cached_as_before() {
    let (requests, written) =
        load_three_times(&[("cache-control", "public, max-age=31536000, immutable")]).await;
    assert_eq!(written, 1);
    assert_eq!(requests, 1, "memory, then disk");
    let (requests, written) = load_three_times(&[]).await;
    assert_eq!((requests, written), (1, 1), "no header at all");
}

#[tokio::test]
async fn no_store_is_found_however_it_is_written() {
    for headers in [
        &[("cache-control", "No-Store")][..],
        &[("cache-control", "private, max-age=0,NO-STORE ")][..],
        &[("cache-control", "public"), ("cache-control", "no-store")][..],
        &[
            ("cache-control", "public, max-age=60"),
            ("cdn-cache-control", "no-store"),
        ][..],
        &[("CDN-Cache-Control", "max-age=0, no-store")][..],
        &[("cache-control", "no-store=\"ignored\"")][..],
    ] {
        let (requests, written) = load_three_times(headers).await;
        assert_eq!((requests, written), (3, 0), "{headers:?}");
    }
}

#[tokio::test]
async fn directives_that_only_look_like_no_store_are_not_it() {
    for headers in [
        &[("cache-control", "no-cache")][..],
        &[("cache-control", "no-storage, max-age=60")][..],
        &[("cache-control", "private=\"no-store\"")][..],
        &[("cache-control", "max-age=60, x-ext=\"a, no-store\"")][..],
        &[("x-cache-control", "no-store")][..],
    ] {
        let (requests, written) = load_three_times(headers).await;
        assert_eq!((requests, written), (1, 1), "{headers:?}");
    }
}

/// A restricted load answered `no-store`: returned, not kept, asked again.
#[tokio::test]
async fn a_restricted_no_store_answer_is_kept_nowhere() {
    let media = MockServer::start().await;
    let route = "/media/game-icons/steam/0123456789abcdef.webp";
    let image = picture(64);
    serve(
        &media,
        route,
        encode(&image, ImageFormat::WebP),
        "image/webp",
        &[("cache-control", "no-store")],
    )
    .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let url = Url::parse(&format!("{}{route}?size=64", media.uri())).expect("url");
    let cache = cache_for(dir.path(), &media);
    for _ in 0..2 {
        let found = cache
            .get_restricted(&url, RestrictedKind::GameIcon)
            .await
            .expect("the icon");
        assert!(matches!(
            found,
            RestrictedBytes::Image(LoadedImage::Still(_))
        ));
        assert!(!cache.is_restricted_in_memory(&url, RestrictedKind::GameIcon));
    }
    assert!(files(dir.path()).is_empty());
    assert_eq!(hits(&media).await, 2);
}

/// The overloaded proxy's original for a 64 px icon is larger than an icon may be: still
/// refused, for good, as the same bytes without `no-store` would be.
#[tokio::test]
async fn a_restricted_no_store_answer_still_passes_its_kinds_checks() {
    let media = MockServer::start().await;
    let route = "/media/game-icons/steam/fedcba9876543210.webp";
    serve(
        &media,
        route,
        encode(&picture(256), ImageFormat::WebP),
        "image/webp",
        &[("cache-control", "no-store")],
    )
    .await;
    let animated = "/media/nameplates/1445000000000000001/5d41402a.webp";
    serve(
        &media,
        animated,
        encode(&picture(64), ImageFormat::Png),
        "image/png",
        &[("cache-control", "no-store")],
    )
    .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = cache_for(dir.path(), &media);
    let icon = Url::parse(&format!("{}{route}?size=64", media.uri())).expect("url");
    let error = cache
        .get_restricted(&icon, RestrictedKind::GameIcon)
        .await
        .expect_err("too large");
    assert!(
        matches!(error, ImageCacheError::GameIconShape { .. }),
        "{error:?}"
    );
    assert!(error.is_final());
    let banner = Url::parse(&format!("{}{animated}?size=640", media.uri())).expect("url");
    let error = cache
        .get_restricted(&banner, RestrictedKind::NameplateStill)
        .await
        .expect_err("not a banner");
    assert!(matches!(error, ImageCacheError::NotABanner), "{error:?}");
    assert!(files(dir.path()).is_empty());
}

/// A `Cache-Control` value holding a byte that is not visible ASCII (obs-text) still says
/// `no-store`: the value is read lossily, not skipped.
#[tokio::test]
async fn no_store_beside_an_obs_text_byte_is_found() {
    let media = MockServer::start().await;
    let route = "/media/avatars/1/abc.webp";
    let image = picture(16);
    let value = reqwest::header::HeaderValue::from_bytes(b"no-store, x-note=\"caf\xe9\"")
        .expect("obs-text is a valid header value");
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_raw(encode(&image, ImageFormat::Png), "image/png")
                .append_header("cache-control", value),
        )
        .mount(&media)
        .await;
    let dir = tempfile::tempdir().expect("tempdir");
    let url = Url::parse(&format!("{}{route}?size=64", media.uri())).expect("url");
    let cache = cache_for(dir.path(), &media);
    for _ in 0..2 {
        cache.get(&url).await.expect("load");
    }
    assert!(files(dir.path()).is_empty(), "nothing on disk");
    assert_eq!(hits(&media).await, 2);
}

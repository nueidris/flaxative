//! `ImageCache::load_restricted` (member cosmetics plan, Task 25; Decisions 5 and 6, spec
//! §6.4): banners and name fonts come only from the media hosts, are refused before any request
//! anywhere else, are cut off while streaming once over their cap, and use the disk cache keyed
//! by URL. The ordinary `load` keeps no allow-list. Since Task 28 a font must also pass the font
//! rules (`cosmetic_fonts`) before it is returned or kept.
//!
//! Every server here is local (wiremock or a plain TCP listener on `127.0.0.1`); nothing names
//! the live instance.

use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use flaxative_platform::cosmetic_fonts::FontRefusal;
use flaxative_platform::images::{
    DEFAULT_MAX_MEM_BYTES, FONT_MAX_BYTES, IMAGE_CACHE_VERSION, ImageCache, ImageCacheError,
    NAMEPLATE_MAX_BYTES, NAMEPLATE_STILL_MAX_BYTES,
};
use flaxative_platform::media_source::MediaHttp;
use flaxative_ui::images::{ImageLoader, LoadedImage, Picture, RestrictedBytes, RestrictedKind};
use fluxer_devserver::images::{FRAME_DELAY_MS, Kind, animated_webp, frames};
use image::{ImageFormat, Rgba, RgbaImage};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A 640 x 128 banner, as the server stores them.
fn banner_webp() -> Vec<u8> {
    let image = RgbaImage::from_fn(640, 128, |x, y| {
        #[allow(clippy::cast_possible_truncation)]
        Rgba([x as u8, y as u8, 90, 255])
    });
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::WebP).expect("webp");
    bytes.into_inner()
}

#[path = "common/sfnt.rs"]
#[allow(
    dead_code,
    reason = "the font validation tests use more of the helpers"
)]
mod sfnt;

/// A valid font (the TrueType fixture of `tests/fonts/`), padded with an unused table to
/// `len` bytes when `len` is larger: fonts are validated since Task 28.
fn valid_font(len: Option<usize>) -> Vec<u8> {
    let font = sfnt::fixture(sfnt::TTF);
    match len {
        Some(len) => {
            let padded = sfnt::with_extra_table(&font, "zpad", vec![0; len - font.len() - 16]);
            assert_eq!(padded.len(), len);
            padded
        }
        None => font,
    }
}

/// Bytes standing for a font file, for loads refused before anything is requested.
fn font_body(len: usize) -> Vec<u8> {
    let mut bytes = b"\x00\x01\x00\x00".to_vec();
    bytes.extend((0..len.saturating_sub(4)).map(|i| u8::try_from(i % 251).unwrap_or(0)));
    bytes
}

async fn serve(server: &MockServer, route: &str, body: Vec<u8>, mime: &str, times: u64) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, mime))
        .expect(times)
        .mount(server)
        .await;
}

fn url(server: &MockServer, route: &str) -> Url {
    Url::parse(&format!("{}{route}", server.uri())).expect("url")
}

/// `server`'s URL with its host written `localhost` instead of `127.0.0.1`.
fn as_localhost(server: &MockServer, route: &str) -> Url {
    let mut url = url(server, route);
    url.set_host(Some("localhost")).expect("a host");
    url
}

/// A cache whose media hosts are `media` (its origin), with its disk tier under `dir`.
fn cache_for(dir: &tempfile::TempDir, media: &MockServer) -> (ImageCache, MediaHttp) {
    let http = MediaHttp::new();
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    // Set after the cache was made: the cache follows the hosts as the runtime sets them.
    http.set_media_hosts([&url(media, "/media/")]);
    (cache, http)
}

fn image_of(found: RestrictedBytes) -> LoadedImage {
    match found {
        RestrictedBytes::Image(image) => image,
        RestrictedBytes::Font(_) => panic!("expected a banner"),
    }
}

#[tokio::test]
async fn banner_from_another_host_is_refused_without_a_request() {
    let media = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    serve(
        &media,
        "/media/nameplates/1/aa.webp",
        banner_webp(),
        "image/webp",
        1,
    )
    .await;
    serve(
        &elsewhere,
        "/nameplates/1/aa.webp",
        banner_webp(),
        "image/webp",
        0,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);

    // Another host on another port.
    let foreign = as_localhost(&elsewhere, "/nameplates/1/aa.webp");
    let result = cache
        .get_restricted(&foreign, RestrictedKind::NameplateStill)
        .await;
    assert!(
        matches!(result, Err(ImageCacheError::NotAllowed)),
        "{result:?}"
    );
    // Through the loader the UI holds, too.
    let result = cache
        .load_restricted(foreign, RestrictedKind::NameplateAnimated)
        .await;
    assert!(result.is_err());
    assert!(
        elsewhere
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty(),
        "the other server got no request"
    );

    // The media host's banner loads, as a picture of its size.
    let image = image_of(
        cache
            .get_restricted(
                &url(&media, "/media/nameplates/1/aa.webp"),
                RestrictedKind::NameplateStill,
            )
            .await
            .expect("the media host's banner"),
    );
    assert_eq!(image.first().map(RgbaImage::dimensions), Some((640, 128)));
}

#[tokio::test]
async fn font_from_another_host_is_refused() {
    let media = MockServer::start().await;
    serve(
        &media,
        "/media/cosmetic-fonts/2/bb.ttf",
        font_body(64),
        "font/ttf",
        0,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);

    // The same port under another host name, and a third-party host.
    for foreign in [
        as_localhost(&media, "/media/cosmetic-fonts/2/bb.ttf"),
        Url::parse("https://fonts.example.invalid/cosmetic-fonts/2/bb.ttf").expect("url"),
    ] {
        let result = cache.get_restricted(&foreign, RestrictedKind::Font).await;
        assert!(
            matches!(result, Err(ImageCacheError::NotAllowed)),
            "{result:?}"
        );
    }
    // Not a web URL at all.
    let file = Url::parse("file:///etc/passwd").expect("url");
    let result = cache.get_restricted(&file, RestrictedKind::Font).await;
    assert!(
        matches!(result, Err(ImageCacheError::UnsupportedScheme(_))),
        "{result:?}"
    );
    assert!(
        media
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty()
    );
    assert!(
        !dir.path().join("images").exists(),
        "nothing reached the disk"
    );
}

#[tokio::test]
async fn same_host_other_port_is_refused() {
    let media = MockServer::start().await;
    let other_port = MockServer::start().await;
    serve(
        &other_port,
        "/media/cosmetic-fonts/2/bb.ttf",
        font_body(64),
        "font/ttf",
        0,
    )
    .await;
    serve(
        &other_port,
        "/media/nameplates/1/aa.webp",
        banner_webp(),
        "image/webp",
        0,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);

    for (route, kind) in [
        ("/media/cosmetic-fonts/2/bb.ttf", RestrictedKind::Font),
        (
            "/media/nameplates/1/aa.webp",
            RestrictedKind::NameplateStill,
        ),
    ] {
        // `127.0.0.1` as the media host, on another port.
        let result = cache.get_restricted(&url(&other_port, route), kind).await;
        assert!(
            matches!(result, Err(ImageCacheError::NotAllowed)),
            "{result:?}"
        );
    }
    assert!(
        other_port
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty()
    );
}

/// What the streaming server saw: the bytes it wrote and whether it wrote all of them.
#[derive(Debug)]
struct Streamed {
    written: u64,
    completed: bool,
}

/// A server on `127.0.0.1` that answers one request with a chunked body of `total` bytes
/// (no `Content-Length`, so only the stream itself can be cut off), and reports how far it
/// got before the client closed the connection.
async fn streaming_server(total: u64) -> (Url, tokio::task::JoinHandle<Streamed>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("a connection");
        let mut request = Vec::new();
        let mut buffer = [0u8; 1024];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            match socket.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(read) => request.extend_from_slice(&buffer[..read]),
            }
        }
        let head =
            "HTTP/1.1 200 OK\r\ncontent-type: font/ttf\r\ntransfer-encoding: chunked\r\n\r\n";
        if socket.write_all(head.as_bytes()).await.is_err() {
            return Streamed {
                written: 0,
                completed: false,
            };
        }
        let chunk = vec![0x41u8; 64 * 1024];
        let mut written = 0u64;
        while written < total {
            let mut frame = format!("{:x}\r\n", chunk.len()).into_bytes();
            frame.extend_from_slice(&chunk);
            frame.extend_from_slice(b"\r\n");
            if socket.write_all(&frame).await.is_err() {
                return Streamed {
                    written,
                    completed: false,
                };
            }
            written += chunk.len() as u64;
        }
        let completed = socket.write_all(b"0\r\n\r\n").await.is_ok();
        Streamed { written, completed }
    });
    let url = Url::parse(&format!("http://{address}/media/cosmetic-fonts/3/big.ttf")).expect("url");
    (url, task)
}

#[tokio::test]
async fn font_over_1_mib_is_cut_off_while_streaming() {
    // Far more than the socket buffers hold, so the server sees the client go away.
    const TOTAL: u64 = 256 * 1024 * 1024;
    let (font, server) = streaming_server(TOTAL).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let http = MediaHttp::new();
    http.set_media_hosts([&font]);
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);

    let result = cache.get_restricted(&font, RestrictedKind::Font).await;
    assert!(
        matches!(result, Err(ImageCacheError::OverLimit(FONT_MAX_BYTES))),
        "{result:?}"
    );
    let streamed = tokio::time::timeout(Duration::from_secs(30), server)
        .await
        .expect("the server noticed in time")
        .expect("the server task");
    assert!(!streamed.completed, "{streamed:?}");
    assert!(streamed.written < TOTAL, "{streamed:?}");
    assert!(!dir.path().join("images").exists(), "nothing was kept");
}

#[tokio::test]
async fn font_of_exactly_1_mib_loads() {
    let media = MockServer::start().await;
    let body = valid_font(Some(usize::try_from(FONT_MAX_BYTES).expect("fits")));
    serve(
        &media,
        "/media/cosmetic-fonts/4/max.ttf",
        body.clone(),
        "font/ttf",
        1,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    let found = cache
        .get_restricted(
            &url(&media, "/media/cosmetic-fonts/4/max.ttf"),
            RestrictedKind::Font,
        )
        .await
        .expect("a font at the cap");
    let RestrictedBytes::Font(font) = found else {
        panic!("expected font bytes");
    };
    assert_eq!(&*font.bytes, &body[..]);
}

#[tokio::test]
async fn banner_over_5_mib_is_refused() {
    let media = MockServer::start().await;
    let size = usize::try_from(NAMEPLATE_MAX_BYTES).expect("fits") + 1;
    // A WebP header in front, so only the size can be the reason.
    let mut body = banner_webp();
    body.resize(size, 0);
    // Asked for once per variant: a refused body is never kept.
    serve(
        &media,
        "/media/nameplates/5/huge.webp",
        body,
        "image/webp",
        2,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);

    for (kind, cap) in [
        (RestrictedKind::NameplateStill, NAMEPLATE_STILL_MAX_BYTES),
        (RestrictedKind::NameplateAnimated, NAMEPLATE_MAX_BYTES),
    ] {
        let result = cache
            .get_restricted(&url(&media, "/media/nameplates/5/huge.webp"), kind)
            .await;
        assert!(
            matches!(result, Err(ImageCacheError::OverLimit(limit)) if limit == cap),
            "{kind:?}: {result:?}"
        );
    }
    assert!(!dir.path().join("images").exists(), "nothing was kept");
}

#[tokio::test]
async fn animated_banner_decodes_to_its_frames() {
    let media = MockServer::start().await;
    let frames = frames(Kind::Banner, "nameplate/7", true);
    let body = animated_webp(&frames, FRAME_DELAY_MS).expect("animated webp");
    serve(
        &media,
        "/media/nameplates/7/a_cc.webp",
        body,
        "image/webp",
        1,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    let image = image_of(
        cache
            .get_restricted(
                &url(&media, "/media/nameplates/7/a_cc.webp"),
                RestrictedKind::NameplateAnimated,
            )
            .await
            .expect("an animated banner"),
    );
    let LoadedImage::Animated(decoded) = image else {
        panic!("expected an animation");
    };
    assert_eq!(decoded.len(), frames.len());
}

#[tokio::test]
async fn restricted_animation_shares_one_decoded_owner_until_last_handle_is_dropped() {
    let media = MockServer::start().await;
    let route = "/media/nameplates/7/a_shared.webp";
    let originals = frames(Kind::Banner, "nameplate/shared", true);
    serve(&media, route, animated_webp(&originals, FRAME_DELAY_MS).expect("animated webp"), "image/webp", 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    let url = url(&media, route);
    let kind = RestrictedKind::NameplateAnimated;
    let RestrictedBytes::Image(first) = cache.load_restricted_shared(url.clone(), kind).await.expect("first restricted animation") else {
        panic!("font where a banner was expected");
    };
    let RestrictedBytes::Image(second) = cache.load_restricted_shared(url.clone(), kind).await.expect("cached restricted animation") else {
        panic!("font where a banner was expected");
    };
    assert!(Arc::ptr_eq(&first, &second), "both loads share one allocation");
    let LoadedImage::Animated(decoded) = first.as_ref() else { panic!("animated fixture") };
    assert_eq!(decoded.len(), originals.len());
    let owner = Arc::downgrade(&first);
    let picture = Picture::from_shared_loaded(second);
    assert!(picture.is_animated());
    cache.forget(&url);
    assert!(!cache.is_restricted_in_memory(&url, kind));
    drop(first);
    assert!(owner.upgrade().is_some(), "UI frame handles keep the shared pixels alive");
    drop(picture);
    assert!(owner.upgrade().is_none(), "no duplicate or retained owner after forget and UI drop");
}

#[tokio::test]
async fn svg_banner_is_refused() {
    let media = MockServer::start().await;
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='640' height='128'/>".to_vec();
    serve(
        &media,
        "/media/nameplates/8/dd.webp",
        svg,
        "image/svg+xml",
        1,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    let result = cache
        .get_restricted(
            &url(&media, "/media/nameplates/8/dd.webp"),
            RestrictedKind::NameplateStill,
        )
        .await;
    assert!(
        matches!(result, Err(ImageCacheError::NotABanner)),
        "{result:?}"
    );
}

#[tokio::test]
async fn font_is_cached_on_disk_by_url() {
    let media = MockServer::start().await;
    let body = valid_font(None);
    // One request in all: the second cache reads the file the first one wrote.
    serve(
        &media,
        "/media/cosmetic-fonts/9/ee.ttf",
        body.clone(),
        "font/ttf",
        1,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let font = url(&media, "/media/cosmetic-fonts/9/ee.ttf");
    let expected_hash: [u8; 32] = Sha256::digest(&body).into();

    let mut seen = Vec::new();
    for _ in 0..2 {
        let (cache, _http) = cache_for(&dir, &media);
        let loader: Arc<dyn ImageLoader> = Arc::new(cache);
        let found = loader
            .load_restricted(font.clone(), RestrictedKind::Font)
            .await
            .expect("the font");
        let RestrictedBytes::Font(bytes) = found else {
            panic!("expected font bytes");
        };
        assert_eq!(&*bytes.bytes, &body[..]);
        assert_eq!(bytes.hash, expected_hash);
        // What the check measured travels with the bytes: the font registry matches the
        // face's family with the payload's (member cosmetics Task 29).
        assert_eq!(bytes.metrics.family, sfnt::TTF_FAMILY);
        assert!(bytes.metrics.w_advance_16px >= 6.0, "{:?}", bytes.metrics);
        seen.push(bytes);
    }
    assert_eq!(seen[0], seen[1]);
    // One file, named by the hash of the kind and the URL.
    let files: Vec<_> = std::fs::read_dir(dir.path().join("images"))
        .expect("the disk tier")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    let key: String = Sha256::digest(format!("v{IMAGE_CACHE_VERSION}:r:font:{font}").as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(files, vec![key]);
}

#[tokio::test]
async fn refused_font_is_neither_returned_nor_cached() {
    let media = MockServer::start().await;
    // A WOFF2 header over the fixture, then the embedding-restricted fixture: once each by each
    // of two caches, since nothing is kept on disk, while a cache remembers its refusals.
    let mut woff2 = valid_font(None);
    woff2[..4].copy_from_slice(b"wOF2");
    let restricted = sfnt::with_fs_type(&valid_font(None), 0x0002);
    serve(
        &media,
        "/media/cosmetic-fonts/5/w2.ttf",
        woff2,
        "font/ttf",
        2,
    )
    .await;
    serve(
        &media,
        "/media/cosmetic-fonts/6/rs.ttf",
        restricted,
        "font/ttf",
        2,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    for _ in 0..2 {
        let (cache, _http) = cache_for(&dir, &media);
        for (route, refusal) in [
            ("/media/cosmetic-fonts/5/w2.ttf", FontRefusal::BadMagic),
            (
                "/media/cosmetic-fonts/6/rs.ttf",
                FontRefusal::EmbeddingRestricted,
            ),
        ] {
            for _ in 0..3 {
                let result = cache
                    .get_restricted(&url(&media, route), RestrictedKind::Font)
                    .await;
                assert!(
                    matches!(result, Err(ImageCacheError::FontRefused(got)) if got == refusal),
                    "{route}: {result:?}"
                );
            }
        }
    }
    let kept = std::fs::read_dir(dir.path().join("images"))
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(kept, 0, "a refused font is not kept on disk");
}

#[tokio::test]
async fn refused_font_is_not_fetched_again() {
    let media = MockServer::start().await;
    let restricted = sfnt::with_fs_type(&valid_font(None), 0x0002);
    // One request: the retries the member list makes are answered from the cache's memory.
    serve(
        &media,
        "/media/cosmetic-fonts/7/rs.ttf",
        restricted,
        "font/ttf",
        1,
    )
    .await;
    // A network failure is not a refusal: it is fetched again.
    Mock::given(method("GET"))
        .and(path("/media/cosmetic-fonts/8/gone.ttf"))
        .respond_with(ResponseTemplate::new(503))
        .expect(2)
        .mount(&media)
        .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    let loader: Arc<dyn ImageLoader> = Arc::new(cache);
    for _ in 0..4 {
        let result = loader
            .load_restricted(
                url(&media, "/media/cosmetic-fonts/7/rs.ttf"),
                RestrictedKind::Font,
            )
            .await;
        assert!(result.is_err(), "{result:?}");
    }
    for _ in 0..2 {
        let result = loader
            .load_restricted(
                url(&media, "/media/cosmetic-fonts/8/gone.ttf"),
                RestrictedKind::Font,
            )
            .await;
        assert!(result.is_err(), "{result:?}");
    }
}

#[tokio::test]
async fn stale_cached_font_is_discarded_and_fetched_again() {
    let media = MockServer::start().await;
    let body = valid_font(None);
    serve(
        &media,
        "/media/cosmetic-fonts/4/st.ttf",
        body.clone(),
        "font/ttf",
        1,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let font = url(&media, "/media/cosmetic-fonts/4/st.ttf");
    let key: String = Sha256::digest(format!("v{IMAGE_CACHE_VERSION}:r:font:{font}").as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    // A file a build without the font rules kept: refused now, so removed and fetched again.
    let images = dir.path().join("images");
    std::fs::create_dir_all(&images).expect("the disk tier");
    std::fs::write(
        images.join(&key),
        sfnt::with_fs_type(&valid_font(None), 0x0002),
    )
    .expect("a stale file");
    let (cache, _http) = cache_for(&dir, &media);
    let found = cache
        .get_restricted(&font, RestrictedKind::Font)
        .await
        .expect("the font from the network");
    let RestrictedBytes::Font(bytes) = found else {
        panic!("expected font bytes");
    };
    assert_eq!(&*bytes.bytes, &body[..]);
    assert_eq!(
        std::fs::read(images.join(&key)).expect("the new file"),
        body,
        "the stale file was replaced by the valid font"
    );
}

#[tokio::test]
async fn ordinary_load_keeps_the_allow_list_too() {
    let media = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    // Never asked: neither load is allowed off the media hosts.
    serve(
        &elsewhere,
        "/avatars/1/ff.webp",
        banner_webp(),
        "image/webp",
        0,
    )
    .await;
    serve(
        &media,
        "/media/avatars/1/ff.webp",
        banner_webp(),
        "image/webp",
        1,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);

    // An avatar on the media host loads through the ordinary path...
    let image = cache
        .load(url(&media, "/media/avatars/1/ff.webp"))
        .await
        .expect("the ordinary load");
    assert_eq!(image.first().map(RgbaImage::dimensions), Some((640, 128)));
    // ... one off the media hosts does not (#1497, Decision 6 extended), nor in a cache made
    // without media hosts.
    let avatar = url(&elsewhere, "/avatars/1/ff.webp");
    assert!(cache.load(avatar.clone()).await.is_err());
    let plain = ImageCache::new(dir.path().join("plain"), DEFAULT_MAX_MEM_BYTES);
    assert!(matches!(
        plain.get(&avatar).await,
        Err(ImageCacheError::NotAllowed)
    ));
    // Nor as a banner.
    let result = cache
        .get_restricted(&avatar, RestrictedKind::NameplateStill)
        .await;
    assert!(
        matches!(result, Err(ImageCacheError::NotAllowed)),
        "{result:?}"
    );
    // And a cache without media hosts refuses every restricted load.
    let result = plain
        .get_restricted(
            &url(&media, "/media/nameplates/1/aa.webp"),
            RestrictedKind::Font,
        )
        .await;
    assert!(
        matches!(result, Err(ImageCacheError::NotAllowed)),
        "{result:?}"
    );
}

#[tokio::test]
async fn redirect_off_the_media_hosts_is_not_followed() {
    let media = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    serve(
        &elsewhere,
        "/nameplates/1/aa.webp",
        banner_webp(),
        "image/webp",
        0,
    )
    .await;
    serve(
        &media,
        "/media/nameplates/1/aa.webp",
        banner_webp(),
        "image/webp",
        1,
    )
    .await;
    // The media host sends the banner elsewhere; then to its own path, which is followed.
    let target = as_localhost(&elsewhere, "/nameplates/1/aa.webp");
    Mock::given(method("GET"))
        .and(path("/media/nameplates/1/away.webp"))
        .respond_with(ResponseTemplate::new(302).insert_header("location", target.as_str()))
        .expect(1)
        .mount(&media)
        .await;
    Mock::given(method("GET"))
        .and(path("/media/nameplates/1/home.webp"))
        .respond_with(ResponseTemplate::new(302).insert_header(
            "location",
            url(&media, "/media/nameplates/1/aa.webp").as_str(),
        ))
        .expect(1)
        .mount(&media)
        .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);

    let result = cache
        .get_restricted(
            &url(&media, "/media/nameplates/1/away.webp"),
            RestrictedKind::NameplateStill,
        )
        .await;
    // Refused for the run, not retried (#1510).
    assert!(
        matches!(&result, Err(error @ ImageCacheError::RedirectRefused) if error.is_final()),
        "{:?}",
        result.map(|_| ())
    );
    assert!(
        elsewhere
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty(),
        "the redirect's target got no request"
    );
    // A name font's load is refused for the run the same way.
    Mock::given(method("GET"))
        .and(path("/media/cosmetic-fonts/2/away.ttf"))
        .respond_with(ResponseTemplate::new(302).insert_header(
            "location",
            as_localhost(&elsewhere, "/cosmetic-fonts/2/bb.ttf").as_str(),
        ))
        .expect(1)
        .mount(&media)
        .await;
    let result = cache
        .get_restricted(
            &url(&media, "/media/cosmetic-fonts/2/away.ttf"),
            RestrictedKind::Font,
        )
        .await;
    assert!(
        matches!(&result, Err(error @ ImageCacheError::RedirectRefused) if error.is_final()),
        "{:?}",
        result.map(|_| ())
    );
    assert!(
        elsewhere
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty(),
        "the font redirect's target got no request"
    );
    cache
        .get_restricted(
            &url(&media, "/media/nameplates/1/home.webp"),
            RestrictedKind::NameplateStill,
        )
        .await
        .expect("a redirect within the media host is followed");
}

/// Hostile-server review, nit 5: an ordinary load of a banner's URL (an embed naming it) does
/// not stand in for the banner: restricted loads have cache keys of their own, in memory and on
/// disk, so the banner's rules apply.
#[tokio::test]
async fn an_ordinary_load_does_not_stand_in_for_a_banner() {
    let media = MockServer::start().await;
    let wide = {
        let image = RgbaImage::from_pixel(2048, 256, Rgba([9, 9, 9, 255]));
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, ImageFormat::WebP).expect("webp");
        bytes.into_inner()
    };
    // Once as an image, once as a banner.
    serve(
        &media,
        "/media/nameplates/9/wide.webp",
        wide,
        "image/webp",
        2,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    let banner = url(&media, "/media/nameplates/9/wide.webp");
    cache.get(&banner).await.expect("fine as an ordinary image");
    let result = cache
        .get_restricted(&banner, RestrictedKind::NameplateStill)
        .await;
    assert!(
        matches!(result, Err(ImageCacheError::BannerTooLarge { .. })),
        "{:?}",
        result.map(|_| ())
    );
}

/// Hostile-server review, nit 6: a restricted load's redirect stays on the origin it was asked
/// of, scheme included: one account's media host cannot send it to another account's, nor
/// from `https` to `http` (here, from `http` to `https`).
#[tokio::test]
async fn a_restricted_redirect_keeps_its_origin_and_scheme() {
    let media = MockServer::start().await;
    let other_account = MockServer::start().await;
    serve(
        &other_account,
        "/media/nameplates/1/aa.webp",
        banner_webp(),
        "image/webp",
        0,
    )
    .await;
    let crossed = url(&other_account, "/media/nameplates/1/aa.webp");
    let mut upgraded = url(&media, "/media/nameplates/1/aa.webp");
    upgraded.set_scheme("https").expect("https");
    for (route, target) in [
        ("/media/nameplates/1/cross.webp", &crossed),
        ("/media/nameplates/1/scheme.webp", &upgraded),
    ] {
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(302).insert_header("location", target.as_str()))
            .expect(1)
            .mount(&media)
            .await;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let http = MediaHttp::new();
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    // Both accounts' media hosts are allowed.
    http.set_media_hosts([&url(&media, "/media/"), &url(&other_account, "/media/")]);
    for route in [
        "/media/nameplates/1/cross.webp",
        "/media/nameplates/1/scheme.webp",
    ] {
        let result = cache
            .get_restricted(&url(&media, route), RestrictedKind::NameplateStill)
            .await;
        assert!(
            matches!(&result, Err(error @ ImageCacheError::RedirectRefused) if error.is_final()),
            "{route}: {:?}",
            result.map(|_| ())
        );
    }
    assert!(
        other_account
            .received_requests()
            .await
            .unwrap_or_default()
            .is_empty(),
        "the other account's host got no request"
    );
}

/// `banner_webp()` in the extended container (`VP8X`, then its `VP8L`) followed by an unknown
/// `XPAD` chunk, so that the file is exactly `total` bytes (even); a reader skips the chunk.
fn banner_webp_of_size(total: usize) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, name: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(name);
        out.extend_from_slice(&u32::try_from(payload.len()).expect("small").to_le_bytes());
        out.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            out.push(0);
        }
    }
    let still = banner_webp();
    // The simple file is RIFF, size, WEBP, then the `VP8L` chunk whole.
    assert_eq!(&still[12..16], b"VP8L", "image writes lossless WebP");
    let lossless = &still[12..];
    let mut body = b"WEBP".to_vec();
    let mut vp8x = vec![0x10, 0, 0, 0];
    vp8x.extend_from_slice(&639u32.to_le_bytes()[..3]);
    vp8x.extend_from_slice(&127u32.to_le_bytes()[..3]);
    chunk(&mut body, b"VP8X", &vp8x);
    body.extend_from_slice(lossless);
    if body.len() % 2 == 1 {
        body.push(0);
    }
    let padding = total - 8 - body.len() - 8;
    chunk(&mut body, b"XPAD", &vec![0; padding]);
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&u32::try_from(body.len()).expect("small").to_le_bytes());
    file.extend_from_slice(&body);
    assert_eq!(file.len(), total);
    file
}

/// A server on `127.0.0.1` that answers one request with `body` as `image/webp`, chunked
/// (no `Content-Length`, so only the streamed bytes can be counted), in 64 KiB chunks.
async fn chunked_server(route: &str, body: Vec<u8>) -> (Url, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("address");
    let task = tokio::spawn(async move {
        let Ok((mut socket, _)) = listener.accept().await else {
            return;
        };
        let mut request = Vec::new();
        let mut buffer = [0u8; 1024];
        while !request.windows(4).any(|window| window == b"\r\n\r\n") {
            match socket.read(&mut buffer).await {
                Ok(0) | Err(_) => break,
                Ok(read) => request.extend_from_slice(&buffer[..read]),
            }
        }
        let head =
            "HTTP/1.1 200 OK\r\ncontent-type: image/webp\r\ntransfer-encoding: chunked\r\n\r\n";
        if socket.write_all(head.as_bytes()).await.is_err() {
            return;
        }
        for piece in body.chunks(64 * 1024) {
            let mut frame = format!("{:x}\r\n", piece.len()).into_bytes();
            frame.extend_from_slice(piece);
            frame.extend_from_slice(b"\r\n");
            if socket.write_all(&frame).await.is_err() {
                return;
            }
        }
        let _ = socket.write_all(b"0\r\n\r\n").await;
    });
    let url = Url::parse(&format!("http://{address}{route}")).expect("url");
    (url, task)
}

/// The server stores banners of up to 5 MiB since 2026-11-28: an animation body of exactly
/// [`NAMEPLATE_MAX_BYTES`] is taken whole, declared (`Content-Length`) or streamed (chunked),
/// and decodes; a still keeps the 1.5 MiB cap ([`NAMEPLATE_STILL_MAX_BYTES`]): exactly that
/// is taken (#1523 review, item 3).
#[tokio::test]
async fn banner_animation_of_5_mib_and_still_of_1_5_mib_are_accepted() {
    assert_eq!(NAMEPLATE_MAX_BYTES, 5 * 1024 * 1024);
    assert_eq!(NAMEPLATE_STILL_MAX_BYTES, 1_572_864);
    let size = usize::try_from(NAMEPLATE_MAX_BYTES).expect("fits");
    let body = banner_webp_of_size(size);
    let still_size = usize::try_from(NAMEPLATE_STILL_MAX_BYTES).expect("fits");
    let media = MockServer::start().await;
    serve(
        &media,
        "/media/nameplates/6/a_max.webp",
        body.clone(),
        "image/webp",
        1,
    )
    .await;
    serve(
        &media,
        "/media/nameplates/6/max.webp",
        banner_webp_of_size(still_size),
        "image/webp",
        1,
    )
    .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &media);
    for (route, kind) in [
        (
            "/media/nameplates/6/a_max.webp",
            RestrictedKind::NameplateAnimated,
        ),
        (
            "/media/nameplates/6/max.webp",
            RestrictedKind::NameplateStill,
        ),
    ] {
        let image = image_of(
            cache
                .get_restricted(&url(&media, route), kind)
                .await
                .expect("a banner at its cap"),
        );
        assert_eq!(image.first().expect("a picture").dimensions(), (640, 128));
    }

    // An animation streamed, with no length declared: the same.
    let (banner, server) = chunked_server("/media/nameplates/6/a_streamed.webp", body).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let http = MediaHttp::new();
    http.set_media_hosts([&banner]);
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    let image = image_of(
        cache
            .get_restricted(&banner, RestrictedKind::NameplateAnimated)
            .await
            .expect("a streamed animation at the cap"),
    );
    assert_eq!(image.first().expect("a picture").dimensions(), (640, 128));
    server.await.expect("the server task");
}

/// One byte over its cap, streamed with no length declared: refused while it streams
/// (`OverLimit`), and nothing is kept: an animation past 5 MiB, a still past 1.5 MiB.
#[tokio::test]
async fn banner_one_byte_over_its_cap_refused_while_streaming() {
    for (kind, cap) in [
        (RestrictedKind::NameplateAnimated, NAMEPLATE_MAX_BYTES),
        (RestrictedKind::NameplateStill, NAMEPLATE_STILL_MAX_BYTES),
    ] {
        let size = usize::try_from(cap).expect("fits");
        let mut body = banner_webp_of_size(size);
        body.push(0);
        let (banner, server) = chunked_server("/media/nameplates/6/over.webp", body).await;
        let dir = tempfile::tempdir().expect("temp dir");
        let http = MediaHttp::new();
        http.set_media_hosts([&banner]);
        let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
        let result = cache.get_restricted(&banner, kind).await;
        assert!(
            matches!(result, Err(ImageCacheError::OverLimit(limit)) if limit == cap),
            "{kind:?}: {:?}",
            result.map(|_| ())
        );
        assert!(result.is_err_and(|error| error.is_final()));
        assert!(!dir.path().join("images").exists(), "nothing was kept");
        let _ = tokio::time::timeout(Duration::from_secs(30), server).await;
    }
}

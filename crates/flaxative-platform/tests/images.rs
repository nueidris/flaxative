//! `ImageCache`: network once, then disk, then memory; bad data is an error, never a panic.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use flaxative_platform::images::{DEFAULT_MAX_MEM_BYTES, ImageCache, ImageCacheError};
use flaxative_platform::media_source::MediaHttp;
use flaxative_ui::images::{ImageLoader, LoadedImage};
use image::{ImageFormat, Rgba, RgbaImage};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A unique scratch directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "fluxer-images-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn cached_files(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.0.join("images"))
            .map(|entries| entries.filter_map(|e| e.ok().map(|e| e.path())).collect())
            .unwrap_or_default()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sample(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        // Truncation is the point: a repeating gradient.
        #[allow(clippy::cast_possible_truncation)]
        Rgba([x as u8, y as u8, 200, 255])
    })
}

fn encode(image: &RgbaImage, format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, format).expect("encode");
    bytes.into_inner()
}

async fn serve(server: &MockServer, route: &str, body: Vec<u8>, mime: &str, times: u64) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, mime))
        .expect(times)
        .mount(server)
        .await;
}

/// A cache whose media host is `server`: ordinary loads come from the media hosts only
/// (#1497).
fn cache_on(server: &MockServer, dir: &Path, max_mem_bytes: usize) -> ImageCache {
    let http = MediaHttp::new();
    http.set_media_hosts([&Url::parse(&server.uri()).expect("url")]);
    ImageCache::with_http(dir, max_mem_bytes, &http)
}

fn url(server: &MockServer, route: &str) -> Url {
    Url::parse(&format!("{}{route}", server.uri())).expect("url")
}

#[tokio::test]
async fn image_cache_hits_disk_after_first_fetch() {
    let server = MockServer::start().await;
    let image = sample(8, 8);
    serve(
        &server,
        "/avatars/1/abc.png",
        encode(&image, ImageFormat::Png),
        "image/png",
        1,
    )
    .await;
    let dir = TempDir::new("disk");
    let url = url(&server, "/avatars/1/abc.png");

    let first = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);
    assert_eq!(
        first.get(&url).await.expect("first fetch"),
        LoadedImage::Still(image.clone())
    );
    assert_eq!(dir.cached_files().len(), 1);

    // A new cache has an empty memory tier, so this can only come from disk; the mock
    // verifies on drop that the server saw exactly one request.
    let second = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);
    assert_eq!(
        second.get(&url).await.expect("disk hit"),
        LoadedImage::Still(image.clone())
    );
}

#[tokio::test]
async fn memory_tier_serves_without_disk_or_network() {
    let server = MockServer::start().await;
    let image = sample(8, 8);
    serve(
        &server,
        "/a.png",
        encode(&image, ImageFormat::Png),
        "image/png",
        1,
    )
    .await;
    let dir = TempDir::new("mem");
    let url = url(&server, "/a.png");
    let cache = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);

    assert_eq!(
        cache.get(&url).await.expect("fetch"),
        LoadedImage::Still(image.clone())
    );
    for file in dir.cached_files() {
        std::fs::remove_file(file).expect("remove cached file");
    }
    assert_eq!(
        cache.get(&url).await.expect("memory hit"),
        LoadedImage::Still(image.clone())
    );
}

#[tokio::test]
async fn memory_tier_evicts_least_recently_used_beyond_budget() {
    let server = MockServer::start().await;
    let image = sample(8, 8); // 256 bytes decoded
    for route in ["/a.png", "/b.png", "/c.png"] {
        serve(
            &server,
            route,
            encode(&image, ImageFormat::Png),
            "image/png",
            1,
        )
        .await;
    }
    let dir = TempDir::new("lru");
    // Room for two decoded images, not three.
    let cache = cache_on(&server, dir.path(), 600);
    let (a, b, c) = (
        url(&server, "/a.png"),
        url(&server, "/b.png"),
        url(&server, "/c.png"),
    );

    cache.get(&a).await.expect("a");
    cache.get(&b).await.expect("b");
    cache.get(&a).await.expect("a again"); // b is now the least recently used
    cache.get(&c).await.expect("c");

    assert_eq!(cache.mem_bytes(), 512);
    assert!(cache.is_in_memory(&a));
    assert!(!cache.is_in_memory(&b));
    assert!(cache.is_in_memory(&c));
}

/// `load_shared` gives out the memory tier's own allocation; evicting it takes it out of the
/// budget and leaves the holder's pixels valid.
#[tokio::test]
async fn shared_loads_reuse_the_cached_pixels_while_held() {
    let server = MockServer::start().await;
    let image = sample(8, 8); // 256 bytes decoded
    for route in ["/a.png", "/b.png"] {
        serve(
            &server,
            route,
            encode(&image, ImageFormat::Png),
            "image/png",
            1,
        )
        .await;
    }
    let dir = TempDir::new("shared");
    // Room for one decoded image.
    let cache = cache_on(&server, dir.path(), 300);
    let (a, b) = (url(&server, "/a.png"), url(&server, "/b.png"));

    let held = cache.load_shared(a.clone()).await.expect("a");
    let again = cache.load_shared(a.clone()).await.expect("a again");
    assert!(Arc::ptr_eq(&held, &again), "one allocation");

    cache.load_shared(b.clone()).await.expect("b");
    assert!(!cache.is_in_memory(&a));
    assert_eq!(cache.mem_bytes(), 256);
    assert_eq!(*held, LoadedImage::Still(image.clone()));

    let found = cache.load_shared(a.clone()).await.expect("still held");
    assert!(Arc::ptr_eq(&held, &found), "no second decode");
    assert!(cache.is_in_memory(&a));
    assert_eq!(cache.mem_bytes(), 256);

    let pixels = Arc::downgrade(&held);
    drop((held, again, found));
    cache.load_shared(b).await.expect("b from disk");
    assert!(pixels.upgrade().is_none(), "evicted with no holder");
    let reloaded = cache.load_shared(a).await.expect("a from disk");
    assert_eq!(*reloaded, LoadedImage::Still(image));
}

#[tokio::test]
async fn webp_is_decoded() {
    let server = MockServer::start().await;
    let image = sample(16, 12);
    serve(
        &server,
        "/avatars/1/abc.webp",
        encode(&image, ImageFormat::WebP),
        "image/webp",
        1,
    )
    .await;
    let dir = TempDir::new("webp");
    let cache = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);

    let decoded = cache
        .get(&url(&server, "/avatars/1/abc.webp"))
        .await
        .expect("webp");
    assert_eq!(decoded, LoadedImage::Still(image));
}

#[tokio::test]
async fn body_that_is_not_an_image_is_an_error_and_is_not_cached() {
    let server = MockServer::start().await;
    serve(
        &server,
        "/broken.webp",
        b"<html>not an image</html>".to_vec(),
        "text/html",
        2,
    )
    .await;
    let dir = TempDir::new("broken");
    let cache = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);
    let url = url(&server, "/broken.webp");

    assert!(matches!(
        cache.get(&url).await,
        Err(ImageCacheError::Decode(_))
    ));
    assert!(dir.cached_files().is_empty());
    // Nothing was cached, so the next call asks the server again.
    assert!(cache.get(&url).await.is_err());
}

#[tokio::test]
async fn http_error_status_is_reported() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let dir = TempDir::new("404");
    let cache = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);

    assert!(matches!(
        cache.get(&url(&server, "/missing.png")).await,
        Err(ImageCacheError::Status(404))
    ));
    assert!(dir.cached_files().is_empty());
}

#[tokio::test]
async fn corrupt_disk_entry_is_discarded_and_refetched() {
    let server = MockServer::start().await;
    let image = sample(8, 8);
    serve(
        &server,
        "/a.png",
        encode(&image, ImageFormat::Png),
        "image/png",
        2,
    )
    .await;
    let dir = TempDir::new("corrupt");
    let url = url(&server, "/a.png");

    cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES)
        .get(&url)
        .await
        .expect("first fetch");
    let files = dir.cached_files();
    assert_eq!(files.len(), 1);
    std::fs::write(&files[0], b"garbage").expect("corrupt the entry");

    let cache = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);
    assert_eq!(
        cache.get(&url).await.expect("refetched"),
        LoadedImage::Still(image.clone())
    );
    // The entry on disk is valid again.
    let again = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);
    assert_eq!(
        again.get(&url).await.expect("disk hit"),
        LoadedImage::Still(image.clone())
    );
}

/// #1497: an ordinary load off the media hosts is refused before anything is asked, the way a
/// restricted one is; the media host itself, and another of them, are loaded.
#[tokio::test]
async fn ordinary_loads_come_from_the_media_hosts_only() {
    let media = MockServer::start().await;
    let elsewhere = MockServer::start().await;
    let image = sample(4, 4);
    serve(
        &media,
        "/a.png",
        encode(&image, ImageFormat::Png),
        "image/png",
        1,
    )
    .await;
    // Never asked.
    serve(
        &elsewhere,
        "/a.png",
        encode(&image, ImageFormat::Png),
        "image/png",
        0,
    )
    .await;
    let dir = TempDir::new("allow-list");
    let http = MediaHttp::new();
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);

    // No account, no media host: nothing is asked.
    assert!(matches!(
        cache.get(&url(&media, "/a.png")).await,
        Err(ImageCacheError::NotAllowed)
    ));
    http.set_media_hosts([&Url::parse(&format!("{}/media/", media.uri())).expect("url")]);
    assert_eq!(
        cache
            .get(&url(&media, "/a.png"))
            .await
            .expect("on the media host"),
        LoadedImage::Still(image.clone())
    );
    assert!(matches!(
        cache.get(&url(&elsewhere, "/a.png")).await,
        Err(ImageCacheError::NotAllowed)
    ));
    // Through the loader the UI uses: an error, retried later as any failed load is.
    let loader: Arc<dyn ImageLoader> = Arc::new(cache.clone());
    assert!(loader.load(url(&elsewhere, "/a.png")).await.is_err());
    // Another account's media host is allowed once it is followed.
    http.set_media_hosts([
        &Url::parse(&media.uri()).expect("url"),
        &Url::parse(&elsewhere.uri()).expect("url"),
    ]);
    serve(
        &elsewhere,
        "/b.png",
        encode(&image, ImageFormat::Png),
        "image/png",
        1,
    )
    .await;
    assert_eq!(
        cache
            .get(&url(&elsewhere, "/b.png"))
            .await
            .expect("another media host"),
        LoadedImage::Still(image)
    );
}

#[tokio::test]
async fn only_http_urls_are_fetched() {
    let dir = TempDir::new("scheme");
    let cache = ImageCache::new(dir.path(), DEFAULT_MAX_MEM_BYTES);
    let url = Url::parse("file:///etc/hostname").expect("url");
    assert!(matches!(
        cache.get(&url).await,
        Err(ImageCacheError::UnsupportedScheme(_))
    ));
}

#[tokio::test]
async fn unwritable_cache_dir_still_returns_the_image() {
    let server = MockServer::start().await;
    let image = sample(8, 8);
    serve(
        &server,
        "/a.png",
        encode(&image, ImageFormat::Png),
        "image/png",
        1,
    )
    .await;
    let dir = TempDir::new("unwritable");
    // A file where the cache wants its directory.
    std::fs::write(dir.path().join("images"), b"in the way").expect("blocker");
    let cache = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);

    assert_eq!(
        cache.get(&url(&server, "/a.png")).await.expect("fetch"),
        LoadedImage::Still(image.clone())
    );
}

/// The `flaxative-ui` loader interface works from a thread that is not a tokio worker (iced runs
/// its tasks on its own executor): the cache hops onto the runtime it was created on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn image_loader_works_off_the_tokio_runtime() {
    let server = MockServer::start().await;
    let image = sample(8, 8);
    serve(
        &server,
        "/a.png",
        encode(&image, ImageFormat::Png),
        "image/png",
        1,
    )
    .await;
    let dir = TempDir::new("loader");
    let loader: Arc<dyn ImageLoader> =
        Arc::new(cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES));
    let url = url(&server, "/a.png");

    let future = loader.load(url);
    // A plain thread has no tokio context; the second worker keeps serving meanwhile.
    let result = std::thread::spawn(move || block_on(future))
        .join()
        .expect("thread");
    assert_eq!(result.expect("loaded"), LoadedImage::Still(image.clone()));
}

/// A tiny executor without any tokio context.
fn block_on<F: Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, Wake, Waker};
    use std::thread::Thread;

    struct ThreadWaker(Thread);
    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    let mut future = std::pin::pin!(future);
    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::park(),
        }
    }
}

// --- Animated images, frame timing, disk bound -----------------------------------------

use std::time::Duration;

use flaxative_platform::images::MAX_ANIMATION_BYTES;
use fluxer_devserver::images::{FRAME_DELAY_MS, Kind, animated_webp, frames};
use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame};

fn gif(frames: &[RgbaImage], delay_ms: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        encoder.set_repeat(Repeat::Infinite).expect("repeat");
        encoder
            .encode_frames(frames.iter().map(|image| {
                Frame::from_parts(image.clone(), 0, 0, Delay::from_numer_denom_ms(delay_ms, 1))
            }))
            .expect("gif");
    }
    bytes
}

fn animated_frames(image: LoadedImage) -> Vec<flaxative_ui::images::Frame> {
    match image {
        LoadedImage::Animated(frames) => frames,
        LoadedImage::Still(_) | LoadedImage::Svg(_) => panic!("expected an animation"),
    }
}

/// What the media proxy sends for `a_hash.webp?animated=true`: an animated WebP.
#[tokio::test]
async fn animated_webp_decodes_to_every_frame_with_its_delay() {
    let server = MockServer::start().await;
    let source = frames(Kind::Icon, "1/a", true);
    let body = animated_webp(&source, FRAME_DELAY_MS).expect("animated webp");
    serve(&server, "/icons/1/a_ff.webp", body, "image/webp", 1).await;
    let dir = TempDir::new("anim-webp");
    let cache = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);

    let decoded = animated_frames(
        cache
            .get(&url(&server, "/icons/1/a_ff.webp"))
            .await
            .expect("get"),
    );
    assert_eq!(decoded.len(), source.len());
    for (frame, original) in decoded.iter().zip(&source) {
        assert_eq!(&frame.image, original);
        assert_eq!(
            frame.delay,
            Duration::from_millis(u64::from(FRAME_DELAY_MS))
        );
    }
}

/// A GIF original is answered as a GIF even under a `.webp` name; delays of 10 ms or less
/// last 100 ms, as in Chromium.
#[tokio::test]
async fn animated_gif_under_a_webp_name_decodes_and_short_delays_are_raised() {
    let server = MockServer::start().await;
    let source = frames(Kind::Avatar, "2/b", true);
    serve(
        &server,
        "/avatars/2/a_b.webp",
        gif(&source, 0),
        "image/gif",
        1,
    )
    .await;
    serve(
        &server,
        "/avatars/2/a_c.webp",
        gif(&source, 70),
        "image/gif",
        1,
    )
    .await;
    let dir = TempDir::new("anim-gif");
    let cache = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);

    let fast = animated_frames(
        cache
            .get(&url(&server, "/avatars/2/a_b.webp"))
            .await
            .expect("gif"),
    );
    assert_eq!(fast.len(), source.len());
    assert!(fast.iter().all(|f| f.delay == Duration::from_millis(100)));
    let normal = animated_frames(
        cache
            .get(&url(&server, "/avatars/2/a_c.webp"))
            .await
            .expect("gif"),
    );
    assert!(normal.iter().all(|f| f.delay == Duration::from_millis(70)));
}

/// A GIF whose frames after the first are only the rectangle that changed, as most GIF
/// encoders write them: what the media proxy answers `stickers/{id}.webp?size=320&animated=true`
/// with for a GIF original (#1513). Every frame decodes, composited on the canvas: the GIF
/// decoder keeps the canvas between frames, reads the rectangle and composes a new canvas,
/// which a memory limit of two canvases refused, so the sticker showed its first frame only.
#[tokio::test]
async fn frame_optimised_gif_sticker_decodes_every_frame() {
    const EDGE: u32 = 320;
    let canvas = RgbaImage::from_pixel(EDGE, EDGE, Rgba([40, 80, 120, 255]));
    let source: Vec<RgbaImage> = (0..4u8)
        .map(|shade| {
            let mut frame = canvas.clone();
            if shade > 0 {
                for (x, y, pixel) in frame.enumerate_pixels_mut() {
                    if (EDGE / 4..EDGE * 3 / 4).contains(&x)
                        && (EDGE / 4..EDGE * 3 / 4).contains(&y)
                    {
                        *pixel = Rgba([shade * 60, 0, 0, 255]);
                    }
                }
            }
            frame
        })
        .collect();
    let bytes = fluxer_devserver::images::optimised_gif(&source, 50).expect("gif");
    let server = MockServer::start().await;
    serve(&server, "/media/stickers/7.webp", bytes, "image/gif", 1).await;
    let dir = TempDir::new("anim-gif-rects");
    let cache = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);

    let frames = match cache
        .get(&url(&server, "/media/stickers/7.webp"))
        .await
        .expect("the sticker")
    {
        LoadedImage::Animated(frames) => frames,
        LoadedImage::Still(_) | LoadedImage::Svg(_) => {
            panic!("a frame-optimised GIF sticker decoded to its first frame only")
        }
    };
    assert_eq!(frames.len(), 4);
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(frame.image.dimensions(), (EDGE, EDGE));
        // The corner is the first frame's everywhere; the centre is each frame's own.
        assert_eq!(
            frame.image.get_pixel(0, 0),
            &Rgba([40, 80, 120, 255]),
            "frame {index}"
        );
        let centre = frame.image.get_pixel(EDGE / 2, EDGE / 2);
        let expected = if index == 0 {
            Rgba([40, 80, 120, 255])
        } else {
            Rgba([u8::try_from(index).expect("small") * 60, 0, 0, 255])
        };
        assert_eq!(centre, &expected, "frame {index}");
    }
}

/// A single-frame GIF is a still image, and an animation too large for memory shows its
/// first frame.
#[tokio::test]
async fn one_frame_and_oversized_animations_are_still_images() {
    let server = MockServer::start().await;
    let one = frames(Kind::Avatar, "3/c", false);
    serve(&server, "/one.gif", gif(&one, 100), "image/gif", 1).await;
    // 2048 x 2048 x 4 bytes = 16 MiB a frame: four frames exceed the animation budget.
    let big = RgbaImage::from_pixel(2048, 2048, Rgba([1, 2, 3, 255]));
    let big_frames: Vec<RgbaImage> = (0..4).map(|_| big.clone()).collect();
    const { assert!(4 * 2048 * 2048 * 4 > MAX_ANIMATION_BYTES) };
    serve(&server, "/big.gif", gif(&big_frames, 100), "image/gif", 1).await;
    let dir = TempDir::new("anim-limits");
    let cache = cache_on(&server, dir.path(), 512 * 1024 * 1024);

    assert_eq!(
        cache.get(&url(&server, "/one.gif")).await.expect("one"),
        LoadedImage::Still(one[0].clone())
    );
    match cache.get(&url(&server, "/big.gif")).await.expect("big") {
        LoadedImage::Still(image) => assert_eq!(image.dimensions(), (2048, 2048)),
        LoadedImage::Animated(_) | LoadedImage::Svg(_) => {
            panic!("an oversized animation must be cut to its first frame")
        }
    }
}

/// The disk tier stays within its budget, deleting the files used longest ago.
#[tokio::test]
async fn disk_tier_is_bounded() {
    let server = MockServer::start().await;
    let mut sizes = Vec::new();
    for index in 0..6u8 {
        let image = RgbaImage::from_fn(64, 64, |x, y| {
            #[allow(clippy::cast_possible_truncation)]
            Rgba([x as u8 ^ index, y as u8, index.wrapping_mul(40), 255])
        });
        let body = encode(&image, ImageFormat::Png);
        sizes.push(body.len() as u64);
        serve(&server, &format!("/f{index}.png"), body, "image/png", 1).await;
    }
    let budget = sizes.iter().take(3).sum::<u64>();
    let dir = TempDir::new("disk-bound");
    let cache = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES).with_max_disk_bytes(budget);
    for index in 0..6 {
        cache
            .get(&url(&server, &format!("/f{index}.png")))
            .await
            .expect("fetch");
    }
    let on_disk: u64 = dir
        .cached_files()
        .iter()
        .map(|path| std::fs::metadata(path).expect("metadata").len())
        .sum();
    assert!(on_disk <= budget, "{on_disk} > {budget}");
    assert!(!dir.cached_files().is_empty());
}

/// What `/media/emoji/{codepoints}.svg` answers: a Twemoji SVG, kept as its source for the
/// UI's `svg` widget, from the network and then from disk.
#[tokio::test]
async fn svg_response_becomes_svg_variant() {
    const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36"><circle fill="#FFCC4D" cx="18" cy="18" r="18"/></svg>"##;
    let server = MockServer::start().await;
    serve(
        &server,
        "/emoji/1f600.svg",
        SVG.as_bytes().to_vec(),
        "image/svg+xml",
        1,
    )
    .await;
    // A charset parameter does not hide the type.
    serve(
        &server,
        "/emoji/1f601.svg",
        SVG.as_bytes().to_vec(),
        "image/svg+xml; charset=utf-8",
        1,
    )
    .await;
    // Bytes that are neither an image nor an SVG stay an error, whatever the name says.
    serve(
        &server,
        "/emoji/broken.svg",
        b"\0\x01\x02 not an image".to_vec(),
        "application/octet-stream",
        1,
    )
    .await;
    let dir = TempDir::new("svg");
    let expected = LoadedImage::Svg(std::sync::Arc::from(SVG.as_bytes()));

    let cache = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);
    let first = cache
        .get(&url(&server, "/emoji/1f600.svg"))
        .await
        .expect("svg");
    assert_eq!(first, expected);
    assert_eq!(first.first(), None);
    assert_eq!(first.byte_size(), SVG.len());
    assert_eq!(
        cache
            .get(&url(&server, "/emoji/1f601.svg"))
            .await
            .expect("svg with charset"),
        expected
    );
    assert!(matches!(
        cache.get(&url(&server, "/emoji/broken.svg")).await,
        Err(ImageCacheError::Decode(_))
    ));

    // From disk, where the content type is not kept.
    let again = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);
    assert_eq!(
        again
            .get(&url(&server, "/emoji/1f600.svg"))
            .await
            .expect("svg from disk"),
        expected
    );
}

/// Pictures with transparency (#609), as uploaded and as the media proxy sends them to the
/// lightbox: an RGBA PNG with a transparent outside (`rgba.png`), a palette PNG whose
/// transparency is a `tRNS` chunk (`palette.png`), a 4000 × 3000 RGBA PNG (`large.png`), and
/// the WebPs libvips writes for them with the proxy's settings (`media_process.rs`:
/// `Q=85,lossless=false,effort=4,smart_subsample=true,alpha_q=90`: VP8 + ALPH; the
/// palette one also lossless, VP8L), the large one down to 2048 × 1536. Each decodes to its
/// size with its transparent pixels transparent and its opaque pixels opaque: nothing in the
/// decoder turns a picture with alpha into an empty one.
#[tokio::test]
async fn transparent_pictures_decode_with_their_alpha() {
    const FIXTURES: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/media/transparent"
    );
    /// Width and height, or a pixel's x and y.
    type Pair = (u32, u32);
    // (file, size, a transparent pixel, an opaque pixel)
    let cases: [(&str, Pair, Pair, Pair); 7] = [
        ("rgba.png", (800, 600), (10, 10), (400, 300)),
        ("rgba_proxy.webp", (800, 600), (10, 10), (400, 300)),
        ("palette.png", (400, 300), (10, 10), (100, 100)),
        ("palette_proxy.webp", (400, 300), (10, 10), (100, 100)),
        ("palette_lossless.webp", (400, 300), (10, 10), (100, 100)),
        ("large.png", (4000, 3000), (10, 10), (2000, 1500)),
        ("large_proxy.webp", (2048, 1536), (10, 10), (1024, 768)),
    ];
    let server = MockServer::start().await;
    for (file, ..) in &cases {
        let bytes = std::fs::read(format!("{FIXTURES}/{file}")).expect("the fixture");
        let mime = if file.ends_with(".png") {
            "image/png"
        } else {
            "image/webp"
        };
        serve(&server, &format!("/attachments/{file}"), bytes, mime, 1).await;
    }
    let dir = TempDir::new("transparent");
    let cache = cache_on(&server, dir.path(), DEFAULT_MAX_MEM_BYTES);
    for (file, size, clear, solid) in cases {
        let decoded = cache
            .get(&url(&server, &format!("/attachments/{file}")))
            .await
            .unwrap_or_else(|error| panic!("{file} does not decode: {error}"));
        let LoadedImage::Still(image) = decoded else {
            panic!("{file} is not a still picture");
        };
        assert_eq!(image.dimensions(), size, "{file}");
        assert_eq!(
            image.get_pixel(clear.0, clear.1)[3],
            0,
            "{file}: transparent"
        );
        assert_eq!(image.get_pixel(solid.0, solid.1)[3], 255, "{file}: opaque");
        let opaque = image.pixels().filter(|pixel| pixel[3] == 255).count();
        assert!(opaque * 10 > image.pixels().len(), "{file}: mostly empty");
    }
}

/// The upload tray's previews (#782): PNG, JPEG, WebP and GIF files decode to a picture
/// scaled down to cover the tray's box, never up; what is not an image is an error.
#[test]
fn thumbnails_cover_the_box_in_every_format() {
    use flaxative_platform::images::thumbnail;

    let big = sample(1600, 1200);
    for format in [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::WebP,
        ImageFormat::Gif,
    ] {
        let bytes = if format == ImageFormat::Jpeg {
            // JPEG has no alpha.
            encode_rgb(&big)
        } else {
            encode(&big, format)
        };
        let picture = thumbnail(&bytes, (368, 272)).expect("a thumbnail");
        // 1600 x 1200 scaled by max(368 / 1600, 272 / 1200) = 0.23.
        assert_eq!(picture.dimensions(), (368, 276), "{format:?}");
    }
    // An animation: its first frame.
    let red = RgbaImage::from_pixel(40, 30, Rgba([255, 0, 0, 255]));
    let blue = RgbaImage::from_pixel(40, 30, Rgba([0, 0, 255, 255]));
    let animation = gif(&[red, blue], 100);
    let picture = thumbnail(&animation, (368, 272)).expect("a thumbnail");
    assert_eq!(
        picture.dimensions(),
        (40, 30),
        "small pictures are not scaled up"
    );
    assert_eq!(picture.get_pixel(20, 15).0[0], 255, "the first frame");
    assert!(matches!(
        thumbnail(b"not an image", (368, 272)),
        Err(ImageCacheError::Decode(_))
    ));
}

fn encode_rgb(image: &RgbaImage) -> Vec<u8> {
    let rgb = image::DynamicImage::ImageRgba8(image.clone()).into_rgb8();
    let mut bytes = Cursor::new(Vec::new());
    rgb.write_to(&mut bytes, ImageFormat::Jpeg).expect("encode");
    bytes.into_inner()
}

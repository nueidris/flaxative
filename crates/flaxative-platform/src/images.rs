//! Image fetching with a memory and a disk cache.
//!
//! [`ImageCache::get`] answers from memory (decoded, least-recently-used eviction within a
//! byte budget), then from `cache_dir/images/<sha256 of the key>` (the bytes as downloaded),
//! then from the network. The key is [`IMAGE_CACHE_VERSION`] and the URL, so a release that
//! bumps the version reads nothing an older one kept. How long an entry is kept depends on
//! what its URL names (#1526):
//!
//! - Most media proxy URLs name immutable content (the hash in the path is the stored file's):
//!   kept until pruned, never revalidated.
//! - A message attachment on a media host (`.../attachments/...`) is keyed without its
//!   signature (`ex`, `is`, `hm`, `uc`, which roll every 12 hours), so a newer signature of the
//!   same file is a hit; the request still carries the signed URL. It ages out
//!   [`ATTACHMENT_MAX_AGE`] (30 days) after it was fetched, as below, but is refreshed only
//!   with a URL whose signature may still be valid; with a lapsed one the old copy is shown.
//! - An external picture through the media proxy (`.../external/...` on a media host: embed
//!   images, link previews, video posters, GIF previews) ages out [`EXTERNAL_MAX_AGE`] (7 days)
//!   after it was fetched, a time kept in a 16-byte header in front of its file. A refresh
//!   answered with a client error other than 408 and 429 drops the copy; any other failure
//!   shows the old copy and the next load tries again.
//! - An answer marked `Cache-Control: no-store` (or `CDN-Cache-Control`) is returned but kept
//!   in neither tier: what the media proxy sends when it is overloaded, the untransformed
//!   original.
//!
//! SVG images (Twemoji, served as `image/svg+xml`) are not rasterised here: they come back
//! as `LoadedImage::Svg` with their source, which the UI draws at its own size. On disk, where
//! the content type is not kept, an SVG is recognised by its markup. Every SVG, from the
//! network or from disk, first passes [`crate::svg_guard::check`] (plain drawing elements,
//! references only within the document, size caps; #1531): the UI's renderer parses it with
//! options that would read local files. One that fails is a final error and is not kept.
//!
//! Animated images (animated WebP, which the media proxy sends for `animated=true`, GIF,
//! which it sends for a GIF original, and APNG) decode to all their frames, each with its
//! delay; a frame delay of 10 ms or less is shown for 100 ms, as Chromium (and so the
//! Electron app) does. An animation whose frames would exceed [`MAX_ANIMATION_BYTES`] or
//! [`MAX_FRAMES`] gives its first frame only; the frames' size is checked before any is
//! decoded, and every animation decoder runs with the still decoder's limits.
//!
//! The disk tier is bounded too: past [`DEFAULT_MAX_DISK_BYTES`] the files used longest ago
//! (by modification time, refreshed on every read) are deleted, the files of older cache
//! versions included.
//!
//! The cache implements `flaxative_ui::images::ImageLoader`, the UI's only door to I/O.
//!
//! Member banners and name fonts (member cosmetics, Decisions 5 and 6 of its plan; spec §6.4)
//! come through [`ImageCache::get_restricted`] (`ImageLoader::load_restricted`): only from the
//! accounts' media hosts (`MediaHttp::allows`, checked before anything else, so a URL elsewhere
//! is never requested), with the body capped while it streams ([`NAMEPLATE_MAX_BYTES`],
//! [`FONT_MAX_BYTES`]), and with the same disk tier keyed by URL. Banners are WebP of at most
//! [`NAMEPLATE_MAX_WIDTH`] x [`NAMEPLATE_MAX_HEIGHT`], read from the header before any pixel is
//! decoded, a still being the first frame only and an animation at most
//! [`NAMEPLATE_MAX_FRAMES`] frames of at least [`NAMEPLATE_MIN_FRAME_DELAY`]
//! (hostile-server review, finding 1); a failure that can never succeed reaches the UI as
//! `ImageError::refused`, which it does not retry ([`ImageCacheError::is_final`]);
//! fonts come back as bytes with their SHA-256, once they pass the font rules
//! ([`crate::cosmetic_fonts`], on the blocking pool; a refused font is neither returned nor kept
//! on disk). A refused font URL is remembered in memory with its reason (at most
//! [`MAX_REFUSED_FONTS`] of them) and answered from there for as long as the cache lives, so the
//! member list's retries neither download nor validate it again.
//!
//! Ordinary loads ([`ImageCache::get`], `ImageLoader::load`) keep the same allow-list (#1497):
//! a URL off the accounts' media hosts (their media and static CDN endpoints) is
//! [`ImageCacheError::NotAllowed`] before anything is asked. Every picture the client shows
//! is there: avatars, icons, banners, emoji (custom ones on the media host, Twemoji on the
//! static CDN), stickers, badges, attachments, and every remote picture (embeds, link
//! previews, GIFs) through the media proxy's `/external/` route. A picture already in memory
//! is still answered from there.
//!
//! Whatever the server sends, this never panics: bodies and decoded sizes are capped, and
//! anything that does not decode is an error.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use flaxative_ui::images::{
    FontBytes, ForgottenSince, Frame, ImageError, ImageLoader, LoadedImage, RestrictedBytes,
    RestrictedKind, SharedRestrictedBytes,
};
use image::codecs::gif::GifDecoder;
use image::codecs::png::PngDecoder;
use image::{AnimationDecoder, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};

use crate::decode_pool::{Cost, DecodeSlot};
pub use crate::decode_pool::{
    DECODE_POOL_BYTES, DecodeKind, MAX_CONCURRENT_DECODES, peak_concurrent_decodes,
    peak_reserved_bytes,
};
use sha2::{Digest, Sha256};
use tokio::runtime::Handle;
use url::Url;

use crate::cosmetic_fonts::{
    self, FontMetrics, FontRefusal, FontSentinel, MAX_OVER_BUDGET, ValidationGate,
};
use crate::media_source::MediaHttp;

/// Default budget of the memory tier: 64 MiB of decoded pixels.
pub const DEFAULT_MAX_MEM_BYTES: usize = 64 * 1024 * 1024;
/// Bound the decoded LRU's bookkeeping independently of its pixel budget. A flood of tiny
/// pictures must not keep millions of hash keys and cache records until 64 MiB fills up.
const MAX_MEMORY_ENTRIES: usize = 4096;

/// Default budget of the disk tier: 256 MiB of downloaded files.
pub const DEFAULT_MAX_DISK_BYTES: u64 = 256 * 1024 * 1024;

/// Most decoded pixels one animation may hold; beyond, its first frame is shown.
pub const MAX_ANIMATION_BYTES: usize = 48 * 1024 * 1024;
/// Most frames one animation may have; beyond, its first frame is shown.
pub const MAX_FRAMES: usize = 1000;
/// Chromium's `ImageDecoder` rule (also Firefox's): a frame of 10 ms or less lasts 100 ms.
const SHORT_FRAME_THRESHOLD: Duration = Duration::from_millis(10);
const SHORT_FRAME_DELAY: Duration = Duration::from_millis(100);

/// Largest body accepted from the network or read from disk.
const MAX_ENCODED_BYTES: u64 = 32 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Largest member banner animation body (`RestrictedKind::NameplateAnimated`; the server's
/// stored banner limit, 5 MiB since 2026-11-28; it was 1.5 MiB). One animation loads at a
/// time. Only the download is bounded by it: what a banner costs to decode and keep is
/// bounded by its pixels and frames ([`NAMEPLATE_MAX_WIDTH`] x [`NAMEPLATE_MAX_HEIGHT`],
/// [`NAMEPLATE_MAX_FRAMES`]), whatever its file's size; on disk it is one file of at most
/// this, within the disk tier's [`DEFAULT_MAX_DISK_BYTES`].
pub const NAMEPLATE_MAX_BYTES: u64 = 5_242_880;
/// Largest member banner still body (`RestrictedKind::NameplateStill`, the first frame the
/// proxy serves): 1.5 MiB, as before 2026-11-28. Up to 40 stills can be on their way at once,
/// each body held whole until it is decoded (within 1 MiB of pixels).
pub const NAMEPLATE_STILL_MAX_BYTES: u64 = 1_572_864;
/// Largest member name font body (`FONT_MAX_BYTES` of the server, 1 MiB).
pub const FONT_MAX_BYTES: u64 = 1_048_576;

/// Largest member banner decoded, read from the file's header before any pixel: the server
/// stores every banner at exactly `NAMEPLATE_WIDTH` x `NAMEPLATE_HEIGHT` (640 x 128), the
/// largest the media proxy serves.
pub const NAMEPLATE_MAX_WIDTH: u32 = 640;
/// See [`NAMEPLATE_MAX_WIDTH`].
pub const NAMEPLATE_MAX_HEIGHT: u32 = 128;
/// Most frames of a banner animation (`NAMEPLATE_MAX_FRAMES` of the server); beyond, its
/// first frame is shown.
pub const NAMEPLATE_MAX_FRAMES: usize = 150;
/// The shortest a banner frame is shown.
pub const NAMEPLATE_MIN_FRAME_DELAY: Duration = Duration::from_millis(20);

/// Largest game picture body (game icons spec §7.2): the stored icons are at most 64 x 64
/// WebP, a few KiB, and the cover pictures (#1523) 128 x 128 WebP, about 5 to 40 KiB; 128 KiB
/// leaves room for an encode that carries metadata. It is the cap while the body streams; a
/// picture over it is refused (a cover's tile then shows the icon).
pub const GAME_ICON_MAX_BYTES: u64 = 131_072;
/// Largest game icon edge, read from the file's header before any pixel: the media host serves
/// game icons at 16 to 64 px and cover pictures (#1523) at 16 to 128 px (`dims_for`), square.
pub const GAME_ICON_MAX_EDGE: u32 = 128;

/// How long an external picture (`.../external/...` on a media host: embed images, link
/// previews, video posters, GIF picker previews) is shown from the cache after it was fetched;
/// past it, it is fetched again. Its URL names a remote address, not a picture.
pub const EXTERNAL_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// How long a message attachment (`.../attachments/...` on a media host) is shown from the
/// cache after it was fetched; past it, it is fetched again with the URL in hand (which carries
/// a current signature). Its key leaves the signature out, so without this bound a file whose
/// stored object was removed (a takedown) would show from disk for as long as it is viewed.
pub const ATTACHMENT_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// How many refused font URLs a cache remembers; past this the memory is emptied and starts
/// over (each entry is a URL hash and a reason).
pub const MAX_REFUSED_FONTS: usize = 1024;

/// How many name checks' verdicts ([`ImageLoader::check_font_text`]) a cache remembers; past
/// this the memory is emptied and starts over.
pub const MAX_NAME_VERDICTS: usize = 4096;

/// Most distinct name font URLs one media origin (one account's media host) may have the cache
/// try per run: [`NAME_FONTS_PER_INSTANCE_CEILING`] (512), the catalogue's own ceiling. A safety
/// ceiling against a hostile or broken instance, not a product limit: every font of a real
/// catalogue is tried, also past the server's `MAX_INSTANCE_FONTS` (24 today; Charles,
/// 2026-11-27). Past it a font is refused before any request ([`FontRefusal::TooManyFonts`];
/// hostile-server review, finding 3).
pub use flaxative_core::cosmetics::NAME_FONTS_PER_INSTANCE_CEILING;

/// The body cap of a restricted load of `kind`.
#[must_use]
pub fn restricted_cap(kind: RestrictedKind) -> u64 {
    match kind {
        RestrictedKind::NameplateStill => NAMEPLATE_STILL_MAX_BYTES,
        RestrictedKind::NameplateAnimated => NAMEPLATE_MAX_BYTES,
        RestrictedKind::Font => FONT_MAX_BYTES,
        RestrictedKind::GameIcon | RestrictedKind::GameCover => GAME_ICON_MAX_BYTES,
    }
}

/// Why [`ImageCache::get`] failed.
#[derive(Debug, thiserror::Error)]
pub enum ImageCacheError {
    #[error("unsupported URL scheme `{0}`")]
    UnsupportedScheme(String),
    #[error("request failed: {0}")]
    Network(#[source] reqwest::Error),
    #[error("server answered HTTP {0}")]
    Status(u16),
    #[error("image is larger than {MAX_ENCODED_BYTES} bytes")]
    TooLarge,
    /// A restricted load's body is over its cap ([`NAMEPLATE_MAX_BYTES`], [`FONT_MAX_BYTES`],
    /// [`GAME_ICON_MAX_BYTES`]).
    #[error("body is larger than {0} bytes")]
    OverLimit(u64),
    /// A restricted load's URL is not on one of the media hosts; nothing was requested.
    #[error("not one of the media hosts")]
    NotAllowed,
    /// A banner that is not a raster image (an SVG).
    #[error("not a banner image")]
    NotABanner,
    /// A banner whose header declares more than [`NAMEPLATE_MAX_WIDTH`] x
    /// [`NAMEPLATE_MAX_HEIGHT`]; nothing was decoded.
    #[error("banner is {width} x {height}, larger than 640 x 128")]
    BannerTooLarge { width: u32, height: u32 },
    /// A name font that breaks a font rule (`cosmetic_fonts::validate_any_family`).
    #[error("font refused: {0}")]
    FontRefused(FontRefusal),
    #[error("not a decodable image: {0}")]
    Decode(#[source] image::ImageError),
    /// An SVG that breaks a rule of [`crate::svg_guard`] (a reference outside the document,
    /// an element other than plain drawing, a size over a cap; #1531); nothing parsed it with
    /// the renderer's options.
    #[error("SVG refused: {0}")]
    SvgRefused(crate::svg_guard::SvgRefusal),
    /// A picture whose header declares more than its kind's largest canvas
    /// ([`DecodeKind::max_edge`]; cosmetics re-check 3, finding 1); nothing was decoded.
    #[error("image is {width} x {height}, larger than {max_edge} x {max_edge} for its kind")]
    CanvasTooLarge {
        width: u32,
        height: u32,
        max_edge: u32,
    },
    /// A picture whose decode may hold more than the whole decode pool
    /// ([`DECODE_POOL_BYTES`]); nothing was decoded.
    #[error("decoding the image may take {0} bytes, more than the decode pool")]
    DecodeTooCostly(u64),
    /// A WebP whose sizes disagree (a bitstream declaring more than its frame or canvas, a
    /// frame outside the canvas, a chunk past the file), refused before any decoder runs
    /// (cosmetics re-check, finding 1; `webp_shape`).
    #[error("malformed WebP: {0}")]
    MalformedWebP(crate::webp_shape::Malformed),
    /// A member banner's hover animation that a newer one replaced before it was decoded (the
    /// pointer moved on; cosmetics re-check, finding 8). Not final: asked for again, it is
    /// decoded.
    #[error("a newer banner animation was asked for")]
    Superseded,
    /// A background task was cancelled or no tokio runtime is available.
    #[error("image task failed: {0}")]
    Runtime(String),
    /// A game icon that is not a WebP (game icons spec §7.2); nothing was decoded.
    #[error("not a game icon image")]
    NotAGameIcon,
    /// A game icon whose header declares a canvas that is not square or is larger than
    /// [`GAME_ICON_MAX_EDGE`]; nothing was decoded.
    #[error("game icon is {width} x {height}, not a square of at most 128")]
    GameIconShape { width: u32, height: u32 },
    /// A restricted load's media host redirected it off its origin or the media hosts (or too
    /// often); the target was not requested (#1510). It will do so again: final for the run.
    #[error("redirected off the media hosts")]
    RedirectRefused,
    /// A game's cover picture the media host does not have (`404`, #1523): the server named
    /// a cover it does not serve; not asked again this run, the tile shows the icon.
    #[error("no such cover picture")]
    CoverMissing,
}

impl ImageCacheError {
    /// Whether loading the same URL again can only fail the same way (hostile-server review,
    /// nit 8): over a cap, not a banner, a banner that does not decode, a font the rules
    /// refuse. A restricted load hands such a failure to the UI as `ImageError::refused`, which
    /// it never retries. Network failures, statuses and the allow-list (whose hosts the runtime
    /// may set later) are not final.
    #[must_use]
    pub fn is_final(&self) -> bool {
        matches!(
            self,
            Self::TooLarge
                | Self::CanvasTooLarge { .. }
                | Self::DecodeTooCostly(_)
                | Self::OverLimit(_)
                | Self::NotABanner
                | Self::BannerTooLarge { .. }
                | Self::Decode(_)
                | Self::SvgRefused(_)
                | Self::MalformedWebP(_)
                | Self::NotAGameIcon
                | Self::GameIconShape { .. }
                | Self::RedirectRefused
                | Self::CoverMissing
        ) || matches!(self, Self::FontRefused(refusal) if refusal.is_final())
    }
}

/// Fetches, decodes and caches images. Cheap to clone; clones share both tiers.
#[derive(Clone)]
pub struct ImageCache {
    inner: Arc<Inner>,
}

/// A name check's key: the font's content hash, the name and the window scale (its bits).
type NameKey = ([u8; 32], String, u32);

struct Inner {
    client: reqwest::Client,
    /// The media hosts restricted loads may come from (shared with video playback, which the
    /// runtime gives every account's media hosts).
    http: MediaHttp,
    /// `cache_dir/images`.
    dir: PathBuf,
    memory: Mutex<Memory>,
    /// Budget of the disk tier, and the bytes it holds once counted (`None` until the
    /// first write has scanned the directory).
    max_disk_bytes: u64,
    disk_bytes: Mutex<Option<u64>>,
    /// Font URLs (by cache key) refused by the font rules, with the reason: a refusal is
    /// permanent for given bytes, so these are not fetched or validated again.
    refused_fonts: Mutex<HashMap<String, FontRefusal>>,
    /// Bounds the font validation threads (finding 3 of the hostile-server review).
    gate: ValidationGate,
    /// The distinct font URLs (cache keys) tried this run, by media origin.
    font_origins: Mutex<HashMap<String, std::collections::HashSet<String>>>,
    /// The font rules' verdicts by content hash (at most [`MAX_REFUSED_FONTS`]).
    font_verdicts: Mutex<HashMap<[u8; 32], Result<FontMetrics, FontRefusal>>>,
    /// The name checks' verdicts ([`ImageLoader::check_font_text`]) by content hash and name
    /// (at most [`MAX_NAME_VERDICTS`]).
    name_verdicts: Mutex<HashMap<NameKey, Result<(), FontRefusal>>>,
    /// The fonts (by content hash) whose validation ran over the budget once: a second time is
    /// final (cosmetics re-check, finding 4; at most [`MAX_REFUSED_FONTS`]).
    slow_fonts: Mutex<std::collections::HashSet<[u8; 32]>>,
    /// How many name checks ran over the budget, by font hash: past [`MAX_OVER_BUDGET`] the
    /// font's names are refused without running (at most [`MAX_REFUSED_FONTS`] fonts).
    slow_names: Mutex<HashMap<[u8; 32], usize>>,
    /// The name fonts' crash sentinel, when the application asked for it
    /// ([`ImageCache::with_font_sentinel`]).
    sentinel: Option<Arc<FontSentinel>>,
    /// The banners' hover animations: decoded one at a time, the newest asked for only.
    animations: Arc<AnimationTurns>,
    /// The runtime this cache was created on, for [`ImageLoader::load`].
    runtime: Option<Handle>,
    /// What [`ImageCache::forget`] dropped: shared by clones, as the tiers are.
    forgotten: Arc<Mutex<Forgotten>>,
    /// The clock external pictures age by ([`ImageCache::with_clock`]).
    now: Clock,
}

/// A wall clock.
type Clock = Arc<dyn Fn() -> std::time::SystemTime + Send + Sync>;

/// The URLs [`ImageCache::forget`] dropped (personal name banners spec §8.4): numbered for the
/// UI's image map ([`ImageLoader::forgotten_since`]), and the mark of each cache key, so a load
/// that started before a forget of its key keeps nothing.
#[derive(Default)]
struct Forgotten {
    /// The number of the last forget.
    last: u64,
    /// The latest URLs forgotten, with their numbers, oldest first (at most
    /// [`FORGOTTEN_KEPT`]).
    recent: std::collections::VecDeque<(u64, Url)>,
    /// The number of the last forget of each cache key (at most [`FORGOTTEN_KEYS`]).
    keys: HashMap<String, u64>,
    /// The mark of a key not in [`Forgotten::keys`]: 0 until they are first dropped, then the
    /// number of the forget that dropped them, so a load that began before the drop (with an
    /// older mark) keeps nothing, whatever it loaded.
    floor: u64,
}

/// The most URLs [`Forgotten::recent`] keeps for the UI: a snapshot follows every effect
/// batch, so the map reads them long before this many more come; when more came anyway (a
/// hostile server), the reader is told it missed some ([`ForgottenSince::missed`]).
const FORGOTTEN_KEPT: usize = 256;
/// The most cache keys [`Forgotten::keys`] keeps; past it they are dropped and
/// [`Forgotten::floor`] rises, so a load on its way across the drop keeps nothing.
const FORGOTTEN_KEYS: usize = 4096;

/// The member banners' hover animations (cosmetics re-check, finding 8): the pointer hovers
/// one row at a time, so only the newest animation asked for is decoded, one at a time (each
/// is up to 48 MiB of frames); an older one still waiting for its turn is skipped
/// ([`ImageCacheError::Superseded`]).
#[derive(Debug)]
struct AnimationTurns {
    /// The number of the newest animation asked for.
    latest: std::sync::atomic::AtomicU64,
    /// One decode at a time.
    decode: Arc<tokio::sync::Semaphore>,
    /// How many were decoded ([`ImageCache::banner_animations_decoded`]).
    decoded: std::sync::atomic::AtomicUsize,
}

impl Default for AnimationTurns {
    fn default() -> Self {
        Self {
            latest: std::sync::atomic::AtomicU64::new(0),
            decode: Arc::new(tokio::sync::Semaphore::new(1)),
            decoded: std::sync::atomic::AtomicUsize::new(0),
        }
    }
}

impl AnimationTurns {
    /// A new animation is asked for: its number, now the newest.
    fn ask(&self) -> u64 {
        self.latest
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            .wrapping_add(1)
    }

    /// The turn to decode animation `number`, once no other decodes, unless a newer one was
    /// asked for meanwhile.
    async fn turn(
        &self,
        number: u64,
    ) -> Result<tokio::sync::OwnedSemaphorePermit, ImageCacheError> {
        let permit = Arc::clone(&self.decode)
            .acquire_owned()
            .await
            .map_err(|error| ImageCacheError::Runtime(error.to_string()))?;
        if self.latest.load(std::sync::atomic::Ordering::SeqCst) != number {
            return Err(ImageCacheError::Superseded);
        }
        Ok(permit)
    }
}

impl Inner {
    /// A copy of a shared cache's settings for a builder (`with_*`) called after the cache was
    /// cloned: its memory and the run's font bookkeeping start empty; the refusals, the gate
    /// and the sentinel carry over.
    fn detached(&self) -> Self {
        Self {
            client: self.client.clone(),
            http: self.http.clone(),
            dir: self.dir.clone(),
            memory: Mutex::new(Memory::new(
                self.memory
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .max_bytes,
            )),
            max_disk_bytes: self.max_disk_bytes,
            disk_bytes: Mutex::new(None),
            refused_fonts: Mutex::new(self.refused_fonts().clone()),
            gate: self.gate.clone(),
            font_origins: Mutex::new(HashMap::new()),
            font_verdicts: Mutex::new(HashMap::new()),
            name_verdicts: Mutex::new(HashMap::new()),
            slow_fonts: Mutex::new(std::collections::HashSet::new()),
            slow_names: Mutex::new(HashMap::new()),
            sentinel: self.sentinel.clone(),
            animations: Arc::clone(&self.animations),
            runtime: self.runtime.clone(),
            forgotten: Arc::clone(&self.forgotten),
            now: Arc::clone(&self.now),
        }
    }
}

impl ImageCache {
    /// A cache storing files under `cache_dir/images` and keeping at most `max_mem_bytes` of
    /// decoded pixels in memory ([`DEFAULT_MAX_MEM_BYTES`]). The directory is created on first
    /// write; if it cannot be, images are still returned, just not kept on disk.
    ///
    /// Create it inside the application's tokio runtime: `ImageLoader::load` runs its work
    /// there, whichever executor polls the returned future.
    #[must_use]
    pub fn new(cache_dir: impl AsRef<Path>, max_mem_bytes: usize) -> Self {
        Self::with_http(cache_dir, max_mem_bytes, &MediaHttp::new())
    }

    /// As [`new`](Self::new), fetching with `http`'s client: the one video playback uses
    /// (`media_source`), so both share one connection pool, user agent and timeouts. Restricted
    /// loads ([`get_restricted`](Self::get_restricted)) take only `http`'s media hosts, as
    /// they are set now and later; with [`new`](Self::new) there are none, and every
    /// restricted load is refused.
    #[must_use]
    pub fn with_http(cache_dir: impl AsRef<Path>, max_mem_bytes: usize, http: &MediaHttp) -> Self {
        let client = http.client().clone();
        Self {
            inner: Arc::new(Inner {
                client,
                http: http.clone(),
                dir: cache_dir.as_ref().join("images"),
                memory: Mutex::new(Memory::new(max_mem_bytes)),
                max_disk_bytes: DEFAULT_MAX_DISK_BYTES,
                disk_bytes: Mutex::new(None),
                refused_fonts: Mutex::new(HashMap::new()),
                gate: ValidationGate::default(),
                font_origins: Mutex::new(HashMap::new()),
                font_verdicts: Mutex::new(HashMap::new()),
                name_verdicts: Mutex::new(HashMap::new()),
                slow_fonts: Mutex::new(std::collections::HashSet::new()),
                slow_names: Mutex::new(HashMap::new()),
                sentinel: None,
                animations: Arc::default(),
                runtime: Handle::try_current().ok(),
                forgotten: Arc::default(),
                now: Arc::new(std::time::SystemTime::now),
            }),
        }
    }

    /// The same cache with a disk budget of `max_disk_bytes` instead of
    /// [`DEFAULT_MAX_DISK_BYTES`]. Call before first use.
    #[must_use]
    pub fn with_max_disk_bytes(self, max_disk_bytes: u64) -> Self {
        let inner = Arc::try_unwrap(self.inner).unwrap_or_else(|shared| shared.detached());
        Self {
            inner: Arc::new(Inner {
                max_disk_bytes,
                ..inner
            }),
        }
    }

    /// The same cache reading the time from `now` instead of the system clock (tests): the
    /// fetch time kept with an external picture and its age ([`EXTERNAL_MAX_AGE`]). Call before
    /// first use.
    #[must_use]
    pub fn with_clock(
        self,
        now: impl Fn() -> std::time::SystemTime + Send + Sync + 'static,
    ) -> Self {
        let inner = Arc::try_unwrap(self.inner).unwrap_or_else(|shared| shared.detached());
        Self {
            inner: Arc::new(Inner {
                now: Arc::new(now),
                ..inner
            }),
        }
    }

    /// How many keys the crash sentinel holds back this run (0 without the sentinel): fonts,
    /// and media origins whose fonts all are; runs ended badly twice while they were in use.
    #[must_use]
    pub fn fonts_held_back(&self) -> usize {
        self.inner
            .sentinel
            .as_ref()
            .map_or(0, |sentinel| sentinel.held_back())
    }

    /// The same cache with the name fonts' crash sentinel ([`FontSentinel`]) in the cache
    /// directory: fonts (or fonts of a media origin) in use at two runs that ended without
    /// [`ImageCache::end_run_cleanly`] are refused ([`FontRefusal::CrashedLastRun`]),
    /// and each font is recorded before
    /// it is handed to the UI. The application's one cache does this; call before first use.
    #[must_use]
    pub fn with_font_sentinel(self) -> Self {
        let dir = self
            .inner
            .dir
            .parent()
            .map_or_else(|| self.inner.dir.clone(), Path::to_path_buf);
        let sentinel = Arc::new(FontSentinel::open(&dir));
        let inner = Arc::try_unwrap(self.inner).unwrap_or_else(|shared| shared.detached());
        Self {
            inner: Arc::new(Inner {
                sentinel: Some(sentinel),
                ..inner
            }),
        }
    }

    /// The same cache validating fonts and names within `gate` instead of its own (tests: a gate
    /// whose budget is zero stands for a slow machine). Call before first use.
    #[must_use]
    pub fn with_validation_gate(self, gate: ValidationGate) -> Self {
        let inner = Arc::try_unwrap(self.inner).unwrap_or_else(|shared| shared.detached());
        Self {
            inner: Arc::new(Inner { gate, ..inner }),
        }
    }

    /// The run ends cleanly: the crash sentinel takes back what it counted for the fonts used
    /// (or validated) this run and counts a clean run for those held back ([`FontSentinel::end_cleanly`]). Call once the window has
    /// closed without a crash.
    pub fn end_run_cleanly(&self) {
        if let Some(sentinel) = &self.inner.sentinel {
            sentinel.end_cleanly();
        }
    }

    /// The decoded image at `url`: from memory, else from disk, else from the network.
    ///
    /// An external picture ([`UrlFamily::External`]) fetched more than [`EXTERNAL_MAX_AGE`] ago,
    /// or an attachment ([`UrlFamily::Attachment`]) more than [`ATTACHMENT_MAX_AGE`] ago, is
    /// fetched again; if that fails, the old copy is returned, unless the server answered a
    /// client error other than 408 and 429, which drops it. An answer marked `no-store` is returned but not kept.
    ///
    /// Must be awaited on a tokio runtime.
    ///
    /// # Errors
    ///
    /// See [`ImageCacheError`]. A failed fetch or decode leaves nothing in either tier (an
    /// expired copy stays on disk unless the server said it is gone).
    pub async fn get(&self, url: &Url) -> Result<LoadedImage, ImageCacheError> {
        self.get_shared(url).await.map(Arc::unwrap_or_clone)
    }

    /// The UI-facing form of [`ImageCache::get`], retaining the cached pixel allocation.
    async fn get_shared(&self, url: &Url) -> Result<Arc<LoadedImage>, ImageCacheError> {
        let family = UrlFamily::of(&self.inner.http, url);
        let key = cache_key(url, family);
        let now = (self.inner.now)();
        if let Some(image) = self.memory().get_fresh(&key, now) {
            return Ok(image);
        }
        if !matches!(url.scheme(), "http" | "https") {
            return Err(ImageCacheError::UnsupportedScheme(url.scheme().to_owned()));
        }
        // Only the accounts' media hosts are asked (#1497): avatars, icons, emoji, stickers,
        // attachments and the media proxy's external pictures are all there. Not final: an
        // account added later may bring the host.
        if !self.inner.http.allows(url) {
            return Err(ImageCacheError::NotAllowed);
        }

        // What the client asked for bounds the canvas (cosmetics re-check 3, finding 1).
        let kind = DecodeKind::of_url(url);
        let mark = self.forget_mark(&key);
        let path = self.inner.dir.join(&key);
        // When the copy kept now was fetched and how long it lasts, for a picture that ages out.
        let max_age = family.max_age();
        let fetched_at = max_age.map(|_| now);
        let aged = max_age.map(|max_age| Aged {
            fetched_at: now,
            max_age,
        });
        let from_disk = {
            let path = path.clone();
            if let Some(max_age) = max_age {
                blocking(move || read_aged(&path, kind, now, max_age)).await?
            } else {
                blocking(move || read_cached(&path, kind))
                    .await?
                    .map_or(FromDisk::Missing, |image| FromDisk::Fresh(image, None))
            }
        };
        let mut stale = match from_disk {
            FromDisk::Fresh(image, fetched) => {
                return Ok(self.keep_in_memory(key, mark, Arc::new(image), fetched));
            }
            FromDisk::Stale(body) => Some(body),
            FromDisk::Missing => None,
        };
        // An attachment's URL whose signature may have lapsed would only learn that it did (a
        // 401 or 404 from the media proxy): the old copy is shown, nothing is asked, and a load
        // with a current URL refreshes it.
        if family == UrlFamily::Attachment
            && let Some(body) = stale.take()
        {
            if !signature_may_be_valid(url, now) {
                if let Some(image) = self.show_stale(body, path.clone(), kind).await? {
                    tracing::debug!("an expired attachment is shown; its URL's signature lapsed");
                    return Ok(image);
                }
                // The old copy did not decode (removed): loaded as a first load.
            } else {
                stale = Some(body);
            }
        }
        let fetched = match self.fetch(url, MAX_ENCODED_BYTES).await {
            Ok(fetched) => fetched,
            Err(error) => return self.stale_or(error, stale, &key, path, kind).await,
        };
        let cache = self.clone();
        let written = key.clone();
        let no_store = fetched.no_store;
        let kept_path = path.clone();
        let decoded = blocking(move || {
            let image = decode(&fetched.bytes, fetched.declared_svg, kind)?;
            // Only bytes that decode are worth keeping, and only when the server lets them
            // be kept.
            if !fetched.no_store {
                cache.keep_on_disk(&written, mark, &kept_path, fetched_at, &fetched.bytes);
            }
            Ok::<_, ImageCacheError>(image)
        })
        .await?;
        let image = match decoded {
            Ok(image) => image,
            Err(error) => return self.stale_or(error, stale, &key, path, kind).await,
        };
        if no_store {
            // For the view that asked only (the UI holds it while it keeps it); the next load
            // asks the server again.
            return Ok(Arc::new(image));
        }
        Ok(self.keep_in_memory(key, mark, Arc::new(image), aged))
    }

    /// After a refresh of an expired picture failed with `error`: the old copy (`stale`, its
    /// body), decoded, unless the server answered a client error ([`drops_the_copy`]), which
    /// removes the file and the memory entry under `key`. Not kept in memory, so the next load
    /// tries the server again. Without an old copy, or when it does not decode (then
    /// removed), `error`.
    async fn stale_or(
        &self,
        error: ImageCacheError,
        stale: Option<Vec<u8>>,
        key: &str,
        path: PathBuf,
        kind: DecodeKind,
    ) -> Result<Arc<LoadedImage>, ImageCacheError> {
        let Some(body) = stale else {
            return Err(error);
        };
        let cache = self.clone();
        let gone = drops_the_copy(&error);
        if gone {
            self.memory().remove(key);
        }
        let old = if gone {
            blocking(move || cache.remove_file(&path)).await?;
            None
        } else {
            self.show_stale(body, path, kind).await?
        };
        match old {
            Some(image) => {
                // Neither the URL nor the file: why the refresh failed.
                tracing::debug!(%error, "an expired picture is shown; its refresh failed");
                Ok(image)
            }
            None => Err(error),
        }
    }

    /// The expired copy `body` of the file at `path`, decoded (the file marked as just used), or
    /// `None` when it does not decode (the file removed). Not kept in memory: the next load
    /// decides again.
    async fn show_stale(
        &self,
        body: Vec<u8>,
        path: PathBuf,
        kind: DecodeKind,
    ) -> Result<Option<Arc<LoadedImage>>, ImageCacheError> {
        let cache = self.clone();
        blocking(move || match decode(&body, false, kind) {
            Ok(image) => {
                touch(&path);
                Some(Arc::new(image))
            }
            Err(_) => {
                cache.remove_file(&path);
                None
            }
        })
        .await
    }

    /// Writes `bytes` at `path` for cache key `key`, behind the header of a picture that ages
    /// out, fetched at `fetched_at`, when there is one ([`aged_header`]), unless `key` was
    /// forgotten since `mark`; a forget during the write takes the file away again. Blocking.
    fn keep_on_disk(
        &self,
        key: &str,
        mark: u64,
        path: &Path,
        fetched_at: Option<std::time::SystemTime>,
        bytes: &[u8],
    ) {
        if self.forget_mark(key) != mark {
            return;
        }
        let header = fetched_at.map(aged_header);
        let header = header.as_ref().map_or(&[][..], |header| &header[..]);
        // A refresh replaces the file: the tally loses the old one's size.
        let replaced = std::fs::metadata(path).map_or(0, |metadata| metadata.len());
        match write_cached(path, header, bytes) {
            Ok(()) => {
                self.account_disk_write(header.len() + bytes.len(), replaced);
                if self.forget_mark(key) != mark {
                    self.remove_file(path);
                }
            }
            Err(error) => {
                tracing::debug!(%error, "image not written to the disk cache");
            }
        }
    }

    /// Keeps `image` in memory under `key`, unless `key` was forgotten since `mark`, with its
    /// age when it ages out. Gives back the picture to use: the one an overlapping load
    /// already published when it is at least as recent, else `image`.
    fn keep_in_memory(
        &self,
        key: String,
        mark: u64,
        image: Arc<LoadedImage>,
        aged: Option<Aged>,
    ) -> Arc<LoadedImage> {
        let now = (self.inner.now)();
        let mut memory = self.memory();
        if self.forget_mark(&key) == mark {
            memory.publish(key, image, aged, now)
        } else {
            image
        }
    }

    /// The number of the last forget of cache key `key` (0: never; the floor once the marks
    /// were dropped).
    fn forget_mark(&self, key: &str) -> u64 {
        let forgotten = self.forgotten();
        forgotten.keys.get(key).copied().unwrap_or(forgotten.floor)
    }

    fn forgotten(&self) -> MutexGuard<'_, Forgotten> {
        // Counters and inserts only: a poisoned lock still holds usable maps.
        self.inner
            .forgotten
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Removes the cached file at `path` and takes it off the disk tally; a missing file is
    /// fine. Blocking.
    fn remove_file(&self, path: &Path) {
        let Ok(metadata) = std::fs::metadata(path) else {
            return;
        };
        if std::fs::remove_file(path).is_ok() {
            let mut tally = self
                .inner
                .disk_bytes
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(total) = tally.as_mut() {
                *total = total.saturating_sub(metadata.len());
            }
        }
    }

    /// The bytes at `url` as the server sends them (#1568: a GIF chosen as a community icon
    /// or banner): refused unless `url` is on one of the media hosts, before any request;
    /// redirects followed only to the media hosts; the body cut off once it passes
    /// `max_bytes`. Nothing is kept, in memory or on disk. Must be awaited on a tokio runtime.
    ///
    /// # Errors
    ///
    /// [`ImageCacheError::UnsupportedScheme`], [`ImageCacheError::NotAllowed`] off the media
    /// hosts, [`ImageCacheError::OverLimit`] over `max_bytes`, else the request's failure.
    pub async fn download_bytes(
        &self,
        url: &Url,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ImageCacheError> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(ImageCacheError::UnsupportedScheme(url.scheme().to_owned()));
        }
        if !self.inner.http.allows(url) {
            return Err(ImageCacheError::NotAllowed);
        }
        let client = self.inner.http.restricted_client().clone();
        let fetched = self
            .fetch_with(&client, url, max_bytes.min(MAX_ENCODED_BYTES))
            .await
            .map_err(|error| match error {
                ImageCacheError::Network(error) if error.is_redirect() => {
                    ImageCacheError::RedirectRefused
                }
                other => other,
            })?;
        Ok(fetched.bytes)
    }

    /// A member banner (decoded) or name font (bytes and their SHA-256) at `url`: refused
    /// unless `url` is on one of the media hosts, before anything is read or requested; then
    /// from memory (banners), else from disk, else from the network with the body cut off
    /// once it passes [`restricted_cap`]. Must be awaited on a tokio runtime.
    ///
    /// # Errors
    ///
    /// [`ImageCacheError::NotAllowed`] off the media hosts, [`ImageCacheError::OverLimit`] over
    /// the cap, [`ImageCacheError::NotABanner`] for an SVG banner,
    /// [`ImageCacheError::FontRefused`] for a font the rules refuse (remembered: the same URL is
    /// refused again without a request), else as [`get`](Self::get).
    pub async fn get_restricted(
        &self,
        url: &Url,
        kind: RestrictedKind,
    ) -> Result<RestrictedBytes, ImageCacheError> {
        self.get_restricted_shared(url, kind)
            .await
            .map(|found| found.map_image(Arc::unwrap_or_clone))
    }

    /// The same restricted loading and validation path, retaining the immutable image owner.
    ///
    /// # Errors
    /// The same as [`Self::get_restricted`].
    async fn get_restricted_shared(
        &self,
        url: &Url,
        kind: RestrictedKind,
    ) -> Result<SharedRestrictedBytes, ImageCacheError> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(ImageCacheError::UnsupportedScheme(url.scheme().to_owned()));
        }
        if !self.inner.http.allows(url) {
            return Err(ImageCacheError::NotAllowed);
        }
        let cap = restricted_cap(kind);
        let key = restricted_key(url, kind);
        let mark = self.forget_mark(&key);
        if kind.is_image()
            && let Some(image) = self.memory().get(&key)
        {
            return Ok(RestrictedBytes::Image(image));
        }
        if !kind.is_image() {
            if let Some(refusal) = self.inner.refused_fonts().get(&key).copied() {
                return Err(ImageCacheError::FontRefused(refusal));
            }
            self.admit_font(url, &key)?;
        }

        // A hover animation waits for its turn before each decode (cosmetics re-check,
        // finding 8).
        let animation =
            (kind == RestrictedKind::NameplateAnimated).then(|| self.inner.animations.ask());
        let turn = async |cache: &Self| match animation {
            Some(number) => cache.inner.animations.turn(number).await.map(Some),
            None => Ok(None),
        };
        let path = self.inner.dir.join(&key);
        let origin = url.origin().ascii_serialization();
        let from_disk = {
            let path = path.clone();
            let cache = self.clone();
            let origin = origin.clone();
            let permit = turn(self).await?;
            blocking(move || {
                let _permit = permit;
                let Some(bytes) = read_capped(&path, cap) else {
                    return Ok(None);
                };
                match cache.restricted_from(&bytes, kind, &origin) {
                    Ok(found) => Ok(Some(found)),
                    // A file that may pass later (the validations were busy or slow, or the
                    // crash sentinel holds it back) is kept, and not fetched again now: the
                    // same bytes would meet the same machine.
                    Err(error)
                        if !error.is_final()
                            || matches!(
                                error,
                                ImageCacheError::FontRefused(FontRefusal::CrashedLastRun)
                            ) =>
                    {
                        Err(error)
                    }
                    Err(_) => {
                        tracing::debug!("discarding unusable restricted cache entry");
                        let _ = std::fs::remove_file(&path);
                        Ok(None)
                    }
                }
            })
            .await?
        };
        let from_disk = match from_disk {
            Ok(found) => found,
            Err(error) => {
                if let ImageCacheError::FontRefused(refusal) = &error
                    && refusal.is_final()
                {
                    self.remember_refusal(key.clone(), *refusal);
                }
                return Err(error);
            }
        };
        // Whether the server said the answer is not to be kept (`no-store`).
        let mut no_store = false;
        let found = match from_disk {
            Some(found) => found,
            None => {
                // Redirects are followed only to the media hosts.
                let client = self.inner.http.restricted_client().clone();
                let fetched =
                    self.fetch_with(&client, url, cap)
                        .await
                        .map_err(|error| match error {
                            // A media host that sends a restricted load elsewhere (a game icon, a
                            // banner, a font) will do so again: refused for the run, not
                            // retried (#1510).
                            ImageCacheError::Network(error) if error.is_redirect() => {
                                ImageCacheError::RedirectRefused
                            }
                            // A cover the server names but does not serve is final (#1523):
                            // a half-deployed server is not asked again every retry.
                            ImageCacheError::Status(404) if kind == RestrictedKind::GameCover => {
                                ImageCacheError::CoverMissing
                            }
                            other => other,
                        })?;
                let cache = self.clone();
                let origin = origin.clone();
                let permit = turn(self).await?;
                let written = key.clone();
                no_store = fetched.no_store;
                let result = blocking(move || {
                    let _permit = permit;
                    // A `no-store` answer passes the same checks; it is only not kept.
                    let found = cache.restricted_from(&fetched.bytes, kind, &origin)?;
                    if !fetched.no_store {
                        cache.keep_on_disk(&written, mark, &path, None, &fetched.bytes);
                    }
                    Ok::<_, ImageCacheError>(found)
                })
                .await?;
                if let Err(ImageCacheError::FontRefused(refusal)) = &result
                    && refusal.is_final()
                {
                    self.remember_refusal(key.clone(), *refusal);
                }
                result?
            }
        };
        // The disk/network decoder creates one owned allocation. Transfer it into the shared
        // owner before keeping it; neither a cache miss nor a cache hit copies pixel buffers.
        let found = found.map_image(Arc::new);
        match &found {
            RestrictedBytes::Image(image) => {
                if !no_store {
                    self.keep_in_memory(key, mark, Arc::clone(image), None);
                }
            }
            RestrictedBytes::Font(font) => {
                if let Some(sentinel) = &self.inner.sentinel {
                    if sentinel.is_quarantined(&font.hash, &origin) {
                        self.remember_refusal(key, FontRefusal::CrashedLastRun);
                        return Err(ImageCacheError::FontRefused(FontRefusal::CrashedLastRun));
                    }
                    // Before the UI registers it with `iced::font::load`.
                    sentinel.record(&font.hash, &origin);
                }
            }
        }
        Ok(found)
    }

    /// What a restricted load of `kind` makes of `bytes`: a banner ([`decode_banner`]), or
    /// font bytes with their hash and metrics once they pass the font rules
    /// ([`ImageCache::check_font`]; the payload's family is matched with the metrics' by the
    /// font registry, `flaxative-ui`'s `cosmetic_fonts`, which knows the payload). Blocking.
    fn restricted_from(
        &self,
        bytes: &[u8],
        kind: RestrictedKind,
        origin: &str,
    ) -> Result<RestrictedBytes, ImageCacheError> {
        match kind {
            RestrictedKind::NameplateStill | RestrictedKind::NameplateAnimated => {
                if kind == RestrictedKind::NameplateAnimated {
                    self.inner
                        .animations
                        .decoded
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                decode_banner(bytes, kind).map(RestrictedBytes::Image)
            }
            RestrictedKind::GameIcon | RestrictedKind::GameCover => {
                decode_game_icon(bytes).map(RestrictedBytes::Image)
            }
            RestrictedKind::Font => self.check_font(bytes, origin),
        }
    }

    /// Remembers that the font at cache key `key` was refused, for as long as the cache lives.
    fn remember_refusal(&self, key: String, refusal: FontRefusal) {
        let mut refused = self.inner.refused_fonts();
        if refused.len() >= MAX_REFUSED_FONTS {
            refused.clear();
        }
        refused.insert(key, refusal);
    }

    /// Adds a written file to the disk tally, less the `replaced` bytes of the file it took the
    /// place of, and trims the directory when it is over budget.
    /// Runs on the blocking pool.
    fn account_disk_write(&self, written: usize, replaced: u64) {
        let mut tally = self
            .inner
            .disk_bytes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let total = match *tally {
            // The scan already sees the new file.
            None => directory_bytes(&self.inner.dir),
            Some(total) => total
                .saturating_add(u64::try_from(written).unwrap_or(u64::MAX))
                .saturating_sub(replaced),
        };
        let total = if total > self.inner.max_disk_bytes {
            prune_disk(&self.inner.dir, self.inner.max_disk_bytes)
        } else {
            total
        };
        *tally = Some(total);
    }

    /// How many member banner hover animations this cache has decoded.
    #[must_use]
    pub fn banner_animations_decoded(&self) -> usize {
        self.inner
            .animations
            .decoded
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// How many font validations this cache has started (each set of bytes is validated once).
    #[must_use]
    pub fn fonts_validated(&self) -> usize {
        self.inner.gate.started()
    }

    /// Counts `url` (cache key `key`) against its origin's
    /// [`NAME_FONTS_PER_INSTANCE_CEILING`]: a URL tried before passes; a new one past the
    /// ceiling is refused (and remembered).
    fn admit_font(&self, url: &Url, key: &str) -> Result<(), ImageCacheError> {
        let origin = url.origin().ascii_serialization();
        let mut origins = self
            .inner
            .font_origins
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let tried = origins.entry(origin).or_default();
        if tried.contains(key) {
            return Ok(());
        }
        if tried.len() >= NAME_FONTS_PER_INSTANCE_CEILING {
            drop(origins);
            self.remember_refusal(key.to_owned(), FontRefusal::TooManyFonts);
            return Err(ImageCacheError::FontRefused(FontRefusal::TooManyFonts));
        }
        tried.insert(key.to_owned());
        Ok(())
    }

    /// The font rules' verdict on `bytes`, fetched from the media origin `origin`: validated
    /// once per content hash within the cache's [`ValidationGate`] (at most two at a time),
    /// the verdict remembered by hash unless it is not final ([`FontRefusal::Busy`],
    /// [`FontRefusal::Slow`]) or is about the origin ([`FontRefusal::ServerFontsStopped`]).
    /// Over the budget once is [`FontRefusal::Slow`], tried again later; the same bytes over
    /// the budget twice are [`FontRefusal::OverBudget`], a strike against `origin`, whose
    /// fonts stop after [`MAX_OVER_BUDGET`] strikes (cosmetics re-check, finding 4). Blocking.
    fn check_font(&self, bytes: &[u8], origin: &str) -> Result<RestrictedBytes, ImageCacheError> {
        let hash: [u8; 32] = Sha256::digest(bytes).into();
        // The validation runs in this process: a font held back is not validated again, and
        // one about to be is recorded first, so a font that ends the process while it is
        // validated (no `catch_unwind` sees a stack overflow or an aborted allocation) is
        // counted like one that crashes it when drawn (cosmetics re-check 3, finding 4).
        if let Some(sentinel) = &self.inner.sentinel {
            if sentinel.is_quarantined(&hash, origin) {
                return Err(ImageCacheError::FontRefused(FontRefusal::CrashedLastRun));
            }
            sentinel.record(&hash, origin);
        }
        let known = self
            .inner
            .font_verdicts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&hash)
            .cloned();
        let verdict = match known {
            Some(verdict) => verdict,
            None => {
                let mut verdict =
                    cosmetic_fonts::validate_any_family_gated(bytes, origin, &self.inner.gate);
                if matches!(verdict, Err(FontRefusal::OverBudget)) {
                    let mut slow = self
                        .inner
                        .slow_fonts
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    if slow.remove(&hash) {
                        drop(slow);
                        self.inner.gate.strike(origin);
                    } else {
                        if slow.len() >= MAX_REFUSED_FONTS {
                            slow.clear();
                        }
                        slow.insert(hash);
                        verdict = Err(FontRefusal::Slow);
                    }
                }
                if verdict.as_ref().err().is_none_or(|refusal| {
                    refusal.is_final() && *refusal != FontRefusal::ServerFontsStopped
                }) {
                    let mut verdicts = self
                        .inner
                        .font_verdicts
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    if verdicts.len() >= MAX_REFUSED_FONTS {
                        verdicts.clear();
                    }
                    verdicts.insert(hash, verdict.clone());
                }
                verdict
            }
        };
        let metrics = verdict.map_err(ImageCacheError::FontRefused)?;
        Ok(RestrictedBytes::Font(FontBytes {
            bytes: Arc::from(bytes),
            hash,
            metrics,
        }))
    }

    /// [`ImageLoader::check_font_text`]'s verdict: `font`'s bytes must hash to its hash; then
    /// [`cosmetic_fonts::check_text_gated`] at the window scale `scale` within the cache's
    /// [`ValidationGate`], once per font, name and scale (a verdict that is not final,
    /// [`FontRefusal::Busy`] or [`FontRefusal::Slow`], is not remembered).
    /// Blocking.
    fn check_name(&self, font: &FontBytes, text: &str, scale: f32) -> Result<(), FontRefusal> {
        let hash: [u8; 32] = Sha256::digest(&font.bytes).into();
        if hash != font.hash {
            return Err(FontRefusal::Unloadable);
        }
        let key = (hash, text.to_owned(), scale.to_bits());
        let known = self
            .inner
            .name_verdicts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .copied();
        if let Some(verdict) = known {
            return verdict;
        }
        let names_over = self
            .inner
            .slow_names
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&hash)
            .copied()
            .unwrap_or(0);
        if names_over >= MAX_OVER_BUDGET {
            return Err(FontRefusal::OverBudget);
        }
        let mut verdict =
            cosmetic_fonts::check_text_gated(&font.bytes, text, scale, &self.inner.gate);
        if matches!(verdict, Err(FontRefusal::OverBudget)) {
            // Not a strike against the font's origin (cosmetics re-check, finding 4): counted
            // per font; the name is tried again until the font has run over too often.
            let mut names = self
                .inner
                .slow_names
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if names.len() >= MAX_REFUSED_FONTS && !names.contains_key(&hash) {
                names.clear();
            }
            let count = names.entry(hash).or_default();
            *count += 1;
            if *count < MAX_OVER_BUDGET {
                verdict = Err(FontRefusal::Slow);
            }
        }
        if verdict.err().is_none_or(FontRefusal::is_final) {
            let mut verdicts = self
                .inner
                .name_verdicts
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if verdicts.len() >= MAX_NAME_VERDICTS {
                verdicts.clear();
            }
            verdicts.insert(key, verdict);
        }
        verdict
    }

    /// Bytes the disk tier counts it holds, once it has counted them (the first write scans
    /// the directory); for tests.
    #[must_use]
    pub fn disk_bytes(&self) -> Option<u64> {
        *self
            .inner
            .disk_bytes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Bytes of decoded pixels currently held in memory.
    #[must_use]
    pub fn mem_bytes(&self) -> usize {
        self.memory().bytes
    }

    /// Whether `url` is kept within the memory budget (an entry past its age is not). An evicted
    /// picture still held elsewhere is not, though a load finds it (`Memory::lent`).
    #[must_use]
    pub fn is_in_memory(&self, url: &Url) -> bool {
        let key = self.plain_key(url);
        let now = (self.inner.now)();
        // As `get` would answer: an entry past its age is not.
        self.memory()
            .entries
            .get(&key)
            .is_some_and(|entry| !entry.aged.is_some_and(|aged| aged.is_expired(now)))
    }

    /// Whether the restricted picture of `url` as `kind` is kept within the memory budget.
    #[must_use]
    pub fn is_restricted_in_memory(&self, url: &Url, kind: RestrictedKind) -> bool {
        self.memory()
            .entries
            .contains_key(&restricted_key(url, kind))
    }

    /// Drops `url` from both tiers (personal name banners spec §8.4; `Effect::ForgetMedia`):
    /// its memory entries and disk files under the plain key and under the restricted keys a
    /// banner can be kept by (its still and its animation), so a picture the owner or a
    /// moderator removed stops being kept here. A load of it on its way keeps nothing. A
    /// missing file or entry is fine; no other URL is touched. The URL is never logged.
    /// Blocking (a few file removals).
    pub fn forget(&self, url: &Url) {
        let keys = [
            self.plain_key(url),
            restricted_key(url, RestrictedKind::NameplateStill),
            restricted_key(url, RestrictedKind::NameplateAnimated),
        ];
        {
            let mut forgotten = self.forgotten();
            forgotten.last += 1;
            let number = forgotten.last;
            if forgotten.keys.len() + keys.len() > FORGOTTEN_KEYS {
                forgotten.keys.clear();
                forgotten.floor = number;
            }
            for key in &keys {
                forgotten.keys.insert(key.clone(), number);
            }
            forgotten.recent.push_back((number, url.clone()));
            while forgotten.recent.len() > FORGOTTEN_KEPT {
                forgotten.recent.pop_front();
            }
        }
        {
            let mut memory = self.memory();
            for key in &keys {
                memory.remove(key);
            }
        }
        for key in &keys {
            self.remove_file(&self.inner.dir.join(key));
        }
    }

    /// See [`ImageLoader::forgotten_since`].
    #[must_use]
    pub fn forgotten_since(&self, seen: u64) -> ForgottenSince {
        let forgotten = self.forgotten();
        let urls = forgotten
            .recent
            .iter()
            .filter(|(number, _)| *number > seen)
            .map(|(_, url)| url.clone())
            .collect();
        // A forget after `seen` older than the oldest kept was dropped from `recent`.
        let oldest_kept = forgotten
            .recent
            .front()
            .map_or(forgotten.last.saturating_add(1), |(number, _)| *number);
        ForgottenSince {
            mark: forgotten.last,
            urls,
            missed: seen.saturating_add(1) < oldest_kept,
        }
    }

    /// The key of an ordinary load of `url` ([`cache_key`] of its [`UrlFamily`]).
    fn plain_key(&self, url: &Url) -> String {
        cache_key(url, UrlFamily::of(&self.inner.http, url))
    }

    fn memory(&self) -> MutexGuard<'_, Memory> {
        // The guarded sections cannot leave the map inconsistent, so a poisoned lock is
        // still usable.
        self.inner
            .memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The body at `url`, at most `max` bytes (the download stops as soon as it passes them),
    /// whether the server called it an SVG and whether it may be kept.
    async fn fetch(&self, url: &Url, max: u64) -> Result<Fetched, ImageCacheError> {
        self.fetch_with(&self.inner.client, url, max).await
    }

    /// [`fetch`](Self::fetch) with `client`.
    async fn fetch_with(
        &self,
        client: &reqwest::Client,
        url: &Url,
        max: u64,
    ) -> Result<Fetched, ImageCacheError> {
        let too_large = || {
            if max == MAX_ENCODED_BYTES {
                ImageCacheError::TooLarge
            } else {
                ImageCacheError::OverLimit(max)
            }
        };
        let mut response = client
            .get(url.clone())
            .timeout(REQUEST_TIMEOUT)
            .send()
            .await
            // Without the URL: the error is logged and shown, and the URL names the file
            // (a game icon's hash, a signed attachment).
            .map_err(|error| ImageCacheError::Network(error.without_url()))?;
        let status = response.status();
        if !status.is_success() {
            return Err(ImageCacheError::Status(status.as_u16()));
        }
        let declared_svg = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .is_some_and(|mime| mime.trim().eq_ignore_ascii_case(SVG_MIME));
        let no_store = forbids_storing(response.headers());
        let declared = response.content_length();
        if declared.is_some_and(|length| length > max) {
            return Err(too_large());
        }
        // A restricted load (a small cap) makes room for its declared body at once, never more
        // than its cap, rather than doubling up to it; an ordinary load (the 32 MiB cap) grows
        // as it streams, so that a declaration alone allocates nothing large.
        let reserve = if max < MAX_ENCODED_BYTES {
            declared.map_or(0, |length| usize::try_from(length.min(max)).unwrap_or(0))
        } else {
            0
        };
        let mut bytes = Vec::with_capacity(reserve);
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| ImageCacheError::Network(error.without_url()))?
        {
            let total = u64::try_from(bytes.len() + chunk.len()).unwrap_or(u64::MAX);
            if total > max {
                // Dropping the response closes the connection: the rest is never read.
                return Err(too_large());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(Fetched {
            bytes,
            declared_svg,
            no_store,
        })
    }
}

impl Inner {
    fn refused_fonts(&self) -> MutexGuard<'_, HashMap<String, FontRefusal>> {
        // Inserts and lookups only: a poisoned lock still holds a usable map.
        self.refused_fonts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

impl std::fmt::Debug for ImageCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageCache")
            .field("dir", &self.inner.dir)
            .field("mem_bytes", &self.mem_bytes())
            .finish_non_exhaustive()
    }
}

impl ImageLoader for ImageCache {
    fn load(
        &self,
        url: Url,
    ) -> Pin<Box<dyn Future<Output = Result<LoadedImage, ImageError>> + Send + 'static>> {
        // iced polls this on its own executor; the work needs tokio (reqwest, the blocking
        // pool), so it runs as a task on the runtime and only the join handle is awaited.
        let cache = self.clone();
        let target = url.clone();
        self.on_runtime(&url, "image", plain_error, async move {
            cache.get(&target).await
        })
    }

    fn load_shared(
        &self,
        url: Url,
    ) -> Pin<Box<dyn Future<Output = Result<Arc<LoadedImage>, ImageError>> + Send + 'static>> {
        let cache = self.clone();
        let target = url.clone();
        self.on_runtime(&url, "image", plain_error, async move {
            cache.get_shared(&target).await
        })
    }

    fn end_run_cleanly(&self) {
        ImageCache::end_run_cleanly(self);
    }

    fn forget(&self, url: &Url) {
        ImageCache::forget(self, url);
    }

    fn forgotten_since(&self, seen: u64) -> ForgottenSince {
        ImageCache::forgotten_since(self, seen)
    }

    fn check_font_text(
        &self,
        font: FontBytes,
        text: String,
        scale: f32,
    ) -> Pin<Box<dyn Future<Output = Result<(), ImageError>> + Send + 'static>> {
        let cache = self.clone();
        let runtime = self.inner.runtime.clone();
        Box::pin(async move {
            let runtime = runtime
                .or_else(|| Handle::try_current().ok())
                .ok_or_else(|| ImageError("no tokio runtime for the image cache".to_owned()))?;
            let result = runtime
                .spawn_blocking(move || cache.check_name(&font, &text, scale))
                .await
                .map_err(|error| ImageError(error.to_string()))?;
            // Neither the name nor the font is logged: a refusal code only.
            result.map_err(name_check_error)
        })
    }

    fn load_restricted(
        &self,
        url: Url,
        kind: RestrictedKind,
    ) -> Pin<Box<dyn Future<Output = Result<RestrictedBytes, ImageError>> + Send + 'static>> {
        let cache = self.clone();
        let target = url.clone();
        // A failure that can never succeed is final: the UI does not retry it.
        self.on_runtime(&url, "cosmetics load", final_error, async move {
            cache.get_restricted(&target, kind).await
        })
    }

    fn load_restricted_shared(
        &self,
        url: Url,
        kind: RestrictedKind,
    ) -> Pin<Box<dyn Future<Output = Result<SharedRestrictedBytes, ImageError>> + Send + 'static>> {
        let cache = self.clone();
        let target = url.clone();
        self.on_runtime(&url, "cosmetics load", final_error, async move {
            cache.get_restricted_shared(&target, kind).await
        })
    }

    fn download(
        &self,
        url: Url,
        max_bytes: u64,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, ImageError>> + Send + 'static>> {
        let cache = self.clone();
        let target = url.clone();
        self.on_runtime(&url, "download", plain_error, async move {
            cache.download_bytes(&target, max_bytes).await
        })
    }
}

impl ImageCache {
    /// Runs `work` (which needs tokio) on the cache's runtime, whichever executor polls the
    /// returned future, and logs a failure with the URL's host only.
    fn on_runtime<T: Send + 'static>(
        &self,
        url: &Url,
        what: &'static str,
        error_of: fn(ImageCacheError) -> ImageError,
        work: impl Future<Output = Result<T, ImageCacheError>> + Send + 'static,
    ) -> Pin<Box<dyn Future<Output = Result<T, ImageError>> + Send + 'static>> {
        let runtime = self.inner.runtime.clone();
        let host = url.host_str().unwrap_or_default().to_owned();
        Box::pin(async move {
            let runtime = runtime
                .or_else(|| Handle::try_current().ok())
                .ok_or_else(|| ImageError("no tokio runtime for the image cache".to_owned()))?;
            let result = runtime
                .spawn(work)
                .await
                .map_err(|error| ImageError(error.to_string()))
                .and_then(|result| result.map_err(error_of));
            // Views only show that it failed (#609); why is in the log. Not the URL: it is
            // signed and names the file.
            if let Err(error) = &result {
                tracing::warn!(%host, %error, "{what} failed to load");
            }
            result
        })
    }
}

/// A name check's refusal, for the UI: `ImageError::refused` when it is final; a plain error
/// when it may pass later ([`FontRefusal::Busy`], [`FontRefusal::Slow`]), which the UI asks
/// again (cosmetics re-check, finding 2).
fn name_check_error(refusal: FontRefusal) -> ImageError {
    if refusal.is_final() {
        tracing::warn!(%refusal, "a name is drawn in the default font");
        ImageError::refused(refusal)
    } else {
        tracing::debug!(%refusal, "a name check is to be asked again");
        ImageError(refusal.to_string())
    }
}

/// An ordinary load's failure, for the UI (retried as images are).
fn plain_error(error: ImageCacheError) -> ImageError {
    ImageError(error.to_string())
}

/// A restricted load's failure, for the UI: `ImageError::refused` when it is final
/// ([`ImageCacheError::is_final`]).
fn final_error(error: ImageCacheError) -> ImageError {
    if error.is_final() {
        ImageError::refused(&error)
    } else {
        ImageError(error.to_string())
    }
}

/// The bytes of the cached file at `path` when it exists and is at most `max` bytes (a larger
/// one is removed); a read marks it as just used.
fn read_capped(path: &Path, max: u64) -> Option<Vec<u8>> {
    let size = std::fs::metadata(path).ok()?.len();
    if size > max {
        let _ = std::fs::remove_file(path);
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max {
        let _ = std::fs::remove_file(path);
        return None;
    }
    if let Ok(file) = std::fs::File::options().write(true).open(path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
    Some(bytes)
}

/// A body as [`ImageCache::fetch`] downloaded it.
struct Fetched {
    bytes: Vec<u8>,
    /// The server called it an SVG (`image/svg+xml`).
    declared_svg: bool,
    /// The server said it is not to be kept ([`forbids_storing`]).
    no_store: bool,
}

/// How far ahead of `now` a signed URL's expiry must be for the URL to be used: the server's
/// clock may be a little behind this one.
const SIGNATURE_SKEW: Duration = Duration::from_secs(60);

/// Whether the signature of the attachment URL `url` may still be valid at `now`, so that a
/// refresh with it tells something about the file: its `ex` (the expiry, hex Unix seconds, as
/// the media proxy's `attachment_signature.rs` reads it; the devserver's `signature_expired`)
/// is more than [`SIGNATURE_SKEW`] ahead. A data-package URL (`uc=dp` with `ex=0`) does not
/// expire. A missing or unparsable `ex` cannot be valid (the proxy refuses it too).
fn signature_may_be_valid(url: &Url, now: std::time::SystemTime) -> bool {
    let field = |name: &str| {
        url.query_pairs()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned())
    };
    let Some(ex) = field("ex") else {
        return false;
    };
    if ex == "0" && field("uc").as_deref() == Some("dp") {
        return true;
    }
    let Ok(expires) = u64::from_str_radix(&ex, 16) else {
        return false;
    };
    let now = now
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    expires > now.saturating_add(SIGNATURE_SKEW.as_secs())
}

/// Whether a refresh that failed with `error` means the expired copy is to be dropped: any
/// client error but 408 (timeout) and 429 (too many requests). The media proxy passes the
/// origin's 400, 401, 403, 404, 410 and 429 through (a deleted object is often 403; a URL it
/// newly refuses is 400, a signature that no longer verifies 401) and maps 451 and 5xx to 502.
/// Transport failures, 5xx, 408 and 429 keep the copy: they say nothing about the picture.
fn drops_the_copy(error: &ImageCacheError) -> bool {
    matches!(error, ImageCacheError::Status(code) if (400..500).contains(code) && !matches!(code, 408 | 429))
}

/// Whether a response's headers forbid keeping its body: a `no-store` directive in
/// `Cache-Control` or `CDN-Cache-Control` (RFC 9111 §5.2, RFC 9213), in any case, among other
/// directives, in any of the header's lines. The media proxy sends it with the untransformed
/// original when it is overloaded. A value is read lossily, whatever bytes it holds.
fn forbids_storing(headers: &reqwest::header::HeaderMap) -> bool {
    [reqwest::header::CACHE_CONTROL.as_str(), "cdn-cache-control"]
        .into_iter()
        .flat_map(|name| headers.get_all(name))
        // Read lossily: a byte that is not visible ASCII (obs-text) elsewhere in the value
        // must not hide the directive.
        .map(|value| String::from_utf8_lossy(value.as_bytes()))
        .any(|value| directives(&value).any(|name| name.eq_ignore_ascii_case("no-store")))
}

/// The directive names of a `Cache-Control` value: comma-separated `name` or `name=value`,
/// where a value may be a quoted string holding commas (and backslash escapes); the names are
/// trimmed.
fn directives(value: &str) -> impl Iterator<Item = &str> {
    let mut rest = value;
    std::iter::from_fn(move || {
        loop {
            if rest.is_empty() {
                return None;
            }
            // The directive runs to the first comma outside a quoted string.
            let bytes = rest.as_bytes();
            let mut end = 0;
            let mut quoted = false;
            while end < bytes.len() {
                match bytes[end] {
                    b'\\' if quoted => end += 1,
                    b'"' => quoted = !quoted,
                    b',' if !quoted => break,
                    _ => {}
                }
                end += 1;
            }
            let end = end.min(bytes.len());
            let directive = &rest[..end];
            rest = rest.get(end + 1..).unwrap_or("");
            let name = directive.split('=').next().unwrap_or("").trim();
            if !name.is_empty() {
                return Some(name);
            }
        }
    })
}

/// The memory tier: decoded images with least-recently-used eviction by byte size.
struct Memory {
    entries: HashMap<String, Entry>,
    bytes: usize,
    max_bytes: usize,
    /// Monotonic use counter; the entry with the smallest stamp is the least recently used.
    clock: u64,
    /// Pictures the budget dropped while someone still held them, by key: loading one again
    /// finds its allocation instead of decoding a second one. Never a key of `entries`, not
    /// counted in `bytes`, at most [`MAX_MEMORY_ENTRIES`].
    lent: HashMap<String, Lent>,
}

struct Entry {
    image: Arc<LoadedImage>,
    last_used: u64,
    /// When it was fetched and how long it lasts, for a picture that ages out
    /// ([`UrlFamily::max_age`]).
    aged: Option<Aged>,
}

/// A picture in [`Memory::lent`].
struct Lent {
    image: Weak<LoadedImage>,
    aged: Option<Aged>,
}

impl Memory {
    fn new(max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            bytes: 0,
            max_bytes,
            clock: 0,
            lent: HashMap::new(),
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn get(&mut self, key: &str) -> Option<Arc<LoadedImage>> {
        let now = self.tick();
        if let Some(entry) = self.entries.get_mut(key) {
            entry.last_used = now;
            return Some(Arc::clone(&entry.image));
        }
        let lent = self.lent.remove(key)?;
        let image = lent.image.upgrade()?;
        self.insert(key.to_owned(), Arc::clone(&image), lent.aged);
        Some(image)
    }

    /// As [`Memory::get`], but an entry past its age at `now` ([`Aged::is_expired`]) is
    /// dropped instead.
    fn get_fresh(&mut self, key: &str, now: std::time::SystemTime) -> Option<Arc<LoadedImage>> {
        let aged = match self.entries.get(key) {
            Some(entry) => entry.aged,
            None => self.lent.get(key)?.aged,
        };
        if aged.is_some_and(|aged| aged.is_expired(now)) {
            self.remove(key);
            return None;
        }
        self.get(key)
    }

    /// Keeps `image` under `key` and gives it back, unless an overlapping load already
    /// published one at least as recent that is not expired at `now`: then that one.
    fn publish(
        &mut self,
        key: String,
        image: Arc<LoadedImage>,
        aged: Option<Aged>,
        now: std::time::SystemTime,
    ) -> Arc<LoadedImage> {
        let kept = self
            .entries
            .get(&key)
            .map(|entry| entry.aged)
            .or_else(|| self.lent.get(&key).map(|lent| lent.aged));
        // Equal policy only: an aged and an unaged entry are not comparable.
        if kept.is_some_and(|kept| match (kept, aged) {
            (None, None) => true,
            (Some(old), Some(new)) => old.max_age == new.max_age && old.fetched_at >= new.fetched_at,
            _ => false,
        })
            && let Some(kept) = self.get_fresh(&key, now)
        {
            return kept;
        }
        self.insert(key, Arc::clone(&image), aged);
        image
    }

    fn remove(&mut self, key: &str) {
        self.lent.remove(key);
        if let Some(entry) = self.entries.remove(key) {
            self.bytes -= entry.image.byte_size();
        }
    }

    fn insert(&mut self, key: String, image: Arc<LoadedImage>, aged: Option<Aged>) {
        let size = image.byte_size();
        self.lent.remove(&key);
        if let Some(previous) = self.entries.remove(&key) {
            self.bytes -= previous.image.byte_size();
        }
        // An image that alone exceeds the budget is not kept, only found while it is held.
        if size > self.max_bytes {
            self.lend(key, &image, aged);
            return;
        }
        while self.bytes + size > self.max_bytes || self.entries.len() >= MAX_MEMORY_ENTRIES {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(evicted) = self.entries.remove(&oldest) {
                self.bytes -= evicted.image.byte_size();
                self.lend(oldest, &evicted.image, evicted.aged);
            }
        }
        let last_used = self.tick();
        self.entries.insert(
            key,
            Entry {
                image,
                last_used,
                aged,
            },
        );
        self.bytes += size;
    }

    /// Remembers a picture leaving `entries` while someone besides the caller holds it. With
    /// [`MAX_MEMORY_ENTRIES`] still held already, it is not remembered.
    fn lend(&mut self, key: String, image: &Arc<LoadedImage>, aged: Option<Aged>) {
        // One reference belongs to the caller.
        if Arc::strong_count(image) < 2 {
            return;
        }
        if self.lent.len() >= MAX_MEMORY_ENTRIES {
            self.lent.retain(|_, lent| lent.image.strong_count() > 0);
        }
        if self.lent.len() < MAX_MEMORY_ENTRIES {
            let image = Arc::downgrade(image);
            self.lent.insert(key, Lent { image, aged });
        }
    }
}

/// The version of what the cache keeps, mixed into every key ([`cache_key`],
/// [`restricted_key`]): a build with another version never reads what an older one kept. Those
/// files stay where they are, under names nothing reads any more, still counted against the
/// disk budget, and are pruned with the files used longest ago ([`prune_disk`]).
///
/// Bump it in a release that follows a known change in how the server builds pictures under
/// unchanged URLs (a size clamp, a quality, a resize mode, a still taken differently): the
/// URL names the stored file, not what the media proxy makes of it. 2 (#1526): game covers
/// cached at 64 px under their `size=128` URL before the proxy's fix of 2026-11-29, name
/// banner stills of the old quality (before 2026-11-28), and pictures kept from a `no-store`
/// answer, which older builds did not honour. Before it, keys had no version.
pub const IMAGE_CACHE_VERSION: u32 = 2;

/// What an ordinary load's URL names, for how long its picture may be kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UrlFamily {
    /// Content-addressed (an avatar, an emoji, a game icon: the hash in the path is the stored
    /// file's) or not on a media host: kept until pruned, keyed by the whole URL.
    Immutable,
    /// A message's file on a media host (`.../attachments/...`): keyed without its signature
    /// ([`SIGNATURE_PARAMETERS`]).
    Attachment,
    /// A remote picture through the media proxy (`.../external/...`: embed images, link
    /// previews, video posters, GIF previews).
    External,
}

/// The query parameters that sign an attachment URL and roll every 12 hours: left out of its
/// key, never out of its request.
const SIGNATURE_PARAMETERS: [&str; 4] = ["ex", "is", "hm", "uc"];

impl UrlFamily {
    /// How long a copy lasts after its fetch: [`EXTERNAL_MAX_AGE`], [`ATTACHMENT_MAX_AGE`], or
    /// for good (until pruned).
    fn max_age(self) -> Option<Duration> {
        match self {
            Self::Immutable => None,
            Self::Attachment => Some(ATTACHMENT_MAX_AGE),
            Self::External => Some(EXTERNAL_MAX_AGE),
        }
    }

    /// The family of `url`: only a URL on one of `http`'s media hosts is anything but
    /// [`UrlFamily::Immutable`], so no other host can make its URLs share a key with a real
    /// attachment, and the host stays in every key. The media endpoint is at the host's root
    /// or one path segment under it (`/media/` on the devserver), so the family is the first
    /// or the second segment.
    fn of(http: &MediaHttp, url: &Url) -> Self {
        if !http.allows(url) {
            return Self::Immutable;
        }
        let family = |segment: Option<&str>| match segment {
            Some("attachments") => Some(Self::Attachment),
            Some("external") => Some(Self::External),
            _ => None,
        };
        let mut segments = url.path_segments().into_iter().flatten();
        let first = segments.next();
        let second = segments.next();
        family(first)
            .or_else(|| family(second))
            .unwrap_or(Self::Immutable)
    }
}

/// File name of an ordinary load of `url` of `family` in the disk cache (and its memory key):
/// the lowercase hex SHA-256 of the cache's version and the URL text; for an attachment, the
/// URL without its fragment and signature, its other parameters sorted, behind its own prefix.
fn cache_key(url: &Url, family: UrlFamily) -> String {
    let text = match family {
        UrlFamily::Immutable => format!("v{IMAGE_CACHE_VERSION}:{url}"),
        // Its own prefix, as an attachment's: these two families' files start with a header.
        UrlFamily::External => format!("v{IMAGE_CACHE_VERSION}:x:{url}"),
        UrlFamily::Attachment => {
            let mut pairs: Vec<(String, String)> = url
                .query_pairs()
                .filter(|(name, _)| !SIGNATURE_PARAMETERS.contains(&name.as_ref()))
                .map(|(name, value)| (name.into_owned(), value.into_owned()))
                .collect();
            pairs.sort();
            let mut canonical = url.clone();
            canonical.set_fragment(None);
            canonical.set_query(None);
            if !pairs.is_empty() {
                canonical.query_pairs_mut().extend_pairs(pairs);
            }
            format!("v{IMAGE_CACHE_VERSION}:a:{canonical}")
        }
    };
    hex_sha256(text.as_bytes())
}

/// File name of a restricted load of `url` as `kind` (hostile-server review, nit 5): the hex
/// SHA-256 of the cache's version, a prefix naming the kind and the URL, so an ordinary load of the same URL (an
/// embed naming a banner) never stands in for it, in memory or on disk, nor a banner's still
/// for its animation.
fn restricted_key(url: &Url, kind: RestrictedKind) -> String {
    let prefix = match kind {
        RestrictedKind::NameplateStill => "r:plate-still:",
        RestrictedKind::NameplateAnimated => "r:plate-animated:",
        RestrictedKind::Font => "r:font:",
        RestrictedKind::GameIcon => "r:game-icon:",
        RestrictedKind::GameCover => "r:game-cover:",
    };
    let mut prefixed = url.clone();
    prefixed.set_fragment(None);
    let text = format!("v{IMAGE_CACHE_VERSION}:{prefix}{prefixed}");
    hex_sha256(text.as_bytes())
}

/// The lowercase hex SHA-256 of `bytes`.
fn hex_sha256(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let digest = Sha256::digest(bytes);
    let mut key = String::with_capacity(digest.len() * 2);
    for byte in digest {
        // Writing to a `String` cannot fail.
        let _ = write!(key, "{byte:02x}");
    }
    key
}

/// Runs blocking file and decode work on tokio's blocking pool.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ImageCacheError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| ImageCacheError::Runtime(error.to_string()))
}

/// The `image` decoders' limits for a picture of `kind` costing `cost`: its kind's edge, and
/// the decoder's share of the reservation.
fn limits(kind: DecodeKind, cost: Cost) -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(kind.max_edge());
    limits.max_image_height = Some(kind.max_edge());
    limits.max_alloc = Some(cost.decoder_limit);
    limits
}

/// What a picture's header says, read before anything is decoded: its canvas, whether it is
/// animated (or may be: a GIF), and what decoding it may cost ([`Cost`]).
struct Header {
    width: u32,
    height: u32,
    animated: bool,
    cost: Cost,
}

impl Header {
    /// The header of `bytes` (walked already when a WebP), in `format`.
    fn read(bytes: &[u8], format: Option<ImageFormat>) -> Result<Self, ImageCacheError> {
        if format == Some(ImageFormat::WebP) {
            let decoder = image_webp::WebPDecoder::new_in_memory(bytes).map_err(webp_error)?;
            let (width, height) = decoder.dimensions();
            let animated = decoder.is_animated();
            return Ok(Self {
                width,
                height,
                animated,
                cost: Cost::webp(width, height, decoder.has_alpha(), animated),
            });
        }
        let animated = match format {
            Some(ImageFormat::Gif) => true,
            Some(ImageFormat::Png) => PngDecoder::new(Cursor::new(bytes))
                .and_then(|decoder| decoder.is_apng())
                .unwrap_or(false),
            _ => false,
        };
        let mut reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|error| ImageCacheError::Decode(error.into()))?;
        // Reading the header allocates nothing the size of the picture.
        reader.no_limits();
        let decoder = reader.into_decoder().map_err(ImageCacheError::Decode)?;
        let (width, height) = decoder.dimensions();
        let rgba8 = decoder.color_type() == image::ColorType::Rgba8;
        Ok(Self {
            width,
            height,
            animated,
            cost: Cost::other(width, height, decoder.total_bytes(), rgba8, animated),
        })
    }

    /// Refuses a canvas over `kind`'s, then waits for the decode's place in the pool.
    fn admit(&self, kind: DecodeKind) -> Result<DecodeSlot, ImageCacheError> {
        kind.admit(self.width, self.height)
            .map_err(|refused| ImageCacheError::CanvasTooLarge {
                width: refused.width,
                height: refused.height,
                max_edge: refused.max_edge,
            })?;
        DecodeSlot::acquire(self.cost.total)
            .map_err(|over| ImageCacheError::DecodeTooCostly(over.0))
    }
}

/// An image-webp error as the `image` crate words it ("Format error decoding WebP: ...").
fn webp_error(error: image_webp::DecodingError) -> ImageCacheError {
    ImageCacheError::Decode(match error {
        image_webp::DecodingError::IoError(error) => image::ImageError::IoError(error),
        other => image::ImageError::Decoding(image::error::DecodingError::new(
            ImageFormat::WebP.into(),
            other,
        )),
    })
}

/// A zeroed buffer of `size` bytes, allocated fallibly.
fn buffer(size: usize) -> Result<Vec<u8>, image_webp::DecodingError> {
    // Filled by copies of a block of zeros: `resize` writes byte by byte in an unoptimised
    // build, which took most of the time of the decode tests (hundreds of MiB per decode).
    static ZEROS: [u8; 64 * 1024] = [0; 64 * 1024];
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(size)
        .map_err(|_| image_webp::DecodingError::MemoryLimitExceeded)?;
    while buffer.len() < size {
        let next = (size - buffer.len()).min(ZEROS.len());
        buffer.extend_from_slice(&ZEROS[..next]);
    }
    Ok(buffer)
}

/// The image-webp decoder of `bytes` (walked already), with `limit` as its memory limit: the
/// `image` crate's WebP wrapper passes no limit (cosmetics re-check 3, finding 1), so WebP is
/// decoded here.
fn webp_decoder(
    bytes: &[u8],
    limit: u64,
) -> Result<image_webp::WebPDecoder<Cursor<&[u8]>>, ImageCacheError> {
    // The in-memory entry points: compiled in image-webp, optimised in test builds too.
    let mut decoder = image_webp::WebPDecoder::new_in_memory(bytes).map_err(webp_error)?;
    decoder.set_memory_limit(usize::try_from(limit).unwrap_or(usize::MAX));
    Ok(decoder)
}

/// `pixels` (RGBA, or RGB when `alpha` is false) of `width` x `height` as RGBA.
fn to_rgba(width: u32, height: u32, alpha: bool, pixels: Vec<u8>) -> Option<RgbaImage> {
    if alpha {
        RgbaImage::from_raw(width, height, pixels)
    } else {
        image::RgbImage::from_raw(width, height, pixels)
            .map(|rgb| image::DynamicImage::ImageRgb8(rgb).into_rgba8())
    }
}

/// The picture of a WebP (an animation's first frame) within `limit`.
fn webp_still(bytes: &[u8], limit: u64) -> Result<RgbaImage, ImageCacheError> {
    let mut decoder = webp_decoder(bytes, limit)?;
    let (width, height) = decoder.dimensions();
    let size =
        decoder
            .output_buffer_size()
            .ok_or(ImageCacheError::Decode(image::ImageError::Limits(
                image::error::LimitError::from_kind(image::error::LimitErrorKind::DimensionError),
            )))?;
    let mut pixels = buffer(size).map_err(webp_error)?;
    decoder
        .read_image_in_memory(&mut pixels)
        .map_err(webp_error)?;
    to_rgba(width, height, decoder.has_alpha(), pixels).ok_or(ImageCacheError::Decode(
        image::ImageError::Limits(image::error::LimitError::from_kind(
            image::error::LimitErrorKind::DimensionError,
        )),
    ))
}

/// The frames of an animated WebP, each decoded within `limit`, as `image` frames.
fn webp_frames(
    bytes: &[u8],
    limit: u64,
) -> Result<impl Iterator<Item = image::ImageResult<image::Frame>> + '_, ImageCacheError> {
    let mut decoder = webp_decoder(bytes, limit)?;
    let (width, height) = decoder.dimensions();
    let alpha = decoder.has_alpha();
    let size = decoder.output_buffer_size().unwrap_or(0);
    let count = decoder.num_frames();
    let mut next = 0;
    Ok(std::iter::from_fn(move || {
        if next == count {
            return None;
        }
        next += 1;
        let frame = buffer(size).and_then(|mut pixels| {
            decoder
                .read_frame_in_memory(&mut pixels)
                .map(|delay| (pixels, delay))
        });
        match frame {
            Ok((pixels, delay)) => Some(
                to_rgba(width, height, alpha, pixels)
                    .map(|image| {
                        image::Frame::from_parts(
                            image,
                            0,
                            0,
                            image::Delay::from_numer_denom_ms(delay, 1),
                        )
                    })
                    .ok_or_else(|| {
                        image::ImageError::Limits(image::error::LimitError::from_kind(
                            image::error::LimitErrorKind::DimensionError,
                        ))
                    }),
            ),
            Err(image_webp::DecodingError::NoMoreFrames) => None,
            Err(error) => Some(Err(match webp_error(error) {
                ImageCacheError::Decode(error) => error,
                other => image::ImageError::IoError(std::io::Error::other(other.to_string())),
            })),
        }
    }))
}

/// The content type of SVG images.
const SVG_MIME: &str = "image/svg+xml";
/// How far into a body the `<svg` element is looked for.
const SVG_SNIFF_BYTES: usize = 4096;

/// Refuses a WebP `bytes` whose sizes disagree before any decoder sees it
/// ([`crate::webp_shape`]), and returns what to decode: for a WebP, the bytes the walk read
/// (up to the RIFF end), so the decoder sees exactly the chunks the walk checked; other bytes
/// as they are. The decoder (image-webp, patched under `third_party/image-webp`) bounds its own
/// allocations by the canvas; this is the second layer. Other formats pass: GIF frames are
/// reserved against the limits before they are allocated, and APNG frames are checked against
/// the IHDR, which the limits bound.
fn check_webp(bytes: &[u8]) -> Result<&[u8], ImageCacheError> {
    if crate::webp_shape::is_webp(bytes) {
        let checked = crate::webp_shape::checked(bytes).map_err(ImageCacheError::MalformedWebP)?;
        return Ok(checked.body);
    }
    Ok(bytes)
}

/// The picture of the original image file `bytes` from a server (an animation's first frame),
/// decoded as every server image is ([`DecodeKind::Original`]: "Copy image", the upload
/// tray's previews): a WebP walked first and only its walked bytes decoded, its canvas checked
/// against its kind and its cost reserved from the decode pool. Blocking: call it off the UI
/// thread.
///
/// # Errors
///
/// [`ImageCacheError::MalformedWebP`] or [`ImageCacheError::Decode`] when `bytes` is not an
/// image the decoders read; [`ImageCacheError::CanvasTooLarge`] or
/// [`ImageCacheError::DecodeTooCostly`] when it is larger than the limits.
pub fn decode_server_still(bytes: &[u8]) -> Result<RgbaImage, ImageCacheError> {
    let bytes = check_webp(bytes)?;
    let format = image::guess_format(bytes).ok();
    let header = Header::read(bytes, format)?;
    let _slot = header.admit(DecodeKind::Original)?;
    decode_still(bytes, format, DecodeKind::Original, header.cost)
}

/// `bytes` decoded as [`ImageCache::get`] decodes a body of `kind`: the same checks, limits and
/// pool. For tests that drive the decoders without a server. Blocking.
///
/// # Errors
///
/// As the loads: the walk's, the kind's, the pool's or the decoder's refusal.
pub fn decode_server_image(bytes: &[u8], kind: DecodeKind) -> Result<LoadedImage, ImageCacheError> {
    decode(bytes, false, kind)
}

/// `bytes` decoded as [`ImageCache::get`] decodes a body (`restricted` none, as the largest
/// kind, [`DecodeKind::Original`]), or as a member banner of that kind: the same checks,
/// limits and pool. For tests that drive the decoders without a server. Blocking.
///
/// # Errors
///
/// As the loads: the walk's or the decoder's refusal.
pub fn decode_server_bytes(
    bytes: &[u8],
    restricted: Option<RestrictedKind>,
) -> Result<LoadedImage, ImageCacheError> {
    match restricted {
        None => decode(bytes, false, DecodeKind::Original),
        Some(kind @ (RestrictedKind::NameplateStill | RestrictedKind::NameplateAnimated)) => {
            decode_banner(bytes, kind)
        }
        Some(RestrictedKind::GameIcon | RestrictedKind::GameCover) => decode_game_icon(bytes),
        Some(RestrictedKind::Font) => Err(ImageCacheError::NotABanner),
    }
}

/// Decodes `bytes` as a picture of `kind`, whatever the URL's extension says: the media proxy
/// answers a `.webp` request for an animated GIF original with a GIF. `declared_svg`: the
/// server sent it as `image/svg+xml`; such a body is kept as SVG source if it is text.
///
/// The header is read first: a canvas over `kind`'s is refused, and the decode waits for its
/// cost in the decode pool (cosmetics re-check 3, finding 1).
fn decode(
    bytes: &[u8],
    declared_svg: bool,
    kind: DecodeKind,
) -> Result<LoadedImage, ImageCacheError> {
    let bytes = check_webp(bytes)?;
    let format = image::guess_format(bytes).ok();
    if format.is_none() && (looks_like_svg(bytes) || (declared_svg && is_text(bytes))) {
        // iced parses it with usvg's default options, which read local files an `<image>`
        // names: only a source that keeps to plain drawing within the document passes (#1531).
        crate::svg_guard::check(bytes).map_err(ImageCacheError::SvgRefused)?;
        return Ok(LoadedImage::Svg(Arc::from(bytes)));
    }
    let header = Header::read(bytes, format)?;
    let _slot = header.admit(kind)?;
    let cost = header.cost;
    let size = (header.width, header.height);
    // Every animation decoder runs with the still decoder's limits, and `animation` checks the
    // frames' size before decoding any; past either, the bounded still decoder below decodes
    // the first frame (or refuses).
    let animation = match format {
        Some(ImageFormat::Gif) => {
            let mut decoder =
                GifDecoder::new(Cursor::new(bytes)).map_err(ImageCacheError::Decode)?;
            match decoder.set_limits(limits(kind, cost)) {
                Ok(()) => animation(decoder.into_frames(), size, AnimationRules::ORDINARY),
                Err(_) => None,
            }
        }
        Some(ImageFormat::WebP) if header.animated => webp_frames(bytes, cost.decoder_limit)
            .ok()
            .and_then(|frames| animation(frames, size, AnimationRules::ORDINARY)),
        Some(ImageFormat::Png) if header.animated => {
            let decoder = PngDecoder::with_limits(Cursor::new(bytes), limits(kind, cost))
                .map_err(ImageCacheError::Decode)?;
            decoder
                .apng()
                .ok()
                .and_then(|apng| animation(apng.into_frames(), size, AnimationRules::ORDINARY))
        }
        _ => None,
    };
    if let Some(frames) = animation {
        return Ok(LoadedImage::Animated(frames));
    }
    decode_still(bytes, format, kind, cost).map(LoadedImage::Still)
}

/// Whether `bytes` start like an SVG document: markup (after a byte-order mark and
/// whitespace) with an `<svg` element near the start.
fn looks_like_svg(bytes: &[u8]) -> bool {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let start = bytes.iter().position(|byte| !byte.is_ascii_whitespace());
    let Some(start) = start else {
        return false;
    };
    let head = &bytes[start..bytes.len().min(start + SVG_SNIFF_BYTES)];
    head.first() == Some(&b'<')
        && head
            .windows(4)
            .any(|window| window.eq_ignore_ascii_case(b"<svg"))
}

/// Whether `bytes` are UTF-8 text without control bytes other than whitespace.
fn is_text(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|text| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| !c.is_control() || c.is_ascii_whitespace())
    })
}

/// What an animation may be: at most `max_bytes` of decoded frames and `max_frames` frames,
/// each shown at least `min_delay` (after the short-frame rule, [`frame_delay`]).
#[derive(Clone, Copy)]
struct AnimationRules {
    max_bytes: usize,
    max_frames: usize,
    min_delay: Duration,
}

impl AnimationRules {
    /// Avatars, icons, emoji, stickers, attachments.
    const ORDINARY: Self = Self {
        max_bytes: MAX_ANIMATION_BYTES,
        max_frames: MAX_FRAMES,
        min_delay: Duration::ZERO,
    };
    /// Member banners: the server's 150 frames, frames of at least 20 ms.
    const BANNER: Self = Self {
        max_bytes: MAX_ANIMATION_BYTES,
        max_frames: NAMEPLATE_MAX_FRAMES,
        min_delay: NAMEPLATE_MIN_FRAME_DELAY,
    };
}

/// The frames of an animation (`frames`, decoded as they are taken) with their delays, or
/// `None` when it has fewer than two frames, a frame fails to decode or the whole is over
/// `rules` (the caller then decodes the first frame as a still image). The size of the frames
/// is checked against `rules` before any frame is decoded: decoding one allocates the whole
/// canvas (twice, for WebP), and the canvas is bounded only by the picture's kind.
fn animation(
    frames: impl IntoIterator<Item = image::ImageResult<image::Frame>>,
    (width, height): (u32, u32),
    rules: AnimationRules,
) -> Option<Vec<Frame>> {
    let frame_bytes = usize::try_from(u64::from(width) * u64::from(height) * 4).ok()?;
    // An animation has two frames at least.
    if frame_bytes.checked_mul(2)? > rules.max_bytes {
        return None;
    }
    let mut kept = Vec::new();
    let mut total = 0usize;
    for frame in frames {
        if kept.len() >= rules.max_frames {
            return None;
        }
        total = total.checked_add(frame_bytes)?;
        if total > rules.max_bytes {
            return None;
        }
        let frame = frame.ok()?;
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        let delay = Duration::from_millis(u64::from(numerator) / u64::from(denominator.max(1)));
        kept.push(Frame {
            image: frame.into_buffer(),
            delay: frame_delay(delay).max(rules.min_delay),
        });
    }
    (kept.len() >= 2).then_some(kept)
}

/// How long a frame with a declared `delay` is shown.
fn frame_delay(delay: Duration) -> Duration {
    if delay <= SHORT_FRAME_THRESHOLD {
        SHORT_FRAME_DELAY
    } else {
        delay
    }
}

/// Most memory the WebP decoder may hold decoding a still banner (its memory limit): a
/// 640 x 128 canvas, its alpha plane and a lossy bitstream's planes are under 1 MiB; the
/// output (320 KiB) is apart.
const NAMEPLATE_STILL_MAX_ALLOC: u64 = 2 * 1024 * 1024;

/// A member banner from `bytes` (hostile-server review, finding 1): a WebP only, whose header
/// (read before any pixel is decoded) declares at most [`NAMEPLATE_MAX_WIDTH`] x
/// [`NAMEPLATE_MAX_HEIGHT`]. For [`RestrictedKind::NameplateStill`] the first frame only,
/// decoded within [`NAMEPLATE_STILL_MAX_ALLOC`]: a still URL answered with an animation gives
/// that animation's first frame. For [`RestrictedKind::NameplateAnimated`] the frames, within
/// [`AnimationRules::BANNER`]; past those, the first frame as a still.
fn decode_banner(bytes: &[u8], kind: RestrictedKind) -> Result<LoadedImage, ImageCacheError> {
    if image::guess_format(bytes).ok() != Some(ImageFormat::WebP) {
        return Err(ImageCacheError::NotABanner);
    }
    // Every size in the file agrees with the canvas, bounded just below; only the walked
    // bytes are decoded.
    let bytes = check_webp(bytes)?;
    let header = Header::read(bytes, Some(ImageFormat::WebP))?;
    let (width, height) = (header.width, header.height);
    if width > NAMEPLATE_MAX_WIDTH || height > NAMEPLATE_MAX_HEIGHT {
        return Err(ImageCacheError::BannerTooLarge { width, height });
    }
    let _slot = header.admit(DecodeKind::Banner)?;
    let limit = header.cost.decoder_limit;
    if kind == RestrictedKind::NameplateAnimated
        && header.animated
        && let Some(frames) = webp_frames(bytes, limit)
            .ok()
            .and_then(|frames| animation(frames, (width, height), AnimationRules::BANNER))
    {
        return Ok(LoadedImage::Animated(frames));
    }
    // The first frame of an animation, the picture of a still, within the still's budget.
    webp_still(bytes, limit.min(NAMEPLATE_STILL_MAX_ALLOC)).map(LoadedImage::Still)
}

/// A game icon from `bytes` (game icons spec §7.2): a WebP only, whose header (read before any
/// pixel is decoded, after the walk of [`check_webp`]) declares a square of at most
/// [`GAME_ICON_MAX_EDGE`]; the first frame only (an animation gives its first frame), within
/// the decode pool as [`DecodeKind::GameIcon`].
fn decode_game_icon(bytes: &[u8]) -> Result<LoadedImage, ImageCacheError> {
    if image::guess_format(bytes).ok() != Some(ImageFormat::WebP) {
        return Err(ImageCacheError::NotAGameIcon);
    }
    let bytes = check_webp(bytes)?;
    let header = Header::read(bytes, Some(ImageFormat::WebP))?;
    let (width, height) = (header.width, header.height);
    if width != height || width > GAME_ICON_MAX_EDGE {
        return Err(ImageCacheError::GameIconShape { width, height });
    }
    let _slot = header.admit(DecodeKind::GameIcon)?;
    webp_still(bytes, header.cost.decoder_limit).map(LoadedImage::Still)
}

/// The picture of the image file `bytes` (an animation's first frame), scaled down to the
/// smallest size that still covers `cover` (width, height) and never up: the preview of a
/// file in the composer's upload tray (#782), drawn `object-fit: cover`. Blocking (it
/// decodes): call it off the UI thread.
///
/// # Errors
///
/// [`ImageCacheError::Decode`] when `bytes` is not an image the decoders read, or is larger
/// than their limits.
pub fn thumbnail(bytes: &[u8], cover: (u32, u32)) -> Result<RgbaImage, ImageCacheError> {
    let image = decode_server_still(bytes)?;
    let (width, height) = image.dimensions();
    let scale = (f64::from(cover.0) / f64::from(width.max(1)))
        .max(f64::from(cover.1) / f64::from(height.max(1)));
    if scale >= 1.0 {
        return Ok(image);
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a scale below 1 keeps each edge within its u32"
    )]
    let scaled = |edge: u32| ((f64::from(edge) * scale).round() as u32).max(1);
    Ok(image::imageops::thumbnail(
        &image,
        scaled(width),
        scaled(height),
    ))
}

/// The picture of `bytes` in `format` (an animated one's first frame) as a picture of `kind`
/// costing `cost`, whose place in the pool the caller holds: WebP through image-webp with its
/// memory limit, the others through `image` with [`limits`].
fn decode_still(
    bytes: &[u8],
    format: Option<ImageFormat>,
    kind: DecodeKind,
    cost: Cost,
) -> Result<RgbaImage, ImageCacheError> {
    if format == Some(ImageFormat::WebP) {
        return webp_still(bytes, cost.decoder_limit);
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| ImageCacheError::Decode(error.into()))?;
    reader.limits(limits(kind, cost));
    // Animated formats decode to their first frame.
    let image = reader.decode().map_err(ImageCacheError::Decode)?;
    Ok(image.into_rgba8())
}

/// Bytes of the files in `dir` (0 when it cannot be read).
fn directory_bytes(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.metadata().ok())
                .filter(std::fs::Metadata::is_file)
                .map(|metadata| metadata.len())
                .sum()
        })
        .unwrap_or(0)
}

/// Deletes the files of `dir` used longest ago until at most three quarters of `max_bytes`
/// remain (so the next writes do not each trigger a scan). Returns the bytes left.
fn prune_disk(dir: &Path, max_bytes: u64) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            metadata.is_file().then(|| {
                let used = metadata.modified().unwrap_or(std::time::UNIX_EPOCH);
                (used, metadata.len(), entry.path())
            })
        })
        .collect();
    let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
    let target = max_bytes / 4 * 3;
    files.sort_by_key(|(used, _, _)| *used);
    for (_, len, path) in files {
        if total <= target {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
    total
}

/// The cached image at `path`, if there is a usable one. A file that does not decode is
/// removed so the caller fetches it again. A read marks the file as just used.
fn read_cached(path: &Path, kind: DecodeKind) -> Option<LoadedImage> {
    let size = std::fs::metadata(path).ok()?.len();
    let bytes = (size <= MAX_ENCODED_BYTES)
        .then(|| std::fs::read(path).ok())
        .flatten();
    match bytes.as_deref().map(|bytes| decode(bytes, false, kind)) {
        Some(Ok(image)) => {
            touch(path);
            Some(image)
        }
        _ => {
            tracing::debug!(path = %path.display(), "discarding unusable image cache entry");
            let _ = std::fs::remove_file(path);
            None
        }
    }
}

/// Marks the cached file at `path` as just used (its modification time, which pruning reads).
fn touch(path: &Path) {
    if let Ok(file) = std::fs::File::options().write(true).open(path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

/// What the disk tier has for a load.
enum FromDisk {
    /// A usable copy, and its age if it ages out.
    Fresh(LoadedImage, Option<Aged>),
    /// The body of a picture fetched too long ago (not decoded yet): shown only if
    /// its refresh fails.
    Stale(Vec<u8>),
    Missing,
}

/// When a picture that ages out was fetched, and how long it lasts.
#[derive(Clone, Copy, Debug)]
struct Aged {
    fetched_at: std::time::SystemTime,
    max_age: Duration,
}

impl Aged {
    fn is_expired(self, now: std::time::SystemTime) -> bool {
        is_expired(self.fetched_at, now, self.max_age)
    }
}

/// How the file of a picture that ages out (an external picture, an attachment) starts: these
/// 8 bytes, then the time it was fetched
/// (seconds since the Unix epoch, little-endian `u64`), then the body as downloaded.
const EXTERNAL_MAGIC: [u8; 8] = *b"FLXEXT\x00\x01";
/// The length of that header.
const EXTERNAL_HEADER_BYTES: usize = 16;
/// How far in the future a fetch time may be (a clock set back) before it reads as corrupt.
const EXTERNAL_CLOCK_SLACK: Duration = Duration::from_secs(24 * 60 * 60);

/// The header of a picture that ages out, fetched at `fetched_at`.
fn aged_header(fetched_at: std::time::SystemTime) -> [u8; EXTERNAL_HEADER_BYTES] {
    let seconds = fetched_at
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let mut header = [0; EXTERNAL_HEADER_BYTES];
    header[..8].copy_from_slice(&EXTERNAL_MAGIC);
    header[8..].copy_from_slice(&seconds.to_le_bytes());
    header
}

/// Whether a picture fetched at `fetched_at` is too old to show at `now`: older than
/// `max_age`, or fetched more than a day in the future (a time that cannot be
/// trusted).
fn is_expired(
    fetched_at: std::time::SystemTime,
    now: std::time::SystemTime,
    max_age: Duration,
) -> bool {
    match now.duration_since(fetched_at) {
        Ok(age) => age >= max_age,
        Err(ahead) => ahead.duration() > EXTERNAL_CLOCK_SLACK,
    }
}

/// The cached picture at `path` that lasts `max_age` after its fetch, at `now`: fresh (decoded; a read marks it as just
/// used), stale (its body, for when the refresh fails), or missing. A file whose header
/// cannot be read (cut short, another layout) is removed, as is a fresh one that does not
/// decode; a fetch time that is out of range or far in the future reads as expired.
fn read_aged(
    path: &Path,
    kind: DecodeKind,
    now: std::time::SystemTime,
    max_age: Duration,
) -> FromDisk {
    let Ok(metadata) = std::fs::metadata(path) else {
        return FromDisk::Missing;
    };
    let limit = MAX_ENCODED_BYTES + EXTERNAL_HEADER_BYTES as u64;
    let bytes = (metadata.len() <= limit)
        .then(|| std::fs::read(path).ok())
        .flatten();
    let parsed = bytes.and_then(|mut bytes| {
        if bytes.len() < EXTERNAL_HEADER_BYTES || bytes[..8] != EXTERNAL_MAGIC {
            return None;
        }
        let mut seconds = [0; 8];
        seconds.copy_from_slice(&bytes[8..EXTERNAL_HEADER_BYTES]);
        let fetched_at =
            std::time::UNIX_EPOCH.checked_add(Duration::from_secs(u64::from_le_bytes(seconds)));
        bytes.drain(..EXTERNAL_HEADER_BYTES);
        Some((fetched_at, bytes))
    });
    let Some((fetched_at, body)) = parsed else {
        tracing::debug!("discarding an unreadable cache entry of a picture that ages out");
        let _ = std::fs::remove_file(path);
        return FromDisk::Missing;
    };
    let Some(fetched_at) = fetched_at.filter(|fetched| !is_expired(*fetched, now, max_age)) else {
        return FromDisk::Stale(body);
    };
    match decode(&body, false, kind) {
        Ok(image) => {
            touch(path);
            FromDisk::Fresh(
                image,
                Some(Aged {
                    fetched_at,
                    max_age,
                }),
            )
        }
        Err(_) => {
            tracing::debug!("discarding an unusable cache entry of a picture that ages out");
            let _ = std::fs::remove_file(path);
            FromDisk::Missing
        }
    }
}

/// Writes `header` then `bytes` through a temporary file and a rename, so a crash never
/// leaves a partial entry under the final name (the rename replaces an older entry, on
/// Windows too).
fn write_cached(path: &Path, header: &[u8], bytes: &[u8]) -> std::io::Result<()> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("cache path has no parent"))?;
    std::fs::create_dir_all(dir)?;
    let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.{unique}.tmp", std::process::id()));
    let temporary = PathBuf::from(temporary);
    let write = || {
        use std::io::Write as _;
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(header)?;
        file.write_all(bytes)?;
        drop(file);
        std::fs::rename(&temporary, path)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoded_memory_bounds_tiny_picture_metadata_as_well_as_pixels() {
        let mut memory = Memory::new(DEFAULT_MAX_MEM_BYTES);
        let pixel = Arc::new(LoadedImage::Still(RgbaImage::new(1, 1)));
        for index in 0..MAX_MEMORY_ENTRIES {
            memory.insert(index.to_string(), Arc::clone(&pixel), None);
        }
        assert_eq!(memory.entries.len(), MAX_MEMORY_ENTRIES);
        assert_eq!(memory.bytes, 4 * MAX_MEMORY_ENTRIES);
        assert!(memory.bytes < DEFAULT_MAX_MEM_BYTES);
        let first = memory.get("0").expect("refresh the oldest");
        assert!(Arc::ptr_eq(&pixel, &first));
        memory.insert("new".to_owned(), Arc::clone(&pixel), None);
        assert_eq!(memory.entries.len(), MAX_MEMORY_ENTRIES);
        assert_eq!(memory.bytes, 4 * MAX_MEMORY_ENTRIES);
        assert!(
            !memory.entries.contains_key("1"),
            "least recently used metadata gave way"
        );
        assert!(memory.get("0").is_some(), "recently touched entry is retained");
        assert!(memory.get("new").is_some());
    }

    const STILL_BYTES: usize = 8 * 8 * 4;

    fn still(value: u8) -> Arc<LoadedImage> {
        let pixel = image::Rgba([value; 4]);
        Arc::new(LoadedImage::Still(RgbaImage::from_pixel(8, 8, pixel)))
    }

    #[test]
    fn an_evicted_animation_still_held_is_found_again() {
        let frame = |value, millis| Frame {
            image: RgbaImage::from_pixel(8, 4, image::Rgba([value; 4])),
            delay: Duration::from_millis(millis),
        };
        let held = Arc::new(LoadedImage::Animated(vec![frame(1, 40), frame(2, 90)]));
        let mut memory = Memory::new(STILL_BYTES);
        memory.insert("a".to_owned(), Arc::clone(&held), None);
        memory.insert("b".to_owned(), still(3), None);
        assert!(!memory.entries.contains_key("a"), "evicted as before");
        let found = memory.get("a").expect("still held");
        assert!(Arc::ptr_eq(&held, &found), "the same allocation");
        assert!(memory.entries.contains_key("a"), "counted again");
        assert_eq!(memory.bytes, STILL_BYTES);
        assert!(memory.lent.is_empty(), "nobody held b");
    }

    #[test]
    fn an_evicted_picture_nobody_holds_is_gone() {
        let mut memory = Memory::new(STILL_BYTES);
        let held = still(1);
        let pixels = Arc::downgrade(&held);
        memory.insert("a".to_owned(), Arc::clone(&held), None);
        memory.insert("b".to_owned(), still(2), None);
        drop(held);
        assert!(pixels.upgrade().is_none(), "no pixels kept alive");
        assert!(memory.get("a").is_none());
        assert!(memory.lent.is_empty());
    }

    #[test]
    fn an_evicted_picture_still_held_keeps_its_age() {
        let fetched_at = std::time::UNIX_EPOCH + Duration::from_secs(1_000);
        let max_age = Duration::from_secs(60);
        let aged = Some(Aged {
            fetched_at,
            max_age,
        });
        let held = still(1);
        let mut memory = Memory::new(STILL_BYTES);
        memory.insert("a".to_owned(), Arc::clone(&held), aged);
        memory.insert("b".to_owned(), still(2), None);
        let last_moment = fetched_at + max_age - Duration::from_secs(1);
        let found = memory.get_fresh("a", last_moment).expect("fresh");
        assert!(Arc::ptr_eq(&held, &found));
        memory.insert("b".to_owned(), still(2), None);
        assert!(memory.get_fresh("a", fetched_at + max_age).is_none());
        assert!(memory.lent.is_empty(), "dropped, though still held");
    }

    #[test]
    fn the_index_of_held_pictures_is_bounded() {
        let tiny = || Arc::new(LoadedImage::Still(RgbaImage::new(1, 1)));
        let mut memory = Memory::new(4);
        let held: Vec<_> = (0..MAX_MEMORY_ENTRIES + 2).map(|_| tiny()).collect();
        for (index, image) in held.iter().enumerate() {
            memory.insert(index.to_string(), Arc::clone(image), None);
        }
        assert_eq!(memory.entries.len(), 1);
        assert_eq!(memory.lent.len(), MAX_MEMORY_ENTRIES);
        drop(held);
        let last = tiny();
        memory.insert("last".to_owned(), Arc::clone(&last), None);
        memory.insert("other".to_owned(), tiny(), None);
        assert_eq!(memory.lent.len(), 1, "the dropped ones made room");
        let found = memory.get("last").expect("still held");
        assert!(Arc::ptr_eq(&last, &found));
    }

    #[test]
    fn overlapping_loads_share_the_first_picture_unless_a_newer_one_comes() {
        let start = std::time::UNIX_EPOCH;
        let now = start + Duration::from_secs(1_000);
        let max_age = Duration::from_secs(60);
        let at = |seconds| {
            Some(Aged {
                fetched_at: start + Duration::from_secs(seconds),
                max_age,
            })
        };
        let mut memory = Memory::new(STILL_BYTES);
        let first = memory.publish("a".to_owned(), still(1), None, now);
        let second = memory.publish("a".to_owned(), still(1), None, now);
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(memory.bytes, STILL_BYTES);

        let newer = memory.publish("b".to_owned(), still(2), at(990), now);
        let older = memory.publish("b".to_owned(), still(1), at(980), now);
        assert!(Arc::ptr_eq(&newer, &older), "an older copy gives way");
        let newest = memory.publish("b".to_owned(), still(3), at(1_000), now);
        assert!(!Arc::ptr_eq(&newer, &newest));
        let later = now + max_age;
        let next = memory.publish("b".to_owned(), still(4), at(1_000), later);
        assert!(!Arc::ptr_eq(&newest, &next), "an expired one is not used");
        let unaged = memory.publish("b".to_owned(), still(5), None, later);
        assert!(!Arc::ptr_eq(&next, &unaged), "policy mismatch keeps incoming unaged");
        let aged = memory.publish("b".to_owned(), still(6), at(1_060), later);
        assert!(!Arc::ptr_eq(&unaged, &aged), "policy mismatch keeps incoming aged");
    }

    #[test]
    fn a_forget_drops_a_held_picture_and_what_a_load_on_its_way_brings() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cache = ImageCache::new(dir.path(), STILL_BYTES);
        let url = Url::parse("https://media.example/avatars/1/abc.webp").expect("url");
        let key = cache.plain_key(&url);
        let mark = cache.forget_mark(&key);
        let held = cache.keep_in_memory(key.clone(), mark, still(1), None);
        cache.keep_in_memory("other".to_owned(), 0, still(2), None);
        assert!(cache.memory().lent.contains_key(&key), "evicted but held");

        cache.forget(&url);
        assert!(cache.memory().get(&key).is_none());
        let late = cache.keep_in_memory(key.clone(), mark, still(1), None);
        assert!(!Arc::ptr_eq(&held, &late));
        assert!(cache.memory().get(&key).is_none(), "nothing kept");
    }

    /// The keys before [`IMAGE_CACHE_VERSION`] (#1526): the hex SHA-256 of the URL, or of the
    /// restricted prefix and the URL.
    fn unversioned(text: &str) -> String {
        hex_sha256(text.as_bytes())
    }

    #[test]
    fn every_key_differs_from_the_unversioned_one() {
        let url = Url::parse("https://media.example/avatars/1/abc.webp?size=64").expect("url");
        assert_ne!(
            cache_key(&url, UrlFamily::Immutable),
            unversioned(url.as_str())
        );
        for (kind, prefix) in [
            (RestrictedKind::NameplateStill, "r:plate-still:"),
            (RestrictedKind::NameplateAnimated, "r:plate-animated:"),
            (RestrictedKind::Font, "r:font:"),
            (RestrictedKind::GameIcon, "r:game-icon:"),
            (RestrictedKind::GameCover, "r:game-cover:"),
        ] {
            assert_ne!(
                restricted_key(&url, kind),
                unversioned(&format!("{prefix}{url}")),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn versioned_keys_stay_distinct_by_kind() {
        let url = Url::parse("https://media.example/nameplates/1/a.webp?size=640").expect("url");
        let mut keys = vec![cache_key(&url, UrlFamily::Immutable)];
        for kind in [
            RestrictedKind::NameplateStill,
            RestrictedKind::NameplateAnimated,
            RestrictedKind::Font,
            RestrictedKind::GameIcon,
            RestrictedKind::GameCover,
        ] {
            keys.push(restricted_key(&url, kind));
        }
        let distinct: std::collections::HashSet<_> = keys.iter().collect();
        assert_eq!(distinct.len(), keys.len());
    }

    #[test]
    fn attachment_keys_leave_out_the_signature_only() {
        let key = |text: &str| cache_key(&Url::parse(text).expect("url"), UrlFamily::Attachment);
        let base = "https://media.example/attachments/1/2/a.png";
        assert_eq!(
            key(&format!("{base}?ex=1&is=2&hm=3&width=8&format=webp#top")),
            key(&format!("{base}?format=webp&uc=9&width=8&hm=4"))
        );
        assert_ne!(
            key(&format!("{base}?width=8")),
            key(&format!("{base}?width=9"))
        );
        assert_ne!(
            key(&format!("{base}?width=8")),
            key("https://other.example/attachments/1/2/a.png?width=8"),
            "the host stays in the key"
        );
        // Never the key of the same text as an ordinary URL.
        let plain = Url::parse(base).expect("url");
        assert_ne!(key(base), cache_key(&plain, UrlFamily::Immutable));
    }

    #[test]
    fn signature_names_are_matched_decoded_and_case_sensitive() {
        let key = |text: &str| cache_key(&Url::parse(text).expect("url"), UrlFamily::Attachment);
        let base = "https://media.example/attachments/1/2/a.png";
        // `%65x` decodes to `ex`: a signature parameter, left out.
        assert_eq!(
            key(&format!("{base}?%65x=1&width=8")),
            key(&format!("{base}?width=8"))
        );
        // `EX` is another parameter: kept.
        assert_ne!(
            key(&format!("{base}?EX=1&width=8")),
            key(&format!("{base}?width=8"))
        );
    }

    #[test]
    fn aged_families_have_keys_of_their_own() {
        for text in [
            "https://media.example/external/s/https/x/y.png",
            "https://media.example/attachments/1/2/a.png",
        ] {
            let url = Url::parse(text).expect("url");
            let plain = cache_key(&url, UrlFamily::Immutable);
            assert_ne!(cache_key(&url, UrlFamily::External), plain, "{text}");
            assert_ne!(cache_key(&url, UrlFamily::Attachment), plain, "{text}");
            assert_ne!(
                cache_key(&url, UrlFamily::External),
                cache_key(&url, UrlFamily::Attachment),
                "{text}"
            );
        }
    }

    #[test]
    fn families_need_a_media_host() {
        let http = MediaHttp::new();
        let on_root = Url::parse("https://media.example/attachments/1/2/a.png").expect("url");
        let under_media =
            Url::parse("https://media.example/media/external/s/https/x/y.png").expect("url");
        let deeper = Url::parse("https://media.example/a/b/attachments/1/2/a.png").expect("url");
        assert_eq!(UrlFamily::of(&http, &on_root), UrlFamily::Immutable);
        http.set_media_hosts([&Url::parse("https://media.example/").expect("url")]);
        assert_eq!(UrlFamily::of(&http, &on_root), UrlFamily::Attachment);
        assert_eq!(UrlFamily::of(&http, &under_media), UrlFamily::External);
        assert_eq!(UrlFamily::of(&http, &deeper), UrlFamily::Immutable);
        let elsewhere = Url::parse("https://evil.example/attachments/1/2/a.png").expect("url");
        assert_eq!(UrlFamily::of(&http, &elsewhere), UrlFamily::Immutable);
    }

    #[test]
    fn directive_names_skip_quoted_values() {
        let names: Vec<&str> =
            directives(r#" private="a, no-store", x="q\"uote, no-store" ,,No-Store=1 , max-age=0"#)
                .collect();
        assert_eq!(names, ["private", "x", "No-Store", "max-age"]);
        assert_eq!(directives("").count(), 0);
        // Multibyte text (a lossily read obs-text byte) after an escape slices nowhere odd.
        assert_eq!(
            directives("x=\"\\\u{fffd}, a\", no-store").collect::<Vec<_>>(),
            ["x", "no-store"]
        );
        // An unterminated quote runs to the end; nothing panics.
        assert_eq!(directives(r#"a="b, no-store\"#).collect::<Vec<_>>(), ["a"]);
    }
}

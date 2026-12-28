//! Remote images for views: the loader interface and the per-URL state the UI keeps.
//!
//! This is the single sanctioned I/O boundary of `flaxative-ui`. The crate itself still opens no
//! socket and no file: it is handed an [`ImageLoader`] (implemented by
//! `flaxative_platform::images::ImageCache`) and runs its futures through `iced::Task::perform`.
//! Images are view data, not application state, so they never enter `flaxative-core`.
//!
//! ```text
//! // update
//! Message::Images(message) => self.images.update(message),
//! // whenever a URL becomes visible
//! let task = self.images.request(&url).map(Message::Images);
//! // view
//! if let Some(handle) = self.images.get(&url) { iced::widget::image(handle.clone()) }
//! ```

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use iced::Task;
use iced::futures::future::BoxFuture;
use iced::widget::image::Handle;
use iced::widget::svg;
use image::RgbaImage;
use url::Url;

/// Why an image could not be loaded. A message for logs; views only need to know it failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageError(pub String);

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImageError {}

impl ImageError {
    /// How a [`ImageError::refused`] message starts.
    pub const REFUSED_PREFIX: &'static str = "refused: ";

    /// A failure that can never succeed (hostile-server review, nit 8): a restricted load over
    /// its cap, a banner that is not a banner or does not decode, a font the rules refuse.
    /// [`Images`] does not retry it: the image is [`ImageState::TooLarge`] for the run.
    #[must_use]
    pub fn refused(reason: impl fmt::Display) -> Self {
        Self(format!("{}{reason}", Self::REFUSED_PREFIX))
    }

    /// The code of a name font held back by the loader's crash sentinel: the last runs, two in
    /// a row, did not end cleanly while it was in use (`flaxative-platform`'s
    /// `FontRefusal::CrashedLastRun`).
    pub const HELD_BACK_CODE: &'static str = "FONT_CRASHED_LAST_RUN";

    /// Whether it is a refusal of a name font held back after crashes ([`Self::HELD_BACK_CODE`]).
    #[must_use]
    pub fn is_held_back_after_crashes(&self) -> bool {
        self.is_refused() && self.0.ends_with(Self::HELD_BACK_CODE)
    }

    /// Whether it was made with [`ImageError::refused`].
    #[must_use]
    pub fn is_refused(&self) -> bool {
        self.0.starts_with(Self::REFUSED_PREFIX)
    }
}

/// One frame of an animation: the whole picture at that moment (already composed onto the
/// frames before it) and how long it stays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub image: RgbaImage,
    pub delay: Duration,
}

/// A decoded image: one picture, the frames of an animation (animated WebP, GIF, APNG), or
/// an SVG document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadedImage {
    Still(RgbaImage),
    /// At least two frames; the animation loops forever, as the web app's `<img>` does for
    /// avatars and icons.
    Animated(Vec<Frame>),
    /// The source of an SVG image (Twemoji), drawn at whatever size the view wants with
    /// iced's `svg` widget (`svg::Handle::from_memory`).
    Svg(Arc<[u8]>),
}

impl LoadedImage {
    /// Bytes of decoded pixels; for an SVG, of its source.
    #[must_use]
    pub fn byte_size(&self) -> usize {
        match self {
            Self::Still(image) => image.as_raw().len(),
            Self::Animated(frames) => frames.iter().map(|f| f.image.as_raw().len()).sum(),
            Self::Svg(source) => source.len(),
        }
    }

    /// The first (or only) picture; `None` for an SVG, which has no pixels until drawn.
    #[must_use]
    pub fn first(&self) -> Option<&RgbaImage> {
        match self {
            Self::Still(image) => Some(image),
            Self::Animated(frames) => frames.first().map(|frame| &frame.image),
            Self::Svg(_) => None,
        }
    }
}

/// The placeholder of an attachment or embed: its `placeholder` field (the standard base64 of
/// a ThumbHash, as the media proxy writes it) decoded to a picture of at most 32 x 32 pixels,
/// which views stretch over the media's box until the media loads. `None` for anything that
/// is not a ThumbHash; never panics.
#[must_use]
pub fn placeholder_from_thumbhash(placeholder: &str) -> Option<RgbaImage> {
    use base64::Engine as _;
    use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};

    // `atob`, which the web app decodes with, takes the text with or without its padding.
    const BASE64: GeneralPurpose = GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    let hash = BASE64.decode(placeholder.trim()).ok()?;
    let (width, height, rgba) = thumbhash::thumb_hash_to_rgba(&hash).ok()?;
    if width == 0 || height == 0 {
        return None;
    }
    RgbaImage::from_raw(
        u32::try_from(width).ok()?,
        u32::try_from(height).ok()?,
        rgba,
    )
}

/// What a restricted load ([`ImageLoader::load_restricted`]) fetches: a member's banner
/// (its still or its animated variant) or a member name font (member cosmetics, spec §6.4),
/// or a game's stored icon (game icons spec §7.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RestrictedKind {
    NameplateStill,
    NameplateAnimated,
    Font,
    /// A game icon (`{media}/game-icons/steam/<hash>.webp`): a small square WebP, its first
    /// frame only.
    GameIcon,
    /// A game's cover picture (#1523, `{media}/game-icons/steam/<cover>.webp`): loaded and
    /// checked as a game icon, but a `404` is final for the run (a server that names a cover
    /// it does not serve is not asked again; the tile shows the icon at once).
    GameCover,
}

impl RestrictedKind {
    /// Whether it is a banner (what only banners have: the banner sets and the animation
    /// budget).
    #[must_use]
    pub fn is_nameplate(self) -> bool {
        matches!(self, Self::NameplateStill | Self::NameplateAnimated)
    }

    /// Whether it is decoded as an image (a banner or a game icon), else font bytes.
    #[must_use]
    pub fn is_image(self) -> bool {
        match self {
            Self::NameplateStill | Self::NameplateAnimated | Self::GameIcon | Self::GameCover => {
                true
            }
            Self::Font => false,
        }
    }
}

/// What a cosmetics font that passed the font rules measures (`flaxative_platform::cosmetic_fonts`
/// re-exports it as the answer of its `validate`): the family its face registers under, the
/// advance of "W" at 16 px, the x-height as a fraction of the em.
#[derive(Debug, Clone, PartialEq)]
pub struct FontMetrics {
    /// The family the face registers under (what `Font::with_name` asks for).
    pub family: String,
    /// The advance of "W" at 16 px.
    pub w_advance_16px: f32,
    /// The x-height as a fraction of the em.
    pub x_height_ratio: f32,
}

/// The bytes of a cosmetics font, as downloaded and checked against the font rules (not yet
/// loaded), the SHA-256 of them, by which fonts are told apart across instances, and what the
/// check measured: the font registry (`crate::cosmetic_fonts`) matches the face's family with
/// the payload's, which the loader does not know (member cosmetics Task 29).
#[derive(Clone, PartialEq)]
pub struct FontBytes {
    pub bytes: Arc<[u8]>,
    pub hash: [u8; 32],
    pub metrics: FontMetrics,
}

impl fmt::Debug for FontBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FontBytes")
            .field("len", &self.bytes.len())
            .field("hash", &format_args!("{:02x?}", &self.hash[..4]))
            .finish_non_exhaustive()
    }
}

/// What a restricted load gives: a decoded picture, or font bytes. The owned form is kept
/// for callers and loaders that don't share a decoded cache.
#[derive(Clone, Debug, PartialEq)]
pub enum RestrictedBytes<I = LoadedImage> {
    Image(I),
    Font(FontBytes),
}

/// A restricted picture with the same immutable backing used by the ordinary image cache.
pub type SharedRestrictedBytes = RestrictedBytes<Arc<LoadedImage>>;

impl<I> RestrictedBytes<I> {
    /// Changes the image owner only; font bytes and validation metrics pass through unchanged.
    pub fn map_image<O>(self, map: impl FnOnce(I) -> O) -> RestrictedBytes<O> {
        match self {
            Self::Image(image) => RestrictedBytes::Image(map(image)),
            Self::Font(font) => RestrictedBytes::Font(font),
        }
    }
}

/// Fetches and decodes an image. Implemented outside this crate (network, disk cache).
///
/// The returned future must be runnable on any executor: iced does not poll it on a tokio
/// runtime.
pub trait ImageLoader: Send + Sync {
    fn load(&self, url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>>;

    /// Loads an image while preserving a shareable owner for its decoded pixels. Loaders with
    /// a decoded cache should override this to return the cached allocation directly.
    fn load_shared(&self, url: Url) -> BoxFuture<'static, Result<Arc<LoadedImage>, ImageError>> {
        let future = self.load(url);
        Box::pin(async move { future.await.map(Arc::new) })
    }

    /// A member banner, name font or game icon at `url`, only from one of the accounts' media
    /// hosts and within a size cap enforced while the body streams (member cosmetics,
    /// Decisions 5 and 6; game icons spec §7.2). Unlike [`load`](Self::load), a URL on any other origin is refused before any
    /// request. A loader without the allow-list refuses every URL.
    fn load_restricted(
        &self,
        url: Url,
        kind: RestrictedKind,
    ) -> BoxFuture<'static, Result<RestrictedBytes, ImageError>> {
        let _ = (url, kind);
        Box::pin(async { Err(ImageError("unsupported".to_owned())) })
    }

    /// The shareable form of [`Self::load_restricted`]. A loader with a decoded image cache
    /// overrides this to return the cached allocation; other loaders keep their owned API.
    fn load_restricted_shared(
        &self,
        url: Url,
        kind: RestrictedKind,
    ) -> BoxFuture<'static, Result<SharedRestrictedBytes, ImageError>> {
        let future = self.load_restricted(url, kind);
        Box::pin(async move { future.await.map(|found| found.map_image(Arc::new)) })
    }

    /// The bytes of the file at `url` as the server sends them, not decoded, only from one of
    /// the accounts' media hosts (redirects too) and at most `max_bytes`, checked while the
    /// body streams: a GIF chosen from the GIF picker as a community icon or banner (#1568).
    /// Nothing is kept. A loader without the allow-list refuses every URL.
    fn download(
        &self,
        url: Url,
        max_bytes: u64,
    ) -> BoxFuture<'static, Result<Vec<u8>, ImageError>> {
        let _ = (url, max_bytes);
        Box::pin(async { Err(ImageError("unsupported".to_owned())) })
    }

    /// Whether the name `text` can be drawn in `font` (bytes this loader handed out) in a
    /// window of scale `scale` (the zoom times the monitor's factor): shaped and rasterised off
    /// the UI thread at the size the renderer draws it, under the same bounds as the font rules
    /// (hostile-server review, finding 2; cosmetics re-check, finding 5). The member list draws
    /// a name in a member's font only once this said yes for that name at the window's scale
    /// (`LoadedFonts::font_for_name`). A loader that cannot check refuses, so the name is drawn
    /// in the default font.
    fn check_font_text(
        &self,
        font: FontBytes,
        text: String,
        scale: f32,
    ) -> BoxFuture<'static, Result<(), ImageError>> {
        let _ = (font, text, scale);
        Box::pin(async { Err(ImageError("unsupported".to_owned())) })
    }

    /// The run ends cleanly (the window closed without a crash): a loader that keeps a crash
    /// sentinel for the name fonts it hands out clears it (hostile-server review, finding 2).
    /// Nothing by default.
    fn end_run_cleanly(&self) {}

    /// Drops `url` from every tier this loader keeps, memory and disk, under every key it may
    /// be kept by (personal name banners spec §8.4): a member's own banner that was replaced
    /// or removed (`Effect::ForgetMedia`, carried out by the runtime). A load of it still on
    /// its way keeps nothing. The UI's [`Images`] learns of it through
    /// [`forgotten_since`](Self::forgotten_since). Nothing by default.
    fn forget(&self, url: &Url) {
        let _ = url;
    }

    /// The URLs [`forget`](Self::forget) dropped after the mark `seen` (0 at first), oldest
    /// first, and the mark to pass next time ([`Images::sync_forgotten`]). A loader keeps
    /// only the latest ones, and says when some after `seen` are no longer kept
    /// ([`ForgottenSince::missed`]); none by default.
    fn forgotten_since(&self, seen: u64) -> ForgottenSince {
        ForgottenSince {
            mark: seen,
            ..ForgottenSince::default()
        }
    }
}

/// What [`ImageLoader::forgotten_since`] answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForgottenSince {
    /// The mark to pass next time: the number of the latest forget.
    pub mark: u64,
    /// The URLs forgotten after the mark asked about that the loader still keeps, oldest
    /// first.
    pub urls: Vec<Url>,
    /// Some URLs forgotten after the mark asked about are no longer kept (more forgets came
    /// than the loader keeps, #1522 item 5): which pictures went is unknown, so the reader
    /// drops every picture it holds.
    pub missed: bool,
}

/// What the UI holds of a loaded image: GPU-ready handles, one per frame, or an SVG handle.
#[derive(Clone, Debug)]
pub enum Picture {
    Still(Handle),
    Animated {
        frames: Vec<(Handle, Duration)>,
        /// The sum of the frame delays, never zero.
        period: Duration,
    },
    /// Drawn with iced's `svg` widget ([`Images::svg`]); it has no raster frame.
    Svg(svg::Handle),
}

/// Keeps the decoded image alive while an Iced `Bytes` handle reads one frame from it.
struct SharedPixels {
    image: Arc<LoadedImage>,
    frame: usize,
}

impl AsRef<[u8]> for SharedPixels {
    fn as_ref(&self) -> &[u8] {
        match self.image.as_ref() {
            LoadedImage::Still(image) => image.as_raw(),
            LoadedImage::Animated(frames) => frames[self.frame].image.as_raw(),
            LoadedImage::Svg(source) => source,
        }
    }
}

/// The frame of a [`Picture::Svg`] for callers that ask for pixels: one transparent pixel.
fn no_pixels() -> &'static Handle {
    static EMPTY: std::sync::LazyLock<Handle> =
        std::sync::LazyLock::new(|| Handle::from_rgba(1, 1, vec![0; 4]));
    &EMPTY
}

impl Picture {
    /// Turns decoded pixels into handles (done off the UI thread, in the load task).
    #[must_use]
    pub fn from_loaded(image: LoadedImage) -> Self {
        let handle = |image: RgbaImage| {
            let (width, height) = image.dimensions();
            Handle::from_rgba(width, height, image.into_raw())
        };
        match image {
            LoadedImage::Still(image) => Self::Still(handle(image)),
            LoadedImage::Animated(frames) if frames.len() < 2 => match frames.into_iter().next() {
                Some(frame) => Self::Still(handle(frame.image)),
                None => Self::Still(Handle::from_rgba(1, 1, vec![0; 4])),
            },
            LoadedImage::Animated(frames) => {
                let frames: Vec<(Handle, Duration)> = frames
                    .into_iter()
                    .map(|frame| (handle(frame.image), frame.delay.max(MIN_FRAME_DELAY)))
                    .collect();
                let period = frames.iter().map(|(_, delay)| *delay).sum();
                Self::Animated { frames, period }
            }
            LoadedImage::Svg(source) => Self::Svg(svg::Handle::from_memory(source.to_vec())),
        }
    }

    /// Makes handles backed by the pixels owned by `image`. Iced's `Bytes` retains the owner,
    /// so a platform cache and the UI cache can share one decoded allocation.
    #[must_use]
    pub fn from_shared_loaded(image: Arc<LoadedImage>) -> Self {
        let handle = |frame: usize, pixels: &RgbaImage| {
            let (width, height) = pixels.dimensions();
            let owner = SharedPixels {
                image: Arc::clone(&image),
                frame,
            };
            Handle::from_rgba(width, height, Bytes::from_owner(owner))
        };
        match image.as_ref() {
            LoadedImage::Still(pixels) => Self::Still(handle(0, pixels)),
            LoadedImage::Animated(frames) if frames.len() < 2 => match frames.first() {
                Some(frame) => Self::Still(handle(0, &frame.image)),
                None => Self::Still(Handle::from_rgba(1, 1, vec![0; 4])),
            },
            LoadedImage::Animated(frames) => {
                let frames: Vec<(Handle, Duration)> = frames
                    .iter()
                    .enumerate()
                    .map(|(index, frame)| {
                        (handle(index, &frame.image), frame.delay.max(MIN_FRAME_DELAY))
                    })
                    .collect();
                let period = frames.iter().map(|(_, delay)| *delay).sum();
                Self::Animated { frames, period }
            }
            LoadedImage::Svg(source) => Self::Svg(svg::Handle::from_memory(source.to_vec())),
        }
    }

    /// The first frame (a transparent pixel for an SVG: draw it with [`Picture::svg`]).
    #[must_use]
    pub fn first(&self) -> &Handle {
        match self {
            Self::Still(handle) => handle,
            Self::Svg(_) => no_pixels(),
            // `from_loaded` makes an animation only of two frames or more.
            Self::Animated { frames, .. } => &frames[0].0,
        }
    }

    /// The frame shown `elapsed` after the animation started (looping).
    #[must_use]
    pub fn frame_at(&self, elapsed: Duration) -> &Handle {
        match self {
            Self::Still(handle) => handle,
            Self::Svg(_) => no_pixels(),
            Self::Animated { frames, period } => {
                let period_ms = period.as_millis().max(1);
                let mut at = elapsed.as_millis() % period_ms;
                for (handle, delay) in frames {
                    if at < delay.as_millis() {
                        return handle;
                    }
                    at -= delay.as_millis();
                }
                &frames[frames.len() - 1].0
            }
        }
    }

    #[must_use]
    pub fn is_animated(&self) -> bool {
        matches!(self, Self::Animated { .. })
    }

    /// The SVG handle, for a picture loaded from an SVG.
    #[must_use]
    pub fn svg(&self) -> Option<&svg::Handle> {
        match self {
            Self::Svg(handle) => Some(handle),
            Self::Still(_) | Self::Animated { .. } => None,
        }
    }

    /// Bytes of pixels the handles hold.
    fn byte_size(&self) -> usize {
        let size = |handle: &Handle| match handle {
            Handle::Rgba { pixels, .. } => pixels.len(),
            _ => 0,
        };
        match self {
            Self::Still(handle) => size(handle),
            Self::Animated { frames, .. } => frames.iter().map(|(h, _)| size(h)).sum(),
            Self::Svg(handle) => match handle.data() {
                iced::advanced::svg::Data::Bytes(bytes) => bytes.len(),
                iced::advanced::svg::Data::Path(_) => 0,
            },
        }
    }
}

/// The shortest time a frame is shown. Browsers (and so the Electron app) show a frame
/// whose delay is 10 ms or less for 100 ms instead; the decoder applies that rule, and
/// this floor only keeps a zero delay from spinning the clock.
pub const MIN_FRAME_DELAY: Duration = Duration::from_millis(20);

/// Identity of a load when it started. Unlike the last-use stamp, it does not
/// change while a picture is requested again in subsequent frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadId(u64);

/// Result of one load, fed back to [`Images::update`].
#[derive(Clone, Debug)]
pub enum Message {
    Loaded {
        url: Url,
        load_id: LoadId,
        result: Result<Picture, ImageError>,
    },
    /// A cosmetics font asked for with [`Images::request_restricted`]. [`Images`] keeps only
    /// that it arrived (so it is not fetched again) or failed (retried as images are); the
    /// bytes are for the font registry, which the application hands them to.
    FontLoaded {
        url: Url,
        load_id: LoadId,
        result: Result<FontBytes, ImageError>,
    },
}

/// Retries a cycle before the cooldown (`IMAGE_RETRY_ATTEMPT_LIMIT`, `ImageCacheUtils.ts:38`).
pub const RETRY_ATTEMPT_LIMIT: u32 = 2;
/// The first retry delay, before its growth (`IMAGE_RETRY_INITIAL_DELAY_MS`).
pub const RETRY_INITIAL_DELAY: Duration = Duration::from_secs(1);
/// The longest retry delay within a cycle (`IMAGE_RETRY_MAX_DELAY_MS`).
pub const RETRY_MAX_DELAY: Duration = Duration::from_secs(10);
/// The cooldown after the first failed cycle (`IMAGE_FAILURE_INITIAL_COOLDOWN_MS`).
pub const FAILURE_INITIAL_COOLDOWN: Duration = Duration::from_secs(2);
/// The longest cooldown between cycles (`IMAGE_FAILURE_COOLDOWN_MS`).
pub const FAILURE_MAX_COOLDOWN: Duration = Duration::from_secs(60);
/// Window focus wakes failed images at most this often
/// (`IMAGE_RECOVERY_ATTENTION_WAKE_INTERVAL_MS`).
pub const FOCUS_WAKE_INTERVAL: Duration = Duration::from_secs(15);

/// The cooldown after failed cycle number `cycle`: `min(60 s, 2 s · 2^(cycle − 1))`
/// (`failureCooldownMs`, `ImageCacheUtils.ts:93-94`).
#[must_use]
pub fn failure_cooldown(cycle: u32) -> Duration {
    let doublings = cycle.saturating_sub(1).min(16);
    (FAILURE_INITIAL_COOLDOWN * (1u32 << doublings)).min(FAILURE_MAX_COOLDOWN)
}

/// Where a requested image is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageState {
    /// Never requested (or forgotten).
    Unknown,
    Loading,
    Ready,
    /// The last load failed; views show the fallback. The next [`Images::request`] at or after
    /// `retry_at` loads it again. `attempts` counts the retries spent in the current cycle
    /// (0 to [`RETRY_ATTEMPT_LIMIT`]; 0 after a whole cycle failed and `retry_at` ends its
    /// cooldown), `cycle` the cycles that failed since the image last loaded.
    Failed {
        attempts: u32,
        cycle: u32,
        retry_at: Instant,
    },
    /// Loaded, but larger than the whole budget, or refused for good by the loader
    /// ([`ImageError::refused`]): never shown, never retried.
    TooLarge,
}

/// The retry state of an image that has not loaded (`ImageCacheEntry`'s `failedAttempts`,
/// `failedCycles` and `retryDelayMs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Retry {
    attempts: u32,
    cycle: u32,
    delay: Duration,
}

impl Retry {
    const FRESH: Self = Self {
        attempts: 0,
        cycle: 0,
        delay: RETRY_INITIAL_DELAY,
    };

    /// After a failed load: the next retry of the cycle, or the cooldown once the cycle has
    /// spent its retries (`scheduleRetryOrFail`, `retryDelayForAttempt`, `failEntry`).
    fn failed(self, random: f64) -> (Self, Duration) {
        if self.attempts >= RETRY_ATTEMPT_LIMIT {
            let cycle = self.cycle.saturating_add(1);
            let next = Self {
                attempts: 0,
                cycle,
                delay: RETRY_INITIAL_DELAY,
            };
            return (next, failure_cooldown(cycle));
        }
        // `Math.random()` is in [0, 1); anything else an injected source returns is clamped
        // to what still makes a finite, non-negative delay.
        let random = if random.is_finite() {
            random.max(0.0)
        } else {
            0.0
        };
        let grown = self.delay.as_secs_f64() * (1.0 + 2.0 * random);
        let delay = Duration::from_secs_f64(grown.min(RETRY_MAX_DELAY.as_secs_f64()));
        let next = Self {
            attempts: self.attempts + 1,
            cycle: self.cycle,
            delay,
        };
        (next, delay)
    }
}

#[derive(Clone, Debug)]
enum Slot {
    Loading(Retry, LoadId),
    Ready(Picture),
    /// A font's bytes were delivered ([`Message::FontLoaded`]); they are not kept here.
    Delivered,
    Failed {
        retry: Retry,
        retry_at: Instant,
    },
    TooLarge,
}

#[derive(Clone, Debug)]
struct Entry {
    slot: Slot,
    /// When it was last requested ([`Images::request`] is how views say they show it).
    last_used: u64,
}

/// Default budget of the pixels [`Images`] keeps: 96 MiB.
pub const DEFAULT_MAX_BYTES: usize = 96 * 1024 * 1024;

/// The images the UI has asked for, by URL.
///
/// Each URL is loaded once while it is kept. A failed load is retried as the web app's
/// `ImageCacheUtils.ts` retries (Daily use spec §3.10): the views keep requesting the images
/// they show, and a request at or after the failure's `retry_at` loads it again; two retries
/// a cycle at `min(d + 2·d·random, 10 s)` from d = 1 s, then a cooldown of
/// `min(60 s, 2 s · 2^(cycle − 1))` before the next cycle. Every failure counts the same,
/// a 404 included (the original loads through an `<img>` and never sees a status). Window
/// focus ([`Images::wake_on_focus`]) makes every failed image due at once, at most once per
/// 15 s. [`Images::next_retry`] is when the shell should request the shown images again.
/// Loaded pixels are bounded by a byte budget: when a new image does not
/// fit, the images requested longest ago are dropped (and loaded again, from the loader's
/// cache, should they be requested again). An image the screen asks for now (since the last
/// [`Images::request_all`]) is never dropped: when what the screen shows does not fit, the
/// budget gives way rather than evicting pictures in view, which the next frame would ask
/// for again, evicting others, forever (#619). Without a loader ([`Images::default`])
/// nothing is ever loaded and every remote image shows its placeholder.
#[derive(Clone)]
pub struct Images {
    loader: Option<Arc<dyn ImageLoader>>,
    entries: HashMap<Url, Entry>,
    bytes: usize,
    max_bytes: usize,
    clock: u64,
    now: Arc<dyn Fn() -> Instant + Send + Sync>,
    random: Arc<dyn Fn() -> f64 + Send + Sync>,
    /// When window focus last woke the failed images (`lastAttentionWakeAt`).
    last_wake: Option<Instant>,
    /// The clock when the screen's current set of images was asked for
    /// ([`Images::request_all`]): entries used since are in view.
    in_view_since: u64,
    /// The URLs asked for as member banners (`RestrictedKind::NameplateStill`):
    /// [`Images::retain_still_banners`] drops those no longer wanted.
    still_banners: HashSet<Url>,
    /// The URLs asked for as banner animations (`RestrictedKind::NameplateAnimated`):
    /// [`Images::retain_animated_banners`] drops those no longer wanted.
    animated_banners: HashSet<Url>,
    /// Every URL asked for through [`Images::request_restricted`] and not forgotten since:
    /// an ordinary load never stands in for it, nor loads it (hostile-server review, nit 5).
    restricted: HashSet<Url>,
    /// The loader's mark of the URLs it forgot that this map has dropped too
    /// ([`Images::sync_forgotten`]).
    forgotten_seen: u64,
    /// The window's physical pixels per logical one ([`Images::set_density`], #213): the
    /// avatars, icons, banners and splashes of the media proxy are fetched (and kept) at it.
    density: f32,
}

impl Default for Images {
    fn default() -> Self {
        Self {
            loader: None,
            entries: HashMap::new(),
            bytes: 0,
            max_bytes: DEFAULT_MAX_BYTES,
            clock: 0,
            now: Arc::new(Instant::now),
            random: Arc::new(jitter),
            last_wake: None,
            // No set asked for yet: nothing is in view.
            in_view_since: u64::MAX,
            still_banners: HashSet::new(),
            animated_banners: HashSet::new(),
            restricted: HashSet::new(),
            forgotten_seen: 0,
            density: 1.0,
        }
    }
}

/// What a media proxy path asks for, by its kind: avatars and icons are snapped into the
/// server's icon range, banners and splashes into its wide range (`snapIconImageSize`,
/// `snapWideAssetImageSize`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EntityKind {
    Icon,
    Wide,
}

/// The kind of entity picture `url` is: `{media}/avatars|icons|banners|splashes|embed-splashes/{id}/{file}`
/// or `{media}/guilds/{guild}/users/{user}/avatars|banners/{file}` (`AvatarUtils.ts`).
fn entity_kind(url: &Url) -> Option<EntityKind> {
    let segments: Vec<&str> = url.path_segments()?.collect();
    let kind = |name: &str| match name {
        "avatars" | "icons" => Some(EntityKind::Icon),
        "banners" | "splashes" | "embed-splashes" => Some(EntityKind::Wide),
        _ => None,
    };
    match segments.as_slice() {
        [.., "guilds", _, "users", _, name, _] => match *name {
            "avatars" => Some(EntityKind::Icon),
            "banners" => Some(EntityKind::Wide),
            _ => None,
        },
        [.., name, _, _] => kind(name),
        _ => None,
    }
}

/// `url` as the web app asks for it at a device pixel ratio of `density` (#213): an entity
/// picture of the media proxy (avatar, icon, banner, splash) with a `size` asks for that
/// size times `density`, snapped up the ladder into the server's range for its kind
/// (`snapMediaProxyImageSize` multiplies by `devicePixelRatio`). `None` when it stays as it
/// is: another kind of URL, no `size`, a density of 1 or less, or the same size.
#[must_use]
pub fn at_density(url: &Url, density: f32) -> Option<Url> {
    if !density.is_finite() || density <= 1.0 {
        return None;
    }
    let kind = entity_kind(url)?;
    let size: u32 = url
        .query_pairs()
        .find(|(key, _)| key == "size")
        .and_then(|(_, value)| value.parse().ok())?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "image sizes are small; the product is clamped to u32"
    )]
    let target = (size as f32 * density).ceil().clamp(0.0, u32::MAX as f32) as u32;
    let snapped = u32::from(match kind {
        EntityKind::Icon => flaxative_core::media_urls::snap_icon_image_size(target),
        EntityKind::Wide => flaxative_core::media_urls::snap_wide_asset_image_size(target),
    });
    if snapped == size {
        return None;
    }
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(key, value)| {
            let value = if key == "size" {
                snapped.to_string()
            } else {
                value.into_owned()
            };
            (key.into_owned(), value)
        })
        .collect();
    let mut out = url.clone();
    out.query_pairs_mut().clear().extend_pairs(pairs);
    Some(out)
}

/// A number in [0, 1) for the retry jitter, as `Math.random()`. Not cryptographic: each
/// `RandomState` is seeded differently, which is all the spread of retries needs.
fn jitter() -> f64 {
    use std::hash::{BuildHasher, Hasher};
    let bits = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    // The top 53 bits, as the mantissa of a double in [0, 1).
    #[allow(clippy::cast_precision_loss)]
    let value = (bits >> 11) as f64 / (1u64 << 53) as f64;
    value
}

impl Images {
    /// Sets the window's physical pixels per logical one (the monitor's factor times the
    /// zoom, #213): the entity pictures asked for from now on are fetched at it
    /// ([`at_density`]), as the web app asks for them at its `devicePixelRatio`. Pictures
    /// fetched at another density stay until the budget drops them; the screen shows the
    /// new ones once they load.
    pub fn set_density(&mut self, density: f32) {
        self.density = if density.is_finite() && density > 0.0 {
            density
        } else {
            1.0
        };
    }

    /// The density pictures are fetched at ([`Images::set_density`]).
    #[must_use]
    pub fn density(&self) -> f32 {
        self.density
    }

    /// The key `url` is kept (and fetched) under: [`at_density`] for an ordinary load, the
    /// URL itself for a restricted one.
    fn key<'u>(&self, url: &'u Url) -> Cow<'u, Url> {
        if self.restricted.contains(url) {
            return Cow::Borrowed(url);
        }
        at_density(url, self.density).map_or(Cow::Borrowed(url), Cow::Owned)
    }

    /// The loader the pictures come from, for a download that goes through its allow-list
    /// ([`ImageLoader::download`], #1568); `None` without one.
    #[must_use]
    pub fn loader(&self) -> Option<Arc<dyn ImageLoader>> {
        self.loader.clone()
    }

    #[must_use]
    pub fn new(loader: Arc<dyn ImageLoader>) -> Self {
        Self::with_budget(loader, DEFAULT_MAX_BYTES)
    }

    /// Keeps at most `max_bytes` of loaded pixels.
    #[must_use]
    pub fn with_budget(loader: Arc<dyn ImageLoader>, max_bytes: usize) -> Self {
        Self {
            loader: Some(loader),
            max_bytes,
            ..Self::default()
        }
    }

    /// Reads the time from `now` instead of the system clock (tests).
    #[must_use]
    pub fn with_clock(mut self, now: impl Fn() -> Instant + Send + Sync + 'static) -> Self {
        self.now = Arc::new(now);
        self
    }

    /// Takes the retry jitter from `random` (a number in [0, 1), as `Math.random()`) instead
    /// of a random source (tests).
    #[must_use]
    pub fn with_random(mut self, random: impl Fn() -> f64 + Send + Sync + 'static) -> Self {
        self.random = Arc::new(random);
        self
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Marks `url` as in use; the retry state of the load to start, and the use stamp, unless
    /// it was requested before (and, after a failure, its retry is not yet due).
    fn due(&mut self, url: &Url) -> Option<(Retry, u64)> {
        let used = self.tick();
        match self.entries.get_mut(url) {
            Some(entry) => {
                entry.last_used = used;
                match entry.slot {
                    Slot::Failed { retry, retry_at } if retry_at <= (self.now)() => {
                        Some((retry, used))
                    }
                    _ => None,
                }
            }
            None => Some((Retry::FRESH, used)),
        }
    }

    /// Starts loading `url` unless it was requested before (or, after a failure, unless its
    /// retry is due), and marks it as in use. Map the task's message into the application's
    /// and return it from `update`.
    pub fn request(&mut self, url: &Url) -> Task<Message> {
        let url = &self.key(url).into_owned();
        if self.restricted.contains(url) {
            // Shown as the restricted load gives it, never loaded the ordinary way.
            let used = self.tick();
            if let Some(entry) = self.entries.get_mut(url) {
                entry.last_used = used;
            }
            return Task::none();
        }
        let Some((retry, used)) = self.due(url) else {
            return Task::none();
        };
        let Some(loader) = &self.loader else {
            return Task::none();
        };
        let future = loader.load_shared(url.clone());
        let load_id = self.begin_loading(url.clone(), retry, used);
        let url = url.clone();
        Task::perform(future, move |result| Message::Loaded {
            url: url.clone(),
            load_id,
            result: result.map(Picture::from_shared_loaded),
        })
    }

    /// The loader's check of the name `text` in `font` at the window scale `scale`
    /// ([`ImageLoader::check_font_text`]),
    /// answered as [`crate::cosmetic_fonts::Message::NameChecked`]: a refusal is final, any
    /// other failure (the loader's validations were busy) may be asked again. Without a loader
    /// the name fails at once.
    pub fn check_font_text(
        &self,
        font: FontBytes,
        text: String,
        scale: f32,
    ) -> Task<crate::cosmetic_fonts::Message> {
        let hash = font.hash;
        let scale_bits = scale.to_bits();
        let Some(loader) = &self.loader else {
            return Task::done(crate::cosmetic_fonts::Message::NameChecked {
                hash,
                name: text,
                scale_bits,
                ok: false,
                retry: false,
            });
        };
        let future = loader.check_font_text(font, text.clone(), scale);
        Task::perform(future, move |result| {
            crate::cosmetic_fonts::Message::NameChecked {
                hash,
                name: text.clone(),
                scale_bits,
                ok: result.is_ok(),
                retry: result.as_ref().is_err_and(|error| !error.is_refused()),
            }
        })
    }

    /// As [`Images::request`], through [`ImageLoader::load_restricted`]: a member banner or a
    /// game icon (kept and drawn as any other image, under the same budget and retries) or a
    /// member name font (delivered once as [`Message::FontLoaded`], not kept). Only the accounts'
    /// media hosts are fetched from; a URL elsewhere fails without a request.
    pub fn request_restricted(&mut self, url: &Url, kind: RestrictedKind) -> Task<Message> {
        if !self.restricted.contains(url) {
            // Loaded the ordinary way before (an embed naming the same URL): not reused.
            self.forget(url);
            self.restricted.insert(url.clone());
        }
        let Some((retry, used)) = self.due(url) else {
            return Task::none();
        };
        let Some(loader) = &self.loader else {
            return Task::none();
        };
        match kind {
            RestrictedKind::NameplateStill => {
                self.still_banners.insert(url.clone());
            }
            RestrictedKind::NameplateAnimated => {
                self.animated_banners.insert(url.clone());
            }
            RestrictedKind::Font | RestrictedKind::GameIcon | RestrictedKind::GameCover => {}
        }
        let future = loader.load_restricted_shared(url.clone(), kind);
        let load_id = self.begin_loading(url.clone(), retry, used);
        let url = url.clone();
        Task::perform(future, move |result| {
            let url = url.clone();
            match (kind.is_image(), result) {
                (true, Ok(RestrictedBytes::Image(image))) => Message::Loaded {
                    url,
                    load_id,
                    result: Ok(Picture::from_shared_loaded(image)),
                },
                (false, Ok(RestrictedBytes::Font(font))) => Message::FontLoaded {
                    url,
                    load_id,
                    result: Ok(font),
                },
                (true, Ok(RestrictedBytes::Font(_))) => Message::Loaded {
                    url,
                    load_id,
                    result: Err(ImageError("a font where an image was asked for".to_owned())),
                },
                (false, Ok(RestrictedBytes::Image(_))) => Message::FontLoaded {
                    url,
                    load_id,
                    result: Err(ImageError("an image where a font was asked for".to_owned())),
                },
                (true, Err(error)) => Message::Loaded {
                    url,
                    load_id,
                    result: Err(error),
                },
                (false, Err(error)) => Message::FontLoaded {
                    url,
                    load_id,
                    result: Err(error),
                },
            }
        })
    }

    /// Drops the member banners ([`RestrictedKind::NameplateStill`]) not in `wanted`, loaded
    /// or loading, so the decoded still banners are at most those the member list asks for
    /// now (member cosmetics spec §7: ≤ 40; review of PR #1482). The budget alone would keep
    /// every banner scrolled past until 96 MiB are full. A failed banner keeps its retry
    /// state, and one the screen asked for through the ordinary set since the last
    /// [`Images::request_all`] is kept: call this after that, before asking for the banners.
    pub fn retain_still_banners(&mut self, wanted: &[Url]) {
        let mut banners = std::mem::take(&mut self.still_banners);
        self.retain_banners(&mut banners, wanted);
        self.still_banners = banners;
    }

    /// Whether `url` is a banner animation asked for
    /// ([`RestrictedKind::NameplateAnimated`]) and not dropped since.
    #[must_use]
    pub fn is_animated_banner(&self, url: &Url) -> bool {
        self.animated_banners.contains(url)
    }

    /// As [`Images::retain_still_banners`], for the banner animations
    /// ([`RestrictedKind::NameplateAnimated`]): drops every one but `wanted` (member cosmetics
    /// spec §7: one animation at a time, and none once the pointer has left its row).
    pub fn retain_animated_banners(&mut self, wanted: Option<&Url>) {
        let wanted: Vec<Url> = wanted.cloned().into_iter().collect();
        let mut banners = std::mem::take(&mut self.animated_banners);
        self.retain_banners(&mut banners, &wanted);
        self.animated_banners = banners;
    }

    /// Drops the URLs of `tracked` not in `wanted`, loaded or loading, and forgets them in
    /// `tracked`, as [`Images::retain_still_banners`] does for the banners: a surface that
    /// keeps its own set (the soundboard's animations, #1525) frees its pictures once it no
    /// longer shows them, not when the budget fills. One the screen asked for through the
    /// ordinary set since the last [`Images::request_all`] is kept, so call this after that.
    pub fn retain_tracked(&mut self, tracked: &mut HashSet<Url>, wanted: &[Url]) {
        self.retain_banners(tracked, wanted);
    }

    /// Drops the URLs of `banners` not in `wanted` (see [`Images::retain_still_banners`]).
    fn retain_banners(&mut self, banners: &mut HashSet<Url>, wanted: &[Url]) {
        let in_view_since = self.in_view_since;
        let drop: Vec<Url> = banners
            .iter()
            .filter(|url| !wanted.contains(url))
            .cloned()
            .collect();
        for url in drop {
            match self.entries.get(self.key(&url).as_ref()) {
                None => {
                    banners.remove(&url);
                }
                Some(entry) if entry.last_used >= in_view_since => {}
                Some(Entry {
                    slot: Slot::Ready(_) | Slot::Loading(..),
                    ..
                }) => {
                    banners.remove(&url);
                    self.forget(&url);
                }
                Some(_) => {}
            }
        }
    }

    /// How many member banners ([`RestrictedKind::NameplateStill`]) are decoded and held.
    #[must_use]
    pub fn still_banners_decoded(&self) -> usize {
        self.still_banners
            .iter()
            .filter(|url| self.picture(url).is_some())
            .count()
    }

    /// Asks for every image the screen shows now ([`Images::request`] for each): they
    /// replace the previous set as the images in view, which loads never evict.
    pub fn request_all<'a>(
        &mut self,
        urls: impl IntoIterator<Item = &'a Url>,
    ) -> Vec<Task<Message>> {
        self.in_view_since = self.clock + 1;
        urls.into_iter().map(|url| self.request(url)).collect()
    }

    /// Identity of the in-flight load for an exact fetched URL (not a density alias).
    /// Also used by synthetic loaders to correlate their manually delivered answers.
    #[doc(hidden)]
    #[must_use]
    pub fn loading_id(&self, url: &Url) -> Option<LoadId> {
        match self.entries.get(url).map(|entry| &entry.slot) {
            Some(Slot::Loading(_, id)) => Some(*id),
            _ => None,
        }
    }

    /// Whether this result still belongs to the one in-flight load for its exact URL.
    /// Check before shell side effects as well as before mutating the image map.
    #[must_use]
    pub(crate) fn accepts(&self, message: &Message) -> bool {
        let (url, load_id) = match message {
            Message::Loaded { url, load_id, .. } | Message::FontLoaded { url, load_id, .. } => {
                (url, load_id)
            }
        };
        self.loading_id(url) == Some(*load_id)
    }

    /// Records the outcome of a load.
    pub fn update(&mut self, message: Message) {
        // A forgotten/replaced load, or a duplicate result after completion, has no effect.
        if !self.accepts(&message) {
            return;
        }
        let (url, result) = match message {
            Message::Loaded { url, result, .. } => (url, result.map(Some)),
            Message::FontLoaded { url, result, .. } => (url, result.map(|_| None)),
        };
        match result {
            Ok(Some(picture)) => self.store(url, picture),
            Ok(None) => {
                if let Some(entry) = self.entries.get_mut(&url)
                    && matches!(entry.slot, Slot::Loading(..))
                {
                    entry.slot = Slot::Delivered;
                }
            }
            Err(error) if error.is_refused() => {
                if let Some(entry) = self.entries.get_mut(&url)
                    && matches!(entry.slot, Slot::Loading(..))
                {
                    // It can never succeed: not retried, as an image over the budget.
                    entry.slot = Slot::TooLarge;
                }
            }
            Err(_) => {
                let now = (self.now)();
                let random = (self.random)();
                if let Some(entry) = self.entries.get_mut(&url) {
                    // Only a load in flight fails; a stray result for anything else is old.
                    if let Slot::Loading(retry, _) = entry.slot {
                        let (retry, delay) = retry.failed(random);
                        entry.slot = Slot::Failed {
                            retry,
                            retry_at: now.checked_add(delay).unwrap_or(now),
                        };
                    }
                }
            }
        }
    }

    /// The window gained focus: every failed image becomes due at once, so the next request
    /// loads it again (`wakeRecoveriesOnAttention`, `ImageCacheUtils.ts:416-433`); loads in
    /// flight are left alone. At most once per [`FOCUS_WAKE_INTERVAL`]; returns whether it
    /// woke them.
    pub fn wake_on_focus(&mut self) -> bool {
        let now = (self.now)();
        if self
            .last_wake
            .is_some_and(|last| now.saturating_duration_since(last) < FOCUS_WAKE_INTERVAL)
        {
            return false;
        }
        self.last_wake = Some(now);
        for entry in self.entries.values_mut() {
            if let Slot::Failed { retry_at, .. } = &mut entry.slot {
                *retry_at = (*retry_at).min(now);
            }
        }
        true
    }

    /// The earliest moment a failed image becomes due, if one is still waiting. The shell
    /// requests the images it shows again then; those it no longer shows wait for their next
    /// request.
    #[must_use]
    pub fn next_retry(&self) -> Option<Instant> {
        let now = (self.now)();
        self.entries
            .values()
            .filter_map(|entry| match entry.slot {
                Slot::Failed { retry_at, .. } if retry_at > now => Some(retry_at),
                _ => None,
            })
            .min()
    }

    /// Records `url` as a restricted load that failed with `error`, as if
    /// [`Images::request_restricted`] had asked for it and the loader had answered so: failed
    /// and waiting for its retry, or refused for good when `error` is
    /// [`ImageError::refused`]. For tests and screenshots, whose `Images` has no loader (the
    /// counterpart of [`Images::insert`]); the shell never calls it.
    #[doc(hidden)]
    pub fn insert_failure(&mut self, url: Url, error: ImageError) {
        let now = self.tick();
        self.restricted.insert(url.clone());
        let load_id = self.begin_loading(url.clone(), Retry::FRESH, now);
        self.update(Message::Loaded {
            url,
            load_id,
            result: Err(error),
        });
    }

    /// Puts a loaded picture in, as a finished load would (tests and screenshots use it to
    /// show images without a loader).
    pub fn insert(&mut self, url: Url, image: LoadedImage) {
        let url = self.key(&url).into_owned();
        let now = self.tick();
        self.begin_loading(url.clone(), Retry::FRESH, now);
        self.store(url, Picture::from_loaded(image));
    }

    /// A new generation replaces the old slot. Ordinary requests only start when absent or
    /// due; the synthetic insert helpers can replace a Ready picture as well.
    fn begin_loading(&mut self, url: Url, retry: Retry, used: u64) -> LoadId {
        let load_id = LoadId(used);
        if let Some(Entry {
            slot: Slot::Ready(picture),
            ..
        }) = self.entries.insert(
            url,
            Entry {
                slot: Slot::Loading(retry, load_id),
                last_used: used,
            },
        ) {
            self.bytes = self.bytes.saturating_sub(picture.byte_size());
        }
        load_id
    }

    fn store(&mut self, url: Url, picture: Picture) {
        let size = picture.byte_size();
        if size > self.max_bytes {
            // Larger than the whole budget: shown never, and not worth loading again.
            if let Some(entry) = self.entries.get_mut(&url) {
                entry.slot = Slot::TooLarge;
            }
            return;
        }
        while self.bytes + size > self.max_bytes {
            let in_view_since = self.in_view_since;
            let oldest = self
                .entries
                .iter()
                .filter(|(key, entry)| {
                    **key != url
                        && matches!(entry.slot, Slot::Ready(_))
                        && entry.last_used < in_view_since
                })
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone());
            let Some(oldest) = oldest else { break };
            self.forget_key(&oldest);
        }
        let in_view = self
            .entries
            .get(&url)
            .is_some_and(|entry| entry.last_used >= self.in_view_since);
        if self.bytes + size > self.max_bytes && !in_view {
            // What is in view fills the budget and this one is no longer shown: drop it,
            // to be loaded again when it is.
            self.entries.remove(&url);
            return;
        }
        // Over the budget only for pictures in view.
        self.bytes += size;
        if let Some(entry) = self.entries.get_mut(&url) {
            entry.slot = Slot::Ready(picture);
        }
    }

    /// The raster image (its first frame), once loaded; `None` for an SVG ([`Images::svg`]).
    #[must_use]
    pub fn get(&self, url: &Url) -> Option<&Handle> {
        self.picture(url)
            .filter(|picture| picture.svg().is_none())
            .map(Picture::first)
    }

    /// The SVG image, once loaded: draw it with `iced::widget::svg(handle.clone())`.
    #[must_use]
    pub fn svg(&self, url: &Url) -> Option<&svg::Handle> {
        self.picture(url).and_then(Picture::svg)
    }

    /// The loaded picture.
    #[must_use]
    pub fn picture(&self, url: &Url) -> Option<&Picture> {
        match self
            .entries
            .get(self.key(url).as_ref())
            .map(|entry| &entry.slot)
        {
            Some(Slot::Ready(picture)) => Some(picture),
            _ => None,
        }
    }

    /// Whether a loaded animation is among the images.
    #[must_use]
    pub fn any_animated<'a>(&self, mut urls: impl Iterator<Item = &'a Url>) -> bool {
        urls.any(|url| self.picture(url).is_some_and(Picture::is_animated))
    }

    /// Whether [`Images::request_restricted`] of `url` would start a load now: never asked for
    /// that way (or forgotten), or failed and its retry is due. Not while it loads, once it
    /// loaded or was refused for good, nor before a failure's retry is due.
    #[must_use]
    pub fn is_due(&self, url: &Url) -> bool {
        if !self.restricted.contains(url) {
            return true;
        }
        match self.entries.get(url).map(|entry| &entry.slot) {
            None => true,
            Some(Slot::Failed { retry_at, .. }) => *retry_at <= (self.now)(),
            Some(_) => false,
        }
    }

    #[must_use]
    pub fn state(&self, url: &Url) -> ImageState {
        match self
            .entries
            .get(self.key(url).as_ref())
            .map(|entry| &entry.slot)
        {
            None => ImageState::Unknown,
            Some(Slot::Loading(..)) => ImageState::Loading,
            Some(Slot::Ready(_) | Slot::Delivered) => ImageState::Ready,
            Some(Slot::Failed { retry, retry_at }) => ImageState::Failed {
                attempts: retry.attempts,
                cycle: retry.cycle,
                retry_at: *retry_at,
            },
            Some(Slot::TooLarge) => ImageState::TooLarge,
        }
    }

    /// Bytes of loaded pixels held.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Drops every URL the loader forgot since this map last asked
    /// ([`ImageLoader::forgotten_since`]): a member's own banner that was replaced or removed
    /// (`Effect::ForgetMedia`) leaves the UI's pixels too. Called with each new snapshot.
    pub fn sync_forgotten(&mut self) {
        let Some(loader) = &self.loader else {
            return;
        };
        let forgotten = loader.forgotten_since(self.forgotten_seen);
        self.forgotten_seen = forgotten.mark;
        if forgotten.missed {
            // Which pictures went is unknown (more forgets than the loader keeps came
            // between two snapshots, #1522 item 5): every one goes; those still on screen
            // load again from the loader's tiers.
            let every: Vec<Url> = self
                .entries
                .keys()
                .chain(self.restricted.iter())
                .cloned()
                .collect();
            for url in every {
                self.forget_key(&url);
            }
            return;
        }
        for url in forgotten.urls {
            self.forget(&url);
        }
    }

    /// Drops what is known about `url`, so the next [`Images::request`] loads it again
    /// ([`Images::sync_forgotten`] does it for each URL of `Effect::ForgetMedia`).
    pub fn forget(&mut self, url: &Url) {
        let key = self.key(url).into_owned();
        self.restricted.remove(url);
        self.forget_key(&key);
    }

    /// Drops the entry kept under `key` (a key of the map, already at its density).
    fn forget_key(&mut self, key: &Url) {
        self.restricted.remove(key);
        if let Some(Entry {
            slot: Slot::Ready(picture),
            ..
        }) = self.entries.remove(key)
        {
            self.bytes = self.bytes.saturating_sub(picture.byte_size());
        }
    }
}

impl fmt::Debug for Images {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Images")
            .field("urls", &self.entries.len())
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[derive(Default)]
    struct CountingLoader(AtomicUsize);

    impl ImageLoader for CountingLoader {
        fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Box::pin(async { Ok(LoadedImage::Still(RgbaImage::new(1, 1))) })
        }
    }

    fn url(path: &str) -> Url {
        Url::parse(&format!("https://media.example/{path}")).expect("url")
    }

    fn loaded(images: &Images, url: &Url, result: Result<Picture, ImageError>) -> Message {
        Message::Loaded {
            url: url.clone(),
            load_id: images.loading_id(url).expect("load in flight"),
            result,
        }
    }

    fn handle() -> Picture {
        Picture::Still(Handle::from_rgba(1, 1, vec![0, 0, 0, 255]))
    }

    fn rgba(handle: &Handle) -> &[u8] {
        let Handle::Rgba { pixels, .. } = handle else {
            panic!("expected an RGBA handle");
        };
        pixels
    }

    #[test]
    fn shared_picture_handle_uses_the_loaded_pixels_without_copying() {
        let pixels = RgbaImage::from_raw(2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]).expect("pixels");
        let image = Arc::new(LoadedImage::Still(pixels));
        let picture = Picture::from_shared_loaded(Arc::clone(&image));

        let source = image.first().expect("a still").as_raw();
        assert_eq!(rgba(picture.first()).as_ptr(), source.as_ptr());
        assert_eq!(rgba(picture.first()), source.as_slice());
    }

    #[test]
    fn each_shared_animation_frame_uses_its_own_loaded_pixels() {
        let image = Arc::new(animation(&[5, 40, 100]));
        let shared = Picture::from_shared_loaded(Arc::clone(&image));
        let copied = Picture::from_loaded(image.as_ref().clone());
        assert_eq!(shared.byte_size(), copied.byte_size());

        let LoadedImage::Animated(sources) = image.as_ref() else {
            panic!("expected an animation");
        };
        let (
            Picture::Animated { frames, period },
            Picture::Animated {
                period: copied_period,
                ..
            },
        ) = (&shared, &copied)
        else {
            panic!("expected animated pictures");
        };
        assert_eq!(period, copied_period);
        assert_eq!(*period, Duration::from_millis(160));
        assert_eq!(frames.len(), sources.len());
        for ((handle, _), source) in frames.iter().zip(sources) {
            assert_eq!(rgba(handle).as_ptr(), source.image.as_raw().as_ptr());
        }
    }

    /// Loads `image` at `url` as a shared picture; the returned `Weak` counts what keeps its
    /// pixels alive.
    fn store_shared(
        images: &mut Images,
        url: &Url,
        image: LoadedImage,
    ) -> std::sync::Weak<LoadedImage> {
        let image = Arc::new(image);
        let owner = Arc::downgrade(&image);
        let _ = images.request(url);
        images.update(loaded(images, url, Ok(Picture::from_shared_loaded(image))));
        owner
    }

    #[test]
    fn evicting_or_forgetting_a_shared_picture_frees_its_pixels() {
        // Room for one 400-byte image.
        let mut images = Images::with_budget(Arc::new(CountingLoader::default()), 500);
        let (a, b) = (url("a"), url("b"));
        let first = store_shared(&mut images, &a, still(10));
        assert_eq!((images.bytes(), first.strong_count()), (400, 1));

        let second = store_shared(&mut images, &b, still(10));
        assert_eq!(images.state(&a), ImageState::Unknown);
        assert_eq!(first.strong_count(), 0, "evicted");
        assert_eq!((images.bytes(), second.strong_count()), (400, 1));

        images.forget(&b);
        assert_eq!((images.bytes(), second.strong_count()), (0, 0));
    }

    #[test]
    fn a_frame_still_in_use_outlives_its_forgotten_animation() {
        let mut images = Images::new(Arc::new(CountingLoader::default()));
        let a = url("a");
        let owner = store_shared(&mut images, &a, animation(&[40, 40, 40]));
        assert_eq!(owner.strong_count(), 3, "one per frame");
        let frame = images
            .picture(&a)
            .expect("loaded")
            .frame_at(Duration::from_millis(50))
            .clone();

        images.forget(&a);
        assert_eq!(rgba(&frame)[..4], [1, 0, 0, 255]);
        drop(frame);
        assert_eq!(owner.strong_count(), 0);
    }

    #[test]
    fn each_url_is_loaded_once() {
        let loader = Arc::new(CountingLoader::default());
        let mut images = Images::new(loader.clone());
        let a = url("a.webp");

        assert_eq!(images.state(&a), ImageState::Unknown);
        let _ = images.request(&a);
        assert_eq!(images.state(&a), ImageState::Loading);
        let _ = images.request(&a);
        assert_eq!(loader.0.load(Ordering::Relaxed), 1);

        images.update(loaded(&images, &a, Ok(handle())));
        assert_eq!(images.state(&a), ImageState::Ready);
        assert!(images.get(&a).is_some());
        let _ = images.request(&a);
        assert_eq!(loader.0.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn failure_waits_for_its_retry_unless_forgotten() {
        let loader = Arc::new(CountingLoader::default());
        let mut images = Images::new(loader.clone());
        let a = url("a.webp");

        let _ = images.request(&a);
        images.update(loaded(&images, &a, Err(ImageError("404".to_owned()))));
        assert!(matches!(
            images.state(&a),
            ImageState::Failed {
                attempts: 1,
                cycle: 0,
                ..
            }
        ));
        assert!(images.get(&a).is_none());
        let _ = images.request(&a);
        assert_eq!(loader.0.load(Ordering::Relaxed), 1);

        images.forget(&a);
        let _ = images.request(&a);
        assert_eq!(loader.0.load(Ordering::Relaxed), 2);
    }

    /// A loader that forgot some URLs (`ImageLoader::forget`, personal name banners Task 6).
    #[derive(Default)]
    struct ForgettingLoader(std::sync::Mutex<Vec<Url>>);

    impl ImageLoader for ForgettingLoader {
        fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
            Box::pin(async { Ok(LoadedImage::Still(RgbaImage::new(1, 1))) })
        }

        fn forget(&self, url: &Url) {
            self.0.lock().expect("forgotten").push(url.clone());
        }

        fn forgotten_since(&self, seen: u64) -> ForgottenSince {
            let forgotten = self.0.lock().expect("forgotten");
            let start = usize::try_from(seen)
                .unwrap_or(usize::MAX)
                .min(forgotten.len());
            ForgottenSince {
                mark: forgotten.len() as u64,
                urls: forgotten[start..].to_vec(),
                missed: false,
            }
        }
    }

    #[test]
    fn sync_forgotten_drops_what_the_loader_forgot_once() {
        let loader = Arc::new(ForgettingLoader::default());
        let mut images = Images::new(loader.clone());
        let a = url("a.webp");
        let b = url("b.webp");
        for each in [&a, &b] {
            let _ = images.request(each);
            images.update(loaded(&images, each, Ok(handle())));
        }
        images.sync_forgotten();
        assert_eq!(images.state(&a), ImageState::Ready, "nothing forgotten yet");
        loader.forget(&a);
        images.sync_forgotten();
        assert_eq!(images.state(&a), ImageState::Unknown);
        assert_eq!(images.state(&b), ImageState::Ready);
        // Loaded again afterwards, it is not dropped by the same forget twice.
        let _ = images.request(&a);
        images.update(loaded(&images, &a, Ok(handle())));
        images.sync_forgotten();
        assert_eq!(images.state(&a), ImageState::Ready);
    }

    /// A loader that forgot more than it keeps since the map last asked.
    struct MissingLoader;

    impl ImageLoader for MissingLoader {
        fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
            Box::pin(async { Ok(LoadedImage::Still(RgbaImage::new(1, 1))) })
        }

        fn forgotten_since(&self, seen: u64) -> ForgottenSince {
            ForgottenSince {
                mark: seen + 300,
                urls: Vec::new(),
                missed: true,
            }
        }
    }

    /// #1522 item 5: forgets the loader no longer keeps were missed, so which pictures went is
    /// unknown: every picture the map holds goes (they load again from the cache's tiers).
    #[test]
    fn sync_forgotten_drops_everything_after_a_miss() {
        let mut images = Images::new(Arc::new(MissingLoader));
        let a = url("a.webp");
        let b = url("b.webp");
        for each in [&a, &b] {
            let _ = images.request(each);
            images.update(loaded(&images, each, Ok(handle())));
            assert_eq!(images.state(each), ImageState::Ready);
        }
        images.sync_forgotten();
        assert_eq!(images.state(&a), ImageState::Unknown);
        assert_eq!(images.state(&b), ImageState::Unknown);
        assert_eq!(images.bytes, 0);
    }

    #[test]
    fn result_for_a_forgotten_url_is_ignored() {
        let mut images = Images::new(Arc::new(CountingLoader::default()));
        let a = url("a.webp");

        let _ = images.request(&a);
        let late = loaded(&images, &a, Ok(handle()));
        images.forget(&a);
        images.update(late);
        assert_eq!(images.state(&a), ImageState::Unknown);
    }

    #[test]
    fn retired_media_load_cannot_replace_or_charge_a_new_generation() {
        for old_first in [true, false] {
            let loader = Arc::new(CountingLoader::default());
            let mut images = Images::new(loader.clone());
            let a = url("soundboard/animated.webp");
            let _ = images.request_all([&a]);
            let old = loaded(&images, &a, Ok(handle()));
            let mut tracked = HashSet::from([a.clone()]);
            let _ = images.request_all([]);
            images.retain_tracked(&mut tracked, &[]);
            assert_eq!(images.state(&a), ImageState::Unknown);

            let _ = images.request_all([&a]);
            let newer = Picture::from_loaded(still(2));
            let current = loaded(&images, &a, Ok(newer));
            let _ = images.request_all([&a]); // only last_used changes, not load identity
            assert_eq!(loader.0.load(Ordering::Relaxed), 2);
            assert!(!images.accepts(&old));
            assert!(images.accepts(&current));
            if old_first {
                images.update(old.clone());
                assert_eq!(images.state(&a), ImageState::Loading);
                assert_eq!(images.bytes(), 0);
            }
            images.update(current.clone());
            if !old_first {
                images.update(old);
            }
            images.update(current); // duplicate completion
            assert_eq!(images.state(&a), ImageState::Ready);
            assert_eq!(images.bytes(), 16);
            assert_eq!(images.picture(&a).expect("new picture").byte_size(), 16);
            images.forget(&a);
            assert_eq!(images.bytes(), 0);
        }
    }

    #[test]
    fn stale_failures_and_refusals_do_not_poison_a_retry() {
        let start = Instant::now();
        let clock = Arc::new(std::sync::Mutex::new(start));
        let read = clock.clone();
        let loader = Arc::new(CountingLoader::default());
        let mut images = Images::new(loader.clone())
            .with_clock(move || *read.lock().expect("clock"))
            .with_random(|| 0.0);
        let a = url("a.png");
        let _ = images.request(&a);
        let old_failure = loaded(&images, &a, Err(ImageError("503".to_owned())));
        let old_refusal = loaded(&images, &a, Err(ImageError::refused("too large")));
        images.update(old_failure.clone());
        let _ = images.request(&a);
        assert_eq!(loader.0.load(Ordering::Relaxed), 1);
        *clock.lock().expect("clock") = start + RETRY_INITIAL_DELAY;
        let _ = images.request(&a);
        assert_eq!(loader.0.load(Ordering::Relaxed), 2);
        assert!(!images.accepts(&old_failure));
        assert!(!images.accepts(&old_refusal));
        images.update(old_failure);
        images.update(old_refusal);
        assert_eq!(images.state(&a), ImageState::Loading);
        images.update(loaded(&images, &a, Ok(handle())));
        assert_eq!(images.state(&a), ImageState::Ready);
        assert_eq!(images.bytes(), 4);
    }

    #[test]
    fn restricted_load_does_not_accept_a_displaced_ordinary_result() {
        let mut images = Images::new(Arc::new(CountingLoader::default()));
        let a = url("nameplates/1/a.webp");
        let _ = images.request(&a);
        let ordinary = loaded(&images, &a, Ok(handle()));
        let _ = images.request_restricted(&a, RestrictedKind::NameplateStill);
        let restricted = loaded(&images, &a, Ok(Picture::from_loaded(still(2))));
        images.update(ordinary);
        assert_eq!(images.state(&a), ImageState::Loading);
        assert_eq!(images.bytes(), 0);
        images.update(restricted);
        assert_eq!(images.bytes(), 16);
    }

    #[test]
    fn stale_font_result_and_refusal_are_rejected_before_delivery() {
        let mut images = Images::new(Arc::new(CountingLoader::default()));
        let font = url("cosmetic-fonts/1/a.ttf");
        let _ = images.request_restricted(&font, RestrictedKind::Font);
        let load_id = images.loading_id(&font).expect("old load");
        let stale = Message::FontLoaded {
            url: font.clone(),
            load_id,
            result: Ok(FontBytes {
                bytes: Arc::from(&b"font"[..]),
                hash: [7; 32],
                metrics: test_metrics(),
            }),
        };
        let refusal = Message::FontLoaded {
            url: font.clone(),
            load_id,
            result: Err(ImageError::refused("invalid old font")),
        };
        images.forget(&font);
        let _ = images.request_restricted(&font, RestrictedKind::Font);
        assert!(!images.accepts(&stale));
        assert!(!images.accepts(&refusal));
        images.update(stale.clone());
        images.update(refusal);
        assert_eq!(images.state(&font), ImageState::Loading);
        let Message::FontLoaded { result, .. } = stale else {
            unreachable!()
        };
        let current = Message::FontLoaded {
            load_id: images.loading_id(&font).expect("new load"),
            url: font.clone(),
            result,
        };
        assert!(images.accepts(&current));
        images.update(current.clone());
        assert!(!images.accepts(&current));
        assert_eq!(images.state(&font), ImageState::Ready);
        assert_eq!(images.bytes(), 0);
    }

    #[test]
    fn load_identity_is_scoped_to_the_exact_fetched_url() {
        let mut images = Images::new(Arc::new(CountingLoader::default()));
        let low = url("avatars/1/a.webp?size=80");
        let different_host = Url::parse("https://other.invalid/avatars/1/a.webp?size=80")
            .expect("url");
        let _ = images.request(&low);
        let old = loaded(&images, &low, Ok(handle()));
        images.set_density(2.0);
        let high = at_density(&low, images.density()).expect("new density");
        let _ = images.request(&low);
        let current = loaded(&images, &high, Ok(handle()));
        let other_high = at_density(&different_host, images.density()).expect("other host");
        let _ = images.request(&different_host);
        let other = loaded(&images, &other_high, Ok(handle()));
        let Message::Loaded { load_id, result, .. } = old.clone() else {
            unreachable!()
        };
        let mismatched = Message::Loaded { url: high.clone(), load_id, result };
        assert!(!images.accepts(&mismatched));
        images.update(mismatched);
        assert!(images.accepts(&current));
        assert!(images.accepts(&other));
        images.update(old); // still-kept old-density entry may finish independently
        assert_eq!(images.state(&low), ImageState::Loading);
        images.update(current);
        images.update(other);
        assert_eq!(images.state(&low), ImageState::Ready);
        assert_eq!(images.state(&different_host), ImageState::Ready);
        assert_eq!(images.bytes(), 12);
    }

    #[test]
    fn replacing_a_synthetic_ready_picture_releases_only_its_cache_charge() {
        let mut images = Images::default();
        let a = url("a.png");
        images.insert(a.clone(), still(1));
        let held = images.get(&a).expect("first").clone();
        assert_eq!(images.bytes(), 4);
        images.insert(a.clone(), still(1));
        assert_eq!(images.bytes(), 4);
        images.insert(a.clone(), still(2));
        assert_eq!(images.bytes(), 16);
        assert_eq!(rgba(&held).len(), 4);
        images.forget(&a);
        assert_eq!(images.bytes(), 0);
        assert_eq!(rgba(&held).len(), 4);
    }

    fn still(edge: u32) -> LoadedImage {
        LoadedImage::Still(RgbaImage::new(edge, edge))
    }

    fn animation(delays_ms: &[u64]) -> LoadedImage {
        LoadedImage::Animated(
            delays_ms
                .iter()
                .zip(0u8..)
                .map(|(ms, n)| Frame {
                    // Distinct pixels, so each frame has a handle of its own.
                    image: RgbaImage::from_pixel(2, 2, image::Rgba([n, 0, 0, 255])),
                    delay: Duration::from_millis(*ms),
                })
                .collect(),
        )
    }

    #[test]
    fn loaded_pixels_stay_within_the_budget_dropping_the_least_recently_requested() {
        // 10 x 10 x 4 = 400 bytes an image; room for two.
        let mut images = Images::with_budget(Arc::new(CountingLoader::default()), 900);
        let (a, b, c) = (url("a"), url("b"), url("c"));
        images.insert(a.clone(), still(10));
        images.insert(b.clone(), still(10));
        assert_eq!(images.bytes(), 800);
        // `a` is shown again, so `b` is the one used longest ago.
        let _ = images.request(&a);
        images.insert(c.clone(), still(10));
        assert_eq!(images.bytes(), 800);
        assert_eq!(images.state(&a), ImageState::Ready);
        assert_eq!(images.state(&b), ImageState::Unknown);
        assert_eq!(images.state(&c), ImageState::Ready);
        // An image larger than the whole budget is never kept.
        let huge = url("huge");
        images.insert(huge.clone(), still(20));
        assert_eq!(images.state(&huge), ImageState::TooLarge);
        let _ = images.request(&huge);
        assert_eq!(images.state(&huge), ImageState::TooLarge);
        assert_eq!(images.bytes(), 800);
    }

    #[test]
    fn images_in_view_are_never_evicted_and_the_rest_gives_way() {
        // 400 bytes an image; room for two.
        let loader = Arc::new(CountingLoader::default());
        let mut images = Images::with_budget(loader.clone(), 900);
        let load = |images: &mut Images, url: &Url| {
            images.update(Message::Loaded {
                load_id: images.loading_id(url).expect("load in flight"),
                url: url.clone(),
                result: Ok(Picture::from_loaded(still(10))),
            });
        };
        let (a, b, c, d, e) = (url("a"), url("b"), url("c"), url("d"), url("e"));
        let _ = images.request_all([&a, &e]);
        load(&mut images, &a);
        // The screen now shows b, c and d, more than the budget holds.
        let _ = images.request_all([&b, &c, &d]);
        for url in [&b, &c, &d] {
            load(&mut images, url);
        }
        // a, out of view, gave way; none of those in view was dropped.
        assert_eq!(images.state(&a), ImageState::Unknown);
        for url in [&b, &c, &d] {
            assert_eq!(images.state(url), ImageState::Ready);
        }
        assert_eq!(images.bytes(), 1200);
        // A late load of e, no longer in view, does not fit: it is dropped, not kept.
        load(&mut images, &e);
        assert_eq!(images.state(&e), ImageState::Unknown);
        assert_eq!(images.bytes(), 1200);
        // Asking for the same screen again loads nothing.
        let loads = loader.0.load(Ordering::SeqCst);
        let _ = images.request_all([&b, &c, &d]);
        assert_eq!(loader.0.load(Ordering::SeqCst), loads);
        // Out of view, they give way again, and the budget holds.
        let _ = images.request_all([&a]);
        load(&mut images, &a);
        assert_eq!(images.state(&a), ImageState::Ready);
        assert!(images.bytes() <= 900);
    }

    #[test]
    fn without_a_loader_nothing_loads() {
        let mut images = Images::default();
        let _ = images.request(&url("a"));
        assert_eq!(images.state(&url("a")), ImageState::Unknown);
    }

    #[test]
    fn animation_frames_follow_their_delays_and_loop() {
        let picture = Picture::from_loaded(animation(&[100, 200, 300]));
        let Picture::Animated { frames, period } = &picture else {
            panic!("an animation");
        };
        assert_eq!(*period, Duration::from_millis(600));
        let at = |ms| picture.frame_at(Duration::from_millis(ms)).id();
        assert_eq!(at(0), frames[0].0.id());
        assert_eq!(at(99), frames[0].0.id());
        assert_eq!(at(100), frames[1].0.id());
        assert_eq!(at(299), frames[1].0.id());
        assert_eq!(at(300), frames[2].0.id());
        assert_eq!(at(599), frames[2].0.id());
        assert_eq!(at(600), frames[0].0.id());
        assert_eq!(at(600_150), at(150));
        assert_eq!(picture.first().id(), frames[0].0.id());
    }

    #[test]
    fn svg_sources_become_svg_handles_not_pixels() {
        let source: Arc<[u8]> = Arc::from(&b"<svg xmlns='http://www.w3.org/2000/svg'/>"[..]);
        let mut images = Images::with_budget(Arc::new(CountingLoader::default()), 1000);
        let emoji = url("emoji/1f600.svg");
        images.insert(emoji.clone(), LoadedImage::Svg(Arc::clone(&source)));
        assert_eq!(images.state(&emoji), ImageState::Ready);
        assert!(images.get(&emoji).is_none(), "an SVG has no raster handle");
        let handle = images.svg(&emoji).expect("an SVG handle");
        assert!(
            matches!(handle.data(), iced::advanced::svg::Data::Bytes(bytes) if **bytes == *source)
        );
        assert_eq!(images.bytes(), source.len());
        // Raster images have no SVG handle.
        let png = url("a.png");
        images.insert(png.clone(), still(2));
        assert!(images.svg(&png).is_none());
        assert!(images.get(&png).is_some());
    }

    #[test]
    fn default_restricted_load_is_unsupported() {
        let loader = CountingLoader::default();
        let result = iced::futures::executor::block_on(
            loader.load_restricted(url("nameplates/1/a.webp"), RestrictedKind::NameplateStill),
        );
        assert_eq!(result, Err(ImageError("unsupported".to_owned())));
        assert_eq!(
            loader.0.load(Ordering::Relaxed),
            0,
            "never an ordinary load"
        );
    }

    #[test]
    fn restricted_ui_requests_use_the_shared_loader_not_the_owned_or_plain_route() {
        #[derive(Default)]
        struct Shared(AtomicUsize);
        impl ImageLoader for Shared {
            fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
                panic!("restricted picture must not use the plain loader");
            }
            fn load_restricted(&self, _url: Url, _kind: RestrictedKind) -> BoxFuture<'static, Result<RestrictedBytes, ImageError>> {
                panic!("restricted UI picture must not request copied pixels");
            }
            fn load_restricted_shared(&self, _url: Url, kind: RestrictedKind) -> BoxFuture<'static, Result<SharedRestrictedBytes, ImageError>> {
                assert_eq!(kind, RestrictedKind::NameplateAnimated);
                self.0.fetch_add(1, Ordering::Relaxed);
                Box::pin(async { Ok(RestrictedBytes::Image(Arc::new(animation(&[40, 40])))) })
            }
        }
        let loader = Arc::new(Shared::default());
        let mut images = Images::new(loader.clone());
        let banner = url("nameplates/shared.webp");
        let _ = images.request_restricted(&banner, RestrictedKind::NameplateAnimated);
        let _ = images.request_restricted(&banner, RestrictedKind::NameplateAnimated);
        assert_eq!(loader.0.load(Ordering::Relaxed), 1, "one restricted request in flight");
        assert_eq!(images.state(&banner), ImageState::Loading);
    }

    #[test]
    fn restricted_requests_use_the_restricted_load_and_fonts_are_delivered_once() {
        #[derive(Default)]
        struct Restricted {
            plain: AtomicUsize,
            restricted: AtomicUsize,
        }
        impl ImageLoader for Restricted {
            fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
                self.plain.fetch_add(1, Ordering::Relaxed);
                Box::pin(async { Ok(LoadedImage::Still(RgbaImage::new(1, 1))) })
            }
            fn load_restricted(
                &self,
                _url: Url,
                _kind: RestrictedKind,
            ) -> BoxFuture<'static, Result<RestrictedBytes, ImageError>> {
                self.restricted.fetch_add(1, Ordering::Relaxed);
                Box::pin(async { Err(ImageError("pending".to_owned())) })
            }
        }
        let loader = Arc::new(Restricted::default());
        let mut images = Images::new(loader.clone());
        let banner = url("nameplates/1/a.webp");
        let font = url("cosmetic-fonts/2/b.ttf");
        let _ = images.request_restricted(&banner, RestrictedKind::NameplateStill);
        let _ = images.request_restricted(&font, RestrictedKind::Font);
        let _ = images.request_restricted(&font, RestrictedKind::Font);
        assert_eq!(loader.restricted.load(Ordering::Relaxed), 2);
        assert_eq!(loader.plain.load(Ordering::Relaxed), 0);

        // A banner is kept as any picture.
        images.update(loaded(&images, &banner, Ok(handle())));
        assert!(images.get(&banner).is_some());
        // A font is delivered, not kept, and not fetched again.
        let bytes = FontBytes {
            bytes: Arc::from(&b"font"[..]),
            hash: [7; 32],
            metrics: test_metrics(),
        };
        images.update(Message::FontLoaded {
            load_id: images.loading_id(&font).expect("load in flight"),
            url: font.clone(),
            result: Ok(bytes),
        });
        assert_eq!(images.state(&font), ImageState::Ready);
        assert!(images.picture(&font).is_none());
        let _ = images.request_restricted(&font, RestrictedKind::Font);
        assert_eq!(loader.restricted.load(Ordering::Relaxed), 2);

        // A failed font waits for its retry, as an image does.
        let other = url("cosmetic-fonts/3/c.ttf");
        let _ = images.request_restricted(&other, RestrictedKind::Font);
        images.update(Message::FontLoaded {
            load_id: images.loading_id(&other).expect("load in flight"),
            url: other.clone(),
            result: Err(ImageError("refused".to_owned())),
        });
        assert!(matches!(images.state(&other), ImageState::Failed { .. }));
    }

    /// `is_due` says whether a restricted request would start a load: the shell paces the
    /// name fonts with it (`media::fonts_to_request`), so a font on its way, delivered,
    /// refused or waiting for its retry is passed over.
    #[test]
    fn a_font_is_due_until_asked_and_again_when_its_retry_is() {
        let loader = Arc::new(CountingLoader::default());
        let start = Instant::now();
        let clock = Arc::new(std::sync::Mutex::new(start));
        let read = Arc::clone(&clock);
        let mut images = Images::new(loader).with_clock(move || {
            *read
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        });
        let font = url("cosmetic-fonts/2/a.ttf");
        assert!(images.is_due(&font), "never asked");
        let _ = images.request_restricted(&font, RestrictedKind::Font);
        assert!(!images.is_due(&font), "on its way");
        images.update(Message::FontLoaded {
            load_id: images.loading_id(&font).expect("load in flight"),
            url: font.clone(),
            result: Err(ImageError("503".to_owned())),
        });
        assert!(!images.is_due(&font), "its retry is not due yet");
        *clock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = start + Duration::from_secs(3600);
        assert!(images.is_due(&font), "its retry is due");
        let _ = images.request_restricted(&font, RestrictedKind::Font);
        images.update(Message::FontLoaded {
            load_id: images.loading_id(&font).expect("load in flight"),
            url: font.clone(),
            result: Ok(FontBytes {
                bytes: Arc::from(&b"font"[..]),
                hash: [7; 32],
                metrics: test_metrics(),
            }),
        });
        assert!(!images.is_due(&font), "delivered");
        let refused = url("cosmetic-fonts/3/b.ttf");
        let _ = images.request_restricted(&refused, RestrictedKind::Font);
        images.update(Message::FontLoaded {
            load_id: images.loading_id(&refused).expect("load in flight"),
            url: refused.clone(),
            result: Err(ImageError::refused("breaks the font rules")),
        });
        assert!(!images.is_due(&refused), "refused for good");
    }

    /// Hostile-server review, nit 8: a banner or font the loader refused for good (over its
    /// cap, not a banner, does not decode, breaks the font rules) is not fetched again on
    /// every retry cycle; any other failure is retried as before.
    #[test]
    fn a_final_refusal_is_never_retried() {
        let loader = Arc::new(CountingLoader::default());
        let mut images = Images::new(loader).with_clock(Instant::now);
        let banner = url("nameplates/1/huge.webp");
        let font = url("cosmetic-fonts/2/bad.ttf");
        let _ = images.request_restricted(&banner, RestrictedKind::NameplateStill);
        let _ = images.request_restricted(&font, RestrictedKind::Font);
        let refused = ImageError::refused("banner is larger than 640 x 128");
        assert!(refused.is_refused());
        assert!(!ImageError("404".to_owned()).is_refused());
        images.update(loaded(&images, &banner, Err(refused.clone())));
        images.update(Message::FontLoaded {
            load_id: images.loading_id(&font).expect("load in flight"),
            url: font.clone(),
            result: Err(refused),
        });
        for url in [&banner, &font] {
            assert_eq!(images.state(url), ImageState::TooLarge, "{url}");
        }
        // Focus wakes failures, not refusals; nothing is due later either.
        assert!(images.wake_on_focus());
        assert_eq!(images.next_retry(), None);
        assert_eq!(images.state(&banner), ImageState::TooLarge);
    }

    /// Hostile-server review, nit 5: a picture loaded the ordinary way (an embed naming a
    /// banner's URL) does not stand in for the banner; once a URL is asked for as a restricted
    /// load, the ordinary path does not load it either.
    #[test]
    fn a_restricted_request_does_not_reuse_an_ordinary_load() {
        #[derive(Default)]
        struct Both {
            plain: AtomicUsize,
            restricted: AtomicUsize,
        }
        impl ImageLoader for Both {
            fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
                self.plain.fetch_add(1, Ordering::Relaxed);
                Box::pin(async { Ok(LoadedImage::Still(RgbaImage::new(1, 1))) })
            }
            fn load_restricted(
                &self,
                _url: Url,
                _kind: RestrictedKind,
            ) -> BoxFuture<'static, Result<RestrictedBytes, ImageError>> {
                self.restricted.fetch_add(1, Ordering::Relaxed);
                Box::pin(async { Err(ImageError("pending".to_owned())) })
            }
        }
        let loader = Arc::new(Both::default());
        let mut images = Images::new(loader.clone());
        let banner = url("nameplates/1/a.webp");
        let _ = images.request(&banner);
        images.update(loaded(&images, &banner, Ok(handle())));
        assert_eq!(images.state(&banner), ImageState::Ready);

        let _ = images.request_restricted(&banner, RestrictedKind::NameplateStill);
        assert_eq!(
            loader.restricted.load(Ordering::Relaxed),
            1,
            "loaded as a banner"
        );
        assert_eq!(images.state(&banner), ImageState::Loading);
        // The ordinary path no longer loads it.
        let _ = images.request(&banner);
        assert_eq!(loader.plain.load(Ordering::Relaxed), 1);
        // A banner asked for again is not loaded twice.
        let _ = images.request_restricted(&banner, RestrictedKind::NameplateStill);
        assert_eq!(loader.restricted.load(Ordering::Relaxed), 1);
    }

    fn test_metrics() -> FontMetrics {
        FontMetrics {
            family: "Cosmetics Sans".to_owned(),
            w_advance_16px: 12.0,
            x_height_ratio: 0.5,
        }
    }

    #[test]
    fn font_bytes_debug_shows_no_content() {
        let bytes = FontBytes {
            bytes: Arc::from(&b"secret-looking font body"[..]),
            hash: [0xab; 32],
            metrics: test_metrics(),
        };
        let text = format!("{bytes:?}");
        assert!(!text.contains("secret"), "{text}");
        assert!(text.contains("len: 24"), "{text}");
    }

    #[test]
    fn thumbhash_placeholders_decode_or_are_none() {
        // The web app's `thumbhash` package encoded a 40 x 24 gradient as this hash.
        let image = placeholder_from_thumbhash("4AcKPJpwd3eAeIiHiIdwcAf3iA==").expect("decodes");
        assert_eq!(image.dimensions(), (32, 18));
        for bad in ["", "AAAA", "%%%", "4AcK"] {
            assert_eq!(placeholder_from_thumbhash(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn degenerate_animations_are_safe() {
        // One frame is a still picture; none gives an empty one; zero delays still advance.
        assert!(!Picture::from_loaded(animation(&[50])).is_animated());
        assert!(!Picture::from_loaded(LoadedImage::Animated(Vec::new())).is_animated());
        let fast = Picture::from_loaded(animation(&[0, 0]));
        let Picture::Animated { period, .. } = &fast else {
            panic!("an animation");
        };
        assert_eq!(*period, MIN_FRAME_DELAY * 2);
        let _ = fast.frame_at(Duration::MAX);
    }

    /// Review of PR #1482: banners that are no longer wanted give their pixels back, so
    /// the decoded still banners are those asked for now, not every one ever scrolled past.
    #[test]
    fn banners_no_longer_wanted_are_dropped() {
        let loader = Arc::new(CountingLoader::default());
        let mut images = Images::new(loader);
        let a = url("nameplates/1/a.webp");
        let b = url("nameplates/2/b.webp");
        let c = url("nameplates/3/c.webp");
        let shared = url("avatars/4/d.webp");
        let _ = images.request_all([]);
        for banner in [&a, &b, &c] {
            let _ = images.request_restricted(banner, RestrictedKind::NameplateStill);
            images.update(loaded(&images, banner, Ok(handle())));
        }
        assert_eq!(images.still_banners_decoded(), 3);
        assert_eq!(images.bytes(), 3 * 4);

        // The next frame wants only `b`: `a` and `c` scrolled away.
        let _ = images.request_all([&shared]);
        images.retain_still_banners(std::slice::from_ref(&b));
        assert_eq!(images.state(&a), ImageState::Unknown);
        assert_eq!(images.state(&c), ImageState::Unknown);
        assert_eq!(images.state(&b), ImageState::Ready);
        assert_eq!(images.still_banners_decoded(), 1);
        assert_eq!(images.bytes(), 4);

        // A load in flight that is no longer wanted is not kept when it arrives.
        let _ = images.request_restricted(&a, RestrictedKind::NameplateStill);
        let late = loaded(&images, &a, Ok(handle()));
        let _ = images.request_all([]);
        images.retain_still_banners(&[]);
        images.update(late);
        assert_eq!(images.state(&a), ImageState::Unknown);
        assert_eq!(images.still_banners_decoded(), 0);

        // A failed banner keeps its retry state: scrolling back does not skip its backoff.
        let _ = images.request_restricted(&c, RestrictedKind::NameplateStill);
        images.update(loaded(&images, &c, Err(ImageError("404".to_owned()))));
        let _ = images.request_all([]);
        images.retain_still_banners(&[]);
        assert!(matches!(images.state(&c), ImageState::Failed { .. }));

        // A URL the screen shows through the ordinary set this frame is not dropped.
        let _ = images.request_restricted(&b, RestrictedKind::NameplateStill);
        images.update(loaded(&images, &b, Ok(handle())));
        let _ = images.request_all([&b]);
        images.retain_still_banners(&[]);
        assert_eq!(images.state(&b), ImageState::Ready);
    }
}

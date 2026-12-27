//! The video widget (Screen share spec §8.2): draws the latest frame of one [`FrameBus`] key.
//!
//! [`video`] reads the bus when it draws, never earlier, so a view built once keeps showing
//! new frames as they arrive. Reading the bus is the second sanctioned exception to "no I/O"
//! in `flaxative-ui` (`CLAUDE.md`): shared memory the runtime writes, never a file, socket or
//! device, and the only way frames reach a view.
//!
//! - **wgpu** (every machine with a GPU): an iced `shader` primitive. Each key has three
//!   `R8Unorm` textures (Y, U, V) that are written with `queue.write_texture` only when the
//!   key's generation on the bus has moved since the last upload, recreated when the frame
//!   size changes, and dropped once the key has left the bus. A WGSL fragment shader
//!   (`video.wgsl`) converts with BT.601 limited range exactly as libyuv does, with bilinear
//!   sampling.
//! - **tiny-skia** (no GPU): the frame is converted to RGBA by `flaxative-video`, downscaled to
//!   the size it is drawn at, and drawn as an image. The image is rebuilt only when the
//!   generation or the drawn size changes. Correct, slower, and only used without a GPU.
//!
//! [`Video::mirrored`] draws the frame flipped left to right (the own camera's tile and
//! preview, Camera spec §10.2): on wgpu the `uv` rectangle's left and right edges are
//! swapped ([`Placement::mirrored`]), on tiny-skia the image's rows are reversed. The frame
//! on the bus is never touched, so what is sent stays as captured.
//!
//! Either way the widget fills its bounds with `--voice-surface-0` first: that is the
//! letterbox of [`Fit::Contain`], and all there is to see while the key has no frame (or a
//! frame that is not valid: server data never panics the client).
//!
//! **Redraws.** A frame on the bus does not wake iced by itself. While its key has a frame,
//! the widget asks for the next redraw at most [`POLL`] after each one, so the window keeps
//! drawing at about the display's rate while video is on screen and stops as soon as no
//! widget shows a key that has a frame: an idle call does not spin. [`redraw_subscription`]
//! is the application-side signal: it emits once per window frame in which a watched key's
//! generation moved (spikes §4 says why the subscription alone cannot keep video moving).

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use flaxative_video::{FrameBus, FrameData, FrameError, VideoFrame, VideoKey, convert, scale};
use iced::advanced::image::{self as advanced_image, Renderer as _};
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, mouse};
use iced::widget::shader::{self, Shader, Viewport};
use iced::{Event, Length, Rectangle, Size, Subscription, wgpu, window};

use crate::Element;
use crate::screens::main::call::VOICE_SURFACE_0;
use crate::theme::Theme;

/// The longest the widget waits between two redraws while its key has a frame: a 60 Hz
/// display's frame time. New frames are shown on the first redraw after they arrive.
pub const POLL: Duration = Duration::from_micros(16_667);

/// How a frame is fitted into the widget's bounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Fit {
    /// The whole frame, as large as fits, centred; the rest is `--voice-surface-0`
    /// (the original's `object-fit: contain`).
    #[default]
    Contain,
    /// The bounds filled, the frame's overflow cropped equally on both sides
    /// (`object-fit: cover`).
    Cover,
}

/// Where a frame is drawn: the rectangle it covers in the widget, and the part of the frame
/// (in texture coordinates, 0 to 1) shown there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The area the frame covers, in the widget's coordinates. Empty when there is nothing to
    /// draw (an empty frame or empty bounds).
    pub dest: Rectangle,
    /// The part of the frame shown in `dest`: all of it for [`Fit::Contain`], the middle for
    /// [`Fit::Cover`].
    pub uv: Rectangle,
}

impl Placement {
    /// The same placement showing the frame flipped left to right: `dest` unchanged, the
    /// `uv` rectangle's left and right edges swapped (its width negative). What a mirror
    /// shows: the own camera's tile and preview (Camera spec §10.2). Twice is the original.
    #[must_use]
    pub fn mirrored(self) -> Placement {
        Placement {
            dest: self.dest,
            uv: Rectangle {
                x: self.uv.x + self.uv.width,
                width: -self.uv.width,
                ..self.uv
            },
        }
    }
}

const FULL: Rectangle = Rectangle {
    x: 0.0,
    y: 0.0,
    width: 1.0,
    height: 1.0,
};

/// Where a `frame` (width, height in pixels) goes in `bounds` with `fit`. Edges of a
/// letterboxed frame are on whole logical pixels.
#[must_use]
pub fn placement(frame: (u32, u32), bounds: Rectangle, fit: Fit) -> Placement {
    // Frame sizes are far below 2^24, where `f32` stops being exact.
    #[expect(clippy::cast_precision_loss, reason = "frame sizes are small integers")]
    let (fw, fh) = (frame.0 as f32, frame.1 as f32);
    if fw <= 0.0 || fh <= 0.0 || bounds.width <= 0.0 || bounds.height <= 0.0 {
        return Placement {
            dest: Rectangle::new(bounds.position(), Size::ZERO),
            uv: FULL,
        };
    }
    match fit {
        Fit::Contain => {
            let scale = (bounds.width / fw).min(bounds.height / fh);
            let (w, h) = (
                (fw * scale).min(bounds.width),
                (fh * scale).min(bounds.height),
            );
            let x0 = (bounds.x + (bounds.width - w) / 2.0).round();
            let y0 = (bounds.y + (bounds.height - h) / 2.0).round();
            let x1 = (bounds.x + (bounds.width + w) / 2.0).round();
            let y1 = (bounds.y + (bounds.height + h) / 2.0).round();
            Placement {
                dest: Rectangle {
                    x: x0,
                    y: y0,
                    width: x1 - x0,
                    height: y1 - y0,
                },
                uv: FULL,
            }
        }
        Fit::Cover => {
            let scale = (bounds.width / fw).max(bounds.height / fh);
            let (u, v) = (
                (bounds.width / scale / fw).min(1.0),
                (bounds.height / scale / fh).min(1.0),
            );
            Placement {
                dest: bounds,
                uv: Rectangle {
                    x: (1.0 - u) / 2.0,
                    y: (1.0 - v) / 2.0,
                    width: u,
                    height: v,
                },
            }
        }
    }
}

/// Draws the latest frame of `key` on `bus`, fitted with `fit`, filling the space it is
/// given (`Length::Fill` both ways; size it with a container). The widget keeps its own
/// handle on the bus (a `FrameBus` is shared), so the element does not borrow `bus`.
/// [`Video::mirrored`] flips the picture left to right on screen.
#[must_use]
pub fn video(bus: &FrameBus, key: VideoKey, fit: Fit) -> Video {
    Video {
        bus: bus.clone(),
        key,
        fit,
        mirrored: false,
    }
}

/// How many times a frame of `key` was uploaded for drawing (textures written on wgpu, an
/// image built on tiny-skia), in this process. For tests: a frame is uploaded once per
/// generation, however often it is drawn.
#[must_use]
pub fn upload_count(key: &VideoKey) -> u64 {
    UPLOADS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(key)
        .copied()
        .unwrap_or(0)
}

static UPLOADS: LazyLock<Mutex<HashMap<VideoKey, u64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn count_upload(key: &VideoKey) {
    *UPLOADS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(key.clone())
        .or_insert(0) += 1;
}

/// Emits `()` in each window frame in which the generation of one of `keys` on `bus` moved
/// (a new frame, or the key left the bus), and never otherwise: the application maps it to
/// a message when a view must react to new frames. With no keys it is
/// [`Subscription::none`].
///
/// Its identity is the set of keys, so the same keys from one `subscription()` call to the
/// next keep the running subscription (and what it has seen).
pub fn redraw_subscription(
    bus: &FrameBus,
    keys: impl IntoIterator<Item = VideoKey>,
) -> Subscription<()> {
    let watch = Watch::new(bus, keys);
    if watch.keys.is_empty() {
        return Subscription::none();
    }
    window::frames()
        .with(watch)
        .filter_map(|(watch, _at)| watch.moved().then_some(()))
}

/// The generations of some keys of a bus as last seen: what [`redraw_subscription`] checks
/// in every window frame. `Clone` shares what has been seen.
#[derive(Clone)]
pub struct Watch {
    bus: FrameBus,
    keys: Arc<[VideoKey]>,
    seen: Arc<Mutex<HashMap<VideoKey, u64>>>,
}

impl Watch {
    /// Watches `keys` (in any order, duplicates ignored) on `bus`; nothing seen yet.
    pub fn new(bus: &FrameBus, keys: impl IntoIterator<Item = VideoKey>) -> Self {
        let mut keys: Vec<VideoKey> = keys.into_iter().collect();
        keys.sort();
        keys.dedup();
        Watch {
            bus: bus.clone(),
            keys: keys.into(),
            seen: Arc::default(),
        }
    }

    /// Whether a key's generation moved since the last call (or, on the first call, whether a
    /// key has a frame), and remembers the generations.
    #[must_use]
    pub fn moved(&self) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let mut moved = false;
        for key in self.keys.iter() {
            let now = self.bus.generation(key);
            let before = match now {
                Some(generation) => seen.insert(key.clone(), generation),
                None => seen.remove(key),
            };
            moved |= before != now;
        }
        moved
    }
}

impl Hash for Watch {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.keys.hash(state);
    }
}

impl fmt::Debug for Watch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Watch").field("keys", &self.keys).finish()
    }
}

/// A generation watcher that wakes an otherwise idle window without asking the renderer to
/// draw just to poll. Only a new/removed frame makes a message. A single pending wake is
/// sufficient because the renderer always reads the latest frame from the bus.
#[derive(Clone, Hash)]
struct PolledWatch {
    watch: Watch,
    interval: Duration,
}

impl PolledWatch {
    fn queue_change(
        &self,
        sender: &mut iced::futures::channel::mpsc::Sender<()>,
        pending: &mut bool,
    ) -> bool {
        if sender.is_closed() {
            return false;
        }
        *pending |= self.watch.moved();
        if *pending {
            match sender.try_send(()) {
                Ok(()) => *pending = false,
                Err(error) if error.is_disconnected() => return false,
                // A wake is already on its way. Keep the dirty flag until the next poll
                // succeeds, so a change arriving as the receiver drains cannot be lost.
                Err(_) => {}
            }
        }
        true
    }
}

fn polled_frames(poll: &PolledWatch) -> impl iced::futures::Stream<Item = ()> + use<> {
    let poll = poll.clone();
    // The one sender's guaranteed slot, no extra queue. A stalled renderer cannot accumulate
    // thousands of frame messages. The thread ends when the subscription drops its receiver.
    let (mut sender, receiver) = iced::futures::channel::mpsc::channel(0);
    let _ = std::thread::Builder::new()
        .name("video-generation-watch".to_owned())
        .spawn(move || {
            let mut pending = false;
            while poll.queue_change(&mut sender, &mut pending) {
                std::thread::sleep(poll.interval);
            }
        });
    receiver
}

/// Polls the shared generation watcher on an independent, bounded timer rather than on
/// window frames. Useful for a wallpaper: a slow or stalled decoder must not keep redrawing
/// the entire window, but the next frame must still wake it. Other video widgets keep their
/// current frame scheduling.
pub(crate) fn polled_redraw_subscription(
    bus: &FrameBus,
    keys: impl IntoIterator<Item = VideoKey>,
    interval: Duration,
) -> Subscription<()> {
    let watch = Watch::new(bus, keys);
    if watch.keys.is_empty() {
        return Subscription::none();
    }
    Subscription::run_with(PolledWatch { watch, interval }, polled_frames)
}

#[cfg(test)]
mod polled_watch_tests {
    use super::*;
    use iced::futures::{FutureExt, StreamExt};

    #[test]
    fn polled_wallpaper_only_wakes_on_generation_and_never_loses_a_pending_change() {
        let bus = FrameBus::new();
        let poll = PolledWatch {
            watch: Watch::new(&bus, [VideoKey::Wallpaper]),
            interval: Duration::from_millis(33),
        };
        let (mut sender, mut receiver) = iced::futures::channel::mpsc::channel(0);
        let mut pending = false;
        let frame = |n| VideoFrame::i420(2, 2, 0, vec![n; 4], vec![128], vec![128]);
        assert!(poll.queue_change(&mut sender, &mut pending));
        assert!(receiver.next().now_or_never().is_none(), "no frame, no wake");
        bus.publish(VideoKey::Wallpaper, frame(1));
        assert!(poll.queue_change(&mut sender, &mut pending));
        assert_eq!(receiver.next().now_or_never(), Some(Some(())));
        for _ in 0..30 {
            assert!(poll.queue_change(&mut sender, &mut pending));
            assert!(receiver.next().now_or_never().is_none(), "a stalled frame must not redraw");
        }
        // A new frame while the previous wake is queued never accumulates a queue of frames.
        bus.publish(VideoKey::Wallpaper, frame(2));
        assert!(poll.queue_change(&mut sender, &mut pending));
        bus.publish(VideoKey::Wallpaper, frame(3));
        assert!(poll.queue_change(&mut sender, &mut pending));
        assert!(pending, "the full channel deferred the latest change");
        assert_eq!(receiver.next().now_or_never(), Some(Some(())));
        assert!(poll.queue_change(&mut sender, &mut pending));
        assert!(!pending);
        assert_eq!(receiver.next().now_or_never(), Some(Some(())));
        assert!(poll.queue_change(&mut sender, &mut pending));
        assert!(receiver.next().now_or_never().is_none());
        bus.remove(&VideoKey::Wallpaper);
        assert!(poll.queue_change(&mut sender, &mut pending));
        assert_eq!(receiver.next().now_or_never(), Some(Some(())), "remove clears the old picture");
        drop(receiver);
        assert!(!poll.queue_change(&mut sender, &mut pending), "hidden/closed subscription stops");
    }
}

// --- The widget -------------------------------------------------------------------------

/// The video widget of [`video`]; an [`Element`] through `into()`.
pub struct Video {
    bus: FrameBus,
    key: VideoKey,
    fit: Fit,
    mirrored: bool,
}

impl Video {
    /// Draws the frame flipped left to right (`transform: scaleX(-1)`): a display concern
    /// only, the frame on the bus and what is sent stay as captured (Camera spec §10.2).
    #[must_use]
    pub fn mirrored(mut self, mirrored: bool) -> Self {
        self.mirrored = mirrored;
        self
    }
}

impl<'a, M: 'a> From<Video> for Element<'a, M> {
    fn from(video: Video) -> Self {
        Element::new(video)
    }
}

/// What the widget keeps between frames: the software renderer's image of the last frame.
#[derive(Default)]
struct State {
    fallback: RefCell<Option<Cached>>,
}

struct Cached {
    generation: u64,
    size: (u32, u32),
    mirrored: bool,
    handle: advanced_image::Handle,
}

impl<M> Widget<M, Theme, iced::Renderer> for Video {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fill)
    }

    fn update(
        &mut self,
        _tree: &mut Tree,
        event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = event
            && self.bus.generation(&self.key).is_some()
        {
            shell.request_redraw_at(window::RedrawRequest::At(*now + POLL));
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                ..renderer::Quad::default()
            },
            VOICE_SURFACE_0,
        );
        let Some((generation, frame)) = self.bus.get(&self.key) else {
            return;
        };
        if frame.validate().is_err() {
            return;
        }
        let place = placement((frame.width, frame.height), bounds, self.fit);
        if place.dest.width < 1.0 || place.dest.height < 1.0 {
            return;
        }
        match renderer {
            iced::Renderer::Primary(_) => {
                let primitive = VideoPrimitive {
                    key: self.key.clone(),
                    bus: self.bus.clone(),
                    generation,
                    frame,
                    uv: if self.mirrored {
                        place.mirrored().uv
                    } else {
                        place.uv
                    },
                    effect: Effect::NONE,
                    view: AtomicUsize::new(NO_VIEW),
                };
                let program = Program(primitive);
                draw_primitive(renderer, theme, style, program, place.dest, viewport);
            }
            iced::Renderer::Secondary(_) => {
                let state = tree.state.downcast_ref::<State>();
                draw_fallback(
                    &self.key,
                    state,
                    renderer,
                    Drawn {
                        generation,
                        frame: &frame,
                        bounds,
                        place,
                        mirrored: self.mirrored,
                    },
                );
            }
        }
    }
}

// --- tiny-skia --------------------------------------------------------------------------

/// The whole frame's rectangle when `place` shows only part of it (cover): `place.dest`
/// grown by the cropped share, so that the visible part lands on `dest`.
fn whole_frame(place: Placement) -> Rectangle {
    let width = place.dest.width / place.uv.width;
    let height = place.dest.height / place.uv.height;
    Rectangle {
        x: place.dest.x - place.uv.x * width,
        y: place.dest.y - place.uv.y * height,
        width,
        height,
    }
}

/// `frame` as tightly packed RGBA of at most `max` pixels each way (aspect kept), each row
/// reversed when `mirrored`.
fn rgba_at(
    frame: &VideoFrame,
    max: (u32, u32),
    mirrored: bool,
) -> Result<(u32, u32, Vec<u8>), FrameError> {
    let small = scale::area_downscale(frame, max.0.max(2), max.1.max(2));
    let rgba = convert::to_rgba(&small)?;
    let FrameData::Rgba { data, stride } = &rgba.data else {
        return Err(FrameError::WrongFormat {
            expected: flaxative_video::PixelFormat::Rgba,
            found: rgba.format(),
        });
    };
    let row = rgba.width as usize * 4;
    let stride = *stride as usize;
    let mut pixels: Vec<u8> = if stride == row {
        data[..row * rgba.height as usize].to_vec()
    } else {
        data.chunks(stride)
            .take(rgba.height as usize)
            .flat_map(|line| &line[..row])
            .copied()
            .collect()
    };
    if mirrored && row > 0 {
        for line in pixels.chunks_exact_mut(row) {
            line.as_chunks_mut::<4>().0.reverse();
        }
    }
    Ok((rgba.width, rgba.height, pixels))
}

/// What one software draw shows: the frame, where, and whether flipped.
struct Drawn<'f> {
    generation: u64,
    frame: &'f VideoFrame,
    bounds: Rectangle,
    /// The placement before mirroring: a cover's crop is centred, so the flipped image
    /// covers the same rectangle.
    place: Placement,
    mirrored: bool,
}

fn draw_fallback(key: &VideoKey, state: &State, renderer: &mut iced::Renderer, drawn: Drawn<'_>) {
    let Drawn {
        generation,
        frame,
        bounds,
        place,
        mirrored,
    } = drawn;
    let target = whole_frame(place);
    // The drawn size in pixels, never larger than the frame (no upscaling on the CPU).
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "positive sizes of a widget, far below u32::MAX"
    )]
    let size = (
        (target.width.ceil() as u32).min(frame.width),
        (target.height.ceil() as u32).min(frame.height),
    );
    let mut cached = state.fallback.borrow_mut();
    let fresh = cached
        .as_ref()
        .is_some_and(|c| c.generation == generation && c.size == size && c.mirrored == mirrored);
    if !fresh {
        let Ok((width, height, pixels)) = rgba_at(frame, size, mirrored) else {
            *cached = None;
            return;
        };
        count_upload(key);
        *cached = Some(Cached {
            generation,
            size,
            mirrored,
            handle: advanced_image::Handle::from_rgba(width, height, pixels),
        });
    }
    let Some(cached) = cached.as_ref() else {
        return;
    };
    let image = advanced_image::Image::new(cached.handle.clone())
        .filter_method(advanced_image::FilterMethod::Linear);
    renderer.with_layer(bounds, |renderer| {
        renderer.draw_image(image, target, bounds);
    });
}

// --- wgpu -------------------------------------------------------------------------------

const NO_VIEW: usize = usize::MAX;

/// What a theme does to the video behind the client.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Effect {
    /// The blur's standard deviation, as a share of the frame's sides.
    pub blur: Size,
    pub brightness: f32,
    pub opacity: f32,
}

impl Effect {
    const NONE: Self = Self {
        blur: Size::ZERO,
        brightness: 1.0,
        opacity: 1.0,
    };
}

/// Whether `renderer` can show a video behind the client: only a GPU blurs it in time.
pub(crate) const fn draws_behind(renderer: &iced::Renderer) -> bool {
    matches!(renderer, iced::Renderer::Primary(_))
}

/// Draws the latest frame of `key` where and how `place` says for a frame of its size.
/// Without a GPU it draws nothing.
pub(crate) fn draw_behind(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    style: &renderer::Style,
    (bus, key): (&FrameBus, VideoKey),
    viewport: &Rectangle,
    place: impl FnOnce((u32, u32)) -> (Placement, Effect),
) {
    let Some((generation, frame)) = bus.get(&key) else {
        return;
    };
    if !draws_behind(renderer) || frame.validate().is_err() {
        return;
    }
    let (Placement { dest, uv }, effect) = place((frame.width, frame.height));
    if dest.width < 1.0 || dest.height < 1.0 {
        return;
    }
    let primitive = VideoPrimitive {
        key,
        bus: bus.clone(),
        generation,
        frame,
        uv,
        effect,
        view: AtomicUsize::new(NO_VIEW),
    };
    draw_primitive(renderer, theme, style, Program(primitive), dest, viewport);
}

/// The shader widget is the one public way to hand `iced_wgpu` a primitive: it is drawn here,
/// on `dest`.
pub(crate) fn draw_primitive(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    style: &renderer::Style,
    program: impl shader::Program<()>,
    dest: Rectangle,
    viewport: &Rectangle,
) {
    let shader = Shader::<(), _>::new(program)
        .width(Length::Fill)
        .height(Length::Fill);
    let shader: &dyn Widget<(), Theme, iced::Renderer> = &shader;
    let tree = Tree {
        tag: shader.tag(),
        state: shader.state(),
        children: Vec::new(),
    };
    let node = layout::Node::new(dest.size()).move_to(dest.position());
    let cursor = mouse::Cursor::Unavailable;
    let layout = Layout::new(&node);
    shader.draw(&tree, renderer, theme, style, layout, cursor, viewport);
}

/// One draw of one key: the frame to show if the textures are older, and the part of it.
struct VideoPrimitive {
    key: VideoKey,
    /// The bus the frame came from: the pipeline drops the key's textures once it is gone.
    bus: FrameBus,
    generation: u64,
    frame: VideoFrame,
    uv: Rectangle,
    effect: Effect,
    /// The pipeline's view slot this draw got in `prepare` ([`NO_VIEW`] when there is
    /// nothing to draw).
    view: AtomicUsize,
}

impl VideoPrimitive {
    fn blurs(&self) -> bool {
        self.effect.blur.width > 0.0 || self.effect.blur.height > 0.0
    }
}

impl fmt::Debug for VideoPrimitive {
    // Not the pixels.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VideoPrimitive")
            .field("key", &self.key)
            .field("generation", &self.generation)
            .field("size", &(self.frame.width, self.frame.height))
            .field("uv", &self.uv)
            .finish_non_exhaustive()
    }
}

impl Clone for VideoPrimitive {
    fn clone(&self) -> Self {
        VideoPrimitive {
            key: self.key.clone(),
            bus: self.bus.clone(),
            generation: self.generation,
            frame: self.frame.clone(),
            uv: self.uv,
            effect: self.effect,
            view: AtomicUsize::new(NO_VIEW),
        }
    }
}

/// The shader program that yields the primitive.
struct Program(VideoPrimitive);

impl<M> shader::Program<M> for Program {
    type State = ();
    type Primitive = VideoPrimitive;

    fn draw(&self, _state: &(), _cursor: mouse::Cursor, _bounds: Rectangle) -> VideoPrimitive {
        self.0.clone()
    }
}

/// The three planes of one key on the GPU.
struct Planes {
    generation: u64,
    /// Size of the Y plane (the frame as uploaded).
    size: (u32, u32),
    textures: [wgpu::Texture; 3],
    bind_group: wgpu::BindGroup,
    bus: FrameBus,
    blurred: Option<Blurred>,
}

/// A frame's planes as a theme blurs them.
struct Blurred {
    /// The frame they were made of.
    generation: u64,
    blur: Size,
    views: [wgpu::TextureView; 3],
    bind_group: wgpu::BindGroup,
}

/// The part of a frame one draw shows (`View` in the shader).
struct ViewSlot {
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

/// Shared by every video primitive of a renderer: the pipeline, the textures per key and the
/// per-draw uniforms.
struct VideoPipeline {
    pipeline: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    planes_layout: wgpu::BindGroupLayout,
    view_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    max_dimension: u32,
    keys: HashMap<VideoKey, Planes>,
    views: Vec<ViewSlot>,
    next_view: usize,
}

const VIEW_BYTES: u64 = 32;

impl shader::Pipeline for VideoPipeline {
    fn new(device: &wgpu::Device, _queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fluxer video"),
            source: wgpu::ShaderSource::Wgsl(include_str!("video.wgsl").into()),
        });
        let plane = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let planes_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fluxer video planes"),
            entries: &[
                plane(0),
                plane(1),
                plane(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let view_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fluxer video view"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(VIEW_BYTES),
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fluxer video"),
            bind_group_layouts: &[&planes_layout, &view_layout],
            push_constant_ranges: &[],
        });
        let drawing = |label, entry_point, targets: &[Option<wgpu::ColorTargetState>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..wgpu::PrimitiveState::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry_point),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets,
                }),
                multiview: None,
                cache: None,
            })
        };
        let entry_point = if format.is_srgb() {
            "fs_main_srgb"
        } else {
            "fs_main"
        };
        let window = wgpu::ColorTargetState {
            format,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        };
        let pipeline = drawing("fluxer video", entry_point, &[Some(window)]);
        let planes = [(); 3].map(|()| Some(wgpu::TextureFormat::R8Unorm.into()));
        let blur = drawing("fluxer video blur", "fs_blur", &planes);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("fluxer video"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        VideoPipeline {
            pipeline,
            blur,
            planes_layout,
            view_layout,
            sampler,
            max_dimension: device.limits().max_texture_dimension_2d,
            keys: HashMap::new(),
            views: Vec::new(),
            next_view: 0,
        }
    }

    fn trim(&mut self) {
        // End of a frame: the view slots are free again, and keys that left the bus lose
        // their textures.
        self.next_view = 0;
        self.keys
            .retain(|key, planes| planes.bus.generation(key).is_some());
    }
}

/// `frame` as I420 no larger than `max` pixels each way: what the textures take.
fn i420_within(frame: &VideoFrame, max: u32) -> Option<VideoFrame> {
    let frame = convert::to_i420(frame).ok()?;
    let frame = if frame.width > max || frame.height > max {
        scale::area_downscale(&frame, max, max)
    } else {
        frame
    };
    frame.validate().ok()?;
    Some(frame)
}

impl VideoPipeline {
    fn planes(&self, device: &wgpu::Device, size: (u32, u32), bus: &FrameBus) -> Planes {
        let chroma = (size.0.div_ceil(2), size.1.div_ceil(2));
        let written = wgpu::TextureUsages::COPY_DST;
        let textures = [
            plane(device, "fluxer video y", size, written),
            plane(device, "fluxer video u", chroma, written),
            plane(device, "fluxer video v", chroma, written),
        ];
        let views = textures
            .each_ref()
            .map(|t| t.create_view(&wgpu::TextureViewDescriptor::default()));
        Planes {
            generation: 0,
            size,
            bind_group: self.planes_group(device, &views),
            textures,
            bus: bus.clone(),
            blurred: None,
        }
    }

    fn planes_group(
        &self,
        device: &wgpu::Device,
        views: &[wgpu::TextureView; 3],
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fluxer video planes"),
            layout: &self.planes_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&views[0]),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&views[1]),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&views[2]),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    /// Blurs the planes of `key` as last uploaded, unless that is done: what is drawn again
    /// without a new frame costs no more than a sharp one.
    fn blur(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, key: &VideoKey, blur: Size) {
        let Some(planes) = self.keys.get(key) else {
            return;
        };
        let (generation, size) = (planes.generation, planes.size);
        let kept = planes.blurred.as_ref().filter(|kept| kept.blur == blur);
        if kept.is_some_and(|kept| kept.generation == generation) {
            return;
        }
        let slot = self.view_slot(device);
        let whole = Effect {
            blur,
            ..Effect::NONE
        };
        self.write_view(queue, slot, FULL, whole);
        let made = self
            .keys
            .get_mut(key)
            .and_then(|planes| planes.blurred.take())
            .filter(|kept| kept.blur == blur);
        let mut blurred = made.unwrap_or_else(|| {
            let size = blurred_size(size, blur);
            let views = [(); 3].map(|()| {
                let drawn = wgpu::TextureUsages::RENDER_ATTACHMENT;
                plane(device, "fluxer video blurred", size, drawn)
                    .create_view(&wgpu::TextureViewDescriptor::default())
            });
            Blurred {
                generation,
                blur,
                bind_group: self.planes_group(device, &views),
                views,
            }
        });
        blurred.generation = generation;
        let Some(planes) = self.keys.get_mut(key) else {
            return;
        };

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let targets = blurred.views.each_ref().map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fluxer video blur"),
            color_attachments: &targets,
            ..wgpu::RenderPassDescriptor::default()
        });
        pass.set_pipeline(&self.blur);
        pass.set_bind_group(0, &planes.bind_group, &[]);
        pass.set_bind_group(1, &self.views[slot].bind_group, &[]);
        pass.draw(0..4, 0..1);
        drop(pass);
        queue.submit([encoder.finish()]);
        planes.blurred = Some(blurred);
    }

    fn write_view(&self, queue: &wgpu::Queue, slot: usize, uv: Rectangle, effect: Effect) {
        let view = [
            uv.x,
            uv.y,
            uv.x + uv.width,
            uv.y + uv.height,
            effect.blur.width,
            effect.blur.height,
            effect.brightness,
            effect.opacity,
        ];
        let mut bytes = [0u8; VIEW_BYTES as usize];
        for (chunk, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(view) {
            *chunk = value.to_ne_bytes();
        }
        queue.write_buffer(&self.views[slot].buffer, 0, &bytes);
    }

    fn view_slot(&mut self, device: &wgpu::Device) -> usize {
        let index = self.next_view;
        self.next_view += 1;
        if index == self.views.len() {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("fluxer video view"),
                size: VIEW_BYTES,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("fluxer video view"),
                layout: &self.view_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                }],
            });
            self.views.push(ViewSlot { buffer, bind_group });
        }
        index
    }
}

/// A texture for one plane, to be read by the shader and filled as `filled` says.
fn plane(
    device: &wgpu::Device,
    label: &str,
    (width, height): (u32, u32),
    filled: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | filled,
        view_formats: &[],
    })
}

/// How large the blurred copy of a frame of `size` is: half as large each way where the blur
/// hides that.
fn blurred_size((width, height): (u32, u32), blur: Size) -> (u32, u32) {
    let half = |side: u32, blur: f32| {
        #[expect(clippy::cast_precision_loss, reason = "a frame's sides are small")]
        let pixels = side as f32 * blur;
        if pixels >= 2.0 {
            side.div_ceil(2)
        } else {
            side
        }
    };
    (half(width, blur.width), half(height, blur.height))
}

fn write_plane(queue: &wgpu::Queue, texture: &wgpu::Texture, data: &[u8], stride: u32) {
    let size = texture.size();
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(stride),
            rows_per_image: Some(size.height),
        },
        size,
    );
}

impl shader::Primitive for VideoPrimitive {
    type Pipeline = VideoPipeline;

    fn prepare(
        &self,
        pipeline: &mut VideoPipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _bounds: &Rectangle,
        _viewport: &Viewport,
    ) {
        let uploaded = pipeline.keys.get(&self.key).map(|planes| planes.generation);
        if uploaded != Some(self.generation) {
            let Some(frame) = i420_within(&self.frame, pipeline.max_dimension) else {
                return;
            };
            let FrameData::I420 { y, u, v, strides } = &frame.data else {
                return;
            };
            let size = (frame.width, frame.height);
            if pipeline
                .keys
                .get(&self.key)
                .is_none_or(|planes| planes.size != size)
            {
                let planes = pipeline.planes(device, size, &self.bus);
                pipeline.keys.insert(self.key.clone(), planes);
            }
            let Some(planes) = pipeline.keys.get_mut(&self.key) else {
                return;
            };
            for ((texture, data), stride) in planes.textures.iter().zip([y, u, v]).zip(strides) {
                write_plane(queue, texture, data, *stride);
            }
            planes.generation = self.generation;
            planes.bus = self.bus.clone();
            count_upload(&self.key);
        }
        if self.blurs() {
            pipeline.blur(device, queue, &self.key, self.effect.blur);
        }
        let index = pipeline.view_slot(device);
        pipeline.write_view(queue, index, self.uv, self.effect);
        self.view.store(index, Ordering::Release);
    }

    fn draw(&self, pipeline: &VideoPipeline, render_pass: &mut wgpu::RenderPass<'_>) -> bool {
        let index = self.view.load(Ordering::Acquire);
        let (Some(view), Some(planes)) = (pipeline.views.get(index), pipeline.keys.get(&self.key))
        else {
            return true;
        };
        let blurred = planes.blurred.as_ref().filter(|_| self.blurs());
        let shown = blurred.map_or(&planes.bind_group, |blurred| &blurred.bind_group);
        render_pass.set_pipeline(&pipeline.pipeline);
        render_pass.set_bind_group(0, shown, &[]);
        render_pass.set_bind_group(1, &view.bind_group, &[]);
        render_pass.draw(0..4, 0..1);
        true
    }
}

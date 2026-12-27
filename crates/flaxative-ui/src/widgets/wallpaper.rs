//! The pictures a CSS theme puts around the client: the wallpaper behind it (`body::before`) and
//! the texture over it (`body::after`).
//!
//! [`prepare`] turns a picture file into a [`Raster`], with the theme's blur and brightness
//! already in its pixels; it is slow and belongs off the UI thread. The wallpaper can also be a
//! video ([`is_video`]): its frames come from the [`FrameBus`] and are blurred on the GPU.
//! [`around`] draws both, placed as the theme worn says.

use ::image::{AnimationDecoder, ImageDecoder, codecs::gif::GifDecoder};
use flaxative_core::voice::SoundBytes;
use std::cell::Cell;
use std::io::Cursor;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

use ::image::imageops::{self, FilterType};
use ::image::{ImageReader, Limits, RgbaImage};
use flaxative_core::theme_css::{
    BackgroundSize, Blend, Content, Display, Filter, Image, Position, Pseudo, Repeat, States, Style,
};
use flaxative_video::{FrameBus, VideoKey};
use iced::advanced::image::{self as advanced_image, Renderer as _};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Renderer as _, Shell, Widget, layout, overlay, renderer};
use iced::widget::image::Handle;
use iced::{Event, Length, Point, Rectangle, Size, Vector, mouse, window};

use super::glass;
use super::texture::blend_over;
use super::video::{self, Effect, Placement};
use crate::Element;
use crate::theme::{Skin, Theme};

/// The largest file that is read for a layer, in bytes: a video of a minute or two.
pub const MAX_BYTES: usize = 100 << 20;
/// The largest of them that is decoded as a picture.
const MAX_STILL_BYTES: usize = 32 << 20;
const MAX_SIDE: u32 = 4096;
const MAX_ALLOC: u64 = 256 << 20;

/// The time between two frames drawn for a video, which rarely has more of them.
pub(crate) const MOVING: Duration = Duration::from_micros(33_333);

/// A covering picture is kept just large enough for a window of this size.
const COVERED: (u32, u32) = (1920, 1080);
/// A repeated picture smaller than this is repeated in its pixels, so that few are drawn.
const REPEATED_SIDE: u32 = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Wallpaper,
    Overlay,
}

impl Layer {
    /// From back to front, with the client between them.
    pub const ALL: [Self; 2] = [Self::Wallpaper, Self::Overlay];

    const fn pseudo(self) -> Pseudo {
        match self {
            Self::Wallpaper => Pseudo::Before,
            Self::Overlay => Pseudo::After,
        }
    }

    /// The style of the layer, when the theme shows a picture there.
    fn style(self, skin: &Skin) -> Option<&Style> {
        let body = flaxative_core::theme_css::Part::Body;
        let style = skin.compiled().pseudo(body, States::NONE, self.pseudo())?;
        let shown = matches!(style.background_image, Some(Image::Url(_)))
            && matches!(style.content, Some(Content::Text(_)))
            && style.display != Some(Display::None);
        shown.then_some(style)
    }

    /// A chosen wallpaper can also be used with a sheet that supplies no image.
    fn drawing(self, skin: &Skin) -> Option<&Style> {
        if let Some(style) = self.style(skin) {
            return Some(style);
        }
        let body = flaxative_core::theme_css::Part::Body;
        let local = skin.compiled().pseudo(body, States::NONE, self.pseudo());
        if let Some(style) = local.filter(|style| {
            matches!(style.background_image, Some(Image::None))
                && matches!(style.content, Some(Content::Text(_)))
                && style.display != Some(Display::None)
        }) {
            // The CSS deliberately leaves its image unlinked. Use its styling only
            // when the user supplies a local file; there is no URL to download.
            return Some(style);
        }
        if self != Layer::Wallpaper {
            return None;
        }
        if local.is_some_and(|style| {
            style.display == Some(Display::None)
                || matches!(style.background_image, Some(Image::Url(_)))
        }) {
            return None;
        }
        static COVER: std::sync::LazyLock<Style> = std::sync::LazyLock::new(|| {
            let center = flaxative_core::theme_css::Length {
                px: 0.0,
                percent: 0.5,
            };
            Style {
                background_size: Some(BackgroundSize::Cover),
                background_position: Some(Position {
                    x: center,
                    y: center,
                }),
                background_repeat: Some(ONCE),
                ..Style::default()
            }
        });
        Some(&COVER)
    }

    /// Where the theme links to for the layer's picture, as it wrote it.
    #[must_use]
    pub fn address(self, skin: &Skin) -> Option<&str> {
        match &self.style(skin)?.background_image {
            Some(Image::Url(address)) => Some(address),
            _ => None,
        }
    }
}

/// Whether `bytes` are a video container the player may know: Matroska, WebM, MP4 or MOV.
#[must_use]
pub fn is_video(bytes: &[u8]) -> bool {
    const EBML: [u8; 4] = [0x1a, 0x45, 0xdf, 0xa3];
    /// Pictures in the container of MP4.
    const STILL_BRANDS: [&[u8]; 6] = [b"avif", b"avis", b"heic", b"heix", b"mif1", b"msf1"];
    let brand = bytes.get(8..12).filter(|_| &bytes[4..8] == b"ftyp");
    bytes.starts_with(&EBML) || brand.is_some_and(|brand| !STILL_BRANDS.contains(&brand))
}

/// Whether `bytes` look like a file `layer` can show, by how they start.
#[must_use]
pub fn is_usable(layer: Layer, bytes: &[u8]) -> bool {
    use ::image::ImageFormat::{Gif, Jpeg, Png, WebP};
    let picture = matches!(::image::guess_format(bytes), Ok(Png | Jpeg | Gif | WebP));
    picture || (layer == Layer::Wallpaper && is_video(bytes))
}

/// What a layer's raster depends on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    blur: f32,
    brightness: f32,
    /// Where the pixels hold the picture more than once.
    repeat: Repeat,
}

impl Look {
    /// The look of `layer`, or `None` when the theme shows no picture there.
    #[must_use]
    pub fn of(skin: &Skin, layer: Layer) -> Option<Self> {
        let style = layer.drawing(skin)?;
        let filter = style.filter.unwrap_or(Filter::NONE);
        let covers = matches!(
            style.background_size,
            Some(BackgroundSize::Cover | BackgroundSize::Contain)
        );
        let repeat = style.background_repeat.filter(|_| !covers);
        Some(Self {
            blur: filter.blur,
            brightness: filter.brightness,
            repeat: repeat.unwrap_or(if covers { ONCE } else { REPEAT }),
        })
    }
}

/// CSS repeats a background unless told otherwise.
const REPEAT: Repeat = Repeat { x: true, y: true };
const ONCE: Repeat = Repeat { x: false, y: false };

/// A picture ready to be drawn.
#[derive(Debug, Clone, PartialEq)]
pub struct Raster {
    handle: Handle,
    /// The picture's own size.
    natural: Size,
    /// How many copies of the picture the pixels hold, across and down.
    copies: (f32, f32),
}

/// What is drawn for a layer.
#[derive(Debug, Clone, PartialEq)]
pub enum Backdrop {
    Still(Raster),
    Gif(Gif),
    /// The frames under [`VideoKey::Wallpaper`].
    Video,
}

/// Decodes `bytes` for `look`. `None` when they are not a picture this client reads, or one
/// too large.
#[must_use]
pub fn prepare(bytes: &[u8], look: Look) -> Option<Raster> {
    if bytes.len() > MAX_STILL_BYTES {
        return None;
    }
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    raster(reader.decode().ok()?.into_rgba8(), look)
}

fn raster(picture: RgbaImage, look: Look) -> Option<Raster> {
    let (width, height) = picture.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let natural = size_of((width, height));

    let repeats = look.repeat != ONCE;
    let (pixels, copies, scale) = if repeats {
        let copies = |repeats, side| {
            if repeats {
                REPEATED_SIDE.div_ceil(side)
            } else {
                1
            }
        };
        let copies = (copies(look.repeat.x, width), copies(look.repeat.y, height));
        (repeated(picture, copies), copies, 1.0)
    } else {
        let covered = size_of(COVERED);
        let scale = (covered.width / natural.width)
            .max(covered.height / natural.height)
            .min(1.0);
        (scaled(picture, scale), (1, 1), scale)
    };
    let pixels = if look.blur > 0.0 {
        // A small picture is drawn larger than it is, which spreads the blur with it.
        let shown = if repeats {
            1.0
        } else {
            let size = natural * scale;
            (size_of(COVERED).width / size.width).max(size_of(COVERED).height / size.height)
        };
        imageops::fast_blur(&pixels, (look.blur / shown).max(0.1))
    } else {
        pixels
    };
    let pixels = brightened(pixels, look.brightness);
    let copies = size_of(copies);
    Some(Raster {
        natural,
        copies: (copies.width, copies.height),
        handle: Handle::from_rgba(pixels.width(), pixels.height(), pixels.into_raw()),
    })
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a picture's sides are far below 2^24"
)]
fn size_of((width, height): (u32, u32)) -> Size {
    Size::new(width as f32, height as f32)
}

fn scaled(picture: RgbaImage, scale: f32) -> RgbaImage {
    if scale >= 1.0 {
        return picture;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a positive part of a side"
    )]
    let side = |side: f32| (side * scale).round().max(1.0) as u32;
    let size = size_of(picture.dimensions());
    imageops::resize(
        &picture,
        side(size.width),
        side(size.height),
        FilterType::Triangle,
    )
}

fn repeated(picture: RgbaImage, (across, down): (u32, u32)) -> RgbaImage {
    if (across, down) == (1, 1) {
        return picture;
    }

    let (width, height) = picture.dimensions();
    let output_width = width * across;
    let output_height = height * down;

    if output_width == 0 || output_height == 0 {
        return RgbaImage::new(output_width, output_height);
    }
    let source = picture.into_raw();
    let source_row_bytes = width as usize * 4;
    let output_row_bytes = output_width as usize * 4;
    let output_len = output_row_bytes * output_height as usize;
    let mut output = vec![0; output_len];

    // Copy one source row, then expand its repeated prefix using bounded block copies.
    // This handles horizontal-only and two-axis repeats without per-pixel modulo.
    for y in 0..height as usize {
        let source_start = y * source_row_bytes;
        let output_start = y * output_row_bytes;
        output[output_start..output_start + source_row_bytes]
            .copy_from_slice(&source[source_start..source_start + source_row_bytes]);

        let mut filled = source_row_bytes;
        while filled < output_row_bytes {
            let count = filled.min(output_row_bytes - filled);
            output.copy_within(
                output_start..output_start + count,
                output_start + filled,
            );
            filled += count;
        }
    }

    // Expand the completed source-height block vertically. The same prefix-copy rule
    // handles vertical-only and both-axis repeats.
    let source_block_bytes = output_row_bytes * height as usize;
    let mut filled = source_block_bytes;
    while filled < output_len {
        let count = filled.min(output_len - filled);
        output.copy_within(0..count, filled);
        filled += count;
    }

    RgbaImage::from_raw(output_width, output_height, output)
        .expect("tiled RGBA buffer has the requested dimensions")
}

fn brightened(mut picture: RgbaImage, brightness: f32) -> RgbaImage {
    if (brightness - 1.0).abs() > f32::EPSILON {
        // Each RGB byte has only 256 possible inputs, regardless of frame size.
        let mut table = [0_u8; 256];
        for (value, out) in (0..=u8::MAX).zip(&mut table) {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "clamped to a byte"
            )]
            let brighter = (f32::from(value) * brightness).clamp(0.0, 255.0) as u8;
            *out = brighter;
        }
        for pixel in picture.pixels_mut() {
            for channel in &mut pixel.0[..3] {
                *channel = table[usize::from(*channel)];
            }
        }
    }
    picture
}

/// One frame on screen and at most one waiting on the decoder thread. Dropping
/// the last view disconnects the rendezvous, including while playback is paused.
#[derive(Clone, Debug)]
pub struct Gif(Arc<Mutex<Playback>>);

impl PartialEq for Gif {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug)]
struct Playback {
    current: (Raster, Duration),
    frames: mpsc::Receiver<(Raster, Duration)>,
    due: Option<Instant>,
}

impl Gif {
    fn advance(&self, now: Instant, playing: bool) -> Option<Instant> {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !playing {
            state.due = None;
            return None;
        }
        if state.due.is_some_and(|due| now >= due) {
            match state.frames.try_recv() {
                Ok(frame) => state.current = frame,
                Err(mpsc::TryRecvError::Empty) => return Some(now + MOVING),
                Err(mpsc::TryRecvError::Disconnected) => return None,
            }
            state.due = None;
        }
        let delay = state.current.1;
        Some(*state.due.get_or_insert(now + delay))
    }
}

fn gif_frames(
    file: &SoundBytes,
) -> Option<impl Iterator<Item = ::image::ImageResult<::image::Frame>> + '_> {
    let mut decoder = GifDecoder::new(Cursor::new(file.as_slice())).ok()?;
    let (w, h) = decoder.dimensions();
    if w.checked_mul(h)? > 4_194_304 || w.max(h) > MAX_SIDE {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(64 << 20);
    decoder.set_limits(limits).ok()?;
    Some(decoder.into_frames())
}

fn gif_frame(frame: ::image::Frame, look: Look) -> Option<(Raster, Duration)> {
    let delay = Duration::from(frame.delay()).clamp(MOVING, Duration::from_secs(60));
    // Limit per-frame CPU filtering and RGBA uploads. Retain the original
    // logical dimensions so positioning and aspect ratio do not change.
    let pixels = frame.into_buffer();
    let natural = size_of(pixels.dimensions());
    let width = pixels.width();
    let height = pixels.height();
    let pixels = if width > 1280 || height > 720 {
        let (w, h) = crate::widgets::message_content::embed_media::fit(width, height, 1280, 720);
        imageops::resize(&pixels, w.max(1), h.max(1), FilterType::Nearest)
    } else {
        pixels
    };
    let mut image = raster(pixels, look)?;
    image.natural = natural;
    Some((image, delay))
}

pub(crate) fn decode(file: SoundBytes, look: Look, layer: Layer) -> Option<Backdrop> {
    let bytes = file.as_slice();
    if layer != Layer::Wallpaper
        || !matches!(::image::guess_format(bytes), Ok(::image::ImageFormat::Gif))
    {
        return prepare(bytes, look).map(Backdrop::Still);
    }
    if bytes.len() > MAX_STILL_BYTES {
        return None;
    }
    let current = gif_frame(gif_frames(&file)?.next()?.ok()?, look)?;
    let (send, frames) = mpsc::sync_channel(0);
    std::thread::Builder::new()
        .name("wallpaper-gif".into())
        .spawn(move || {
            let mut skip = 1;
            while let Some(sequence) = gif_frames(&file) {
                let mut sent = false;
                for frame in sequence.skip(skip) {
                    let Some(next) = frame.ok().and_then(|frame| gif_frame(frame, look)) else {
                        return;
                    };
                    if send.send(next).is_err() {
                        return;
                    }
                    sent = true;
                }
                if !sent {
                    return;
                }
                skip = 0;
            }
        })
        .ok()?;
    Some(Backdrop::Gif(Gif(Arc::new(Mutex::new(Playback {
        current,
        frames,
        due: None,
    })))))
}

/// The size of one copy of a picture of `natural` size over `area` (CSS `background-size`).
fn copy_size(size: BackgroundSize, natural: Size, area: Size) -> Size {
    let across = area.width / natural.width;
    let down = area.height / natural.height;
    match size {
        BackgroundSize::Cover => natural * across.max(down),
        BackgroundSize::Contain => natural * across.min(down),
        BackgroundSize::Explicit(width, height) => {
            let width = width.map(|width| width.resolve(area.width));
            let height = height.map(|height| height.resolve(area.height));
            match (width, height) {
                (None, None) => natural,
                (Some(width), None) => natural * (width / natural.width),
                (None, Some(height)) => natural * (height / natural.height),
                (Some(width), Some(height)) => Size::new(width, height),
            }
        }
    }
}

/// Where along one side the pictures of `length` start so that they fill `area` from
/// `first`, or `first` alone when they do not repeat.
fn starts(first: f32, length: f32, area: f32, repeats: bool) -> impl Iterator<Item = f32> + Clone {
    let from = if repeats {
        first - (first / length).ceil() * length
    } else {
        first
    };
    std::iter::successors(Some(from), move |start| repeats.then_some(start + length))
        .take_while(move |start| *start < area)
}

thread_local! {
    static SHOWS_VIDEO: Cell<bool> = const { Cell::new(true) };
}

/// Whether the renderer that last drew [`around`] on this thread can show a video. There is no
/// reason to play one where it cannot.
#[must_use]
pub fn shows_video() -> bool {
    SHOWS_VIDEO.get()
}

/// `content`, the whole window, with the theme's pictures around it: `backdrops` in the order
/// of [`Layer::ALL`], a video's frames from `frames`. While `moving`, the window is drawn again
/// for each frame. It keeps `content`'s widget tree, so showing and hiding the pictures loses
/// no widget state, and no picture takes part in the input. What iced draws as an overlay
/// (menus and tooltips) comes after the texture and goes without it.
pub fn around<'a, Message: 'a>(
    content: Element<'a, Message>,
    backdrops: [Option<Backdrop>; 2],
    frames: &FrameBus,
    moving: bool,
) -> Element<'a, Message> {
    Element::new(Around {
        content,
        moving,
        backdrops,
        frames: frames.clone(),
    })
}

struct Around<'a, Message> {
    content: Element<'a, Message>,
    backdrops: [Option<Backdrop>; 2],
    frames: FrameBus,
    moving: bool,
}

impl<Message> Around<'_, Message> {
    fn draw_layer(
        &self,
        layer: Layer,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        area: Rectangle,
    ) {
        let backdrop = self.backdrops[layer as usize].as_ref();
        let (Some(skin), Some(backdrop)) = (theme.skin(), backdrop) else {
            return;
        };
        let Some(look) = layer.drawing(&skin) else {
            return;
        };
        renderer.with_layer(area, |renderer| match backdrop {
            Backdrop::Still(raster) if layer == Layer::Overlay && blends(look) => {
                let opacity = look.opacity.unwrap_or(1.0);
                if let Some(place) = place_blended(look, raster, area) {
                    blend_over(renderer, theme, style, &raster.handle, place, opacity);
                }
            }
            Backdrop::Still(raster) => draw(renderer, look, raster, area),
            Backdrop::Gif(gif) => {
                let frame = gif
                    .0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .current
                    .0
                    .clone();
                draw(renderer, look, &frame, area);
            }
            Backdrop::Video => {
                let source = (&self.frames, VideoKey::Wallpaper);
                video::draw_behind(renderer, theme, style, source, &area, |frame| {
                    place_video(look, size_of(frame), area)
                });
            }
        });
    }
}

fn blends(style: &Style) -> bool {
    style.blend == Some(Blend::Overlay)
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Around<'_, Message> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            let due = match &self.backdrops[0] {
                Some(Backdrop::Gif(gif)) => gif.advance(*now, self.moving),
                // The shell's generation watcher wakes video frames independently. Polling
                // them here would redraw the whole window even if the decoder has stalled.
                _ => None,
            };
            if let Some(due) = due {
                shell.request_redraw_at(window::RedrawRequest::At(due));
            }
        }
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        SHOWS_VIDEO.set(video::draws_behind(renderer));
        let area = layout.bounds();
        self.draw_layer(Layer::Wallpaper, renderer, theme, style, area);
        if theme.skin().is_some_and(|skin| skin.blurs_behind_popups()) {
            glass::get_ready(renderer, theme, style, viewport);
        }
        // Without a layer of its own, the content would go to the one under the wallpaper.
        renderer.with_layer(area, |renderer| {
            self.content
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        });
        self.draw_layer(Layer::Overlay, renderer, theme, style, area);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

/// The first copy of a picture of `natural` size over an area of `area`.
fn first_copy(style: &Style, natural: Size, area: Size) -> Rectangle {
    let size = style
        .background_size
        .unwrap_or(BackgroundSize::Explicit(None, None));
    let copy = copy_size(size, natural, area);
    let position = style.background_position.unwrap_or(Position::TOP_LEFT);
    let first = Point::new(
        position.x.resolve(area.width - copy.width),
        position.y.resolve(area.height - copy.height),
    );
    Rectangle::new(first, copy)
}

/// Where in `area` a video with frames of `natural` size goes, and what the theme does to it.
/// It is not repeated.
fn place_video(style: &Style, natural: Size, area: Rectangle) -> (Placement, Effect) {
    let whole = first_copy(style, natural, area.size()) + (area.position() - Point::ORIGIN);
    let dest = area
        .intersection(&whole)
        .unwrap_or(Rectangle::new(area.position(), Size::ZERO));
    let uv = share(dest, whole);
    let filter = style.filter.unwrap_or(Filter::NONE);
    let effect = Effect {
        blur: Size::new(filter.blur / whole.width, filter.blur / whole.height),
        brightness: filter.brightness,
        opacity: style.opacity.unwrap_or(1.0),
    };
    (Placement { dest, uv }, effect)
}

/// `part` in shares of the sides of `whole`.
fn share(part: Rectangle, whole: Rectangle) -> Rectangle {
    Rectangle {
        x: (part.x - whole.x) / whole.width,
        y: (part.y - whole.y) / whole.height,
        width: part.width / whole.width,
        height: part.height / whole.height,
    }
}

/// The first place in an area of `area` where the pixels of `raster` go, unless a window would
/// take too many of them.
fn first_drawn(style: &Style, raster: &Raster, area: Size) -> Option<Rectangle> {
    let copy = first_copy(style, raster.natural, area);
    let drawn = Size::new(copy.width * raster.copies.0, copy.height * raster.copies.1);
    (drawn.width >= 16.0 && drawn.height >= 16.0).then(|| Rectangle::new(copy.position(), drawn))
}

/// What of `area` a blended picture covers, and what part of `raster` goes there: more than all
/// of it where it repeats.
fn place_blended(
    style: &Style,
    raster: &Raster,
    area: Rectangle,
) -> Option<(Rectangle, Rectangle)> {
    let first = first_drawn(style, raster, area.size())? + (area.position() - Point::ORIGIN);
    let repeat = style.background_repeat.unwrap_or(REPEAT);
    let mut covered = first;
    if repeat.x {
        (covered.x, covered.width) = (area.x, area.width);
    }
    if repeat.y {
        (covered.y, covered.height) = (area.y, area.height);
    }
    let dest = area.intersection(&covered)?;
    Some((dest, share(dest, first)))
}

fn draw(renderer: &mut iced::Renderer, style: &Style, raster: &Raster, area: Rectangle) {
    let Some(drawn) = first_drawn(style, raster, area.size()) else {
        return;
    };
    let (first, drawn) = (drawn.position(), drawn.size());
    let repeat = style.background_repeat.unwrap_or(REPEAT);
    let across = starts(first.x, drawn.width, area.width, repeat.x);
    for y in starts(first.y, drawn.height, area.height, repeat.y) {
        for x in across.clone() {
            let bounds = Rectangle::new(Point::new(area.x + x, area.y + y), drawn);
            let image = advanced_image::Image::new(raster.handle.clone())
                .opacity(style.opacity.unwrap_or(1.0));
            renderer.draw_image(image, bounds, area);
        }
    }
}

#[cfg(test)]
mod tests {
    use flaxative_core::theme_css;

    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let picture = RgbaImage::from_fn(width, height, |x, _| {
            ::image::Rgba([if x < width / 2 { 0 } else { 200 }, 100, 0, 255])
        });
        let mut bytes = Vec::new();
        picture
            .write_to(&mut Cursor::new(&mut bytes), ::image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    fn pixels(raster: &Raster) -> (u32, u32, &[u8]) {
        match &raster.handle {
            Handle::Rgba {
                width,
                height,
                pixels,
                ..
            } => (*width, *height, pixels),
            other => panic!("{other:?}"),
        }
    }

    const PLAIN: Look = Look {
        blur: 0.0,
        brightness: 1.0,
        repeat: ONCE,
    };

    fn look(css: &str, layer: Layer) -> Option<Look> {
        let sheet = theme_css::Theme::parse(css).unwrap();
        let skin = Skin::new(&sheet, Theme::DARK, Size::new(1280.0, 720.0), false).unwrap();
        Look::of(&skin, layer)
    }

    #[test]
    fn manual_wallpaper_is_available_without_exposing_inactive_css_urls() {
        let css = "body::before { content: ''; background: url(https://a.example/b.png) \
                   center / cover no-repeat; filter: blur(4px) brightness(50%) }
                   body::after { content: ''; background: url(https://a.example/c.png) }";
        assert_eq!(
            look(css, Layer::Wallpaper),
            Some(Look {
                blur: 4.0,
                brightness: 0.5,
                repeat: ONCE,
            })
        );
        assert_eq!(
            look(css, Layer::Overlay),
            Some(Look {
                repeat: REPEAT,
                ..PLAIN
            })
        );
        assert_eq!(look("", Layer::Wallpaper), Some(PLAIN));
        let without_content = "body::before { background: url(https://a.example/b.png) }";
        // Without generated content there is no CSS image to download.
        // The user can still choose a file for the independent wallpaper.
        assert_eq!(look(without_content, Layer::Wallpaper), Some(PLAIN));
        let hidden = "body::before { content: ''; display: none; \
                      background: url(https://a.example/b.png) }";
        for inactive in [without_content, hidden] {
            let sheet = theme_css::Theme::parse(inactive).unwrap();
            let skin = Skin::new(&sheet, Theme::DARK, Size::new(1280.0, 720.0), false).unwrap();
            assert_eq!(Layer::Wallpaper.address(&skin), None);
            assert_eq!(look(inactive, Layer::Overlay), None);
        }
    }

    #[test]
    fn explicitly_unlinked_layers_keep_their_css_for_local_media() {
        let css = "body::before { content: ''; background-image: none; filter: blur(2px) }                    body::after { content: ''; background-image: none; background-repeat: repeat }";
        let sheet = theme_css::Theme::parse(css).unwrap();
        let skin = Skin::new(&sheet, Theme::DARK, Size::new(1280.0, 720.0), false).unwrap();
        for layer in Layer::ALL {
            assert_eq!(layer.address(&skin), None);
            assert!(Look::of(&skin, layer).is_some());
        }
        assert_eq!(Look::of(&skin, Layer::Wallpaper).unwrap().blur, 2.0);
        assert_eq!(Look::of(&skin, Layer::Overlay).unwrap().repeat, REPEAT);
    }

    #[test]
    fn a_covering_picture_is_no_larger_than_it_has_to_be() {
        let raster = prepare(&png(3840, 1080), PLAIN).unwrap();
        assert_eq!(pixels(&raster).0, 3840);
        let raster = prepare(&png(3840, 2400), PLAIN).unwrap();
        let (width, height, _) = pixels(&raster);
        assert_eq!((width, height), (1920, 1200));
        assert_eq!(raster.natural, Size::new(3840.0, 2400.0));
    }

    #[test]
    fn repeated_matches_reference_tiling_for_rgba_and_alpha() {
        fn reference(picture: &RgbaImage, (across, down): (u32, u32)) -> RgbaImage {
            if (across, down) == (1, 1) {
                return picture.clone();
            }

            let (width, height) = picture.dimensions();
            RgbaImage::from_fn(width * across, height * down, |x, y| {
                *picture.get_pixel(x % width, y % height)
            })
        }

        let mut picture = RgbaImage::new(3, 2);
        let colors = [
            [11, 22, 33, 44],
            [55, 66, 77, 88],
            [99, 110, 121, 132],
            [143, 154, 165, 176],
            [187, 198, 209, 220],
            [231, 242, 253, 17],
        ];
        for (pixel, color) in picture.pixels_mut().zip(colors) {
            *pixel = ::image::Rgba(color);
        }

        for copies in [(1, 1), (4, 1), (1, 3), (3, 4), (0, 2), (2, 0)] {
            assert_eq!(
                repeated(picture.clone(), copies),
                reference(&picture, copies),
                "repeat copies {copies:?}",
            );
        }
    }

    #[test]
    fn a_small_repeated_picture_is_repeated_in_its_pixels() {
        let tiled = Look {
            repeat: REPEAT,
            ..PLAIN
        };
        let raster = prepare(&png(100, 600), tiled).unwrap();
        let (width, height, bytes) = pixels(&raster);
        assert_eq!((width, height), (600, 600));
        assert_eq!(raster.copies, (6.0, 1.0));
        assert_eq!(bytes[..4], bytes[100 * 4..101 * 4]);
        assert_ne!(bytes[..4], bytes[60 * 4..61 * 4]);

        // Only along the side it repeats on.
        let across = Look {
            repeat: Repeat { x: true, y: false },
            ..PLAIN
        };
        let raster = prepare(&png(100, 100), across).unwrap();
        assert_eq!(raster.copies, (6.0, 1.0));
    }

    #[test]
    fn a_blended_picture_covers_the_window_where_it_repeats() {
        let place = |css: &str| {
            let css = format!(
                "body::after {{ content: ''; mix-blend-mode: overlay;
                 background: url(https://a.example/c.png) {css} }}"
            );
            let sheet = theme_css::Theme::parse(&css).unwrap();
            let skin = Skin::new(&sheet, Theme::DARK, Size::new(1280.0, 720.0), false).unwrap();
            let style = Layer::Overlay.style(&skin).unwrap();
            assert!(blends(style));
            let look = Look::of(&skin, Layer::Overlay).unwrap();
            let raster = prepare(&png(512, 512), look).unwrap();
            let area = Rectangle::new(Point::new(0.0, 32.0), Size::new(1024.0, 768.0));
            place_blended(style, &raster, area)
        };
        let rectangle = |x, y, width, height| Rectangle {
            x,
            y,
            width,
            height,
        };
        let window = rectangle(0.0, 32.0, 1024.0, 768.0);
        assert_eq!(place(""), Some((window, rectangle(0.0, 0.0, 2.0, 1.5))));
        assert_eq!(
            place("center / 256px"),
            Some((window, rectangle(-1.5, -1.0, 4.0, 3.0)))
        );
        assert_eq!(
            place("0 0 no-repeat"),
            Some((
                rectangle(0.0, 32.0, 512.0, 512.0),
                rectangle(0.0, 0.0, 1.0, 1.0)
            ))
        );
        assert_eq!(place("0 0 / 4px"), None);
    }

    #[test]
    fn brightness_preserves_alpha_and_byte_rounding() {
        let mut image = RgbaImage::new(256, 1);
        for (v, pixel) in (0..=u8::MAX).zip(image.pixels_mut()) {
            pixel.0 = [v, 255 - v, v / 2, v];
        }
        for factor in [0.0, 0.75, 1.0, 1.5] {
            let result = brightened(image.clone(), factor);
            for (before, after) in image.pixels().zip(result.pixels()) {
                assert_eq!(before.0[3], after.0[3]);
                for i in 0..3 {
                    let expected = (f32::from(before.0[i]) * factor).clamp(0.0, 255.0);
                    assert!((f32::from(after.0[i]) - expected.trunc()).abs() < f32::EPSILON);
                }
            }
        }
    }

    #[test]
    fn the_filter_is_in_the_pixels() {
        let dark = Look {
            brightness: 0.5,
            ..PLAIN
        };
        let raster = prepare(&png(8, 8), dark).unwrap();
        assert_eq!(pixels(&raster).2[..4], [0, 50, 0, 255]);
        let blurred = Look {
            blur: 600.0,
            ..PLAIN
        };
        let raster = prepare(&png(8, 8), blurred).unwrap();
        let red = pixels(&raster).2[3 * 4];
        assert!((1..200).contains(&red), "{red}");
    }

    #[test]
    fn what_is_no_picture_is_refused() {
        assert_eq!(prepare(b"<svg/>", PLAIN), None);
        assert_eq!(prepare(b"", PLAIN), None);
    }

    #[test]
    fn gif_wallpaper_advances_pauses_loops_and_bounds_uploads() {
        use ::image::{Delay, Frame, codecs::gif::GifEncoder};
        let mut bytes = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut bytes);
            for red in [0, 255] {
                let frame = Frame::from_parts(
                    RgbaImage::from_pixel(32, 24, ::image::Rgba([red, 0, 0, 255])),
                    0,
                    0,
                    Delay::from_numer_denom_ms(80, 1),
                );
                encoder.encode_frame(frame).unwrap();
            }
        }
        let Some(Backdrop::Gif(gif)) = decode(bytes.into(), PLAIN, Layer::Wallpaper) else {
            panic!("GIF")
        };
        let red = || pixels(&gif.0.lock().unwrap().current.0).2[0];
        let mut now = Instant::now();
        assert_eq!(red(), 0);
        assert_eq!(gif.advance(now, false), None);
        for expected in [255, 0, 255] {
            let due = gif.advance(now, true).unwrap();
            assert_eq!(due - now, Duration::from_millis(80));
            now = due;
            for _ in 0..100 {
                gif.advance(now, true);
                if red() == expected {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(red(), expected);
            assert_eq!(gif.advance(now, false), None);
            now += Duration::from_secs(1);
        }
        let (frame, delay) = gif_frame(Frame::new(RgbaImage::new(1920, 1080)), PLAIN).unwrap();
        assert_eq!(pixels(&frame).2.len(), 1280 * 720 * 4);
        assert_eq!(delay, MOVING);
    }

    #[test]
    #[ignore = "synthetic timing probe, run alone with --nocapture"]
    fn measure_wallpaper_frames() {
        use ::image::{Frame, codecs::gif::GifEncoder};
        let mut bytes = Vec::new();
        GifEncoder::new(&mut bytes)
            .encode_frame(Frame::new(RgbaImage::from_fn(1920, 1080, |x, y| {
                ::image::Rgba([x.to_le_bytes()[0], y.to_le_bytes()[0], 128, 255])
            })))
            .unwrap();
        let file = SoundBytes::from(bytes);
        for look in [
            PLAIN,
            Look {
                blur: 4.0,
                brightness: 0.75,
                ..PLAIN
            },
        ] {
            let mut times = Vec::new();
            for i in 0..43 {
                let start = Instant::now();
                let frame = gif_frames(&file).unwrap().next().unwrap().unwrap();
                let (raster, _) = gif_frame(frame, look).unwrap();
                let elapsed = start.elapsed();
                assert_eq!(pixels(&raster).2.len(), 1280 * 720 * 4);
                if i >= 3 {
                    times.push(elapsed);
                }
            }
            times.sort_unstable();
            println!(
                "GIF 1080p decode+prepare blur={} p50={:?} p95={:?}",
                look.blur, times[19], times[37]
            );
        }
    }

    #[test]
    fn a_file_is_told_by_how_it_starts() {
        let mp4 = b"\0\0\0\x18ftypisom\0\0\0\0";
        let webm = b"\x1a\x45\xdf\xa3\x01\0\0\0";
        let avif = b"\0\0\0\x18ftypavif\0\0\0\0";
        for video in [&mp4[..], webm] {
            assert!(is_video(video) && is_usable(Layer::Wallpaper, video));
            assert!(!is_usable(Layer::Overlay, video));
        }
        for other in [
            &avif[..],
            b"<!doctype html><title>x",
            b"\0\0\0\x18ftyp",
            b"",
        ] {
            assert!(!is_video(other) && !is_usable(Layer::Wallpaper, other));
        }
        assert!(!is_video(&png(8, 8)) && is_usable(Layer::Overlay, &png(8, 8)));
    }

    #[test]
    fn a_video_covers_the_window_as_a_picture_does() {
        let css = "body::before { content: ''; background: url(https://a.example/b.webm) \
                   center / cover no-repeat; filter: blur(4px) brightness(50%); opacity: .8 }";
        let sheet = theme_css::Theme::parse(css).unwrap();
        let skin = Skin::new(&sheet, Theme::DARK, Size::new(1280.0, 720.0), false).unwrap();
        assert_eq!(
            Layer::Wallpaper.address(&skin),
            Some("https://a.example/b.webm")
        );
        let style = Layer::Wallpaper.style(&skin).unwrap();
        let area = Rectangle::new(Point::new(10.0, 0.0), Size::new(200.0, 200.0));
        let (place, effect) = place_video(style, Size::new(800.0, 400.0), area);
        assert_eq!(place.dest, area);
        assert_eq!(
            place.uv,
            Rectangle::new(Point::new(0.25, 0.0), Size::new(0.5, 1.0))
        );
        assert_eq!(effect.blur, Size::new(0.01, 0.02));
        assert_eq!((effect.brightness, effect.opacity), (0.5, 0.8));
    }

    #[test]
    fn a_background_is_sized_and_repeated_as_in_css() {
        let area = Size::new(200.0, 100.0);
        let natural = Size::new(50.0, 50.0);
        let size = |size| copy_size(size, natural, area);
        assert_eq!(size(BackgroundSize::Cover), Size::new(200.0, 200.0));
        assert_eq!(size(BackgroundSize::Contain), Size::new(100.0, 100.0));
        assert_eq!(size(BackgroundSize::Explicit(None, None)), natural);
        let half = theme_css::Length {
            px: 0.0,
            percent: 0.5,
        };
        assert_eq!(
            size(BackgroundSize::Explicit(Some(half), None)),
            Size::new(100.0, 100.0)
        );

        let all = |first, repeats| starts(first, 50.0, 120.0, repeats).collect::<Vec<_>>();
        assert_eq!(all(0.0, true), [0.0, 50.0, 100.0]);
        assert_eq!(all(10.0, true), [-40.0, 10.0, 60.0, 110.0]);
        assert_eq!(all(-60.0, true), [-10.0, 40.0, 90.0]);
        assert_eq!(all(10.0, false), [10.0]);
    }
}

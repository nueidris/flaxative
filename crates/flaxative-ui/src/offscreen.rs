//! Draws an element without a window: iced's wgpu renderer on an offscreen texture (or iced's
//! software renderer), one frame at a time.
//!
//! The screenshot tests draw with it (re-exported by [`crate::testing`]), and so does the
//! in-game overlay ([`crate::overlay`]): iced's software renderer, a transparent clear colour,
//! a scale factor, and a frame sized to its content ([`Offscreen::render_fitted`]). Nothing here
//! performs I/O: the fonts are the bundled ones, compiled in.

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Condvar, Mutex, Once, PoisonError};
use std::time::Duration;

use iced::advanced::renderer::{self, Headless};
use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Renderer as _, Shell, clipboard, layout};
use iced::theme::Base;
use iced::time::Instant;
use iced::{Color, Event, Pixels, Rectangle, Size, Vector, mouse, window};
use image::RgbaImage;

use crate::theme::fonts::{self, FONT_SANS};
use crate::theme::{Theme, set_view_theme};
use crate::widgets::glass::forget_device;
use crate::{Element, UiMessage};

/// The default text size of the application (iced's own default; `run` does not change it).
const TEXT_SIZE: Pixels = Pixels(16.0);
/// How often a frame is laid out again because a widget asked for it while handling the
/// redraw. One pass is the rule; the limit only keeps a widget that always asks from hanging
/// a test.
const MAX_LAYOUT_PASSES: usize = 4;

/// Registers the bundled fonts with iced's font system, once per process. Every renderer
/// made here calls it; a test calls it itself before it builds a view that measures text
/// while it is built (`inline_flow::measure_text`, the member list's banner scrim), or that
/// view measures in fallback fonts when no renderer of the run exists yet (#1511).
pub fn load_fonts() {
    static LOADED: Once = Once::new();
    LOADED.call_once(|| {
        let mut font_system = iced::advanced::graphics::text::font_system()
            .write()
            .expect("iced's font system is not poisoned");
        for font in fonts::load() {
            font_system.load_font(font);
        }
    });
}

/// Held while a wgpu renderer is made or dropped, so that only one thread at a time sets up or
/// tears down a GPU instance in this process (#1521).
///
/// Every wgpu [`Offscreen`] has an instance of its own, and the screenshot tests make one per
/// test on parallel threads. Making a Vulkan instance calls the loader's
/// `vkEnumerateInstanceExtensionProperties`, which loads every installed driver (ICD) and
/// negotiates with it. Two threads doing that at once crashed the screenshot tests on a host
/// with the NVIDIA driver (Vulkan loader 1.4.363): in every core one thread was inside the
/// NVIDIA driver's negotiation (`vk_icdNegotiateLoaderICDInterfaceVersion`, which opens an X
/// display and is slow) while another, in `vkEnumerateInstanceExtensionProperties`, called
/// through a null function pointer in the loader (`segfault at 0 ip 0`). With this lock the
/// instances are made and dropped one at a time; drawing still runs in parallel.
static GPU_SETUP: Mutex<()> = Mutex::new(());

/// Draws `view` as the application would draw its first frame in a window of `size`
/// (width, height) logical pixels at scale factor 1, and returns the pixels.
///
/// The frame is drawn with the dark theme ([`Offscreen::with_theme`] picks another) and the
/// bundled fonts by iced's wgpu renderer into
/// an offscreen texture; no window is opened and no cursor is over it. Which adapter draws
/// is wgpu's choice: set `WGPU_BACKEND` (and, for Vulkan, `VK_ICD_FILENAMES`) to pin it.
///
/// # Panics
///
/// When wgpu finds no adapter (there is no software fallback here: a golden image is only
/// comparable with frames of the same renderer), or when either side of `size` is zero.
pub fn render(view: Element<'_, UiMessage>, size: (u32, u32)) -> RgbaImage {
    Offscreen::wgpu().render(view, size)
}

/// [`render`] with the pointer at `cursor`, for what shows on hover (an attachment's hover
/// toolbar). The widgets see it in their first update, as a window's do on a redraw.
///
/// # Panics
///
/// As [`render`].
pub fn render_with_cursor(
    view: Element<'_, UiMessage>,
    size: (u32, u32),
    cursor: iced::Point,
) -> RgbaImage {
    Offscreen::wgpu().render_at(view, size, mouse::Cursor::Available(cursor))
}

/// One renderer and one widget tree that live across frames, as a window's do: what a
/// widget keeps between frames (textures, cached images, its tree state) is kept here too.
///
/// [`Offscreen::wgpu`] is the renderer of [`render`] and of the screenshot tests;
/// [`Offscreen::tiny_skia`] is iced's software renderer, the one a machine without a GPU
/// falls back to, and needs no adapter.
pub struct Offscreen {
    renderer: Renderer,
    tree: Option<Tree>,
    /// What the frames are drawn with; [`Theme::DARK`] unless set.
    theme: Theme,
    /// The redraws the renderer asked for since the last frame.
    redraws: Redraws,
}

impl Offscreen {
    /// iced's wgpu renderer on an offscreen texture.
    ///
    /// # Panics
    ///
    /// When wgpu finds no adapter.
    #[must_use]
    pub fn wgpu() -> Self {
        Self::new("wgpu").expect(
            "no wgpu adapter for offscreen rendering; install a Vulkan driver (lavapipe: \
             docs/screenshots/README.md) or check WGPU_BACKEND and VK_ICD_FILENAMES",
        )
    }

    /// [`Offscreen::wgpu`], or `None` when wgpu finds no adapter: for a test whose wgpu half
    /// is skipped on a machine without one.
    #[must_use]
    pub fn try_wgpu() -> Option<Self> {
        Self::new("wgpu")
    }

    /// iced's software renderer (tiny-skia): no GPU, no adapter.
    ///
    /// # Panics
    ///
    /// Never in practice: tiny-skia needs nothing from the machine.
    #[must_use]
    pub fn tiny_skia() -> Self {
        Self::new("tiny-skia").expect("tiny-skia renders without a device")
    }

    fn new(backend: &str) -> Option<Self> {
        load_fonts();
        let redraws = Redraws::default();
        let renderer = if backend == "wgpu" {
            let _setup = GPU_SETUP.lock().unwrap_or_else(PoisonError::into_inner);
            iced::futures::executor::block_on(wgpu_renderer(redraws.clone()))
        } else {
            iced::futures::executor::block_on(<iced::Renderer as Headless>::new(
                FONT_SANS,
                TEXT_SIZE,
                Some(backend),
            ))
        }?;
        let renderer = Renderer(Some(renderer));
        // A renderer starts on the default theme, and so do the views built after it.
        set_view_theme(Theme::DARK);
        forget_device();
        Some(Offscreen {
            renderer,
            tree: None,
            theme: Theme::DARK,
            redraws,
        })
    }

    /// Waits up to `timeout` for the renderer to ask for another frame, and returns whether
    /// it asked since the last frame began. A window's renderer asks its window, which then
    /// draws again without any input: iced_wgpu uploads a picture of 2 MiB or more (decoded)
    /// on a worker and leaves it out of the frame that met it, and asks for a redraw once
    /// it is on the GPU (#1564). The next [`Offscreen::render`] draws it.
    ///
    /// The software renderer draws every picture in the frame that meets it and never asks.
    #[must_use]
    pub fn wait_for_redraw(&self, timeout: Duration) -> bool {
        self.redraws.wait(timeout)
    }

    /// This renderer drawing its frames with `theme` ([`Offscreen::set_theme`]).
    #[must_use]
    pub fn with_theme(mut self, theme: Theme) -> Self {
        self.set_theme(theme);
        self
    }

    /// Draws the next frames with `theme`: the styles' colours and the window background.
    ///
    /// It is also this thread's [`view_theme`](crate::theme::view_theme) from now on, so build
    /// the view after this call: what a view fixes when it is built (rich-text spans, SVG
    /// documents) reads it.
    pub fn set_theme(&mut self, theme: Theme) {
        set_view_theme(theme);
        self.theme = theme;
    }

    /// The theme the frames are drawn with.
    #[must_use]
    pub fn theme(&self) -> Theme {
        self.theme
    }

    /// `"wgpu"` or `"tiny-skia"`: which renderer draws.
    #[must_use]
    pub fn backend(&self) -> &'static str {
        match *self.renderer {
            iced::Renderer::Primary(_) => "wgpu",
            iced::Renderer::Secondary(_) => "tiny-skia",
        }
    }

    /// The renderer's own description (for wgpu: the adapter and its driver).
    #[must_use]
    pub fn name(&self) -> String {
        Headless::name(&*self.renderer)
    }

    /// Draws `view` as the next frame of a window of `size` (width, height) logical pixels at
    /// scale factor 1, and returns the pixels. The widget tree of the previous frame is
    /// reconciled with `view`, as iced does between frames.
    ///
    /// # Panics
    ///
    /// When either side of `size` is zero.
    pub fn render<'a>(
        &mut self,
        view: impl Into<Element<'a, UiMessage>>,
        size: (u32, u32),
    ) -> RgbaImage {
        self.render_at(view.into(), size, mouse::Cursor::Unavailable)
    }

    /// Delivers `event` to `view`, laid out as the next frame of a window of `size`, with the
    /// pointer at `cursor`, and returns what the widgets published. The widget tree is kept,
    /// so the next [`Offscreen::render`] draws what the event left (a row being dragged).
    ///
    /// # Panics
    ///
    /// When either side of `size` is zero.
    pub fn event<Message>(
        &mut self,
        view: Element<'_, Message>,
        size: (u32, u32),
        cursor: iced::Point,
        event: &Event,
    ) -> Vec<Message> {
        let (width, height) = size;
        assert!(
            width > 0 && height > 0,
            "cannot lay out a {width}x{height} frame"
        );
        #[expect(clippy::cast_precision_loss, reason = "frame sizes are small integers")]
        let bounds = Size::new(width as f32, height as f32);
        let mut view = view;
        let tree = match &mut self.tree {
            Some(tree) => {
                tree.diff(view.as_widget());
                tree
            }
            empty @ None => empty.insert(Tree::new(&view)),
        };
        let node = view.as_widget_mut().layout(
            tree,
            &*self.renderer,
            &layout::Limits::new(Size::ZERO, bounds),
        );
        let mut published = Vec::new();
        let mut shell = Shell::new(&mut published);
        view.as_widget_mut().update(
            tree,
            event,
            Layout::new(&node),
            mouse::Cursor::Available(cursor),
            &*self.renderer,
            &mut clipboard::Null,
            &mut shell,
            &Rectangle::with_size(bounds),
        );
        published
    }

    /// [`Offscreen::render`] with the pointer at `cursor`.
    ///
    /// # Panics
    ///
    /// When either side of `size` is zero.
    pub fn render_at(
        &mut self,
        view: Element<'_, UiMessage>,
        size: (u32, u32),
        cursor: mouse::Cursor,
    ) -> RgbaImage {
        let background = self.theme.base().background_color;
        self.draw(view, Frame::Exact(size), 1.0, background, cursor)
    }

    /// Draws `view` as the next frame of a window of `size` (width, height) logical pixels at
    /// scale factor `scale`, on `clear` instead of the theme's background, and returns the
    /// pixels: `ceil(size * scale)` of them on each side. With [`Color::TRANSPARENT`] what
    /// the view leaves undrawn has alpha 0 (the in-game overlay's bitmap, Overlay 1).
    ///
    /// The bytes are R, G, B, A. On the software renderer they are **premultiplied** by the
    /// alpha (`iced_tiny_skia` draws into a `tiny_skia::PixmapMut` and copies its pixels out
    /// as they are, `window/compositor.rs` `screenshot`); on wgpu they are what the offscreen
    /// texture holds.
    ///
    /// # Panics
    ///
    /// When either side of `size` is zero, or `scale` is not a positive finite number.
    pub fn render_scaled<'a>(
        &mut self,
        view: impl Into<Element<'a, UiMessage>>,
        size: (u32, u32),
        scale: f32,
        clear: Color,
    ) -> RgbaImage {
        self.draw(
            view.into(),
            Frame::Exact(size),
            scale,
            clear,
            mouse::Cursor::Unavailable,
        )
    }

    /// The size `view` lays itself out at within `max` (width, height) logical pixels, rounded
    /// up to whole logical pixels, at least 1 × 1: what [`Offscreen::render_fitted`] draws.
    /// The widget tree is kept, as by a frame.
    ///
    /// # Panics
    ///
    /// When either side of `max` is zero.
    pub fn content_size<'a>(
        &mut self,
        view: impl Into<Element<'a, UiMessage>>,
        max: (u32, u32),
    ) -> (u32, u32) {
        let mut view = view.into();
        let limits = limits_of(max);
        let tree = reconcile(&mut self.tree, &view);
        let node = view.as_widget_mut().layout(tree, &*self.renderer, &limits);
        fitted(node.size(), max)
    }

    /// [`Offscreen::render_scaled`] of a frame as small as its content: `view` is laid out
    /// within `max` (width, height) logical pixels, and the frame is the size it took
    /// ([`Offscreen::content_size`]), so what a `Shrink` view leaves of `max` is not in the
    /// image. The in-game overlay's bitmap (Overlay 6): `ceil(content * scale)` device pixels
    /// on each side.
    ///
    /// # Panics
    ///
    /// When either side of `max` is zero, or `scale` is not a positive finite number.
    pub fn render_fitted<'a>(
        &mut self,
        view: impl Into<Element<'a, UiMessage>>,
        max: (u32, u32),
        scale: f32,
        clear: Color,
    ) -> RgbaImage {
        self.draw(
            view.into(),
            Frame::Fit(max),
            scale,
            clear,
            mouse::Cursor::Unavailable,
        )
    }

    fn draw(
        &mut self,
        view: Element<'_, UiMessage>,
        frame: Frame,
        scale: f32,
        clear: Color,
        cursor: mouse::Cursor,
    ) -> RgbaImage {
        let (Frame::Exact((width, height)) | Frame::Fit((width, height))) = frame;
        assert!(
            width > 0 && height > 0,
            "cannot render a {width}x{height} frame"
        );
        assert!(
            scale.is_finite() && scale > 0.0,
            "cannot render at scale factor {scale}"
        );
        let theme = self.theme;
        let style = theme.base();
        // What the renderer asks for from here on is for a frame after this one.
        self.redraws.clear();

        let mut view = view;
        let mut limits = limits_of((width, height));
        let tree = reconcile(&mut self.tree, &view);
        let renderer: &mut iced::Renderer = &mut self.renderer;
        let mut node = view.as_widget_mut().layout(tree, renderer, &limits);
        let (width, height) = match frame {
            Frame::Exact(size) => size,
            Frame::Fit(max) => {
                let size = fitted(node.size(), max);
                limits = limits_of(size);
                node = view.as_widget_mut().layout(tree, renderer, &limits);
                size
            }
        };

        // Frame sizes are far below 2^24, where `f32` stops being exact.
        #[expect(clippy::cast_precision_loss, reason = "frame sizes are small integers")]
        let bounds = Size::new(width as f32, height as f32);
        let physical = Size::new(physical_edge(width, scale), physical_edge(height, scale));
        let viewport = Rectangle::with_size(bounds);
        // What iced does before every draw: the widgets settle their status (a button that
        // has not seen a redraw draws as disabled) and may ask for another layout.
        let redraw = Event::Window(window::Event::RedrawRequested(Instant::now()));
        for _ in 0..MAX_LAYOUT_PASSES {
            let mut published = Vec::new();
            let mut shell = Shell::new(&mut published);
            view.as_widget_mut().update(
                tree,
                &redraw,
                Layout::new(&node),
                cursor,
                renderer,
                &mut clipboard::Null,
                &mut shell,
                &viewport,
            );
            if !shell.is_layout_invalid() {
                break;
            }
            node = view.as_widget_mut().layout(tree, renderer, &limits);
        }

        renderer.reset(viewport);
        view.as_widget().draw(
            tree,
            renderer,
            &theme,
            &renderer::Style {
                text_color: style.text_color,
            },
            Layout::new(&node),
            cursor,
            &viewport,
        );
        // What floats over the screen (the message hover bar), on a layer above it, as
        // iced's user interface draws overlays.
        if let Some(mut overlay) = view.as_widget_mut().overlay(
            tree,
            Layout::new(&node),
            renderer,
            &viewport,
            Vector::ZERO,
        ) {
            let overlay_node = overlay.as_overlay_mut().layout(renderer, bounds);
            renderer.with_layer(viewport, |renderer| {
                overlay.as_overlay().draw(
                    renderer,
                    &theme,
                    &renderer::Style {
                        text_color: style.text_color,
                    },
                    Layout::new(&overlay_node),
                    cursor,
                );
            });
        }
        // Below scale 1 the software renderer clips what it draws to the frame's device size
        // times the scale (`iced_tiny_skia` 0.14.1: `window/compositor.rs` `screenshot` passes
        // the damage in device pixels and `lib.rs` `draw` multiplies it by the scale again),
        // so the frame is drawn into a buffer of `physical / scale` and cut back to its size.
        let buffer = if scale < 1.0 {
            Size::new(
                physical_edge(physical.width, 1.0 / scale),
                physical_edge(physical.height, 1.0 / scale),
            )
        } else {
            physical
        };
        let pixels = renderer.screenshot(buffer, scale, clear);
        let image = RgbaImage::from_raw(buffer.width, buffer.height, pixels)
            .expect("the renderer returns width x height RGBA pixels");
        if buffer == physical {
            image
        } else {
            image::imageops::crop_imm(&image, 0, 0, physical.width, physical.height).to_image()
        }
    }
}

/// iced's wgpu renderer on an offscreen texture, as `iced_wgpu`'s `Headless::new` makes it
/// (same instance, adapter, device and engine settings, so the frames are the same) but with
/// a shell that records the redraws it asks for into `redraws`, where `Headless::new` gives a
/// shell that drops them. `None` when wgpu finds no adapter or device.
async fn wgpu_renderer(redraws: Redraws) -> Option<iced::Renderer> {
    use iced_wgpu::graphics::{self, Antialiasing};
    use iced_wgpu::wgpu;

    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY),
        flags: wgpu::InstanceFlags::empty(),
        ..wgpu::InstanceDescriptor::default()
    });
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
        })
        .await
        .ok()?;
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("iced_wgpu [headless]"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits {
                max_bind_groups: 2,
                ..wgpu::Limits::default()
            },
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        })
        .await
        .ok()?;
    let format = if graphics::color::GAMMA_CORRECTION {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    };
    let engine = iced_wgpu::Engine::new(
        &adapter,
        device,
        queue,
        format,
        Some(Antialiasing::MSAAx4),
        graphics::Shell::new(redraws),
    );
    Some(iced::Renderer::Primary(iced_wgpu::Renderer::new(
        engine, FONT_SANS, TEXT_SIZE,
    )))
}

/// The redraws (and new layouts) a renderer asked of its shell, counted, as a window's shell
/// turns them into frames (`iced_winit`'s proxy: `RedrawAll`, `RelayoutAll`).
#[derive(Clone, Default)]
struct Redraws(Arc<(Mutex<u64>, Condvar)>);

impl Redraws {
    fn clear(&self) {
        *self.0.0.lock().unwrap_or_else(PoisonError::into_inner) = 0;
    }

    fn wait(&self, timeout: Duration) -> bool {
        let (count, asked) = &*self.0;
        let count = count.lock().unwrap_or_else(PoisonError::into_inner);
        let (count, _) = asked
            .wait_timeout_while(count, timeout, |count| *count == 0)
            .unwrap_or_else(PoisonError::into_inner);
        *count > 0
    }

    fn ask(&self) {
        let (count, asked) = &*self.0;
        *count.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        asked.notify_all();
    }
}

impl iced_wgpu::graphics::shell::Notifier for Redraws {
    fn request_redraw(&self) {
        self.ask();
    }

    fn invalidate_layout(&self) {
        self.ask();
    }
}

/// The renderer of an [`Offscreen`]; a wgpu one is dropped under [`GPU_SETUP`], as it is made,
/// since dropping it destroys its Vulkan instance. Always `Some` until it is dropped.
struct Renderer(Option<iced::Renderer>);

impl Deref for Renderer {
    type Target = iced::Renderer;

    fn deref(&self) -> &iced::Renderer {
        self.0
            .as_ref()
            .expect("the renderer is only taken when it is dropped")
    }
}

impl DerefMut for Renderer {
    fn deref_mut(&mut self) -> &mut iced::Renderer {
        self.0
            .as_mut()
            .expect("the renderer is only taken when it is dropped")
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        if let Some(renderer @ iced::Renderer::Primary(_)) = self.0.take() {
            let _setup = GPU_SETUP.lock().unwrap_or_else(PoisonError::into_inner);
            // It keeps the instance too.
            forget_device();
            drop(renderer);
        }
    }
}

/// The widget tree of the last frame, reconciled with `view` as iced does between frames.
fn reconcile<'t>(tree: &'t mut Option<Tree>, view: &Element<'_, UiMessage>) -> &'t mut Tree {
    match tree {
        Some(tree) => {
            tree.diff(view.as_widget());
            tree
        }
        empty @ None => empty.insert(Tree::new(view)),
    }
}

/// What a frame's size is.
#[derive(Clone, Copy)]
enum Frame {
    /// This (width, height), whatever the view takes of it.
    Exact((u32, u32)),
    /// What the view takes of this (width, height).
    Fit((u32, u32)),
}

/// The limits of a frame of `size` logical pixels.
fn limits_of((width, height): (u32, u32)) -> layout::Limits {
    // Frame sizes are far below 2^24, where `f32` stops being exact.
    #[expect(clippy::cast_precision_loss, reason = "frame sizes are small integers")]
    layout::Limits::new(Size::ZERO, Size::new(width as f32, height as f32))
}

/// A laid-out `size` rounded up to whole logical pixels, within `max` and at least 1 × 1. A
/// size within a thousandth of a pixel above a whole number is that number.
fn fitted(size: Size, max: (u32, u32)) -> (u32, u32) {
    let edge = |logical: f32, max: u32| {
        let logical = if logical.is_finite() { logical } else { 0.0 };
        // Laid-out sizes are small and non-negative: the result fits a `u32`.
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "laid-out sizes are small and non-negative"
        )]
        let edge = (f64::from(logical) - 1e-3).ceil().max(0.0) as u32;
        edge.clamp(1, max.max(1))
    };
    (edge(size.width, max.0), edge(size.height, max.1))
}

/// `logical` pixels at `scale`, rounded up to whole device pixels. A product within a
/// thousandth of a pixel above a whole number is that number: 1.1 is not exact in `f32`, and
/// 100 logical pixels at 1.1 are 110 device pixels, not 111.
fn physical_edge(logical: u32, scale: f32) -> u32 {
    // Frame sizes and scale factors are small and positive: the result fits a `u32`.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "frame sizes are small integers and the scale is positive"
    )]
    let edge = (f64::from(logical) * f64::from(scale) - 1e-3).ceil() as u32;
    edge.max(1)
}

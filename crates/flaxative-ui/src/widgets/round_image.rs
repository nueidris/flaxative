//! Round pictures on both renderers (#1065).
//!
//! iced's software renderer ignores an image's border radius (`iced_tiny_skia` 0.14.1,
//! `engine.rs` `draw_image` draws the raster without it), so on a machine without a usable
//! GPU every round avatar came out square (only the in-game overlay masked its own). The
//! avatars of the client and of the overlay are masked here, only when the software renderer
//! draws them: [`masked`] is the picture cut to its centred square with the
//! outside of its corners made transparent (anti-aliased), kept per image so it is
//! made once. The wgpu renderer keeps drawing the picture itself with its border radius.
//!
//! [`view`] is a picture of a fixed edge with round corners (an avatar); [`for_renderer`] is
//! the handle a widget that draws its own images (the group DM cluster) passes to
//! `draw_image`. Corners are given to the masks as their share of the edge: [`CIRCLE`] is a
//! full circle and 0 a square.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock, PoisonError};

use iced::advanced::image::{self as advanced_image, Renderer as _};
use iced::advanced::renderer;
use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Widget, layout};
use iced::border::Radius;
use iced::widget::image::{FilterMethod, Handle};
use iced::{ContentFit, Element, Length, Rectangle, Size, mouse};
use image::{ImageBuffer, Rgba, RgbaImage, imageops};

use crate::theme::Theme;

/// At most this many masked pictures are kept; past it the store starts again (an animated
/// avatar makes one per frame).
const MAX_MASKED: usize = 512;

// The GPU atlas has one mip level; bilinear filtering alone samples only four source
// pixels even for a 160px avatar rendered at 32px. Prefilter still images to the physical
// edge while retaining the original shared decoded image for other views.
const MAX_FILTERED_BYTES: usize = 2 * 1024 * 1024;
const MAX_FILTERED_INPUT: u32 = 512;
const MAX_FILTERED_EDGE: u32 = 128;
type FilterKey = (advanced_image::Id, u32);

#[derive(Default)]
struct Filtered {
    handles: HashMap<FilterKey, Handle>,
    order: VecDeque<FilterKey>,
    bytes: usize,
}

thread_local! {
    static VIEW_SCALE: Cell<f32> = const { Cell::new(1.0) };
    static FILTERED: RefCell<Filtered> = RefCell::new(Filtered::default());
}

/// Sets physical pixels per logical unit before building a window's view.
pub(crate) fn set_view_scale(scale: f32) {
    VIEW_SCALE.set(if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    });
}

pub(crate) fn view_scale() -> f32 {
    VIEW_SCALE.get()
}

/// The same still picture, prefiltered only when it is reduced by at least twofold. The
/// integer physical size and source identity keep this cache stable across layout passes.
/// New animated frames bypass this cache: no per-frame CPU filtering or extra uploads.
pub(crate) fn prefiltered(handle: &Handle, logical: f32, scale: f32) -> Handle {
    let Handle::Rgba {
        width,
        height,
        pixels,
        ..
    } = handle
    else {
        return handle.clone();
    };
    let physical = (logical * scale).ceil();
    if !physical.is_finite()
        || !(1.0..=MAX_FILTERED_EDGE as f32).contains(&physical)
        || (*width).max(*height) > MAX_FILTERED_INPUT
    {
        return handle.clone();
    }
    let edge = physical as u32;
    let side = (*width).min(*height);
    if side < 2 * edge {
        return handle.clone();
    }
    let key = (handle.id(), edge);
    FILTERED.with_borrow_mut(|cache| {
        if let Some(cached) = cache.handles.get(&key) {
            return cached.clone();
        }
        let Some(src) = ImageBuffer::<Rgba<u8>, _>::from_raw(*width, *height, pixels.as_ref())
        else {
            return handle.clone();
        };
        let left = (*width - side) / 2;
        let top = (*height - side) / 2;
        // Premultiplied alpha prevents RGB under transparent pixels from bleeding into art.
        let square = RgbaImage::from_fn(side, side, |x, y| {
            let [r, g, b, a] = src.get_pixel(x + left, y + top).0;
            let premultiply = |channel: u8| ((u32::from(channel) * u32::from(a) + 127) / 255) as u8;
            Rgba([premultiply(r), premultiply(g), premultiply(b), a])
        });
        let mut image = imageops::resize(&square, edge, edge, imageops::FilterType::Triangle);
        for pixel in image.pixels_mut() {
            let [r, g, b, a] = pixel.0;
            if a == 0 {
                continue;
            }
            let unpremultiply = |channel: u8| {
                ((u32::from(channel) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
            };
            *pixel = Rgba([unpremultiply(r), unpremultiply(g), unpremultiply(b), a]);
        }
        let bytes = image.as_raw().len();
        let made = Handle::from_rgba(edge, edge, image.into_raw());
        while cache.bytes + bytes > MAX_FILTERED_BYTES {
            let Some(old) = cache.order.pop_front() else {
                break;
            };
            if let Some(Handle::Rgba { pixels, .. }) = cache.handles.remove(&old) {
                cache.bytes -= pixels.len();
            }
        }
        cache.bytes += bytes;
        cache.order.push_back(key);
        cache.handles.insert(key, made.clone());
        made
    })
}

/// The corners of a circle: half of the edge.
pub const CIRCLE: f32 = 0.5;

/// A picture of edge `size` with corners of radius `corner` (`ContentFit::Cover`), at
/// `opacity`.
pub fn view<'a, Message: 'a>(
    handle: Handle,
    size: f32,
    corner: f32,
    opacity: f32,
) -> Element<'a, Message, Theme> {
    view_raw(
        prefiltered(&handle, size, view_scale()),
        size,
        corner,
        opacity,
    )
}

/// Draws an animation frame using its existing handle, not a per-frame image transform.
pub(crate) fn view_raw<'a, Message: 'a>(
    handle: Handle,
    size: f32,
    corner: f32,
    opacity: f32,
) -> Element<'a, Message, Theme> {
    let picture = iced::widget::image(handle.clone())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .content_fit(ContentFit::Cover)
        .opacity(opacity)
        .border_radius(corner)
        .into();
    Element::new(RoundImage {
        picture,
        handle,
        corner: share(corner, size),
        opacity,
    })
}

/// The radii to give a picture so that it shows `corners`: iced's wgpu renderer gives each
/// corner of a picture the radius of the opposite one.
#[must_use]
pub const fn picture_corners(corners: Radius) -> Radius {
    Radius {
        top_left: corners.bottom_right,
        top_right: corners.bottom_left,
        bottom_right: corners.top_left,
        bottom_left: corners.top_right,
    }
}

/// The share of an edge of `size` that a corner of radius `corner` takes.
#[must_use]
pub fn share(corner: f32, size: f32) -> f32 {
    if size > 0.0 {
        (corner / size).clamp(0.0, CIRCLE)
    } else {
        CIRCLE
    }
}

/// The handle to draw `handle` with on `renderer` as a picture with corners of `corner` of its
/// edge: itself on the wgpu renderer (which honours the border radius), [`masked`] on the
/// software renderer.
#[must_use]
pub fn for_renderer(renderer: &iced::Renderer, handle: &Handle, corner: f32) -> Handle {
    if is_software(renderer) {
        masked(handle, corner)
    } else {
        handle.clone()
    }
}

/// Whether `renderer` is iced's software renderer (tiny-skia), the one that ignores an
/// image's border radius.
#[must_use]
pub fn is_software(renderer: &iced::Renderer) -> bool {
    !matches!(renderer, iced::Renderer::Primary(_))
}

/// `handle`'s picture cut to its centred square and to corners of `corner` of its edge, made
/// once per image and corner. A picture that cannot be read here (a file path, undecodable
/// bytes) is given back as it is.
#[must_use]
pub fn masked(handle: &Handle, corner: f32) -> Handle {
    static MASKED: OnceLock<Mutex<HashMap<(advanced_image::Id, u32), Handle>>> = OnceLock::new();
    let store = MASKED.get_or_init(Mutex::default);
    let key = (handle.id(), corner.to_bits());
    if let Some(found) = store
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
    {
        return found.clone();
    }
    let picture = match handle {
        Handle::Rgba {
            width,
            height,
            pixels,
            ..
        } => RgbaImage::from_raw(*width, *height, pixels.to_vec()),
        Handle::Bytes(_, bytes) => image::load_from_memory(bytes)
            .ok()
            .map(image::DynamicImage::into_rgba8),
        // No I/O from the UI: a path is drawn as it is.
        Handle::Path(..) => None,
    };
    let Some(picture) = picture else {
        return handle.clone();
    };
    let round = round(picture, corner);
    let made = Handle::from_rgba(round.width(), round.height(), round.into_raw());
    let mut store = store.lock().unwrap_or_else(PoisonError::into_inner);
    if store.len() >= MAX_MASKED {
        store.clear();
    }
    store.insert(key, made.clone());
    made
}

/// `picture` cut to its centred square, with each pixel's alpha multiplied by how much of it
/// the square with corners of `corner` of its edge covers (sampled 4 × 4 times; straight
/// alpha).
#[must_use]
pub fn round(picture: RgbaImage, corner: f32) -> RgbaImage {
    let side = picture.width().min(picture.height());
    let mut square = if picture.width() == picture.height() {
        picture
    } else {
        image::imageops::crop_imm(
            &picture,
            (picture.width() - side) / 2,
            (picture.height() - side) / 2,
            side,
            side,
        )
        .to_image()
    };
    const SAMPLES: u32 = 4;
    #[expect(clippy::cast_precision_loss, reason = "picture edges are small")]
    let half = side as f32 / 2.0;
    let radius = half * 2.0 * corner.clamp(0.0, CIRCLE);
    // How far a coordinate is past the centre of the corner next to it.
    let past = |at: f32| ((at - half).abs() - (half - radius)).max(0.0);
    for (x, y, pixel) in square.enumerate_pixels_mut() {
        let mut inside = 0u32;
        for sy in 0..SAMPLES {
            for sx in 0..SAMPLES {
                #[expect(clippy::cast_precision_loss, reason = "small pixel coordinates")]
                let (px, py) = (
                    past(x as f32 + (sx as f32 + 0.5) / SAMPLES as f32),
                    past(y as f32 + (sy as f32 + 0.5) / SAMPLES as f32),
                );
                if px * px + py * py <= radius * radius {
                    inside += 1;
                }
            }
        }
        let alpha = u32::from(pixel.0[3]) * inside / (SAMPLES * SAMPLES);
        pixel.0[3] = u8::try_from(alpha).unwrap_or(u8::MAX);
    }
    square
}

/// See [`view`]: iced's image on the wgpu renderer, the masked picture on the software one.
struct RoundImage<'a, Message> {
    picture: Element<'a, Message, Theme>,
    handle: Handle,
    /// See [`share`].
    corner: f32,
    opacity: f32,
}

impl<Message> Widget<Message, Theme, iced::Renderer> for RoundImage<'_, Message> {
    fn size(&self) -> Size<Length> {
        self.picture.as_widget().size()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.picture)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.picture));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.picture
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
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
        if !is_software(renderer) {
            self.picture.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
            return;
        }
        let bounds = layout.bounds();
        if bounds.intersection(viewport).is_none() {
            return;
        }
        // The masked picture is square: drawn over the whole bounds, it is `Cover`.
        let mut image = advanced_image::Image::new(masked(&self.handle, self.corner));
        image.filter_method = FilterMethod::Linear;
        image.opacity = self.opacity;
        image.snap = true;
        renderer.draw_image(image, bounds, bounds);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UiMessage;
    use crate::testing::Offscreen;
    use iced::Color;

    fn dimensions(handle: &Handle) -> (u32, u32) {
        let Handle::Rgba { width, height, .. } = handle else {
            panic!("RGBA pixels")
        };
        (*width, *height)
    }

    fn stripes() -> Handle {
        let image = RgbaImage::from_fn(160, 128, |x, _| {
            let level = if x % 4 == 1 || x % 4 == 2 { 255 } else { 0 };
            Rgba([level, level, level, 255])
        });
        Handle::from_rgba(image.width(), image.height(), image.into_raw())
    }

    #[test]
    fn avatar_prefilter_uses_physical_edge_and_preserves_cache_identity() {
        let image = stripes();
        for (scale, edge) in [(1.0, 32), (1.25, 40), (1.5, 48), (2.0, 64)] {
            let a = prefiltered(&image, 32.0, scale);
            let b = prefiltered(&image, 32.0, scale);
            assert_eq!(dimensions(&a), (edge, edge));
            assert_eq!(
                a.id(),
                b.id(),
                "same asset and physical edge is not re-uploaded"
            );
        }
        assert_eq!(prefiltered(&image, 32.0, 4.0).id(), image.id());
        FILTERED.with_borrow(|cache| assert!(cache.bytes <= MAX_FILTERED_BYTES));
    }

    #[test]
    fn transparent_pixels_do_not_pollute_resampled_avatar_colour() {
        let source = RgbaImage::from_fn(64, 64, |x, _| {
            if x % 2 == 0 {
                Rgba([0, 0, 255, 0])
            } else {
                Rgba([255, 0, 0, 255])
            }
        });
        let source = Handle::from_rgba(64, 64, source.into_raw());
        let result = prefiltered(&source, 16.0, 1.0);
        let Handle::Rgba { pixels, .. } = result else {
            panic!("RGBA pixels")
        };
        assert!(
            pixels
                .chunks_exact(4)
                .all(|p| p[0] == 255 && p[1] == 0 && p[2] == 0)
        );
        assert!(pixels.chunks_exact(4).all(|p| p[3] > 100 && p[3] < 160));
    }

    #[test]
    fn actual_avatar_draw_preserves_subpixel_detail_from_identical_source() {
        let source = stripes();
        let center = |picture: &RgbaImage| {
            let mut error = 0;
            for y in 10..22 {
                for x in 10..22 {
                    error += picture.get_pixel(x, y).0[0].abs_diff(128) as u32;
                }
            }
            error
        };
        let verify = |mut renderer: Offscreen, name: &str| {
            set_view_scale(1.0);
            let before = renderer.render_scaled(
                view_raw::<UiMessage>(source.clone(), 32.0, 16.0, 1.0),
                (32, 32),
                1.0,
                Color::BLACK,
            );
            let after = renderer.render_scaled(
                view::<UiMessage>(source.clone(), 32.0, 16.0, 1.0),
                (32, 32),
                1.0,
                Color::BLACK,
            );
            let before = center(&before);
            let after = center(&after);
            println!(
                "{name}: absolute center error without/with minification filter: {before}/{after}"
            );
            assert!(after <= 144 * 5, "{name}: preserves the stripe average");
            assert!(
                after < before,
                "{name}: one-level sampling should alias the reference"
            );
        };
        verify(Offscreen::tiny_skia(), "software");
        if let Some(renderer) = Offscreen::try_wgpu() {
            verify(renderer, "wgpu");
        }
    }
}

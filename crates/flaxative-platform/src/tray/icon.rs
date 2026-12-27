//! The tray icon's pictures (spec §6), as the original's `D/TrayIconImage.ts` (fork
//! `fluxer_desktop/src/main/TrayIconImage.ts`, ba98441b4): the packaged logo coloured, or a
//! one-colour glyph, with the red "unread" dot in the top-right corner.
//!
//! The selected Veil colour logo is shared with the desktop-entry icon and rasterised with
//! `resvg` (the SVG renderer iced already brings). Pixels are worked on premultiplied, as
//! Electron's bitmaps are, and come out as straight RGBA, which both back ends take.
//!
//! The monochrome glyph differs from the original on purpose (#1538). The original cuts the
//! glyph out of its logo by luminance, which for Flaxative's logo (a white roll on an indigo
//! disc) gave a disc with a roll-shaped hole: a blob at panel sizes. It is drawn instead from
//! its own one-colour pictures of the roll (`packaging/logo/tray/`, [`MonoGlyph`]), cropped to
//! the drawing and centred, as the original crops its glyph (`cropTrayGlyph`, `:125-150`). A
//! back end that wants a margin around it (Linux panels) pads the picture itself.

use std::sync::OnceLock;

use image::RgbaImage;
use resvg::{tiny_skia, usvg};

use flaxative_core::shell::TrayAppearance;

/// The sizes the back ends ask for (SNI `IconPixmap`, the Windows notification area at each
/// scale).
pub const SIZES: [u32; 6] = [16, 22, 24, 32, 48, 64];

/// The dot's colour (`DOT_BGR`, `:23`).
pub const DOT_RGB: [u8; 3] = [0xdd, 0x00, 0x00];

/// The dot's radius, a fraction of the size (`:14`).
const DOT_RADIUS_RATIO: f32 = 0.22;
/// The clear ring around the dot, a fraction of the size (`:15`).
const DOT_GAP_RATIO: f32 = 0.0625;
/// Samples per pixel side for the dot's anti-aliasing (`:16`).
const SUBSAMPLES: u32 = 4;

const LOGO: &[u8] = crate::APP_ICON_SVG;

/// The monochrome glyph the client draws. The other [`MonoGlyph`]s are candidates that
/// `examples/tray_icons.rs` draws for comparison; switching is this one line.
pub const MONO_GLYPH: MonoGlyph = MonoGlyph::Mark;

/// A design of the monochrome glyph (#1538): one-colour pictures of the logo's roll, black on
/// transparent (only their alpha is used), in `packaging/logo/tray/`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MonoGlyph {
    /// The solid roll, its core and the edge of its end cut out, and from
    /// [`MARK_DETAILED_FROM`] up the waves printed on its sheet.
    Mark,
    /// The roll as line art.
    Outline,
    /// The logo's disc as a ring around the solid roll.
    Ring,
}

/// From this size up the [`MonoGlyph::Mark`] has the waves on its sheet; below, they would
/// close up.
pub const MARK_DETAILED_FROM: u32 = 22;

const MONO_MARK: &[u8] = include_bytes!("../../../../packaging/logo/tray/mono-mark.svg");
const MONO_MARK_SMALL: &[u8] =
    include_bytes!("../../../../packaging/logo/tray/mono-mark-small.svg");
const MONO_OUTLINE: &[u8] = include_bytes!("../../../../packaging/logo/tray/mono-outline.svg");
const MONO_RING: &[u8] = include_bytes!("../../../../packaging/logo/tray/mono-ring.svg");

/// The side of the square the glyph is first drawn in to find where it lies.
const CROP_PROBE: u32 = 512;

impl MonoGlyph {
    /// Every design, the client's first.
    pub const ALL: [Self; 3] = [Self::Mark, Self::Outline, Self::Ring];

    /// The design's picture for `size`, with its index in [`PICTURES`].
    fn picture(self, size: u32) -> usize {
        match self {
            Self::Mark if size >= MARK_DETAILED_FROM => 0,
            Self::Mark => 1,
            Self::Outline => 2,
            Self::Ring => 3,
        }
    }
}

/// The monochrome pictures, as [`MonoGlyph::picture`] numbers them.
const PICTURES: [&[u8]; 4] = [MONO_MARK, MONO_MARK_SMALL, MONO_OUTLINE, MONO_RING];

/// Where each of [`PICTURES`] draws ([`drawn_area`]), found once.
static DRAWN_AREAS: [OnceLock<Option<Area>>; PICTURES.len()] =
    [const { OnceLock::new() }; PICTURES.len()];

/// A part of a picture in its own units: left, top, width, height.
type Area = (f32, f32, f32, f32);

/// How the icon is coloured (`TrayIconAppearance` without macOS's `template`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Appearance {
    /// The logo as it is ("Use colored tray icon").
    Colored,
    /// A white glyph: dark task bars and panels.
    White,
    /// A near-black glyph (`#1c1c1c`): Windows with the light system theme.
    Black,
}

impl Appearance {
    /// `resolveTrayIconAppearance` (`:30-39`): the model's choice, and for a monochrome icon
    /// black only on a light system theme (Windows' `AppsUseLightTheme`; Linux passes false).
    #[must_use]
    pub fn resolve(model: TrayAppearance, light_system_theme: bool) -> Self {
        match model {
            TrayAppearance::Colored => Self::Colored,
            TrayAppearance::Mono if light_system_theme => Self::Black,
            TrayAppearance::Mono => Self::White,
        }
    }

    /// The glyph's colour of a monochrome appearance (`GLYPH_BGR`, `:25-28`).
    fn glyph(self) -> Option<[f32; 3]> {
        match self {
            Self::Colored => None,
            Self::White => Some([255.0; 3]),
            Self::Black => Some([28.0; 3]),
        }
    }
}

/// The icon at `size` × `size` pixels, straight (not premultiplied) RGBA. Never panics: a size
/// of 0 is an empty image.
#[must_use]
pub fn render(appearance: Appearance, indicator: bool, size: u32) -> RgbaImage {
    render_with(MONO_GLYPH, appearance, indicator, size)
}

/// [`render`] with the monochrome glyph `glyph` (a coloured icon does not use it).
#[must_use]
pub fn render_with(
    glyph: MonoGlyph,
    appearance: Appearance,
    indicator: bool,
    size: u32,
) -> RgbaImage {
    let base = match appearance.glyph() {
        None => rasterise(size),
        Some(_) => rasterise_glyph(glyph, size),
    };
    let Some(base) = base else {
        return RgbaImage::new(size, size);
    };
    let mut pixels: Vec<[f32; 4]> = base
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| {
            let alpha = f32::from(pixel[3]);
            match appearance.glyph() {
                // One colour, by the picture's alpha (premultiplied).
                Some(colour) => [
                    colour[0] * alpha / 255.0,
                    colour[1] * alpha / 255.0,
                    colour[2] * alpha / 255.0,
                    alpha,
                ],
                None => [
                    f32::from(pixel[0]),
                    f32::from(pixel[1]),
                    f32::from(pixel[2]),
                    alpha,
                ],
            }
        })
        .collect();
    if indicator {
        paint_indicator_dot(&mut pixels, size);
    }
    let mut image = RgbaImage::new(size, size);
    for (out, [r, g, b, a]) in image.pixels_mut().zip(pixels) {
        let alpha = to_u8(a);
        out.0 = if alpha == 0 {
            [0, 0, 0, 0]
        } else {
            let unpremultiply = |channel: f32| to_u8(channel * 255.0 / a);
            [unpremultiply(r), unpremultiply(g), unpremultiply(b), alpha]
        };
    }
    image
}

/// The logo at `size`, premultiplied RGBA; `None` for a size of 0 (or a logo that does not
/// parse, which the tests rule out).
fn rasterise(size: u32) -> Option<Vec<u8>> {
    let tree = usvg::Tree::from_data(LOGO, &usvg::Options::default()).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(size, size)?;
    let tree_size = tree.size();
    let scale = size as f32 / tree_size.width().max(tree_size.height());
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Some(pixmap.take())
}

/// The monochrome glyph at `size`, premultiplied RGBA: the picture cropped to what it draws
/// and scaled so that its longer side fills the square, centred (`cropTrayGlyph`,
/// `D/TrayIconImage.ts:125-150`, done on the vector picture so that it stays sharp). `None` for
/// a size of 0 or a picture that draws nothing (the tests rule both out).
fn rasterise_glyph(glyph: MonoGlyph, size: u32) -> Option<Vec<u8>> {
    let picture = glyph.picture(size);
    let tree = usvg::Tree::from_data(PICTURES[picture], &usvg::Options::default()).ok()?;
    let &(left, top, width, height) = DRAWN_AREAS[picture]
        .get_or_init(|| drawn_area(&tree))
        .as_ref()?;
    let mut pixmap = tiny_skia::Pixmap::new(size, size)?;
    let scale = size as f32 / width.max(height);
    let dx = (size as f32 - width * scale) / 2.0 - left * scale;
    let dy = (size as f32 - height * scale) / 2.0 - top * scale;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, dx, dy),
        &mut pixmap.as_mut(),
    );
    Some(pixmap.take())
}

/// Where the picture draws, in its own units (left, top, width, height): the pixels it covers
/// when drawn at [`CROP_PROBE`] (a mask or a cut-out does not show in the tree's bounds).
fn drawn_area(tree: &usvg::Tree) -> Option<Area> {
    let mut probe = tiny_skia::Pixmap::new(CROP_PROBE, CROP_PROBE)?;
    let tree_size = tree.size();
    let scale = CROP_PROBE as f32 / tree_size.width().max(tree_size.height());
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut probe.as_mut(),
    );
    let (mut left, mut top, mut right, mut bottom) = (u32::MAX, u32::MAX, 0, 0);
    for (index, pixel) in probe.pixels().iter().enumerate() {
        if pixel.alpha() == 0 {
            continue;
        }
        let index = index as u32;
        let (x, y) = (index % CROP_PROBE, index / CROP_PROBE);
        left = left.min(x);
        top = top.min(y);
        right = right.max(x + 1);
        bottom = bottom.max(y + 1);
    }
    (right > left && bottom > top).then(|| {
        (
            left as f32 / scale,
            top as f32 / scale,
            (right - left) as f32 / scale,
            (bottom - top) as f32 / scale,
        )
    })
}

/// How much of the pixel at (`x`, `y`) lies in the circle (`coverage`, `:41-53`).
fn coverage(x: u32, y: u32, centre: (f32, f32), radius: f32) -> f32 {
    let mut hits = 0_u32;
    for sy in 0..SUBSAMPLES {
        let dy = pixel_offset(y, sy) - centre.1;
        for sx in 0..SUBSAMPLES {
            let dx = pixel_offset(x, sx) - centre.0;
            if dx * dx + dy * dy <= radius * radius {
                hits += 1;
            }
        }
    }
    hits as f32 / (SUBSAMPLES * SUBSAMPLES) as f32
}

/// The position of sample `sample` inside pixel `pixel`.
fn pixel_offset(pixel: u32, sample: u32) -> f32 {
    pixel as f32 + (sample as f32 + 0.5) / SUBSAMPLES as f32
}

/// `paintTrayIndicatorDot` (`:103-123`): a clear ring cut into the glyph and the red dot in it,
/// in the top-right corner.
fn paint_indicator_dot(pixels: &mut [[f32; 4]], size: u32) {
    let size_f = size as f32;
    let radius = size_f * DOT_RADIUS_RATIO;
    let cut_radius = radius + size_f * DOT_GAP_RATIO;
    let centre = (size_f - radius, radius);
    let min_x = (centre.0 - cut_radius).floor().max(0.0) as u32;
    let max_y = ((centre.1 + cut_radius).ceil() as u32).min(size);
    for y in 0..max_y {
        for x in min_x..size {
            let cut = coverage(x, y, centre, cut_radius);
            if cut == 0.0 {
                continue;
            }
            let dot = coverage(x, y, centre, radius);
            let Some(pixel) = pixels.get_mut((y * size + x) as usize) else {
                continue;
            };
            for (channel, dot_channel) in pixel.iter_mut().zip(DOT_RGB) {
                *channel = (*channel * (1.0 - cut) + f32::from(dot_channel) * dot).round();
            }
            pixel[3] = (pixel[3] * (1.0 - cut) + 255.0 * dot).round();
        }
    }
}

/// Rounds and clamps a channel value to a byte.
fn to_u8(value: f32) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_logo_parses() {
        assert!(usvg::Tree::from_data(LOGO, &usvg::Options::default()).is_ok());
    }

    #[test]
    fn every_glyph_parses_and_draws() {
        for picture in PICTURES {
            let tree = usvg::Tree::from_data(picture, &usvg::Options::default()).expect("parses");
            assert!(drawn_area(&tree).is_some());
        }
        for glyph in MonoGlyph::ALL {
            assert!(glyph.picture(MARK_DETAILED_FROM) < PICTURES.len());
        }
        assert_ne!(
            MonoGlyph::Mark.picture(MARK_DETAILED_FROM - 1),
            MonoGlyph::Mark.picture(MARK_DETAILED_FROM)
        );
    }
}

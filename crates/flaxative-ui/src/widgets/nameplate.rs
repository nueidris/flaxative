//! A member's banner behind their member-list row (Member cosmetics plan, Task 26; spec §5.9):
//! the picture fills the row, cover-scaled from 5:1, anchored right and cut from the middle
//! vertically ([`cover_rect`]). As on Discord, it shows across the whole row and is dimmed
//! towards the left, never hidden (asked by Charles, 2026-11-27: "on discord the name style
//! banners don't go completely dark on the left side"; spec §5.9's fade to nothing is
//! superseded): one dimming gradient in the row's background colour, at [`DIM_ALPHA_DARK`] or
//! [`DIM_ALPHA_LIGHT`] at the row's left edge, falling on an eased curve
//! ([`gradient_alpha`]) to nothing at [`FADE_END`] of the row's width; the left end of a row
//! shows the banner's own colour, darkened (lightened in Light).
//!
//! Every row has the same dimming, whatever lines it has, as on Discord (Charles, 2026-11-27:
//! "do as Discord does"; a stronger scrim per row drew a boxy, nearly opaque patch behind a
//! row with a custom status or a game clock). Behind the row's text lies a scrim in the
//! background colour at [`SCRIM_ALPHA_DARK`] or [`SCRIM_ALPHA_LIGHT`] ([`scrim_alpha`]),
//! [`SCRIM_PAD`] wider than the text, then eased to nothing over [`SCRIM_FADE`]
//! ([`scrim_at`]; smoothstep, flat at both ends, so that it ends in no edge even where the
//! gradient is already weak). The dimming at a given x is the larger of the gradient and the
//! scrim ([`dimming_at`]), not the two stacked: the scrim is drawn first, as it is, and the
//! gradient over it only where and by as much as it is the darker of the two.
//!
//! The name, the row's first line, keeps [`MIN_CONTRAST`] over the worst banner (white in
//! Dark, black in Light): 4.68:1 in Dark, 5.10:1 in Light, at the start, middle and end of its
//! extent. The other lines are not held to it, as on Discord, where a small line can be hard
//! to read over a very bright banner. Their worst case, measured over a white and a black
//! banner (`tests/member_list_banners.rs` records it, so that it cannot silently get worse):
//! the custom status and the game's line (in the status line's colour since game icons
//! §7.8; the clock is on the Activity cards, which have no banner) 2.91:1 in Dark, 1.99:1 in
//! Light. Offline rows, at their 0.3, show 1.25 to 2.46:1, near what their plain rows have (the
//! name 2.5:1 in Dark on the bare list).
//!
//! iced's image has no mask, so the dimming is quads in the row's background colour drawn over
//! the picture: what the row shows is the picture blended with the background it lies on
//! (`--background-secondary`, the member list's surface). The picture is drawn in a layer
//! clipped to the row (a taller row's picture is wider than the row, and the software
//! renderer does not clip an image to the bounds it is given). The scrim and the gradient are
//! drawn in a layer of their own, above the picture (a layer draws its quads under its
//! images). The row's content goes over all of it: the member list puts the layer under the
//! row in a `stack`, whose later children are drawn in later layers. A gradient has at most 8
//! stops in iced: the gradient's are placed where the curve bends most ([`fit_stops`]).
//!
//! The layer is a box with rounded corners, as Discord's nameplates are (asked by Charles,
//! 2026-11-27), of the radius the channel rows' highlight has (`--radius-md`, 6 px; the
//! member row has no highlight of its own). iced's image has no mask here either (the GPU
//! renderer rounds an image's clip bounds, the software renderer ignores it), so the corners
//! are cut like the dimming is drawn: last, over the picture, the scrim and the gradient, a
//! ring in the colour around the row (the list's surface; on the picker's samples, the
//! sheet's) whose inner edge is the rounded box ([`corner_ring`]). One anti-aliased edge makes
//! the curve: rounding the picture and the dimming as well would lay several half-covered
//! edges on the same pixels, and the picture would show through as a faint outline round the
//! left corners (seen on lavapipe). Where the viewport cuts a row, its edge is square, as any
//! clipped row's: the ring is clipped with the rest.
//!
//! The whole layer is drawn at the row's opacity (the offline rows' 0.3): the picture at that
//! opacity over the background; the dimming is the background itself and keeps its alpha.

use iced::advanced::image::{self as advanced_image, Renderer as _};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Widget, layout};
use iced::gradient::Linear;
use iced::widget::image::Handle;
use iced::{
    Background, Border, Color, Element as IcedElement, Length, Radians, Rectangle, Size, mouse,
};

use crate::theme::{Theme, palette};

/// Where the dimming gradient ends, as a fraction of the row's width from its left: right of
/// it the banner shows whole. Discord's reaches about 60 to 75 % of the row.
pub const FADE_END: f32 = 0.70;
/// The dimming gradient's alpha at the row's left edge in the dark themes: a saturated
/// banner still reads as its colour there (pure red shows as about `#5a1116` on Dark's
/// surface), as on Discord. The text's legibility does not rest on it but on the scrim.
pub const DIM_ALPHA_DARK: f32 = 0.72;
/// The same in the light theme (pure red shows as about `#efb8ba`).
pub const DIM_ALPHA_LIGHT: f32 = 0.78;
/// The scrim's alpha in the dark themes, the same under every row's text, whatever lines it
/// has (Charles, 2026-11-27: "do as Discord does"). The spec's 55 % leaves `text_chat` at
/// 3.4:1 over a white banner in Dark (WCAG asks 4.5:1, which the spec's own contrast test
/// pins); 65 % is the least whole percent that gives the name it with a margin (4.68:1). See
/// `tests/member_list_banners.rs`.
pub const SCRIM_ALPHA_DARK: f32 = 0.65;
/// The scrim's alpha in the light theme (`text_chat` at 5.10:1 over a black banner).
pub const SCRIM_ALPHA_LIGHT: f32 = 0.70;
/// How much wider than the row's text the scrim is.
pub const SCRIM_PAD: f32 = 8.0;
/// How wide the scrim's right end is: past the text and its pad, its alpha eases to none
/// (smoothstep, flat at both ends) over this many pixels, so that it ends in no edge over a
/// banner that contrasts with the list (a dark one in Light most of all), even where the
/// dimming gradient is already weak. 48 px still showed the scrim's end as a soft edge
/// behind a short name in Light (judged on real banners, 2026-11-27); 80 px does not.
pub const SCRIM_FADE: f32 = 80.0;
/// The contrast the row's name keeps over any banner (WCAG 2's AA for body text).
pub const MIN_CONTRAST: f32 = 4.5;
/// A gradient's most stops in iced (`iced_core::gradient::Linear`).
const MAX_STOPS: usize = 8;

/// The dimming gradient's alpha at the row's left edge in `theme`: [`DIM_ALPHA_LIGHT`] in the
/// light theme, else [`DIM_ALPHA_DARK`].
#[must_use]
pub fn dim_alpha(theme: &Theme) -> f32 {
    if palette::is_light(theme) {
        DIM_ALPHA_LIGHT
    } else {
        DIM_ALPHA_DARK
    }
}

/// The dimming gradient's alpha at `t` of the row's width from its left, `left` at the left
/// edge: `left` eased down (smoothstep, flat at both ends so that it shows no band) to none
/// at [`FADE_END`], none from there on.
#[must_use]
pub fn gradient_alpha(left: f32, t: f32) -> f32 {
    if !t.is_finite() || t >= FADE_END {
        return 0.0;
    }
    left * (1.0 - smoothstep(t / FADE_END))
}

/// 0 at `u` <= 0, 1 at `u` >= 1, eased between (flat at both ends).
fn smoothstep(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// The scrim's alpha at `x` px from the left edge of a row `width` wide whose text reaches
/// `text_width`, at `scrim` under the text: `scrim` to [`SCRIM_PAD`] past the text, then
/// eased to none over [`SCRIM_FADE`].
#[must_use]
pub fn scrim_at(x: f32, width: f32, text_width: f32, scrim: f32) -> f32 {
    let end = (text_width + SCRIM_PAD).min(width);
    scrim * (1.0 - smoothstep((x - end) / SCRIM_FADE))
}

/// How much the background covers the banner at `x` px from the row's left edge: the larger
/// of the gradient ([`gradient_alpha`] from `dim`) and the scrim ([`scrim_at`]).
#[must_use]
pub fn dimming_at(x: f32, width: f32, text_width: f32, dim: f32, scrim: f32) -> f32 {
    let t = if width > 0.0 { x / width } else { 1.0 };
    gradient_alpha(dim, t).max(scrim_at(x, width, text_width, scrim))
}

/// The rounded box's corner radius in `theme`: the channel rows' (`--radius-md`,
/// `.channelItemCore { border-radius: 0.375rem }`), the member row having no highlight whose
/// radius it could take.
#[must_use]
pub fn corner_radius(theme: &Theme) -> f32 {
    theme.corner(theme.tokens().radii.md)
}

/// The quad that covers what lies outside the rounded box of `bounds` and `radius` with
/// `color`: a ring `radius` wide around `bounds`, whose inner edge is `bounds` with corners
/// of `radius` (both of iced's renderers draw a border's inner edge with the quad's radius
/// less the border's width). Drawn clipped to the row, only its corners show.
#[must_use]
pub fn corner_ring(bounds: Rectangle, radius: f32, color: Color) -> Quad {
    let width = radius.max(0.0);
    Quad {
        bounds: bounds.expand(width),
        border: Border {
            color,
            width,
            radius: (radius + width).into(),
        },
        ..Quad::default()
    }
}

/// The width to height ratio of a stored banner (640×128, spec §5.2): a picture of no size
/// is laid out as one of this shape.
const BANNER_RATIO: f32 = 5.0;

/// Where a picture of `image`'s size is drawn to cover a row of `row`'s size, in the row's
/// coordinates: scaled to cover it, keeping its shape, its right edge on the row's right edge,
/// and its middle on the row's middle (what overflows above, below and on the left is cut).
/// An empty or broken size is taken as a 5:1 banner.
#[must_use]
pub fn cover_rect(image: Size, row: Size) -> Rectangle {
    let finite = |value: f32| {
        if value.is_finite() {
            value.max(0.0)
        } else {
            0.0
        }
    };
    let row = Size::new(finite(row.width), finite(row.height));
    let image = if finite(image.width) > 0.0 && finite(image.height) > 0.0 {
        image
    } else {
        Size::new(BANNER_RATIO, 1.0)
    };
    let scale = (row.width / image.width).max(row.height / image.height);
    let (width, height) = (image.width * scale, image.height * scale);
    Rectangle {
        x: row.width - width,
        y: (row.height - height) / 2.0,
        width,
        height,
    }
}

/// The scrim's alpha in `theme`: [`SCRIM_ALPHA_LIGHT`] in the light theme, else
/// [`SCRIM_ALPHA_DARK`].
#[must_use]
pub fn scrim_alpha(theme: &Theme) -> f32 {
    if palette::is_light(theme) {
        SCRIM_ALPHA_LIGHT
    } else {
        SCRIM_ALPHA_DARK
    }
}

/// The stops, as (x, alpha) with x from 0 to 1, of a gradient that follows `alpha` over 0..=1
/// with at most iced's 8 stops: its ends, `kinks` (where `alpha` bends sharply), and then,
/// one by one, the sampled point the stops so far miss the most.
#[must_use]
pub fn fit_stops(alpha: impl Fn(f32) -> f32, kinks: &[f32]) -> Vec<(f32, f32)> {
    const SAMPLES: usize = 96;
    #[expect(clippy::cast_precision_loss, reason = "a hundred samples")]
    let mut samples: Vec<f32> = (0..=SAMPLES).map(|i| i as f32 / SAMPLES as f32).collect();
    samples.extend(kinks.iter().copied().filter(|x| (0.0..=1.0).contains(x)));
    samples.sort_by(f32::total_cmp);
    samples.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    let points: Vec<(f32, f32)> = samples.iter().map(|&x| (x, alpha(x))).collect();
    let mut chosen = vec![0, points.len() - 1];
    // The kinks first: interpolating across one rounds its corner off (the scrim's alpha
    // would fall short of its own under the text's last pixels).
    for kink in kinks {
        if chosen.len() < MAX_STOPS
            && let Some(i) = points.iter().position(|p| (p.0 - kink).abs() < 1e-4)
            && !chosen.contains(&i)
        {
            chosen.push(i);
        }
    }
    chosen.sort_unstable();
    let at = |chosen: &[usize], x: f32| {
        let right = chosen
            .iter()
            .position(|&i| points[i].0 >= x)
            .unwrap_or(chosen.len() - 1)
            .max(1);
        let (x0, a0) = points[chosen[right - 1]];
        let (x1, a1) = points[chosen[right]];
        if x1 - x0 <= f32::EPSILON {
            a1
        } else {
            a0 + (a1 - a0) * (x - x0) / (x1 - x0)
        }
    };
    while chosen.len() < MAX_STOPS {
        let worst = points
            .iter()
            .enumerate()
            .filter(|(i, _)| !chosen.contains(i))
            .map(|(i, &(x, a))| (i, (at(&chosen, x) - a).abs()))
            .max_by(|a, b| a.1.total_cmp(&b.1));
        match worst {
            Some((i, error)) if error > 0.002 => {
                chosen.push(i);
                chosen.sort_unstable();
            }
            _ => break,
        }
    }
    chosen.into_iter().map(|i| points[i]).collect()
}

/// The banner layer of a row of `row`'s size: `image` (the banner's still frame, or the frame
/// its animation shows while the row is hovered, `media::State::member_banner`; while it
/// loads, only the corners outside the rounded box, in the list's colour) cover-scaled and
/// dimmed towards the left, and the scrim behind the row's text, which reaches `text_width`
/// from the row's left edge (the avatar and the gap before the text included), at
/// [`scrim_alpha`] whatever the text. Drawn in `theme`'s colours, the picture at `opacity`. Put it under the row's content (`stack(..).push_under(..)`), which is drawn
/// above it.
#[must_use]
pub fn layer<'a, Message: 'a>(
    image: Option<&Handle>,
    row: Size,
    text_width: f32,
    theme: &Theme,
    opacity: f32,
) -> IcedElement<'a, Message, Theme, iced::Renderer> {
    layer_on(
        image,
        row,
        text_width,
        theme,
        opacity,
        theme.colors().background_secondary,
    )
}

/// [`layer`] on a row whose surface lies on `around` (the picker's sample rows, drawn on its
/// sheet): the corners outside the rounded box are drawn in `around`, so the row's own
/// surface shows rounded too. They are drawn whether or not the picture has loaded.
#[must_use]
pub fn layer_on<'a, Message: 'a>(
    image: Option<&Handle>,
    row: Size,
    text_width: f32,
    theme: &Theme,
    opacity: f32,
    around: Color,
) -> IcedElement<'a, Message, Theme, iced::Renderer> {
    let opacity = if opacity.is_finite() {
        opacity.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let text_width = if text_width.is_finite() {
        text_width.max(0.0)
    } else {
        0.0
    };
    IcedElement::new(Nameplate {
        image: image.cloned(),
        row,
        text_width,
        background: theme.colors().background_secondary,
        dim_alpha: dim_alpha(theme),
        scrim_alpha: scrim_alpha(theme),
        radius: corner_radius(theme),
        around,
        opacity,
    })
}

/// See [`layer`].
struct Nameplate {
    image: Option<Handle>,
    row: Size,
    text_width: f32,
    /// The row's background (the member list's surface).
    background: Color,
    /// The gradient's alpha at the row's left edge ([`dim_alpha`]).
    dim_alpha: f32,
    /// The scrim's alpha behind the text ([`scrim_alpha`]).
    scrim_alpha: f32,
    /// The rounded box's corner radius ([`corner_radius`]).
    radius: f32,
    /// The colour around the row: the corners outside the rounded box are drawn in it.
    around: Color,
    opacity: f32,
}

/// The size of the picture behind `handle`, when iced knows it without decoding (a handle of
/// pixels); a banner's shape otherwise.
fn image_size(handle: &Handle) -> Size {
    match handle {
        Handle::Rgba { width, height, .. } =>
        {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a picture's side is far below f32's exact integers"
            )]
            Size::new(*width as f32, *height as f32)
        }
        _ => Size::new(BANNER_RATIO, 1.0),
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Nameplate {
    fn size(&self) -> Size<Length> {
        Size::new(
            Length::Fixed(self.row.width.max(0.0)),
            Length::Fixed(self.row.height.max(0.0)),
        )
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = <Self as Widget<Message, Theme, iced::Renderer>>::size(self);
        layout::Node::new(limits.resolve(size.width, size.height, Size::ZERO))
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        // iced does not clip a new layer to its parent's clip (`iced_graphics` 0.14,
        // `layer::Stack::push_clip`): a row partly scrolled out of a scrollable would draw its
        // dimming over what lies outside it. Everything is clipped to the part of the
        // row in the viewport, and nothing is drawn when none of it is (UI review finding 1).
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        // Until the picture has loaded the row shows as it would without a banner, its
        // corners aside.
        if let Some(handle) = &self.image {
            let cover = cover_rect(image_size(handle), bounds.size());
            let target = Rectangle {
                x: bounds.x + cover.x,
                y: bounds.y + cover.y,
                ..cover
            };
            let mut image = advanced_image::Image::new(handle.clone());
            image.opacity = self.opacity;
            // In a layer of its own, clipped to the row: a picture taller rows scale wider
            // overflows the row's left edge, and the software renderer does not clip an image
            // to the bounds it is given (it drew into the list's padding).
            renderer.with_layer(clip, |renderer| {
                renderer.draw_image(image, target, clip);
            });
        }
        // Above the picture: a layer draws its quads under its images.
        renderer.with_layer(clip, |renderer| {
            if self.image.is_some() {
                self.draw_dimming(renderer, bounds);
            }
            // Last, the corners outside the rounded box, in the colour around the row: one
            // anti-aliased curve over the picture and the dimming, which stay square under
            // it.
            renderer.fill_quad(
                corner_ring(bounds, self.radius, self.around),
                Color::TRANSPARENT,
            );
        });
    }
}

/// The scrim behind a row's text, as it is: `background` at `scrim` to the text's end
/// (`text_width` from the row's left edge) and its pad, then eased to none over
/// [`SCRIM_FADE`] (its stops placed by [`fit_stops`]); the layer's clip cuts what would pass
/// the row's end. Shared with the flag banners (`widgets::flag_banner`), which keep the same
/// contrast rule.
pub(crate) fn draw_scrim(
    renderer: &mut iced::Renderer,
    bounds: Rectangle,
    text_width: f32,
    scrim: f32,
    background: Color,
) {
    if scrim <= 0.0 {
        return;
    }
    let width = bounds.width;
    let end = (text_width + SCRIM_PAD).min(width);
    let reach = end + SCRIM_FADE;
    let stops = fit_stops(
        |fraction| scrim_at(fraction * reach, width, text_width, scrim),
        &[end / reach],
    );
    renderer.fill_quad(
        Quad {
            bounds: Rectangle {
                width: reach,
                ..bounds
            },
            ..Quad::default()
        },
        Background::Gradient(horizontal(&stops, background)),
    );
}

/// A left-to-right gradient of `color` through `stops` (x from 0 to 1, alpha).
pub(crate) fn horizontal(stops: &[(f32, f32)], color: Color) -> iced::Gradient {
    stops
        .iter()
        .fold(
            Linear::new(Radians(std::f32::consts::FRAC_PI_2)),
            |linear, &(x, alpha)| {
                linear.add_stop(
                    x,
                    Color {
                        a: alpha.clamp(0.0, 1.0),
                        ..color
                    },
                )
            },
        )
        .into()
}

impl Nameplate {
    /// The scrim behind the text, then the gradient where it is the darker of the two, over
    /// `bounds`: together, the background at [`dimming_at`] over the picture.
    fn draw_dimming(&self, renderer: &mut iced::Renderer, bounds: Rectangle) {
        let width = bounds.width;
        let scrim = self.scrim_alpha;
        let end = (self.text_width + SCRIM_PAD).min(width);
        draw_scrim(renderer, bounds, self.text_width, scrim, self.background);
        // Over it, the gradient by as much as it is darker than the scrim: the background at
        // `g` over the scrim's `s` gives `g` when it is drawn at `(g - s) / (1 - s)`.
        let reach = width * FADE_END;
        if reach <= 0.0 || self.dim_alpha <= 0.0 {
            return;
        }
        let excess = |fraction: f32| {
            let x = fraction * reach;
            let g = gradient_alpha(self.dim_alpha, x / width);
            let s = scrim_at(x, width, self.text_width, scrim);
            if s >= 1.0 {
                0.0
            } else {
                ((g - s) / (1.0 - s)).max(0.0)
            }
        };
        let kinks = [end / reach, (end + SCRIM_FADE) / reach];
        let stops = fit_stops(excess, &kinks);
        if stops.iter().all(|&(_, alpha)| alpha <= 0.0) {
            return;
        }
        renderer.fill_quad(
            Quad {
                bounds: Rectangle {
                    width: reach,
                    ..bounds
                },
                ..Quad::default()
            },
            Background::Gradient(horizontal(&stops, self.background)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The scrim's right end eases from its alpha to none over `SCRIM_FADE`: flat where it
    /// starts and where it ends (no edge at either), half way at its middle.
    #[test]
    fn scrim_end_is_eased() {
        let (width, text, scrim) = (248.0, 100.0, SCRIM_ALPHA_DARK);
        let end = text + SCRIM_PAD;
        assert!((scrim_at(end, width, text, scrim) - scrim).abs() < 1e-6);
        assert!((scrim_at(end + SCRIM_FADE / 2.0, width, text, scrim) - scrim / 2.0).abs() < 1e-6);
        assert!(scrim_at(end + SCRIM_FADE, width, text, scrim).abs() < 1e-6);
        // Flat at both ends: the first and last pixel of the fade move it by under 1 %.
        assert!(scrim - scrim_at(end + 1.0, width, text, scrim) < 0.01);
        assert!(scrim_at(end + SCRIM_FADE - 1.0, width, text, scrim) < 0.01);
    }

    /// The dimming falls from the left edge to nothing at `FADE_END`, never rising, and is
    /// never less than the scrim under the text.
    #[test]
    fn dimming_never_rises_left_to_right() {
        for (text_width, scrim) in [(60.0, 0.65), (200.0, 0.65), (120.0, 0.70)] {
            let mut last = f32::INFINITY;
            for x in 0..=248 {
                let x = x as f32;
                let dimming = dimming_at(x, 248.0, text_width, DIM_ALPHA_DARK, scrim);
                assert!(dimming <= last + 1e-6, "{x}: {dimming} after {last}");
                if x <= text_width + SCRIM_PAD {
                    assert!(dimming >= scrim);
                }
                last = dimming;
            }
            assert!(
                (dimming_at(0.0, 248.0, text_width, DIM_ALPHA_DARK, scrim)
                    - DIM_ALPHA_DARK.max(scrim))
                .abs()
                    < 1e-6
            );
            assert!(dimming_at(248.0 * FADE_END + 1.0, 248.0, 0.0, DIM_ALPHA_DARK, scrim) < scrim);
        }
    }

    /// The gradient fits in iced's 8 stops, its ends included, and follows the curve within a
    /// hundredth of alpha.
    #[test]
    fn stops_fit_in_eight_and_follow_the_curve() {
        let curve = |t: f32| gradient_alpha(DIM_ALPHA_DARK, t * FADE_END);
        let stops = fit_stops(curve, &[0.3, 0.42]);
        assert!(stops.len() <= MAX_STOPS, "{stops:?}");
        assert_eq!(stops.first().map(|s| s.0), Some(0.0));
        assert_eq!(stops.last().map(|s| s.0), Some(1.0));
        for step in 0..=200 {
            let t = step as f32 / 200.0;
            let right = stops
                .iter()
                .position(|s| s.0 >= t)
                .unwrap_or(stops.len() - 1)
                .max(1);
            let ((x0, a0), (x1, a1)) = (stops[right - 1], stops[right]);
            let drawn = a0 + (a1 - a0) * (t - x0) / (x1 - x0);
            assert!(
                (drawn - curve(t)).abs() < 0.01,
                "{t}: {drawn} for {}",
                curve(t)
            );
        }
    }

    #[test]
    fn a_broken_size_is_a_banner_and_never_nan() {
        let rect = cover_rect(Size::new(0.0, f32::NAN), Size::new(248.0, 40.0));
        assert_eq!(
            rect,
            cover_rect(Size::new(640.0, 128.0), Size::new(248.0, 40.0))
        );
        let rect = cover_rect(Size::new(640.0, 128.0), Size::new(f32::INFINITY, -3.0));
        assert!(
            [rect.x, rect.y, rect.width, rect.height]
                .iter()
                .all(|value| value.is_finite()),
            "{rect:?}"
        );
    }
}

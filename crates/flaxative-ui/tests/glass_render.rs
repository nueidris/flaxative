//! What is behind a popup, blurred where a CSS theme asks for it, next to a blur of the same
//! frame worked out here. It needs a GPU; the frames are left in cargo's temporary directory for
//! tests, to look at.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use flaxative_core::theme_css::{self, Part};
use flaxative_ui::testing::Offscreen;
use flaxative_ui::theme::skin::surface;
use flaxative_ui::theme::{Skin, Theme};
use flaxative_ui::widgets::glass::OnGlass as _;
use flaxative_ui::{Element, UiMessage};
use iced::widget::image::Handle;
use iced::widget::{Space, container, float, stack, text};
use iced::{Length, Padding, Vector};
use image::{Rgba, RgbaImage};

const SIZE: (u32, u32) = (640, 400);
/// Left, top, width and height.
type Area = (u32, u32, u32, u32);
const MODAL: Area = (121, 80, 300, 200);
const TOOLTIP: Area = (330, 210, 200, 120);
const DEVIATION: f32 = 8.0;

const BLUR: &str = "
    [class*='Modal.module__root_'], [class*='Tooltip.module__tooltip_'] {
        background: none; border: none; box-shadow: none; border-radius: 24px;
        backdrop-filter: blur(8px) }
";
const CLEAR: &str = "
    [class*='Modal.module__root_'], [class*='Tooltip.module__tooltip_'] {
        background: none; border: none; box-shadow: none; border-radius: 24px }
";

fn skin(css: &str) -> Arc<Skin> {
    let sheet = theme_css::Theme::parse(css).expect("a style sheet");
    let size = iced::Size::new(1280.0, 720.0);
    Skin::new(&sheet, Theme::DARK, size, false).expect("a theme")
}

fn handle(picture: &RgbaImage) -> Handle {
    Handle::from_rgba(picture.width(), picture.height(), picture.as_raw().clone())
}

/// Stripes that slant, so that a blur along one axis alone would show.
fn stripes() -> Handle {
    handle(&RgbaImage::from_fn(SIZE.0, SIZE.1, |x, y| {
        if (x + y / 2) % 48 < 20 {
            Rgba([0xf0, 0x50, 0x10, 0xff])
        } else {
            Rgba([0x10, 0x30, 0xc0, 0xff])
        }
    }))
}

fn ground(picture: &Handle) -> Element<'static, UiMessage> {
    stack![
        iced::widget::image(picture.clone()),
        text("What is written behind a popup").size(40)
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn popup<'a>(
    part: Part,
    (left, top, width, height): Area,
    content: impl Into<Element<'a, UiMessage>>,
) -> Element<'a, UiMessage> {
    let card = container(content)
        .width(width)
        .height(height)
        .style(surface(part, |_| container::Style::default()))
        .on_glass(part, 0.0);
    container(card)
        .padding(Padding::ZERO.left(left).top(top))
        .into()
}

fn save(name: &str, image: &RgbaImage) {
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.png"));
    image.save(&to).expect("the frame is written");
    println!("{}", to.display());
}

/// The third frame: the first learns the device, and the second is drawn as any other.
fn draw<'a>(name: &str, skin: &Skin, view: impl Fn() -> Element<'a, UiMessage>) -> RgbaImage {
    let mut offscreen = Offscreen::wgpu().with_theme(skin.theme());
    offscreen.render(view(), SIZE);
    offscreen.render(view(), SIZE);
    let image = offscreen.render(view(), SIZE);
    save(name, &image);
    image
}

/// The Gaussian blur of what `image` has in `area`, mirrored at its edges.
fn blurred(image: &RgbaImage, area: Area) -> Vec<[f32; 3]> {
    let (left, top, width, height) = area;
    let (width, height) = (width as usize, height as usize);
    let reach = (DEVIATION * 4.0) as isize;
    let weights: Vec<f32> = (-reach..=reach)
        .map(|step| (-0.5 * (step as f32 / DEVIATION).powi(2)).exp())
        .collect();
    let total: f32 = weights.iter().sum();
    let mirrored = |place: isize, size: usize| {
        let within = place.rem_euclid(2 * size as isize) as usize;
        within.min(2 * size - 1 - within)
    };
    let pass = |from: &[[f32; 3]], across: bool| -> Vec<[f32; 3]> {
        (0..width * height)
            .map(|index| {
                let (x, y) = (index % width, index / width);
                let mut sum = [0.0; 3];
                for (step, weight) in (-reach..=reach).zip(&weights) {
                    let source = if across {
                        y * width + mirrored(x as isize + step, width)
                    } else {
                        mirrored(y as isize + step, height) * width + x
                    };
                    for (sum, value) in sum.iter_mut().zip(from[source]) {
                        *sum += value * weight / total;
                    }
                }
                sum
            })
            .collect()
    };
    let plain: Vec<[f32; 3]> = (0..width * height)
        .map(|index| {
            let (x, y) = ((index % width) as u32, (index / width) as u32);
            let [r, g, b, _] = image.get_pixel(left + x, top + y).0;
            [r, g, b].map(f32::from)
        })
        .collect();
    pass(&pass(&plain, true), false)
}

/// That `shown` has in `area` the blur of what `behind` has there, but for its corners, and
/// around it what `behind` has.
fn assert_blurs(shown: &RgbaImage, behind: &RgbaImage, area: Area) {
    let (left, top, width, height) = area;
    let expected = blurred(behind, area);
    let (mut worst, mut sum, mut count) = (0.0_f32, 0.0_f32, 0.0_f32);
    for (x, y, pixel) in shown.enumerate_pixels() {
        let inside = (left..left + width).contains(&x) && (top..top + height).contains(&y);
        if !inside {
            assert_eq!(
                pixel,
                behind.get_pixel(x, y),
                "around the popup at {x}, {y}"
            );
            continue;
        }
        let (x, y) = (x - left, y - top);
        let corner = 25;
        if (x < corner || x >= width - corner) && (y < corner || y >= height - corner) {
            continue;
        }
        let expected = expected[(y * width + x) as usize];
        for (value, expected) in pixel.0.into_iter().zip(expected) {
            let off = (f32::from(value) - expected).abs();
            worst = worst.max(off);
            sum += off;
            count += 1.0;
        }
    }
    println!("off by {:.2} on average, {worst:.1} at most", sum / count);
    assert!(worst < 8.0 && sum / count < 1.5, "{worst}, {}", sum / count);
    // Outside the round corner.
    assert_eq!(
        shown.get_pixel(left + 1, top + 1),
        behind.get_pixel(left + 1, top + 1)
    );
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn what_is_behind_a_popup_is_blurred_as_a_browser_does() {
    let picture = stripes();
    let view = || stack![ground(&picture), popup(Part::Modal, MODAL, Space::new())].into();
    let plain = draw("glass-none", &skin(CLEAR), view);
    let shown = draw("glass", &skin(BLUR), view);
    assert_blurs(&shown, &plain, MODAL);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn a_popup_over_another_blurs_that_one_with_what_it_shows() {
    let picture = stripes();
    let modal = || {
        let content = container(text("Written in the first").size(40)).padding([110, 60]);
        stack![ground(&picture), popup(Part::Modal, MODAL, content)]
    };
    let skin = skin(BLUR);
    let first = draw("glass-first", &skin, || modal().into());
    let both = draw("glass-both", &skin, || {
        modal()
            .push(popup(Part::Tooltip, TOOLTIP, Space::new()))
            .into()
    });
    assert_blurs(&both, &first, TOOLTIP);
}

/// As the bar over a message does, which is laid out in its row.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn a_popup_that_floats_blurs_what_is_where_it_is_drawn() {
    const UP: f32 = 30.0;
    let picture = stripes();
    let view = || {
        let (left, top, width, height) = MODAL;
        let card = container(Space::new())
            .width(width)
            .height(height)
            .style(surface(Part::Modal, |_| container::Style::default()))
            .on_glass(Part::Modal, 0.0);
        let floating = float(card).translate(|_, _| Vector::new(0.0, -UP));
        stack![
            ground(&picture),
            container(floating).padding(Padding::ZERO.left(left).top(top))
        ]
        .into()
    };
    let plain = draw("glass-floating-none", &skin(CLEAR), view);
    let shown = draw("glass-floating", &skin(BLUR), view);
    assert_blurs(
        &shown,
        &plain,
        (MODAL.0, MODAL.1 - UP as u32, MODAL.2, MODAL.3),
    );
}

/// Drawing the window up to a popup must not make the renderer drop the pictures above it: one
/// this large is loaded on a worker, and would come and go.
#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn a_large_picture_in_a_popup_stays() {
    const COLOR: Rgba<u8> = Rgba([0x20, 0xd0, 0x40, 0xff]);
    let (behind, large) = (stripes(), handle(&RgbaImage::from_pixel(1024, 1024, COLOR)));
    let view = || -> Element<'_, UiMessage> {
        let shown = iced::widget::image(large.clone()).width(120).height(120);
        let content = container(shown).padding(40);
        stack![ground(&behind), popup(Part::Modal, MODAL, content)].into()
    };
    let mut offscreen = Offscreen::wgpu().with_theme(skin(BLUR).theme());
    let middle = (MODAL.0 + 100, MODAL.1 + 100);
    for _ in 0..3 {
        offscreen.render(view(), SIZE);
        std::thread::sleep(Duration::from_millis(400));
    }
    for frame in 0..5 {
        let image = offscreen.render(view(), SIZE);
        assert_eq!(*image.get_pixel(middle.0, middle.1), COLOR, "frame {frame}");
        assert!(
            !offscreen.wait_for_redraw(Duration::from_millis(200)),
            "the renderer loads something again after frame {frame}"
        );
    }
}

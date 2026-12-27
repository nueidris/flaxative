//! Avatars are round on iced's software renderer too (#1065): `iced_tiny_skia` 0.14.1 ignores
//! an image's border radius, so the client masks the picture there, as the overlay does.

use flaxative_ui::UiMessage;
use flaxative_ui::testing::Offscreen;
use flaxative_ui::widgets::round_image::CIRCLE;
use flaxative_ui::widgets::{avatar, group_avatar, round_image};
use fluxer_proto::UserStatus;
use iced::Color;
use iced::widget::image::Handle;
use image::{Rgba, RgbaImage};

const RED: [u8; 4] = [255, 0, 0, 255];

/// A solid red picture, wider than tall (the avatar shows its centred square).
fn red(width: u32, height: u32) -> Handle {
    Handle::from_rgba(width, height, RED.repeat((width * height) as usize))
}

fn is_red(pixel: &Rgba<u8>) -> bool {
    pixel.0[0] > 200 && pixel.0[1] < 40 && pixel.0[2] < 40
}

#[test]
fn the_mask_cuts_the_centred_square_to_a_circle() {
    let picture = RgbaImage::from_pixel(60, 40, Rgba(RED));
    let round = round_image::round(picture, CIRCLE);
    assert_eq!(round.dimensions(), (40, 40));
    // Corners transparent, centre opaque, the edge in between.
    assert_eq!(round.get_pixel(0, 0).0[3], 0);
    assert_eq!(round.get_pixel(39, 39).0[3], 0);
    assert_eq!(round.get_pixel(20, 20).0[3], 255);
    assert_eq!(round.get_pixel(20, 0).0[3], 255);
    let edge = round.get_pixel(5, 5).0[3];
    assert!(edge > 0 && edge < 255, "{edge}");
    // The same picture again is the same masked handle, made once.
    let handle = red(10, 10);
    assert_eq!(
        round_image::masked(&handle, CIRCLE).id(),
        round_image::masked(&handle, CIRCLE).id()
    );
}

#[test]
fn the_mask_can_leave_the_corners_or_a_part_of_them() {
    let alpha = |corner, x, y| {
        let picture = RgbaImage::from_pixel(60, 40, Rgba(RED));
        round_image::round(picture, corner).get_pixel(x, y).0[3]
    };
    assert_eq!([alpha(0.0, 0, 0), alpha(0.0, 39, 39)], [255, 255]);
    // A radius of 10 px: the corner is cut, and 10 px along the edge nothing is.
    assert_eq!([alpha(0.25, 0, 0), alpha(0.25, 10, 0)], [0, 255]);
    assert_eq!(alpha(0.5, 10, 0), 0);
}

#[test]
fn avatars_are_round_on_the_software_renderer() {
    let mut offscreen = Offscreen::tiny_skia();
    let background = offscreen.theme().colors().background_primary;
    let avatar = avatar::view::<UiMessage>(avatar::Source::Image(red(48, 40)), 40.0, None);
    let pixels = offscreen.render(avatar, (40, 40));
    // The centre is the picture, the corners are the window's background.
    assert!(is_red(pixels.get_pixel(20, 20)));
    assert!(is_red(pixels.get_pixel(20, 1)));
    for (x, y) in [(0, 0), (39, 0), (0, 39), (39, 39), (3, 3)] {
        let pixel = pixels.get_pixel(x, y);
        assert!(!is_red(pixel), "({x}, {y}) is {pixel:?}");
        let expected = background.into_rgba8();
        for channel in 0..3 {
            assert!(
                pixel.0[channel].abs_diff(expected[channel]) <= 2,
                "({x}, {y}) is {pixel:?}, the background {expected:?}"
            );
        }
    }
}

#[test]
fn group_avatars_are_round_on_the_software_renderer() {
    let mut offscreen = Offscreen::tiny_skia();
    let cluster = group_avatar::view::<UiMessage>(
        vec![avatar::Source::Image(red(32, 32))],
        40.0,
        None::<UserStatus>,
        Color::BLACK,
    );
    let pixels = offscreen.render(cluster, (40, 40));
    assert!(is_red(pixels.get_pixel(20, 20)));
    assert!(!is_red(pixels.get_pixel(1, 1)));
    assert!(!is_red(pixels.get_pixel(38, 38)));
}

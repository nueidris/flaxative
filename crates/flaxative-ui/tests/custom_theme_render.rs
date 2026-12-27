//! The main screen drawn with a CSS theme: panels apart from each other, with the theme's
//! picture showing between them and through them.
//!
//! The themes are invented for these tests. They need a GPU, and compare no golden: what is
//! asserted is where the colours of the theme are. The frames are left in cargo's temporary
//! directory for tests, to look at.

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use flaxative_core::theme_css;
use flaxative_core::voice::VoiceEvent;
use flaxative_core::{ApiResult, App, CoreEvent, ProfileAnchor, ProfileTab, UserAction};
use flaxative_ui::testing::Offscreen;
use flaxative_ui::theme::{Skin, Theme};
use flaxative_ui::widgets::wallpaper::{self, Backdrop, Layer, Look};
use flaxative_ui::{Local, view};
use flaxative_video::{FrameBus, VideoFrame, VideoKey};
use fluxer_proto::Snowflake;
use iced::mouse;
use image::RgbaImage;
use serde_json::json;

mod common;
use common::{ADA, app_with_history};

const SIZE: (u32, u32) = (1280, 720);

/// Every large area as an opaque colour of its own, 10 px apart.
const APART: &str = "
    :root { --gap: 10px }
    html { background: #000 }
    body::before { content: ''; background: url(https://a.example/b.png) center / cover }
    [class*='AppLayout.module__appLayout_'] { padding: var(--gap); background: none }
    [class*='GuildsLayout.module__guildsLayoutContainer_'],
    [class*='GuildLayout.module__guildLayoutContent_'] { gap: var(--gap) }
    [class*='ChannelIndexPage.module__channelGrid_'] { row-gap: var(--gap) }
    [class*='OutlineFrame.module__divider_'],
    [class*='UserArea.module__separator_'],
    [class*='ChannelIndexPage.module__memberListDivider_'] { display: none }
    [class*='GuildsLayout.module__guildListScrollerWrapper_'] { background: #a00000; width: 84px }
    [class*='GuildNavbar.module__guildNavbarContainer_'] {
        background: #00a000; border-top-left-radius: 24px }
    [class*='ChannelHeader.module__headerWrapper_'] { background: #0000a0 }
    [class*='ChannelHeader.module__headerContainer_'] { background: none }
    [class*='ChannelChatLayout.module__messagesArea_'] { background: #a0a000 }
    [class*='MemberListContainer.module__memberListContainer_'] {
        background: #00a0a0; margin-left: var(--gap) }
";

const RAIL: [u8; 3] = [0xa0, 0, 0];
const NAVBAR: [u8; 3] = [0, 0xa0, 0];
const HEADER: [u8; 3] = [0, 0, 0xa0];
const MESSAGES: [u8; 3] = [0xa0, 0xa0, 0];
const MEMBERS: [u8; 3] = [0, 0xa0, 0xa0];
/// The one colour of the picture behind the client.
const PICTURE: [u8; 3] = [0xe0, 0x60, 0xe0];

fn skin(css: &str) -> Arc<Skin> {
    let sheet = theme_css::Theme::parse(css).expect("a style sheet");
    let size = iced::Size::new(1280.0, 720.0);
    Skin::new(&sheet, Theme::DARK, size, false).expect("a theme")
}

/// `picture` as the file chosen for a layer of `skin`.
fn backdrop(skin: &Skin, layer: Layer, picture: &RgbaImage) -> Option<Backdrop> {
    let mut png = Vec::new();
    picture
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("a picture");
    let look = Look::of(skin, layer).expect("the theme shows a picture there");
    wallpaper::prepare(&png, look).map(Backdrop::Still)
}

fn draw(
    name: &str,
    skin: &Skin,
    picture: &RgbaImage,
    app: &App,
    cursor: mouse::Cursor,
) -> RgbaImage {
    let backdrops = [backdrop(skin, Layer::Wallpaper, picture), None];
    draw_around(name, skin, &backdrops, &FrameBus::new(), app, cursor)
}

fn draw_around(
    name: &str,
    skin: &Skin,
    backdrops: &[Option<Backdrop>; 2],
    frames: &FrameBus,
    app: &App,
    cursor: mouse::Cursor,
) -> RgbaImage {
    let local = local_for(app);
    draw_local(name, skin, backdrops, frames, (app, &local), cursor)
}

fn draw_local(
    name: &str,
    skin: &Skin,
    backdrops: &[Option<Backdrop>; 2],
    frames: &FrameBus,
    (app, local): (&App, &Local),
    cursor: mouse::Cursor,
) -> RgbaImage {
    let mut offscreen = Offscreen::wgpu().with_theme(skin.theme());
    let mut frame = || {
        let window = wallpaper::around(view(app, local), backdrops.clone(), frames, false);
        offscreen.render_at(window, SIZE, cursor)
    };
    frame();
    // A large picture is only there once it is on the GPU.
    std::thread::sleep(std::time::Duration::from_millis(500));
    let image = frame();
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.png"));
    image.save(&to).expect("the frame is written");
    println!("{}", to.display());
    image
}

fn local_for(app: &App) -> Local {
    let mut local = Local::default();
    local.login.sync(app);
    local.account.messages.sync(app);
    common::load_fixture_images(app, &mut local);
    local
}

fn is(pixel: [u8; 3], color: [u8; 3]) -> bool {
    pixel.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 2)
}

fn at(image: &RgbaImage, (x, y): (u32, u32)) -> [u8; 3] {
    let [r, g, b, _] = image.get_pixel(x, y).0;
    [r, g, b]
}

/// The rectangle that holds every pixel of `color`: left, top, right and bottom, the last two
/// after the last pixel.
fn extent(image: &RgbaImage, color: [u8; 3]) -> [u32; 4] {
    let mut found = [u32::MAX, u32::MAX, 0, 0];
    for (x, y, _) in image.enumerate_pixels() {
        if is(at(image, (x, y)), color) {
            found = [
                found[0].min(x),
                found[1].min(y),
                found[2].max(x + 1),
                found[3].max(y + 1),
            ];
        }
    }
    assert_ne!(found[2], 0, "nothing has the colour {color:?}");
    found
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn the_panels_stand_apart_over_the_picture() {
    let skin = skin(APART);
    let [r, g, b] = PICTURE;
    let picture = RgbaImage::from_pixel(64, 36, image::Rgba([r, g, b, 255]));
    let app = app_with_history(Vec::new());
    let image = draw("apart", &skin, &picture, &app, mouse::Cursor::Unavailable);

    let [rail, navbar, header, messages, members] =
        [RAIL, NAVBAR, HEADER, MESSAGES, MEMBERS].map(|color| extent(&image, color));
    println!("{rail:?} {navbar:?} {header:?} {messages:?} {members:?}");
    assert_eq!([rail[0], rail[2]], [10, 10 + 84]);
    assert_eq!(navbar[0], rail[2] + 10);
    assert_eq!(header[0], navbar[2] + 10);
    assert_eq!(messages[0], header[0]);
    assert_eq!(messages[1], header[3] + 10);
    assert_eq!(members[0], messages[2] + 10);
    assert_eq!(members[2], SIZE.0 - 10);
    for gap in [
        (5, 300),
        (rail[2] + 5, 300),
        (navbar[2] + 5, 300),
        (messages[2] + 5, 300),
        (messages[0] + 50, header[3] + 5),
        (SIZE.0 - 5, 300),
    ] {
        assert!(is(at(&image, gap), PICTURE), "{gap:?}");
    }
    // The community's banner has the corners of the channel list: only the first is round.
    let banner_end = navbar[1] - 2;
    assert!(is(at(&image, (navbar[0] + 2, 12)), PICTURE));
    for square in [
        (navbar[2] - 3, 12),
        (navbar[0] + 2, banner_end),
        (navbar[2] - 3, banner_end),
    ] {
        assert!(!is(at(&image, square), PICTURE), "{square:?}");
        assert!(!is(at(&image, square), NAVBAR), "{square:?}");
    }
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn the_community_rail_goes_to_the_right_end() {
    let skin = skin(&format!(
        "{APART} [class*='GuildsLayout.module__guildsLayoutContainer_'] {{ \
         flex-direction: row-reverse }}"
    ));
    let [r, g, b] = PICTURE;
    let picture = RgbaImage::from_pixel(64, 36, image::Rgba([r, g, b, 255]));
    let app = app_with_history(Vec::new());
    let image = draw("right", &skin, &picture, &app, mouse::Cursor::Unavailable);

    let [rail, navbar, messages, members] =
        [RAIL, NAVBAR, MESSAGES, MEMBERS].map(|color| extent(&image, color));
    println!("{rail:?} {navbar:?} {messages:?} {members:?}");
    assert_eq!(navbar[0], 10);
    assert_eq!(members[0], messages[2] + 10);
    assert_eq!(rail[0], members[2] + 10);
    assert_eq!([rail[0], rail[2]], [SIZE.0 - 10 - 84, SIZE.0 - 10]);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn the_community_rail_runs_across_the_screen() {
    let [r, g, b] = PICTURE;
    let picture = RgbaImage::from_pixel(64, 36, image::Rgba([r, g, b, 255]));
    let app = app_with_history(Vec::new());
    let measure = |name: &str, css: &str| {
        let skin = skin(&format!("{APART} {css}"));
        let image = draw(name, &skin, &picture, &app, mouse::Cursor::Unavailable);
        let areas = [RAIL, NAVBAR, HEADER, MESSAGES, MEMBERS].map(|color| extent(&image, color));
        println!("{areas:?}");
        areas
    };

    let [rail, navbar, header, messages, members] = measure(
        "top",
        "[class*='GuildsLayout.module__guildListScrollerWrapper_'] { rotate: -90deg }",
    );
    assert_eq!([rail[0], rail[1], rail[2]], [10, 10, SIZE.0 - 10]);
    assert_eq!(header[1], rail[3] + 10);
    assert_eq!(navbar[0], 10);
    assert_eq!(header[0], navbar[2] + 10);
    assert_eq!(members[0], messages[2] + 10);
    assert_eq!(members[2], SIZE.0 - 10);
    let thickness = rail[3] - rail[1];

    let [rail, _, header, _, members] = measure(
        "bottom",
        "[class*='GuildsLayout.module__guildsLayoutContainer_'] { flex-direction: column-reverse }",
    );
    assert_eq!([rail[0], rail[2]], [10, SIZE.0 - 10]);
    assert_eq!([rail[1], rail[3]], [SIZE.1 - 10 - thickness, SIZE.1 - 10]);
    assert_eq!(header[1], 10);
    assert_eq!(members[3], rail[1] - 10);
}

/// Rounded, see-through panels with a line around them, which light up under the pointer.
const GLASS: &str = "
    :root { --gap: 12px; --line: rgb(255 255 255 / 20%); --background-textarea: transparent;
        --under: calc(100% - var(--gap) - var(--layout-user-area-overlay-height)) }
    body::before { content: ''; background: url(https://a.example/b.png) center / cover }
    [class*='AppLayout.module__appLayout_'] { padding: var(--gap); background: none }
    [class*='GuildsLayout.module__guildsLayoutContainer_'],
    [class*='GuildLayout.module__guildLayoutContent_'] { column-gap: var(--gap) }
    [class*='ChannelIndexPage.module__channelGrid_'] { row-gap: var(--gap) }
    [data-flx='channel.channel-chat-layout.container'] { row-gap: var(--gap); background: none }
    [class*='OutlineFrame.module__divider_'],
    [class*='UserArea.module__separator_'],
    [class*='ChannelIndexPage.module__memberListDivider_'] { display: none }
    [class*='MemberListContainer.module__memberListContainer_'] { margin-left: var(--gap) }
    [class*='GuildsLayout.module__guildListScrollerWrapper_'],
    [class*='GuildNavbar.module__guildNavbarContainer_'] { height: var(--under) }
    [class*='ChannelHeader.module__headerContainer_'] { background: none }
    [data-flx='app.guilds-layout.user-area-wrapper'] { padding: 0; width: calc(
        var(--layout-guild-list-width) + var(--layout-sidebar-width) + var(--gap)) }
    [class*='GuildsLayout.module__guildListScrollerWrapper_'],
    [class*='GuildNavbar.module__guildNavbarContainer_'],
    [data-flx='app.guilds-layout.user-area-wrapper'],
    [class*='ChannelHeader.module__headerWrapper_'],
    [class*='ChannelChatLayout.module__messagesArea_'],
    [data-flx='channel.channel-chat-layout.textarea-area'],
    [class*='MemberListContainer.module__memberListContainer_'] {
        background: rgb(0 0 0 / 50%); border: 1px solid var(--line); border-radius: 20px;
        &:hover { border-color: #00ff00 }
    }
";

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn glass_panels_show_the_picture_and_light_up_under_the_pointer() {
    let skin = skin(GLASS);
    // Bright and dark halves, so that what shows through can be told from a plain panel.
    let picture = RgbaImage::from_fn(1280, 720, |_, y| {
        let level = if y < 360 { 240 } else { 80 };
        image::Rgba([level, 60, 120, 255])
    });
    let over_messages = mouse::Cursor::Available(iced::Point::new(700.0, 300.0));
    let app = app_with_history(Vec::new());
    let image = draw("glass", &skin, &picture, &app, over_messages);

    let lit = extent(&image, [0, 0xff, 0]);
    println!("{lit:?}");
    // The panel under the pointer alone is lit, and half of the picture comes through it.
    let inside = (lit[0] + 100, lit[1] + 30);
    assert!(
        is(at(&image, inside), [120, 30, 60]),
        "{:?}",
        at(&image, inside)
    );
    let below = (inside.0, lit[3] - 30);
    assert!(
        is(at(&image, below), [40, 30, 60]),
        "{:?}",
        at(&image, below)
    );
    // Its corners are cut.
    assert!(is(at(&image, (lit[0] + 1, lit[1] + 1)), [240, 60, 120]));
    assert!(is(at(&image, (lit[2] - 2, lit[3] - 2)), [80, 60, 120]));
    // So are those of the channel list, where the community's banner reaches into them.
    let sidebar_right = lit[0] - 12;
    assert!(is(at(&image, (sidebar_right - 2, 13)), [240, 60, 120]));
}

/// Square avatars with a line for each presence, and the names of two panels.
const MARKS: &str = "
    body::before { content: ''; background: url(https://a.example/b.png) center / cover }
    [class*='AppLayout.module__appLayout_'] { padding: 20px; background: none }
    [class*='GuildsLayout.module__guildsLayoutContainer_'],
    [class*='GuildLayout.module__guildLayoutContent_'] { gap: 20px }
    [data-flx='ui.status-aware-avatar.avatar'] {
        border-radius: 0;
        &[data-flx-status='online'] { outline: 3px solid #00ff00 }
        &[data-flx-status='idle'] { outline: 3px solid #ffff00 }
        &[data-flx-status='dnd'] { outline: 3px solid #ff0000 }
        &[data-flx-status='offline'] { outline: 3px solid #0000ff }
    }
    [class*='GuildNavbar.module__guildNavbarContainer_']::after {
        content: 'channels'; top: -18px; left: 8px; color: #00ffff; font-weight: 700 }
    [class*='ChannelIndexPage.module__channelGrid_'] { row-gap: 20px }
    [class*='ChannelChatLayout.module__messagesArea_']::after {
        content: 'messages'; bottom: 4px; right: 8px; color: #ff00ff; font-weight: 700 }
";

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn avatars_are_square_with_a_line_and_panels_have_their_names() {
    let skin = skin(MARKS);
    let picture = RgbaImage::from_pixel(64, 36, image::Rgba([0, 0, 0, 255]));
    let mut app = app_with_history(Vec::new());
    app.apply(CoreEvent::Gateway(common::dispatch(PRESENCE)));
    let image = draw("marks", &skin, &picture, &app, mouse::Cursor::Unavailable);

    let lines = [[0, 0xff, 0], [0xff, 0xff, 0], [0xff, 0, 0], [0, 0, 0xff]];
    let mut corners = 0;
    for (x, y, _) in image.enumerate_pixels() {
        let color = at(&image, (x, y));
        let starts = lines.contains(&color)
            && x > 0
            && y > 0
            && at(&image, (x - 1, y)) != color
            && at(&image, (x, y - 1)) != color
            && at(&image, (x + 1, y)) == color
            && at(&image, (x, y + 1)) == color;
        corners += u32::from(starts);
    }
    println!("{corners} square lines");
    assert!(corners > 0);

    let name = extent(&image, [0, 0xff, 0xff]);
    println!("name {name:?}");
    // It is over the channel list, in the padding of the window.
    assert!(name[1] < 20 && name[3] <= 24, "{name:?}");
    assert!(name[2] - name[0] > 40, "{name:?}");
    // One line at the lower right of the messages, before the member list.
    let name = extent(&image, [0xff, 0, 0xff]);
    println!("name {name:?}");
    assert!(name[2] - name[0] > 40 && name[3] - name[1] < 20, "{name:?}");
    assert!(name[2] > SIZE.0 - 20 - 264 - 14, "{name:?}");
}

const VIDEO: &str = "
    html { background: #000 }
    body::before { content: ''; background: url(https://a.example/b.webm) center / cover;
        filter: blur(10px) brightness(50%); opacity: .5 }
    [class*='AppLayout.module__appLayout_'] { padding: 40px; background: none }
";

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn a_video_behind_the_client_is_blurred_and_dimmed() {
    let skin = skin(VIDEO);
    let (width, height) = SIZE;
    // Black on the left, white on the right.
    let luma = (0..width * height).map(|at| if at % width < width / 2 { 16 } else { 235 });
    let chroma = vec![128; (width / 2 * (height / 2)) as usize];
    let frame = VideoFrame::i420(width, height, 0, luma.collect(), chroma.clone(), chroma);
    let frames = FrameBus::new();
    frames.publish(VideoKey::Wallpaper, frame);
    let app = app_with_history(Vec::new());
    let cursor = mouse::Cursor::Unavailable;
    let video = [Some(Backdrop::Video), None];
    let image = draw_around("video", &skin, &video, &frames, &app, cursor);

    let level = |x| i32::from(at(&image, (x, SIZE.1 - 20))[0]);
    let levels = [100, 620, 630, 640, 650, 660, 1200].map(level);
    println!("{levels:?}");
    // Half of half of white, and a Gaussian of 10 px between it and black. The blur has seven
    // samples across: at a hard edge it is off by up to half the weight of the middle one.
    for (level, expected) in levels.into_iter().zip([0, 1, 10, 32, 54, 63, 64]) {
        assert!((level - expected).abs() <= 11, "{levels:?}");
    }
    assert!(levels.is_sorted());
    // The client is drawn over it.
    assert_ne!(at(&image, (1200, 300)), at(&image, (1200, SIZE.1 - 20)));
}

const TEXTURE: &str = "
    body::after { content: ''; background: url(https://a.example/c.png); opacity: .5;
        mix-blend-mode: overlay }
";

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn the_texture_blends_with_everything_the_client_draws() {
    let skin = skin(TEXTURE);
    // Stripes of 32 px, white and black, over the whole window.
    let stripes = RgbaImage::from_fn(64, 64, |x, _| {
        let level = if x < 32 { 255 } else { 0 };
        image::Rgba([level, level, level, 255])
    });
    let app = app_with_history(Vec::new());
    let frames = FrameBus::new();
    let cursor = mouse::Cursor::Unavailable;
    let plain = draw_around("plain", &skin, &[None, None], &frames, &app, cursor);
    let texture = [None, backdrop(&skin, Layer::Overlay, &stripes)];
    let image = draw_around("texture", &skin, &texture, &frames, &app, cursor);

    let mut dark = 0;
    let mut bright = 0;
    for (x, y, _) in image.enumerate_pixels() {
        // The colours run into each other where two stripes meet.
        if !(1..31).contains(&(x % 32)) {
            continue;
        }
        let factor = if x % 64 < 32 { 1.5 } else { 0.5 };
        for (was, now) in at(&plain, (x, y)).into_iter().zip(at(&image, (x, y))) {
            let expected = (f32::from(was) * factor).min(255.0);
            assert!(
                (f32::from(now) - expected).abs() <= 2.0,
                "{was} became {now} at {x}, {y}"
            );
            if was < 128 {
                dark += 1;
            } else {
                bright += 1;
            }
        }
    }
    println!("{dark} dark and {bright} bright");
    // Text is drawn after panels: it is under the texture too.
    assert!(dark > 0 && bright > 0);
}

/// No round corners but those of the profile card.
const SQUARE: &str = "
    :root { --background-textarea: #a05000 }
    * { border-radius: 0 }
    [class*='MessageReactions.module__reactionButton_'] { background: #0000a0 }
    [class*='Embed.module__embedFull_'] { background: #a0a000 }
    [class*='ProfileCardLayout.module__profileCard_'] {
        background: #00a0a0; border: 6px solid #a000a0; border-radius: 24px }
";

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn a_theme_without_round_corners_squares_all_but_its_exceptions() {
    let mut app = app_with_parts();
    common::user(
        &mut app,
        UserAction::OpenProfile {
            user_id: Snowflake(ADA),
            guild_id: Some(common::GUILD),
            anchor: ProfileAnchor {
                x: 1024.0,
                y: 132.0,
                width: 248.0,
                height: 40.0,
            },
        },
    );
    answer_profile(&mut app);
    let frames = FrameBus::new();
    let cursor = mouse::Cursor::Unavailable;
    let corners = |image: &RgbaImage, color| {
        // The search bar in the header has the colour of the composer.
        let from = if color == [0xa0, 0x50, 0] { 600 } else { 0 };
        let below = image::imageops::crop_imm(image, 0, from, SIZE.0, SIZE.1 - from).to_image();
        let [left, top, right, bottom] = extent(&below, color);
        let [top, bottom] = [top + from, bottom + from];
        [
            (left, top),
            (right - 1, top),
            (left, bottom - 1),
            (right - 1, bottom - 1),
        ]
        .map(|corner| is(at(image, corner), color))
    };
    let [composer, reaction, card] = [[0xa0, 0x50, 0], [0, 0, 0xa0], [0xa0, 0, 0xa0]];

    let square = draw_around(
        "square",
        &skin(SQUARE),
        &[None, None],
        &frames,
        &app,
        cursor,
    );
    assert_eq!(corners(&square, composer), [true; 4]);
    assert_eq!(corners(&square, reaction), [true; 4]);
    assert_eq!(corners(&square, card), [false; 4]);
    // The banner in the card keeps to the card's round corners.
    let [left, top, right, _] = extent(&square, card);
    for corner in [(left + 9, top + 9), (right - 10, top + 9)] {
        assert!(is(at(&square, corner), card), "{corner:?}");
    }

    // The same theme without the rule for everything keeps the client's own corners.
    let round = skin(&SQUARE.replace("* { border-radius: 0 }", ""));
    let round = draw_around("round", &round, &[None, None], &frames, &app, cursor);
    assert_eq!(corners(&round, composer), [false; 4]);
}

/// The client's own ground and the places of a call, each in a colour of its own.
const CALLS: &str = "
    body::before { content: ''; background: url(https://a.example/b.png) center / cover }
    [class*='AppLayout.module__appLayout_'] { background: #a00000; padding: 10px }
    [class*='DMChannelView.module__callBanner_'] {
        background: #00a000; border: 2px solid #0000a0 }
    [class*='VoiceCallView.module__root_'] {
        background: #a0a000; border: 2px solid #00a0a0 }
";

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn the_ground_and_the_calls_wear_the_theme() {
    let skin = skin(CALLS);
    let [r, g, b] = PICTURE;
    let picture = RgbaImage::from_pixel(64, 36, image::Rgba([r, g, b, 255]));
    let mut app = app_with_history(Vec::new());
    common::user(&mut app, UserAction::SelectGuild(None));
    common::user(&mut app, UserAction::SelectChannel(common::DM_ADA));
    common::call_create(&mut app, &[ADA], &[]);
    let banner = draw("banner", &skin, &picture, &app, mouse::Cursor::Unavailable);
    // The theme gives the ground a colour, so the picture is only behind it.
    assert!(is(at(&banner, (5, 300)), [0xa0, 0, 0]));
    let line = extent(&banner, [0, 0, 0xa0]);
    let inside = extent(&banner, [0, 0xa0, 0]);
    println!("banner {line:?} {inside:?}");
    assert_eq!(line[2], SIZE.0 - 10);
    assert_eq!(inside, [line[0] + 2, line[1] + 2, line[2] - 2, line[3] - 2]);

    common::user(&mut app, UserAction::SelectGuild(Some(common::GUILD)));
    common::user(&mut app, UserAction::SelectChannel(common::HANGOUT));
    let call = draw("call", &skin, &picture, &app, mouse::Cursor::Unavailable);
    let line = extent(&call, [0, 0xa0, 0xa0]);
    let inside = extent(&call, [0xa0, 0xa0, 0]);
    println!("call {line:?} {inside:?}");
    // The member list is beside it.
    assert_eq!([line[2], line[3]], [SIZE.0 - 10 - 264, SIZE.1 - 10]);
    assert_eq!(inside, [line[0] + 2, line[1] + 2, line[2] - 2, line[3] - 2]);
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn a_call_beside_its_chat_and_no_channel_at_all_wear_the_theme() {
    let skin = skin(
        "
        [class*='VoiceCallView.module__root_'] {
            background: #a0a000; border: 2px solid #00a0a0 }
        [class*='ChannelIndexPage.module__emptyStateContent_'] {
            background: #a00000; border: 2px solid #0000a0 }
    ",
    );
    let none = mouse::Cursor::Unavailable;
    let frames = FrameBus::new();
    let mut app = app_with_history(Vec::new());
    common::user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(common::GUILD),
            channel_id: common::HANGOUT,
        },
    );
    let server = include_str!("../../../fixtures/gateway/voice_server_update.json");
    app.apply(CoreEvent::Gateway(common::dispatch(server)));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    common::voice_update(
        &mut app,
        common::voice_state(common::CHARLIE, "amber-kestrel"),
    );
    common::user(&mut app, UserAction::SelectChannel(common::HANGOUT));
    let mut local = local_for(&app);
    local.call.server_voice_chat_open = true;
    let shown = (&app, &local);
    let call = draw_local("server-voice-chat", &skin, &[None, None], &frames, shown, none);
    let line = extent(&call, [0, 0xa0, 0xa0]);
    let inside = extent(&call, [0xa0, 0xa0, 0]);
    println!("call beside chat {line:?} {inside:?}");
    assert_eq!(line[2], SIZE.0 - 264, "right sidebar takes the shared member-list width");
    assert!(line[3] - line[1] > 320, "the call stage is not the compact avatar strip");
    assert_eq!(inside, [line[0] + 2, line[1] + 2, line[2] - 2, line[3] - 2]);

    let mut app = app_with_history(Vec::new());
    app.ui.selected_channel = None;
    let empty = draw_around("empty", &skin, &[None, None], &frames, &app, none);
    let line = extent(&empty, [0, 0, 0xa0]);
    let inside = extent(&empty, [0xa0, 0, 0]);
    println!("no channel {line:?} {inside:?}");
    assert_eq!(line[3], SIZE.1);
    assert_eq!(inside, [line[0] + 2, line[1] + 2, line[2] - 2, line[3] - 2]);
}

/// The parts of messages and of both profiles, each in a colour of its own.
const PARTS: &str = "
    body::before { content: ''; background: url(https://a.example/b.png) center / cover }
    [class*='ChannelItemSurface.module__channelItemSurfaceSelected_'] { background: #a00000 }
    [class*='Message.module__messageMentioned_'] { background: #00a000 }
    [class*='MessageReactions.module__reactionButton_'] {
        background: #0000a0; border-radius: 0 }
    [class*='Embed.module__embedFull_'] { background: #a0a000 }
    [class*='Markup.module__blockquoteContainer_'] { background: #005050 }
    [class*='Markup.module__blockquoteDivider_'] { background: #a00050; border-radius: 0 }
    [class*='ProfileCardLayout.module__profileCard_'] {
        background: #00a0a0; border: 6px solid #a000a0; border-radius: 24px }
    [class*='UserProfilePopout.module__profileCustomStatus_'] {
        background: #a05000; padding: 4px; width: 200px; margin-left: 12px }
    [class*='UserProfileModal.module__modalContainer_'] {
        background: #00a050; border: 3px solid #5000a0; border-radius: 30px }
    [class*='UserProfileShared.module__bioContainer_'] { background: #50a000; padding: 8px }
";

/// Ada's presence, with a custom status.
const PRESENCE: &str = include_str!("../../../fixtures/gateway/presence_update.json");

/// #general with a mention of everyone, a quote, a reaction and an embed.
fn app_with_parts() -> App {
    let mut mention = common::message(common::NEW, ADA, "2026-11-11T13:50:00Z", "Look, @everyone");
    mention.mention_everyone = true;
    let mut value = serde_json::to_value(common::message(
        common::NEW + 1,
        ADA,
        "2026-11-11T13:55:00Z",
        "The notes\n> as agreed",
    ))
    .expect("a message as JSON");
    value["reactions"] = json!([{"emoji": {"id": null, "name": "🎉"}, "count": 2}]);
    value["embeds"] = json!([{"type": "rich", "title": "Notes", "description": "What changed"}]);
    app_with_history(vec![
        mention,
        serde_json::from_value(value).expect("a message"),
    ])
}

fn answer_profile(app: &mut App) {
    let profile = serde_json::from_str(include_str!("../../../fixtures/rest/user_profile.json"))
        .expect("user_profile.json");
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(ADA),
        guild_id: Some(common::GUILD),
        profile: Box::new(profile),
    }));
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn messages_and_the_profile_card_wear_the_theme() {
    let skin = skin(PARTS);
    let [r, g, b] = PICTURE;
    let picture = RgbaImage::from_pixel(64, 36, image::Rgba([r, g, b, 255]));
    let mut app = app_with_parts();
    common::user(
        &mut app,
        UserAction::OpenProfile {
            user_id: Snowflake(ADA),
            guild_id: Some(common::GUILD),
            anchor: ProfileAnchor {
                x: 1024.0,
                y: 132.0,
                width: 248.0,
                height: 40.0,
            },
        },
    );
    answer_profile(&mut app);
    app.apply(CoreEvent::Gateway(common::dispatch(PRESENCE)));
    let image = draw("card", &skin, &picture, &app, mouse::Cursor::Unavailable);

    for part in [[0xa0, 0, 0], [0, 0xa0, 0], [0, 0, 0xa0], [0xa0, 0xa0, 0]] {
        println!("{part:?} {:?}", extent(&image, part));
    }
    let quote = extent(&image, [0, 0x50, 0x50]);
    let bar = extent(&image, [0xa0, 0, 0x50]);
    println!("quote {quote:?}, bar {bar:?}");
    assert_eq!([bar[1], bar[3]], [quote[1], quote[3]]);
    assert!(bar[2] <= quote[0] && quote[2] - quote[0] > 100);
    let [left, top, right, bottom] = extent(&image, [0xa0, 0, 0xa0]);
    let status = extent(&image, [0xa0, 0x50, 0]);
    println!("card {left} {top} {right} {bottom}, status {status:?}");
    assert_eq!(right - left, 305);
    assert!(status[0] >= left + 6 + 12 && status[2] < right - 6);
    assert_eq!(status[2] - status[0], 200);
    // The banner starts inside the line and leaves its round corners alone.
    let line = [0xa0, 0, 0xa0];
    let middle = u32::midpoint(left, right);
    assert!(is(at(&image, (middle, top + 5)), line));
    assert!(!is(at(&image, (middle, top + 7)), line));
    for corner in [(left + 9, top + 9), (right - 10, top + 9)] {
        assert!(is(at(&image, corner), line), "{corner:?}");
    }
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn a_popup_blurs_the_client_behind_it() {
    const GLASS: &str = "
        body::before { content: ''; background: url(https://a.example/b.png) center / cover }
        [class*='AppLayout.module__appLayout_'],
        [data-flx='channel.channel-chat-layout.container'],
        [class*='ChannelChatLayout.module__messagesArea_'] { background: none }
        [class*='ProfileCardLayout.module__profileCard_'] {
            background: rgb(0 0 0 / 40%); border: 2px solid #a000a0; border-radius: 24px;
            backdrop-filter: blur(8px) }
    ";
    let stripes = RgbaImage::from_fn(SIZE.0, SIZE.1, |x, _| {
        image::Rgba(if x % 8 < 4 {
            [0xf0, 0xf0, 0xf0, 0xff]
        } else {
            [0x10, 0x10, 0x10, 0xff]
        })
    });
    let mut app = app_with_parts();
    common::user(
        &mut app,
        UserAction::OpenProfile {
            user_id: Snowflake(ADA),
            guild_id: Some(common::GUILD),
            anchor: ProfileAnchor {
                x: 1024.0,
                y: 132.0,
                width: 248.0,
                height: 40.0,
            },
        },
    );
    answer_profile(&mut app);
    let none = mouse::Cursor::Unavailable;
    let clear = GLASS.replace("blur(8px)", "none");
    let plain = draw("popup-plain", &skin(&clear), &stripes, &app, none);
    let glass = draw("popup-glass", &skin(GLASS), &stripes, &app, none);

    let [left, top, right, bottom] = extent(&plain, [0xa0, 0, 0xa0]);
    assert_eq!(
        extent(&glass, [0xa0, 0, 0xa0]),
        [left, top, right, bottom],
        "the card stays where it is"
    );
    // Pixels far from the one before them: the stripes, unless they are blurred, and the text.
    let edges = |image: &RgbaImage| {
        let columns = left + 24..right - 24;
        columns
            .flat_map(|x| (top + 24..bottom - 24).map(move |y| (x, y)))
            .filter(|(x, y)| at(image, (*x, *y))[1].abs_diff(at(image, (x - 1, *y))[1]) > 40)
            .count()
    };
    let (sharp, blurred) = (edges(&plain), edges(&glass));
    println!("{sharp} edges without the blur, {blurred} with it");
    assert!(blurred * 4 < sharp);
    for (x, y, pixel) in glass.enumerate_pixels() {
        if !(left..right).contains(&x) || !(top..bottom).contains(&y) {
            assert_eq!(pixel, plain.get_pixel(x, y), "around the card at {x}, {y}");
        }
    }
}

#[test]
#[ignore = "needs a Vulkan adapter; run by `cargo xtask ci` when FLUXER_SCREENSHOT_TESTS=1"]
fn the_full_profile_wears_the_theme() {
    let skin = skin(PARTS);
    let [r, g, b] = PICTURE;
    let picture = RgbaImage::from_pixel(64, 36, image::Rgba([r, g, b, 255]));
    let mut app = app_with_parts();
    common::user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: Snowflake(ADA),
            guild_id: Some(common::GUILD),
            tab: ProfileTab::Overview,
        },
    );
    answer_profile(&mut app);
    let image = draw("profile", &skin, &picture, &app, mouse::Cursor::Unavailable);

    let line = [0x50, 0, 0xa0];
    let [left, top, right, bottom] = extent(&image, line);
    let bio = extent(&image, [0x50, 0xa0, 0]);
    println!("profile {left} {top} {right} {bottom}, bio {bio:?}");
    assert!(bio[0] > left + 3 && bio[2] < right - 3);
    let middle = u32::midpoint(left, right);
    assert!(is(at(&image, (middle, top + 2)), line));
    assert!(!is(at(&image, (middle, top + 4)), line));
    // The line follows the corner, and the banner stays inside it.
    for corner in [(left + 9, top + 9), (right - 10, top + 9)] {
        assert!(is(at(&image, corner), line), "{corner:?}");
    }
}

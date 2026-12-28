//! The lightbox over the main screen (#609, #610, #611), through iced's widget protocol with
//! the software renderer: no window, no GPU.
//!
//! - #610: nothing of the screen floats over the lightbox (the hover bar of the message the
//!   pointer was on is an iced overlay, which a stack draws over every layer), and opening
//!   it leaves no message hovered.
//! - #611: a click on the backdrop closes it, as in the original (`MediaModal.tsx`
//!   `.modalBackdrop` and `usePanZoomSurface.ts` `onBackdropTap`); a click on the picture or
//!   a drag does not.
//! - #609: a picture that could not be loaded says so instead of staying an empty box.

use std::sync::Arc;

use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::images::{self, ImageError, ImageLoader, Images, LoadedImage};
use flaxative_ui::screens::main::media::Hovered;
use flaxative_ui::screens::main::{self, Message, media_viewer, messages};
use flaxative_ui::widgets::message_content::{MediaPolicy, attachments};
use fluxer_proto::{Message as ProtoMessage, Snowflake};
use iced::futures::future::BoxFuture;
use iced::{Event, Point, Size, mouse};
use serde_json::{Value, json};
use url::Url;

mod common;
use common::{ADA, GENERAL, app_with_history};

mod headless;
use headless::Harness;

const PICTURE: Snowflake = Snowflake(1_554_260_000_000_000_200);
const HISTORY: &str = include_str!("../../../fixtures/textchat/history.json");
/// The text of a picture that failed to load ([`media_viewer::LOAD_FAILED_TEXT`]).
const FAILED: &str = "This image could not be loaded.";

/// ada's one picture: 1080 × 1350 (in the harness's 900 × 600 window, 384 × 480 in the
/// middle: x 258–642, y 60–540).
fn picture_message() -> ProtoMessage {
    serde_json::from_value(json!({
        "id": PICTURE.0.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "",
        "timestamp": "2026-11-11T14:00:00.000Z",
        "attachments": [{
            "id": "1554260000000000201",
            "filename": "sticker.png",
            "content_type": "image/png",
            "size": 364_500,
            "url": "https://fluxer.forked.io/media/attachments/1/2/sticker.png",
            "proxy_url": "https://fluxer.forked.io/media/attachments/1/2/sticker.png",
            "width": 1080,
            "height": 1350,
            "flags": 0
        }]
    }))
    .expect("a picture message")
}

fn open(app: &mut App, message_id: Snowflake) {
    app.apply(CoreEvent::User(UserAction::OpenMedia {
        channel_id: GENERAL,
        message_id,
        index: 0,
    }));
}

/// The lightbox measured the harness's window, as its sensor does in the app.
fn measured(harness: &Harness, app: &App) -> Local {
    let mut local = Local::default();
    let size = harness.size();
    let _ = main::update(
        &mut local,
        Message::MediaViewer(media_viewer::Message::Viewport(Size::new(
            size.width,
            size.height,
        ))),
        app,
    );
    local
}

/// The store actions of a click at `at` (the pointer moved there first), as the shell hands
/// the published messages to `main::update`.
fn click(harness: &mut Harness, local: &mut Local, app: &App, at: Point) -> Vec<UserAction> {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    let mut published = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    published.extend(harness.click(&mut frame, at, mouse::Button::Left));
    drop(frame);
    published
        .into_iter()
        .flat_map(|message| main::update(local, message, app))
        .collect()
}

fn closes(actions: &[UserAction]) -> bool {
    actions
        .iter()
        .any(|action| matches!(action, UserAction::CloseMedia))
}

/// #610: the hover bar of the hovered message floats over the screen, but not over the
/// lightbox: with the lightbox open, nothing of the screen floats at all.
#[test]
fn nothing_of_the_screen_floats_over_the_lightbox() {
    let mut app = app_with_history(vec![picture_message()]);
    let mut local = Local::default();
    local.media.hover(Hovered::Message(PICTURE));
    let mut harness = Harness::new();

    let model = main::model(&app);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    assert!(
        harness.overlay(&mut frame).is_some(),
        "the hovered message's bar floats over the list"
    );
    drop(frame);

    open(&mut app, PICTURE);
    let model = main::model(&app);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    assert!(
        harness.overlay(&mut frame).is_none(),
        "something of the screen is drawn over the lightbox"
    );
}

/// #610: opening the lightbox from a message leaves it (and its bar) unhovered.
#[test]
fn opening_the_lightbox_clears_the_hover() {
    let app = app_with_history(vec![picture_message()]);
    let mut local = Local::default();
    local.media.hover(Hovered::Message(PICTURE));
    local.account.messages.actions.bar_hovered = Some(PICTURE);

    let actions = main::update(
        &mut local,
        Message::Messages(messages::Message::Attachment {
            message: PICTURE,
            event: attachments::Message::Open(0),
        }),
        &app,
    );
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, UserAction::OpenMedia { .. }))
    );
    assert!(!local.media.is_hovered(Hovered::Message(PICTURE)));
    assert_eq!(local.account.messages.actions.bar_hovered, None);
}

/// #611: a click on the backdrop closes the lightbox; one on the picture, or a drag that
/// starts on the backdrop, does not.
#[test]
fn a_click_on_the_backdrop_closes() {
    let mut app = app_with_history(vec![picture_message()]);
    open(&mut app, PICTURE);
    let mut harness = Harness::new();
    let mut local = measured(&harness, &app);

    // On the picture (it is 384 × 480 in the middle).
    for at in [Point::new(450.0, 300.0), Point::new(270.0, 80.0)] {
        assert!(
            !closes(&click(&mut harness, &mut local, &app, at)),
            "a click on the picture at {at:?} closed"
        );
    }

    // A drag from the backdrop.
    let model = main::model(&app);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let from = Point::new(100.0, 300.0);
    let to = Point::new(160.0, 300.0);
    let mut published = harness.event(
        &mut frame,
        from,
        &Event::Mouse(mouse::Event::CursorMoved { position: from }),
    );
    published.extend(harness.event(
        &mut frame,
        from,
        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
    ));
    published.extend(harness.event(
        &mut frame,
        to,
        &Event::Mouse(mouse::Event::CursorMoved { position: to }),
    ));
    published.extend(harness.event(
        &mut frame,
        to,
        &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ));
    drop(frame);
    let actions: Vec<UserAction> = published
        .into_iter()
        .flat_map(|message| main::update(&mut local, message, &app))
        .collect();
    assert!(!closes(&actions), "a drag closed");

    // Beside the picture, left and right of it.
    for at in [Point::new(100.0, 300.0), Point::new(800.0, 200.0)] {
        assert!(
            closes(&click(&mut harness, &mut local, &app, at)),
            "a click on the backdrop at {at:?} did not close"
        );
    }
}

/// #611: beside a video (which does not zoom or pan), a click on the backdrop closes too.
#[test]
fn a_click_beside_a_video_closes() {
    let history: Value = serde_json::from_str(HISTORY).expect("the textchat history");
    let video: ProtoMessage = serde_json::from_value(
        history["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .find(|message| message["id"] == json!("1554253271554588672"))
            .expect("the video message")
            .clone(),
    )
    .expect("a message");
    let mut app = app_with_history(vec![video.clone()]);
    open(&mut app, video.id);
    let viewer = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    assert!(viewer.is_video);
    let mut harness = Harness::new();
    let mut local = measured(&harness, &app);
    assert!(closes(&click(
        &mut harness,
        &mut local,
        &app,
        Point::new(8.0, 300.0)
    )));
}

/// A loader whose loads never finish: the test says how they end.
struct Pending;

impl ImageLoader for Pending {
    fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        Box::pin(std::future::pending())
    }
}

/// #609: while the picture loads, its box is empty; when the load fails, the box says so.
#[test]
fn a_picture_that_failed_to_load_says_so() {
    let mut app = app_with_history(vec![picture_message()]);
    open(&mut app, PICTURE);
    let mut harness = Harness::new();
    let mut local = measured(&harness, &app);
    local.media.images = Images::new(Arc::new(Pending));
    let viewer = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    let url = media_viewer::picture_url(&viewer).expect("a URL");
    let _ = local.media.images.request(&url);

    let model = main::model(&app);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    assert!(
        !harness.texts(&mut frame).iter().any(|text| text == FAILED),
        "still loading"
    );
    drop(frame);

    local.media.images.update(images::Message::Loaded {
        load_id: local.media.images.loading_id(&url).expect("load in flight"),
        url,
        result: Err(ImageError("not a decodable image".to_owned())),
    });
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    assert!(
        harness.texts(&mut frame).iter().any(|text| text == FAILED),
        "the failed picture is an empty box"
    );
}

/// #1563: the loaded picture is drawn in the lightbox, whole and centred: ada's 1080 × 1350
/// picture, a solid red one, fills x 258–642, y 60–540 of the 900 × 600 window.
#[test]
fn the_loaded_picture_is_drawn_whole_and_centred() {
    let mut app = app_with_history(vec![picture_message()]);
    open(&mut app, PICTURE);
    let mut harness = Harness::new();
    let mut local = measured(&harness, &app);
    let viewer = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    let url = media_viewer::picture_url(&viewer).expect("a URL");
    let red = image::RgbaImage::from_pixel(1080, 1350, image::Rgba([255, 0, 0, 255]));
    local.media.images.insert(url, LoadedImage::Still(red));
    let model = main::model(&app);
    let frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let pixels = harness.draw(&frame, Point::new(1.0, 1.0), "lightbox_tall_picture");
    let red = |[r, g, b, _]: [u8; 4]| r > 200 && g < 40 && b < 40;
    for (x, y) in [(450, 300), (262, 64), (638, 536), (262, 536), (638, 64)] {
        assert!(
            red(headless::pixel(&pixels, x, y)),
            "({x}, {y}) is {:?}",
            headless::pixel(&pixels, x, y)
        );
    }
    for (x, y) in [(250, 300), (650, 300), (450, 50), (450, 550)] {
        assert!(
            !red(headless::pixel(&pixels, x, y)),
            "({x}, {y}) is outside the picture"
        );
    }
}

//! Attachment actions in the lightbox and on an attachment's hover toolbar (Daily use 37a,
//! spec §3.9, #376, #317): which buttons show for whom and in which order
//! (`MediaControls.tsx`, `MediaContainer.tsx`), "Delete attachment" through the confirm with
//! Shift skipping it (`useDeleteAttachment.tsx`), the star and "Add to saved media"
//! (`useMediaFavorite.tsx`, `AddFavoriteMemeModal.tsx`), "Copy media to clipboard" and
//! "Forward media", and the group icon's crop step (`AssetCropModal.tsx`,
//! `ImageCropModal.tsx`).

use std::collections::HashSet;
use std::path::PathBuf;

use flaxative_core::chat::port::{FilePurpose, FileRef, FileSource, FilesPicked};
use flaxative_core::{ApiRequest, App, CoreEvent, Effect, MediaItem, UserAction};
use flaxative_ui::screens::main::dms::group_settings::{
    self, Crop, CropShape, can_skip, crop_frame, crop_geometry,
};
use flaxative_ui::screens::main::media_viewer::{self, Tool};
use flaxative_ui::screens::main::message_actions::forward;
use flaxative_ui::screens::main::modals::add_saved_media::{self, Favorite};
use flaxative_ui::screens::main::{self as main, dms, messages};
use flaxative_ui::widgets::message_content::attachments::{self, Ctx, HoverTool};
use flaxative_ui::widgets::message_content::{MediaPolicy, audio};
use fluxer_proto::{Message, Snowflake};
use iced::{Size, Vector};
use serde_json::json;

mod common;
use common::{CHARLIE, GENERAL, GROUP_DM, app_with_history, textchat_app};

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

const MINE: Snowflake = Snowflake(1_554_249_000_000_000_501);
const THEIRS: Snowflake = Snowflake(1_554_249_000_000_000_502);
const PHOTO: Snowflake = Snowflake(1_554_249_000_000_000_601);
const SAVED: Snowflake = Snowflake(1_554_249_000_000_000_602);
const SONG: Snowflake = Snowflake(1_554_249_000_000_000_603);
const OTHER_PHOTO: Snowflake = Snowflake(1_554_249_000_000_000_604);
const SAVED_HASH: &str = "0000000000000000aaaa000000000000";

fn attachment(
    id: Snowflake,
    filename: &str,
    content_type: &str,
    hash: Option<&str>,
) -> serde_json::Value {
    json!({
        "id": id.to_string(),
        "filename": filename,
        "content_type": content_type,
        "content_hash": hash,
        "size": 160_000,
        "url": format!("https://fluxer.forked.io/media/attachments/{GENERAL}/{id}/{filename}"),
        "proxy_url": format!("https://fluxer.forked.io/media/attachments/{GENERAL}/{id}/{filename}"),
        "width": 800,
        "height": 600,
    })
}

fn message(id: Snowflake, author: u64, attachments: Vec<serde_json::Value>) -> Message {
    let mut message = common::message(id.0, author, "2026-11-11T13:00:00Z", "");
    message.attachments =
        serde_json::from_value(serde_json::Value::Array(attachments)).expect("attachments");
    message
}

/// #general with the user's message (two pictures, the second saved, and a song) and Ada's
/// (one picture); the saved one is among the saved media.
fn app() -> App {
    let mut song = attachment(SONG, "song.ogg", "audio/ogg", None);
    song["duration"] = json!(180.0);
    song.as_object_mut().expect("object").remove("width");
    let mut app = app_with_history(vec![
        message(
            MINE,
            CHARLIE,
            vec![
                attachment(
                    PHOTO,
                    "beach.png",
                    "image/png",
                    Some("0000000000000000bbbb000000000000"),
                ),
                attachment(SAVED, "cat.png", "image/png", Some(SAVED_HASH)),
                song,
            ],
        ),
        message(
            THEIRS,
            common::ADA,
            vec![attachment(OTHER_PHOTO, "dog.png", "image/png", None)],
        ),
    ]);
    app.chat.expressions.memes.push(
        serde_json::from_value(json!({
            "id": "1554249000000000999",
            "user_id": CHARLIE.to_string(),
            "name": "cat",
            "alt_text": null,
            "tags": [],
            "attachment_id": "1554249000000000998",
            "filename": "cat.png",
            "content_type": "image/png",
            "content_hash": SAVED_HASH,
            "size": 160000,
            "width": 800,
            "height": 600,
            "duration": null,
            "url": "https://fluxer.forked.io/media/memes/cat.png",
            "is_gifv": false,
        }))
        .expect("a saved media item"),
    );
    app
}

fn open_viewer(app: &mut App, message_id: Snowflake, index: usize) {
    app.apply(CoreEvent::User(UserAction::OpenMedia {
        channel_id: GENERAL,
        message_id,
        index,
    }));
}

/// The lightbox's toolbar: the author's pictures have "Delete attachment", anyone's the star
/// (filled for a saved one), Copy media, Download, Reply and Forward, in the original's order;
/// the channel's media policy hides the links and copies.
#[test]
fn viewer_toolbar_items_by_permission() {
    let mut app = app();
    open_viewer(&mut app, MINE, 0);
    let model = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    assert_eq!(
        media_viewer::toolbar(&model),
        vec![
            Tool::Close,
            Tool::Gap,
            Tool::OpenInBrowser,
            Tool::CopyLink,
            Tool::CopyMedia,
            Tool::Favorite { saved: false },
            Tool::Download,
            Tool::Delete,
            Tool::Gap,
            Tool::RotateCounterclockwise,
            Tool::RotateClockwise,
            Tool::Reset,
            Tool::ZoomIn,
            Tool::ZoomOut,
            Tool::LargeGap,
            Tool::Reply,
            Tool::Forward,
        ]
    );
    let labels: Vec<&str> = media_viewer::toolbar(&model)
        .into_iter()
        .map(Tool::label)
        .filter(|label| !label.is_empty())
        .collect();
    assert_eq!(
        labels,
        [
            "Close media viewer",
            "Open in browser",
            "Copy link",
            "Copy media to clipboard",
            "Add to favorites",
            "Download media",
            "Delete attachment",
            "Rotate counterclockwise",
            "Rotate clockwise",
            "Reset media position",
            "Zoom in",
            "Zoom out",
            "Reply to message",
            "Forward media",
        ]
    );

    // The saved picture: the filled star, "Remove from favorites".
    open_viewer(&mut app, MINE, 1);
    let model = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    assert!(media_viewer::toolbar(&model).contains(&Tool::Favorite { saved: true }));
    assert_eq!(
        Tool::Favorite { saved: true }.label(),
        "Remove from favorites"
    );

    // Someone else's picture: no Delete.
    open_viewer(&mut app, THEIRS, 0);
    let model = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    let tools = media_viewer::toolbar(&model);
    assert!(!tools.contains(&Tool::Delete));
    assert!(tools.contains(&Tool::Forward) && tools.contains(&Tool::CopyMedia));

    // "Show the delete button" off: no Delete on the user's own either.
    if let Some(settings) = std::sync::Arc::make_mut(&mut app.machine).settings.as_mut() {
        settings.chat.settings.show_media_delete_button = false;
    }
    open_viewer(&mut app, MINE, 0);
    let model = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    assert!(
        !media_viewer::toolbar(&model).contains(&Tool::Delete) || app.machine.settings.is_none()
    );

    // A channel that hides downloads: no links, no copy, no download.
    let model = media_viewer::model(&app, MediaPolicy { downloads: false }).expect("the lightbox");
    let tools = media_viewer::toolbar(&model);
    for hidden in [
        Tool::OpenInBrowser,
        Tool::CopyLink,
        Tool::CopyMedia,
        Tool::Download,
    ] {
        assert!(!tools.contains(&hidden), "{hidden:?}");
    }

    // The hover toolbar of a picture: Delete, Download, the star, in that order; only the
    // star on someone else's.
    let revealed = HashSet::new();
    let ctx = Ctx {
        revealed: &revealed,
        now_unix: 0,
        policy: MediaPolicy::default(),
    };
    let app = self::app();
    let mine = &app.messages.by_channel[&GENERAL].items[&MINE].message;
    let model = attachments::model(&app, mine, &ctx);
    assert_eq!(
        attachments::hover_tools(&model.mosaic[0]),
        [
            HoverTool::Delete,
            HoverTool::Download,
            HoverTool::Favorite { saved: false }
        ]
    );
    assert_eq!(
        attachments::hover_tools(&model.mosaic[1]),
        [
            HoverTool::Delete,
            HoverTool::Download,
            HoverTool::Favorite { saved: true }
        ]
    );
    assert_eq!(HoverTool::Delete.label(), "Delete");
    let theirs = &app.messages.by_channel[&GENERAL].items[&THEIRS].message;
    let model = attachments::model(&app, theirs, &ctx);
    assert_eq!(
        attachments::hover_tools(&model.mosaic[0]),
        [HoverTool::Download, HoverTool::Favorite { saved: false }]
    );
}

fn deletes(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| {
            matches!(
                effect,
                Effect::Api {
                    req: ApiRequest::DeleteAttachment { .. },
                    ..
                }
            )
        })
        .count()
}

/// "Delete" on the hover toolbar and "Delete attachment" in the lightbox ask first with the
/// generic confirm ("Delete attachment", its body, no Shift tip); with Shift held they delete
/// at once.
#[test]
fn delete_confirm_shift_skips() {
    use flaxative_ui::screens::main::message_actions::confirm;
    let mut app = app();
    let mut state = messages::State::default();
    state.sync(&app);
    let actions = messages::update(
        &mut state,
        messages::Message::Attachment {
            message: MINE,
            event: attachments::Message::Delete(PHOTO),
        },
        &app,
    );
    assert_actions!(
        actions,
        [UserAction::DeleteAttachment {
            channel_id: GENERAL,
            message_id: MINE,
            attachment_id: PHOTO,
            confirmed: false,
        }]
    );
    let mut effects = Vec::new();
    for action in actions {
        effects.extend(app.apply(CoreEvent::User(action)));
    }
    assert_eq!(deletes(&effects), 0);
    let shown = confirm::model(&app, &state.actions).expect("the confirm");
    assert_eq!(shown.title, "Delete attachment");
    assert_eq!(shown.primary, "Delete attachment");
    assert_eq!(
        shown.body,
        "Are you sure you want to delete this attachment? This action cannot be undone and \
         will remove the attachment from this message."
    );
    assert!(shown.danger && !shown.shift_tip);
    app.apply(CoreEvent::User(UserAction::CloseConfirm));

    // Shift held: no confirm, the request goes.
    state.actions.shift = true;
    let actions = messages::update(
        &mut state,
        messages::Message::Attachment {
            message: MINE,
            event: attachments::Message::Delete(PHOTO),
        },
        &app,
    );
    let mut effects = Vec::new();
    for action in actions {
        effects.extend(app.apply(CoreEvent::User(action)));
    }
    assert_eq!(deletes(&effects), 1);
    assert!(app.chat.confirm.is_none());

    // The lightbox's button, with and without Shift.
    let mut app = self::app();
    open_viewer(&mut app, MINE, 0);
    let mut viewer = media_viewer::State::default();
    let outcome = media_viewer::act(&mut viewer, media_viewer::Message::Delete, &app, false);
    assert_actions!(
        outcome.actions,
        [UserAction::DeleteAttachment {
            channel_id: GENERAL,
            message_id: MINE,
            attachment_id: PHOTO,
            confirmed: false,
        }]
    );
    let outcome = media_viewer::act(&mut viewer, media_viewer::Message::Delete, &app, true);
    assert_actions!(
        outcome.actions,
        [UserAction::DeleteAttachment {
            channel_id: GENERAL,
            message_id: MINE,
            attachment_id: PHOTO,
            confirmed: true,
        }]
    );
    // Someone else's: nothing.
    open_viewer(&mut app, THEIRS, 0);
    let outcome = media_viewer::act(&mut viewer, media_viewer::Message::Delete, &app, true);
    assert!(outcome.actions.is_empty());
}

/// The star of an item not saved opens "Add to saved media" filled in from it; the name is
/// required (Save is off while it is blank), at most 100 characters; tags are at most 10, 30
/// characters each, without repeats; Save sends the trimmed fields. The star of a saved item
/// removes it at once. Copy and Forward from the lightbox.
#[test]
fn saved_media_modal_validation() {
    let app = app();
    let media = MediaItem::Attachment(PHOTO);
    let Some(Favorite::Open(form)) = add_saved_media::favorite(&app, GENERAL, MINE, media) else {
        panic!("the modal opens for an item not saved");
    };
    assert_eq!(add_saved_media::TITLE, "Add to saved media");
    assert_eq!(form.name, "beach");
    assert!(form.can_save());
    let mut open = Some(form);

    // A blank name: Save is off, and pressing it shows "Name is required".
    add_saved_media::update(&mut open, add_saved_media::Message::Name("   ".to_owned()));
    let state = open.as_ref().expect("open");
    assert!(!state.can_save());
    assert_eq!(state.name_error(), None);
    assert!(add_saved_media::update(&mut open, add_saved_media::Message::Save).is_empty());
    assert_eq!(
        open.as_ref().expect("still open").name_error(),
        Some(add_saved_media::NAME_REQUIRED)
    );
    // At most 100 characters.
    add_saved_media::update(&mut open, add_saved_media::Message::Name("n".repeat(140)));
    assert_eq!(open.as_ref().expect("open").name.chars().count(), 100);
    add_saved_media::update(
        &mut open,
        add_saved_media::Message::Name(" Beach day ".to_owned()),
    );

    // Tags: trimmed, no repeats, at most 30 characters, at most 10.
    assert_eq!(add_saved_media::tags_label(0), "Tags (0/10)");
    for tag in [" summer ", "summer", "sea"] {
        add_saved_media::update(
            &mut open,
            add_saved_media::Message::TagInput(tag.to_owned()),
        );
        add_saved_media::update(&mut open, add_saved_media::Message::AddTag);
    }
    assert_eq!(open.as_ref().expect("open").tags, ["summer", "sea"]);
    add_saved_media::update(
        &mut open,
        add_saved_media::Message::TagInput("t".repeat(40)),
    );
    assert_eq!(open.as_ref().expect("open").tag_input.chars().count(), 30);
    for n in 0..20 {
        add_saved_media::update(
            &mut open,
            add_saved_media::Message::TagInput(format!("tag{n}")),
        );
        add_saved_media::update(&mut open, add_saved_media::Message::AddTag);
    }
    assert_eq!(
        open.as_ref().expect("open").tags.len(),
        add_saved_media::MAX_TAGS
    );
    assert!(!open.as_ref().expect("open").can_add_tag());
    add_saved_media::update(
        &mut open,
        add_saved_media::Message::RemoveTag("sea".to_owned()),
    );
    assert_eq!(open.as_ref().expect("open").tags.len(), 9);

    let actions = add_saved_media::update(&mut open, add_saved_media::Message::Save);
    assert!(open.is_none(), "Save closes it");
    match actions.as_slice() {
        [
            UserAction::FavoriteAttachment {
                channel_id,
                message_id,
                media: MediaItem::Attachment(id),
                name,
                alt_text,
                tags,
            },
        ] => {
            assert_eq!((*channel_id, *message_id, *id), (GENERAL, MINE, PHOTO));
            assert_eq!(name, "Beach day");
            assert_eq!(alt_text, &None);
            assert_eq!(tags.first().map(String::as_str), Some("summer"));
            assert!(!tags.contains(&"sea".to_owned()));
        }
        other => panic!("one save, got {other:?}"),
    }

    // Cancel closes without a word to the store.
    let Some(Favorite::Open(form)) = add_saved_media::favorite(&app, GENERAL, MINE, media) else {
        panic!("the modal");
    };
    let mut open = Some(form);
    assert!(add_saved_media::update(&mut open, add_saved_media::Message::Cancel).is_empty());
    assert!(open.is_none());

    // The saved item's star removes it.
    let Some(Favorite::Remove(action)) =
        add_saved_media::favorite(&app, GENERAL, MINE, MediaItem::Attachment(SAVED))
    else {
        panic!("a saved item's star removes it");
    };
    let mut removing = app.clone();
    let effects = removing.apply(CoreEvent::User(action));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Api {
            req: ApiRequest::DeleteMeme { .. },
            ..
        }
    )));

    // From the screen: the hover toolbar's star opens the modal in `Local`.
    let mut local = flaxative_ui::Local::default();
    local.account.messages.sync(&app);
    let actions = main::update(
        &mut local,
        main::Message::Messages(messages::Message::Attachment {
            message: MINE,
            event: attachments::Message::Favorite(PHOTO),
        }),
        &app,
    );
    assert!(actions.is_empty());
    assert_eq!(
        local.account.saved_media.as_ref().map(|form| form.media),
        Some(media)
    );

    // The lightbox: the star opens the modal, Copy copies, Forward opens the forward modal
    // with this one item.
    let mut app = self::app();
    open_viewer(&mut app, MINE, 0);
    // "Copy link" carries the file's own URL, which the shell writes to the clipboard
    // (`MediaViewerModal.tsx:583-586`: `originalSrc`).
    let model = media_viewer::model(&app, MediaPolicy::default()).expect("the lightbox");
    let original = app.messages.by_channel[&GENERAL].items[&MINE]
        .message
        .attachments[0]
        .url
        .clone();
    assert_eq!(model.url, original);
    assert!(media_viewer::toolbar(&model).contains(&Tool::CopyLink));
    let mut viewer = media_viewer::State::default();
    let outcome = media_viewer::act(&mut viewer, media_viewer::Message::Favorite, &app, false);
    assert!(matches!(
        outcome.open,
        Some(media_viewer::Open::SavedMedia(_))
    ));
    let outcome = media_viewer::act(&mut viewer, media_viewer::Message::CopyMedia, &app, false);
    assert_actions!(
        outcome.actions,
        [UserAction::CopyAttachmentImage {
            channel_id: GENERAL,
            message_id: MINE,
            media,
        }]
    );
    let outcome = media_viewer::act(&mut viewer, media_viewer::Message::Forward, &app, false);
    let Some(media_viewer::Open::Forward(form)) = outcome.open else {
        panic!("the forward modal");
    };
    assert_eq!(form.media, Some(media));
    let mut actions_state = flaxative_ui::screens::main::message_actions::State {
        forward: Some(form),
        ..Default::default()
    };
    forward::update(
        &mut actions_state,
        forward::Message::Toggle(common::DM_ADA),
        &app,
    );
    let sent = forward::update(&mut actions_state, forward::Message::Send, &app);
    assert_actions!(
        sent,
        [UserAction::ForwardAttachment {
            channel_id: GENERAL,
            message_id: MINE,
            media,
            destinations: vec![common::DM_ADA],
            comment: String::new(),
        }]
    );
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255])
    });
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(picture)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .expect("encode");
    bytes
}

fn pick(app: &mut App, id: u64, name: &str, content_type: &str) -> FileRef {
    let file = FileRef {
        id,
        source: FileSource::Path(PathBuf::from(format!("/tmp/{name}"))),
        name: name.to_owned(),
        size: 2048,
        content_type: content_type.to_owned(),
    };
    app.apply(CoreEvent::Files(FilesPicked {
        purpose: FilePurpose::GroupIcon {
            channel_id: GROUP_DM,
        },
        files: vec![file.clone()],
    }));
    file
}

/// The picked group icon opens "Crop group icon": the circle is the fitted picture's shorter
/// side, the zoom 1–3 keeps it covered, "Save icon" crops the circle's square at the
/// picture's resolution, at most 1024 px; "Skip cropping" is offered for a square picture of
/// at most 1024 px and sends the file as picked; "Cancel" drops the pick.
#[test]
fn group_icon_crop_and_skip() {
    // The geometry: a 2000 × 1000 picture in the 408 × 350 area fits at 408 × 204; the
    // circle is 204 across; unzoomed it crops the middle 1000 × 1000.
    let area = group_settings::CROP_AREA;
    assert_eq!(area, Size::new(408.0, 350.0));
    let geometry = crop_geometry((2000, 1000), area, 1.0, Vector::ZERO);
    assert_eq!(geometry.fitted, Size::new(408.0, 204.0));
    assert_eq!(geometry.side, 204.0);
    assert_eq!(geometry.source, (500, 0, 1000));
    assert_eq!(geometry.output, 1000);
    // Moved as far left as it goes: the picture's left edge.
    let geometry = crop_geometry((2000, 1000), area, 1.0, Vector::new(10_000.0, 0.0));
    assert_eq!(geometry.offset, Vector::new(102.0, 0.0));
    assert_eq!(geometry.source, (0, 0, 1000));
    // Zoomed 2 ×: half as much of the picture; a bigger picture is scaled to 1024.
    let geometry = crop_geometry((4000, 2000), area, 2.0, Vector::ZERO);
    assert_eq!(geometry.source, (1500, 500, 1000));
    let geometry = crop_geometry((4000, 2000), area, 1.0, Vector::ZERO);
    assert_eq!((geometry.source.2, geometry.output), (2000, 1024));
    // Zoom is kept within 1 and 3.
    assert_eq!(
        crop_geometry((800, 800), area, 9.0, Vector::ZERO),
        crop_geometry((800, 800), area, 3.0, Vector::ZERO)
    );
    // "Skip cropping": square (within 1 %) and at most 1024 px.
    assert!(can_skip(512, 512) && can_skip(1024, 1018));
    assert!(!can_skip(1025, 1025) && !can_skip(800, 600) && !can_skip(0, 0));

    // The community banner's 16:9 rectangle (#747): a 1200 × 1000 picture fits at 408 × 340
    // in the area; the rectangle is its whole width, 408 × 229.5; it crops 1200 × 675 out of
    // the middle. Halved in height (32:9) and moved to the top: 1200 × 337 from the top.
    let banner = CropShape::GUILD_BANNER;
    let frame = crop_frame(
        (1200, 1000),
        area,
        1.0,
        Vector::ZERO,
        banner.aspect,
        banner.max,
    );
    assert_eq!(frame.fitted, Size::new(408.0, 340.0));
    assert_eq!(frame.size, Size::new(408.0, 229.5));
    assert_eq!(frame.source, (0, 163, 1200, 675));
    assert_eq!(frame.output, (1200, 675));
    let frame = crop_frame(
        (1200, 1000),
        area,
        1.0,
        Vector::new(0.0, 10_000.0),
        banner.aspect / 0.5,
        banner.max,
    );
    assert_eq!((frame.source.1, frame.source.3), (0, 337));
    // A bigger picture is fitted into 2048 × 1152.
    let frame = crop_frame(
        (4000, 3000),
        area,
        1.0,
        Vector::ZERO,
        banner.aspect,
        banner.max,
    );
    assert_eq!(frame.output, (2048, 1152));
    // "Skip cropping" for a banner: within 2048 × 1152, between 16:9 and 32:9.
    assert!(banner.can_skip(1920, 1080) && banner.can_skip(2048, 576));
    assert!(!banner.can_skip(1000, 1000) && !banner.can_skip(4096, 2304));
    assert!(CropShape::ICON.can_skip(512, 512) && !CropShape::ICON.has_height());

    // The flow in the group settings.
    let mut app = textchat_app(None);
    let mut local = dms::State::default();
    let settings = |message| dms::Message::Settings(message);
    dms::update(&mut local, dms::Message::EditGroup(GROUP_DM), &app);
    let file = pick(&mut app, 7, "beach.png", "image/png");
    let request = local.take_icon_request(&app).expect("the pick is read");
    assert_eq!(request.file_id, 7);
    dms::update(
        &mut local,
        dms::Message::IconRead {
            file_id: 7,
            bytes: Some(std::sync::Arc::new(png(1200, 800))),
        },
        &app,
    );
    let crop: &Crop = local
        .settings
        .as_ref()
        .and_then(|form| form.crop.as_ref())
        .expect("the crop step opens");
    assert!(!crop.skip, "not square");
    assert!(!crop.has_edits());
    assert_eq!(group_settings::CROP_TITLE, "Crop group icon");
    assert_eq!(group_settings::SAVE_ICON, "Save icon");

    // Zoom in, then "Save icon": a PNG of the circle's square for the shell to name.
    dms::update(
        &mut local,
        settings(group_settings::Message::CropZoom(2.0)),
        &app,
    );
    dms::update(
        &mut local,
        settings(group_settings::Message::CropRotate),
        &app,
    );
    assert!(
        local
            .settings
            .as_ref()
            .and_then(|f| f.crop.as_ref())
            .is_some_and(Crop::has_edits)
    );
    dms::update(
        &mut local,
        settings(group_settings::Message::CropSave),
        &app,
    );
    let png_out = group_settings::take_crop_output(&mut local.settings).expect("the cropped PNG");
    let cropped = image::load_from_memory(&png_out).expect("a PNG");
    // Turned a quarter, the picture is 800 × 1200: its circle is 800 across, at zoom 2 400.
    assert_eq!((cropped.width(), cropped.height()), (400, 400));
    let named = FileRef {
        id: 42,
        source: FileSource::Clipboard(42),
        name: "image.png".to_owned(),
        size: png_out.len() as u64,
        content_type: "image/png".to_owned(),
    };
    dms::update(
        &mut local,
        settings(group_settings::Message::Cropped(named.clone())),
        &app,
    );
    let model = group_settings::model(&app, local.settings.as_ref().expect("open"));
    assert!(model.preview.is_some(), "the cropped icon is the preview");
    assert_actions!(
        dms::update(&mut local, settings(group_settings::Message::Save), &app),
        [UserAction::EditGroupDm {
            channel_id: GROUP_DM,
            name: Some(
                app.channels.by_id[&GROUP_DM]
                    .name
                    .clone()
                    .unwrap_or_default()
            ),
            icon: Some(Some(named)),
        }]
    );

    // A square picture: "Skip cropping" sends the file as picked; so does "Save icon"
    // untouched.
    dms::update(&mut local, dms::Message::EditGroup(GROUP_DM), &app);
    let square = pick(&mut app, 8, "cat.png", "image/png");
    let _ = local.take_icon_request(&app).expect("read");
    dms::update(
        &mut local,
        dms::Message::IconRead {
            file_id: 8,
            bytes: Some(std::sync::Arc::new(png(512, 512))),
        },
        &app,
    );
    assert!(
        local
            .settings
            .as_ref()
            .and_then(|f| f.crop.as_ref())
            .is_some_and(|c| c.skip)
    );
    dms::update(
        &mut local,
        settings(group_settings::Message::CropSkip),
        &app,
    );
    assert!(group_settings::take_crop_output(&mut local.settings).is_none());
    let actions = dms::update(&mut local, settings(group_settings::Message::Save), &app);
    assert!(
        format!("{actions:?}").contains(&format!("{:?}", Some(Some(square)))),
        "{actions:?}"
    );

    // "Cancel" drops the pick: Save leaves the icon.
    dms::update(&mut local, dms::Message::EditGroup(GROUP_DM), &app);
    pick(&mut app, 9, "sea.png", "image/png");
    let _ = local.take_icon_request(&app).expect("read");
    dms::update(
        &mut local,
        dms::Message::IconRead {
            file_id: 9,
            bytes: Some(std::sync::Arc::new(png(300, 200))),
        },
        &app,
    );
    dms::update(
        &mut local,
        settings(group_settings::Message::CropCancel),
        &app,
    );
    let model = group_settings::model(&app, local.settings.as_ref().expect("open"));
    assert_eq!(model.picked, None);
    let actions = dms::update(&mut local, settings(group_settings::Message::Save), &app);
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::EditGroupDm { icon: None, .. }]
        ),
        "{actions:?}"
    );

    // A file that is not a picture this client reads: "Unsupported icon format".
    dms::update(&mut local, dms::Message::EditGroup(GROUP_DM), &app);
    pick(&mut app, 10, "photo.heic", "image/heic");
    let _ = local.take_icon_request(&app).expect("read");
    dms::update(
        &mut local,
        dms::Message::IconRead {
            file_id: 10,
            bytes: Some(std::sync::Arc::new(b"not a picture".to_vec())),
        },
        &app,
    );
    let model = group_settings::model(&app, local.settings.as_ref().expect("open"));
    assert_eq!(model.icon_error.as_deref(), Some("Unsupported icon format"));
    assert!(
        local
            .settings
            .as_ref()
            .is_some_and(|form| form.crop.is_none())
    );
    drop(file);
}

/// The audio card's buttons tell the store through `messages::update`; its drags are the
/// screen's (`audio::is_local`).
#[test]
fn audio_messages_route() {
    assert!(audio::is_local(&audio::Message::SeekRelease));
    assert!(!audio::is_local(&audio::Message::ToggleMute));
}

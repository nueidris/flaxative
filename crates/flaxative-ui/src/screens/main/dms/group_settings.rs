//! The group settings modal ("Edit group",
//! `fork:fluxer_app/src/features/channel/components/modals/{EditGroupModal.tsx,EditGroupModal.module.css,useEditGroupForm.tsx}`):
//! the group's icon and name.
//!
//! ```text
//! +----------------------------------------+
//! | Edit group                             |
//! | Group icon                             |
//! | ( icon )  [Change icon] [Remove icon]  |  80 px; "Upload icon" without one
//! | Group name                             |
//! | [ Weekend plans                    ]   |  at most 100 characters
//! |                       [Cancel] [Save]  |
//! +----------------------------------------+
//! ```
//!
//! "Change icon" asks the store for the system's open dialog
//! (`UserAction::OpenFileDialog(FileDialog::GroupIcon)`); the runtime shows it through
//! `flaxative-platform`'s dialogs and hands the picked file back to the store, which checks
//! it (static images only, the avatar size limit) and keeps it until "Save"
//! (`app.chat.dms.icon`). The picked icon shows as its preview (#383, Daily use 33): the
//! shell reads the file with the injected `SoundFileReader` (`dms::State::take_icon_request`)
//! and the picture replaces the icon; until then, its file name shows.
//!
//! Once read, the picked picture opens "Crop group icon" (`AssetCropModal.tsx` with
//! `AssetType.CHANNEL_ICON`, `ImageCropModal.{tsx,module.css}`; Daily use 37a, #317): the
//! picture fitted into a 350 px high area under a round mask, dragged to move it and zoomed
//! 1–3 × with the slider or the wheel, turned by quarter turns; "Reset", "Cancel" (the pick is
//! dropped), "Skip cropping" (only for a square picture of at most 1024 px: the file goes as
//! picked) and "Save icon", which crops the circle's square out of the picture at its own
//! resolution, at most 1024 px, as a PNG ([`Crop::export`]) that the shell names for the
//! store (`files::LocalFiles::keep_pasted`, [`take_crop_output`]). A picture that cannot be
//! read is refused with "Unsupported icon format"; an SVG is sent as picked, as the original
//! does. The store checks the file before sending it (`check_group_dm_icon`: the instance's
//! `avatar_max_size`, static formats only) and the refusal shows under the icon with the
//! original's message. "Save" sends the name (the original always does) and the icon change
//! with `UserAction::EditGroupDm`.
//!
//! The crop step is shared: the community icon and the avatar use it round, and the
//! community banner as a 16:9 rectangle ([`CropShape::GUILD_BANNER`], `cropShape: 'rect'`)
//! with the original's "Height" slider, which lowers the rectangle to 32:9.

use std::sync::Arc;

use flaxative_core::chat::dms::{DmRefusal, GROUP_NAME_MAX_CHARS};
use flaxative_core::chat::port::{FileDialog, FileRef};
use flaxative_core::{App, Auth, UserAction};
use fluxer_proto::{ChannelType, Snowflake};
use iced::widget::image::Handle;
use iced::widget::{
    Space, column, container, image, mouse_area, pin, row, slider, stack, svg, text,
};
use iced::{Center, Fill, Pixels, Point, Size, Vector, border, mouse};

use super::super::media::{self, Animate};
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::avatar;
use crate::widgets::text_input::{error_text, field, input};

/// `EDIT_GROUP_DESCRIPTOR`.
pub const TITLE: &str = "Edit group";
pub const ICON_LABEL: &str = "Group icon";
pub const CHANGE_ICON: &str = "Change icon";
pub const UPLOAD_ICON: &str = "Upload icon";
pub const REMOVE_ICON: &str = "Remove icon";
/// `GROUP_NAME_DESCRIPTOR` and `MY_GROUP_DESCRIPTOR` (the placeholder of a group named
/// after nobody).
pub const NAME_LABEL: &str = "Group name";
pub const NAME_PLACEHOLDER: &str = "My group";
pub const NAME_TOO_LONG: &str = "Group name must not exceed 100 characters";
pub const CANCEL: &str = "Cancel";
pub const SAVE: &str = "Save";
/// The icon errors (`EditGroupModal.tsx:21-55`).
pub const ICON_UNSUPPORTED: &str = "Unsupported icon format";
pub const ICON_ANIMATED: &str = "Animated icons are not supported. Use a static image.";
/// The crop step (`AssetCropModal.tsx`, `ImageCropModal.tsx`).
pub const CROP_TITLE: &str = "Crop group icon";
pub const CROP_DESCRIPTION: &str = "Drag to reposition your group icon and use the scroll wheel or pinch to zoom. The recommended minimum size is 256×256 pixels.";
pub const SAVE_ICON: &str = "Save icon";
pub const SKIP_CROPPING: &str = "Skip cropping";
pub const RESET: &str = "Reset";
pub const ZOOM: &str = "Zoom";
/// The "Height" slider of a rectangle whose height may change (`heightSliderEnabled`).
pub const HEIGHT: &str = "Height";
pub const ROTATE_CLOCKWISE: &str = "Rotate clockwise";
/// `CHANNEL_ICON`'s `maxWidth`/`maxHeight` (its `minWidth` of 256 is only recommended).
pub const CROP_MAX: u32 = 1024;
/// `MIN_ZOOM`, `MAX_ZOOM` of `ImageCropModal.tsx`.
pub const CROP_MIN_ZOOM: f32 = 1.0;
pub const CROP_MAX_ZOOM: f32 = 3.0;
/// `.cropperContainer`: the modal's content width (27.5 rem less 2 × 1 rem) × 21.875 rem.
pub const CROP_AREA: Size = Size::new(408.0, 350.0);
/// `ASSET_ASPECT_RATIO_TOLERANCE`.
const SKIP_TOLERANCE: f64 = 0.01;
/// `.roundMask`: a 0.3125 rem white ring; outside it `rgba(47, 49, 54, 0.6)`.
const MASK_RING: f32 = 5.0;
/// `.overlayRect { border-radius: 0.25rem }`.
const RECT_RADIUS: f32 = 4.0;
/// `.heightIconShort`, `.heightIconTall { width: 0.75rem }`.
const HEIGHT_BAR_WIDTH: f32 = 12.0;

/// `.root.small { width: 27.5rem }`.
pub const WIDTH: f32 = 440.0;
const PADDING: f32 = 16.0;
const TITLE_SIZE: f32 = 20.0;
/// `.iconPreview { width: 5rem; height: 5rem }`.
const ICON_SIZE: f32 = 80.0;
/// `.iconPlaceholder { border: 0.25rem dashed --text-tertiary }`, its plus 2 rem.
const PLACEHOLDER_BORDER: f32 = 4.0;
const PLACEHOLDER_GLYPH: f32 = 32.0;
/// `.iconLabel { margin-bottom: 0.5rem; font-size: 0.875rem }`, `.iconContainer { gap: 1rem }`,
/// `.iconSection { margin-bottom: 1.5rem }`.
const LABEL_GAP: f32 = 8.0;
const ICON_GAP: f32 = 16.0;
const SECTION_GAP: f32 = 24.0;

/// What is typed into the modal.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub channel_id: Snowflake,
    pub name: String,
    /// "Remove icon" was pressed: save without an icon.
    pub remove_icon: bool,
    /// "Crop group icon", while the picked picture is being cropped.
    pub crop: Option<Crop>,
    /// The icon chosen from the pick: cropped, or as picked ("Skip cropping"), with its
    /// preview.
    pub chosen: Option<Chosen>,
    /// The PNG of "Save icon", until the shell names it ([`take_crop_output`]).
    pub pending: Option<Arc<Vec<u8>>>,
    /// A pick that is not used: its crop was cancelled, or it could not be read.
    pub dropped: Option<u64>,
    /// The pick could not be read as a picture: "Unsupported icon format".
    pub unreadable: bool,
}

/// The icon that "Save" sends instead of the pick.
#[derive(Clone, Debug, PartialEq)]
pub struct Chosen {
    /// The pick it comes from.
    pub pick: u64,
    /// The file; a cropped icon has none until the shell names its PNG.
    pub file: Option<FileRef>,
    /// Its picture, once known.
    pub preview: Option<Handle>,
}

/// Where the crop square is, for a picture of `natural` size in `area` at `zoom` moved by
/// `offset` from the centre (`recalculateLayout`, `computeCropRect`,
/// `computeDragBoundaries`, `exportStaticImage`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropGeometry {
    /// The picture fitted into the area (`object-fit: contain`), before the zoom.
    pub fitted: Size,
    /// The crop circle's diameter: the fitted picture's shorter side.
    pub side: f32,
    /// The move, kept within what the zoomed picture overhangs the circle by.
    pub offset: Vector,
    /// The square cut out of the picture, in its pixels: left, top, side.
    pub source: (u32, u32, u32),
    /// The side of the PNG: the square's, at most [`CROP_MAX`] (`containSize` never scales
    /// up).
    pub output: u32,
}

/// The crop of a picture of `natural` size (pixels) in `area` at `zoom`, moved by `offset`.
#[must_use]
pub fn crop_geometry(natural: (u32, u32), area: Size, zoom: f32, offset: Vector) -> CropGeometry {
    let frame = crop_frame(natural, area, zoom, offset, 1.0, (CROP_MAX, CROP_MAX));
    CropGeometry {
        fitted: frame.fitted,
        side: frame.size.width,
        offset: frame.offset,
        source: (frame.source.0, frame.source.1, frame.source.2),
        output: frame.output.0,
    }
}

/// Where the crop rectangle is, for a picture of `natural` size in `area` at `zoom` moved by
/// `offset` from the centre, the rectangle `aspect` wide for 1 high (`computeCropRect`,
/// `computeDragBoundaries`, `exportStaticImage`; a square for the round icons).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropFrame {
    /// The picture fitted into the area (`object-fit: contain`), before the zoom.
    pub fitted: Size,
    /// The crop rectangle on screen: the largest of its aspect in the fitted picture.
    pub size: Size,
    /// The move, kept within what the zoomed picture overhangs the rectangle by.
    pub offset: Vector,
    /// The rectangle cut out of the picture, in its pixels: left, top, width, height.
    pub source: (u32, u32, u32, u32),
    /// The size of the PNG: the rectangle's, fitted into `max` (`containSize` never scales
    /// up).
    pub output: (u32, u32),
}

/// The crop rectangle of `aspect` (width over height) of a picture of `natural` size in
/// `area` at `zoom`, moved by `offset`, its PNG at most `max`.
#[must_use]
pub fn crop_frame(
    natural: (u32, u32),
    area: Size,
    zoom: f32,
    offset: Vector,
    aspect: f32,
    max: (u32, u32),
) -> CropFrame {
    let width = f64::from(natural.0.max(1));
    let height = f64::from(natural.1.max(1));
    let scale = (f64::from(area.width) / width).min(f64::from(area.height) / height);
    let fitted = (width * scale, height * scale);
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        f64::from(aspect)
    } else {
        1.0
    };
    // `computeCropRect`: as wide as the picture, else as high.
    let mut rect = (fitted.0, fitted.0 / aspect);
    if rect.1 > fitted.1 {
        rect = (fitted.1 * aspect, fitted.1);
    }
    let zoom = f64::from(zoom.clamp(CROP_MIN_ZOOM, CROP_MAX_ZOOM));
    let scaled = (fitted.0 * zoom, fitted.1 * zoom);
    let max_x = ((scaled.0 - rect.0) / 2.0).max(0.0);
    let max_y = ((scaled.1 - rect.1) / 2.0).max(0.0);
    let x = f64::from(offset.x).clamp(-max_x, max_x);
    let y = f64::from(offset.y).clamp(-max_y, max_y);
    // The rectangle's top left in the zoomed picture, then in its pixels.
    let per_pixel = scale * zoom;
    let left = (scaled.0 / 2.0 - x - rect.0 / 2.0) / per_pixel;
    let top = (scaled.1 / 2.0 - y - rect.1 / 2.0) / per_pixel;
    let source_width = (rect.0 / per_pixel).round().clamp(1.0, width);
    let source_height = (rect.1 / per_pixel).round().clamp(1.0, height);
    let left = left.round().clamp(0.0, width - source_width);
    let top = top.round().clamp(0.0, height - source_height);
    // `containSize`: fitted into `max`, never scaled up, floored.
    let fit = (f64::from(max.0.max(1)) / source_width)
        .min(f64::from(max.1.max(1)) / source_height)
        .min(1.0);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to the picture's size, a u32"
    )]
    let source = (
        left as u32,
        top as u32,
        source_width as u32,
        source_height as u32,
    );
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "at most the picture's size, a u32"
    )]
    let output = (
        ((source_width * fit).floor() as u32).max(1),
        ((source_height * fit).floor() as u32).max(1),
    );
    #[expect(
        clippy::cast_possible_truncation,
        reason = "layout sizes, far below f32's range"
    )]
    CropFrame {
        fitted: Size::new(fitted.0 as f32, fitted.1 as f32),
        size: Size::new(rect.0 as f32, rect.1 as f32),
        offset: Vector::new(x as f32, y as f32),
        source,
        output,
    }
}

/// What the crop step cuts out (`AssetCropModal.tsx`'s `ASSET_CONFIGS`): the rectangle's
/// aspect, round or not, the largest PNG, and the "Height" slider's range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropShape {
    /// Width over height (`aspectRatio`).
    pub aspect: f32,
    /// `cropShape: 'round'`: the circle's mask, no "Height" slider.
    pub round: bool,
    /// `maxWidth`, `maxHeight`.
    pub max: (u32, u32),
    /// `minHeightRatio`, `maxHeightRatio`: the "Height" slider shows when they differ.
    pub height_ratios: (f32, f32),
}

impl CropShape {
    /// `CHANNEL_ICON`, `GUILD_ICON`, `AVATAR`: a circle, at most 1024 px.
    pub const ICON: Self = Self {
        aspect: 1.0,
        round: true,
        max: (CROP_MAX, CROP_MAX),
        height_ratios: (1.0, 1.0),
    };
    /// `GUILD_BANNER`: 16:9, at most 2048 × 1152, its height 50–100 % of that.
    pub const GUILD_BANNER: Self = Self {
        aspect: 16.0 / 9.0,
        round: false,
        max: (2048, 1152),
        height_ratios: (0.5, 1.0),
    };
    /// `PROFILE_BANNER`: 17:6, at most 2048 × 723 (#1096).
    pub const PROFILE_BANNER: Self = Self {
        aspect: 17.0 / 6.0,
        round: false,
        max: (2048, 723),
        height_ratios: (1.0, 1.0),
    };

    /// The "Height" slider is drawn (`heightSliderEnabled`).
    #[must_use]
    pub fn has_height(&self) -> bool {
        !self.round && self.height_ratios.0 < self.height_ratios.1
    }

    /// Whether "Skip cropping" is offered for a picture of this size
    /// (`canSkipOriginalAssetImage`): within `max`, its aspect within the shape's range,
    /// 1 % either way.
    #[must_use]
    pub fn can_skip(&self, width: u32, height: u32) -> bool {
        if self.round || *self == Self::ICON {
            return can_skip(width, height);
        }
        if width == 0 || height == 0 || width > self.max.0 || height > self.max.1 {
            return false;
        }
        let aspect = f64::from(width) / f64::from(height);
        let base = f64::from(self.aspect);
        let (low, high) = (
            f64::from(self.height_ratios.0.max(f32::EPSILON)),
            f64::from(self.height_ratios.1.max(f32::EPSILON)),
        );
        let (min, max) = ((base / high).min(base / low), (base / high).max(base / low));
        aspect >= min * (1.0 - SKIP_TOLERANCE) && aspect <= max * (1.0 + SKIP_TOLERANCE)
    }
}

/// Whether "Skip cropping" is offered for a picture of this size
/// (`canSkipOriginalAssetImage`): at most 1024 × 1024 and square, within 1 %.
#[must_use]
pub fn can_skip(width: u32, height: u32) -> bool {
    if width == 0 || height == 0 || width > CROP_MAX || height > CROP_MAX {
        return false;
    }
    (f64::from(width) / f64::from(height) - 1.0).abs() <= SKIP_TOLERANCE
}

/// The crop step of a picked picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Crop {
    /// The pick it crops.
    pub file_id: u64,
    original: Arc<::image::RgbaImage>,
    /// The picture turned by [`Crop::rotation`] quarter turns, and its handle.
    picture: Arc<::image::RgbaImage>,
    handle: Handle,
    pub zoom: f32,
    pub offset: Vector,
    /// Quarter turns clockwise.
    pub rotation: u8,
    /// Where a drag is.
    drag: Option<Point>,
    /// Where the pointer is over the area.
    pointer: Point,
    /// "Skip cropping" is offered.
    pub skip: bool,
    /// What it cuts out.
    pub shape: CropShape,
    /// The "Height" slider: the rectangle's height over its shape's (1: the shape's aspect).
    pub height: f32,
}

impl Crop {
    /// The round crop step of the picked file `file_id`, whose picture is `picture`.
    #[must_use]
    pub fn new(file_id: u64, picture: ::image::RgbaImage) -> Self {
        Self::shaped(file_id, picture, CropShape::ICON)
    }

    /// The crop step of the picked file `file_id` cutting out `shape` (the community banner's
    /// 16:9 rectangle, Server administration 23 follow-up).
    #[must_use]
    pub fn shaped(file_id: u64, picture: ::image::RgbaImage, shape: CropShape) -> Self {
        let skip = shape.can_skip(picture.width(), picture.height());
        let picture = Arc::new(picture);
        Self {
            file_id,
            handle: handle_of(&picture),
            original: Arc::clone(&picture),
            picture,
            zoom: CROP_MIN_ZOOM,
            offset: Vector::ZERO,
            rotation: 0,
            drag: None,
            pointer: Point::ORIGIN,
            skip,
            shape,
            height: 1.0,
        }
    }

    /// Where the crop rectangle is now.
    #[must_use]
    pub fn frame(&self) -> CropFrame {
        crop_frame(
            (self.picture.width(), self.picture.height()),
            CROP_AREA,
            self.zoom,
            self.offset,
            self.shape.aspect / self.height,
            self.shape.max,
        )
    }

    /// "Save" on an untouched step whose picture is skippable and wholly inside the
    /// rectangle takes the file as picked (`handleSave`, `cropCoversDisplayedImage`).
    #[must_use]
    pub fn saves_as_picked(&self) -> bool {
        let frame = self.frame();
        !self.has_edits()
            && self.skip
            && (frame.size.width - frame.fitted.width * self.zoom).abs() <= 1.0
            && (frame.size.height - frame.fitted.height * self.zoom).abs() <= 1.0
    }

    /// Where the crop square is now.
    #[must_use]
    pub fn geometry(&self) -> CropGeometry {
        crop_geometry(
            (self.picture.width(), self.picture.height()),
            CROP_AREA,
            self.zoom,
            self.offset,
        )
    }

    /// Something was changed (`hasEditsFrom`): "Reset" is on, "Save icon" crops.
    #[must_use]
    pub fn has_edits(&self) -> bool {
        (self.zoom - CROP_MIN_ZOOM).abs() > f32::EPSILON
            || self.rotation != 0
            || self.offset != Vector::ZERO
            || (self.height - 1.0).abs() > f32::EPSILON
    }

    fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(CROP_MIN_ZOOM, CROP_MAX_ZOOM);
        self.offset = self.frame().offset;
    }

    /// The "Height" slider (`handleHeightRatioChange`): the rectangle's height, within the
    /// shape's range; the move is kept within the new overhang.
    fn set_height(&mut self, height: f32) {
        if !self.shape.has_height() {
            return;
        }
        let (min, max) = self.shape.height_ratios;
        self.height = height.clamp(min, max);
        self.offset = self.frame().offset;
    }

    fn move_by(&mut self, delta: Vector) {
        self.offset += delta;
        self.offset = self.frame().offset;
    }

    fn rotate(&mut self) {
        self.rotation = (self.rotation + 1) % 4;
        let turned = match self.rotation {
            1 => ::image::imageops::rotate90(self.original.as_ref()),
            2 => ::image::imageops::rotate180(self.original.as_ref()),
            3 => ::image::imageops::rotate270(self.original.as_ref()),
            _ => self.original.as_ref().clone(),
        };
        self.picture = Arc::new(turned);
        self.handle = handle_of(&self.picture);
        self.offset = self.frame().offset;
    }

    fn reset(&mut self) {
        *self = Self::shaped(self.file_id, self.original.as_ref().clone(), self.shape);
    }

    /// The crop of every frame of an animated picture (#1096): the same quarter turns,
    /// rectangle and size as [`Crop::export`]'s, for `bytes`, the picked file, at most
    /// `max_bytes` written.
    #[must_use]
    pub fn animated_job(&self, bytes: Arc<Vec<u8>>, max_bytes: u64) -> super::animated_crop::Job {
        let frame = self.frame();
        super::animated_crop::Job {
            bytes,
            rotation: self.rotation,
            source: frame.source,
            output: frame.output,
            max_bytes,
        }
    }

    /// The cropped picture: the circle's square (the rectangle) of the picture, at most the
    /// shape's largest size, as a PNG and as a picture for the preview; `None` if it cannot
    /// be encoded.
    #[must_use]
    pub fn export(&self) -> Option<(Vec<u8>, ::image::RgbaImage)> {
        let frame = self.frame();
        let (left, top, width, height) = frame.source;
        let cut =
            ::image::imageops::crop_imm(self.picture.as_ref(), left, top, width, height).to_image();
        let out = if frame.output == (width, height) {
            cut
        } else {
            ::image::imageops::resize(
                &cut,
                frame.output.0,
                frame.output.1,
                ::image::imageops::FilterType::Lanczos3,
            )
        };
        let mut png = Vec::new();
        ::image::DynamicImage::ImageRgba8(out.clone())
            .write_to(
                &mut std::io::Cursor::new(&mut png),
                ::image::ImageFormat::Png,
            )
            .ok()?;
        Some((png, out))
    }
}

fn handle_of(picture: &::image::RgbaImage) -> Handle {
    Handle::from_rgba(picture.width(), picture.height(), picture.as_raw().clone())
}

/// The PNG of "Save icon" waiting to be named for the store, taken once.
pub fn take_crop_output(form: &mut Option<Form>) -> Option<Arc<Vec<u8>>> {
    form.as_mut()?.pending.take()
}

/// What the picked file `file_id`'s bytes open: the crop step for a picture, the icon as
/// picked for an SVG, "Unsupported icon format" for anything else (`canCropFile`).
pub fn picked_read(form: &mut Form, app: &App, file_id: u64, bytes: Option<&[u8]>) {
    let Some(pick) = picked_icon(app, form.channel_id).filter(|pick| pick.file.id == file_id)
    else {
        return;
    };
    form.unreadable = false;
    let svg = pick.file.content_type.starts_with("image/svg");
    match bytes {
        Some(bytes) if svg => {
            form.chosen = Some(Chosen {
                pick: file_id,
                file: Some(pick.file.clone()),
                preview: Some(Handle::from_bytes(bytes.to_vec())),
            });
        }
        Some(bytes) => match ::image::load_from_memory(bytes) {
            Ok(picture) => form.crop = Some(Crop::new(file_id, picture.to_rgba8())),
            Err(_) => {
                form.unreadable = true;
                form.dropped = Some(file_id);
            }
        },
        None => {
            form.unreadable = true;
            form.dropped = Some(file_id);
        }
    }
}

impl Form {
    /// The modal for the group DM `channel_id`, its name filled in; `None` for a channel
    /// that is not a group DM.
    #[must_use]
    pub fn open(app: &App, channel_id: Snowflake) -> Option<Self> {
        let channel = app
            .channels
            .by_id
            .get(&channel_id)
            .filter(|channel| channel.r#type == ChannelType::GroupDm)?;
        Some(Self {
            channel_id,
            name: channel.name.clone().unwrap_or_default(),
            remove_icon: false,
            crop: None,
            chosen: None,
            pending: None,
            dropped: None,
            unreadable: false,
        })
    }
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Name(String),
    /// "Change icon" or "Upload icon".
    ChangeIcon,
    RemoveIcon,
    Cancel,
    Save,
    /// The crop step's zoom slider, or the wheel over the picture.
    CropZoom(f32),
    CropScrolled(mouse::ScrollDelta),
    /// The "Height" slider of a rectangle whose height may change (the community banner).
    CropHeight(f32),
    /// A press on the picture: a drag starts.
    CropPressed,
    /// The pointer moved over the area; it moves the picture during a drag.
    CropMoved(Point),
    CropReleased,
    CropRotate,
    CropReset,
    CropCancel,
    CropSkip,
    /// "Save icon".
    CropSave,
    /// The shell named the cropped PNG for the store.
    Cropped(FileRef),
}

/// Applies `message` to the form and says what the store has to be told.
pub fn update(form: &mut Option<Form>, message: Message, app: &App) -> Vec<UserAction> {
    let Some(open) = form.as_mut() else {
        return Vec::new();
    };
    let channel_id = open.channel_id;
    match message {
        // `maxLength={100}`.
        Message::Name(name) => {
            open.name = name.chars().take(GROUP_NAME_MAX_CHARS).collect();
            Vec::new()
        }
        Message::ChangeIcon => {
            open.remove_icon = false;
            open.chosen = None;
            open.unreadable = false;
            vec![UserAction::OpenFileDialog(FileDialog::GroupIcon {
                channel_id,
            })]
        }
        Message::RemoveIcon => {
            open.remove_icon = true;
            open.chosen = None;
            Vec::new()
        }
        Message::CropZoom(_)
        | Message::CropScrolled(_)
        | Message::CropHeight(_)
        | Message::CropPressed
        | Message::CropMoved(_)
        | Message::CropReleased
        | Message::CropRotate
        | Message::CropReset => {
            if let Some(crop) = open.crop.as_mut() {
                crop_step(crop, &message);
            }
            Vec::new()
        }
        // The pick is dropped: nothing changes the icon.
        Message::CropCancel => {
            if let Some(crop) = open.crop.take() {
                open.dropped = Some(crop.file_id);
            }
            Vec::new()
        }
        Message::CropSkip => {
            if let Some(crop) = open.crop.take() {
                skip(open, app, &crop);
            }
            Vec::new()
        }
        Message::CropSave => {
            if let Some(crop) = open.crop.take() {
                // Untouched and skippable: the file goes as picked (`handleSave`).
                if !crop.has_edits() && crop.skip {
                    skip(open, app, &crop);
                } else if let Some((png, picture)) = crop.export() {
                    open.pending = Some(Arc::new(png));
                    open.chosen = None;
                    open.cropped_preview(crop.file_id, handle_of(&picture));
                } else {
                    open.dropped = Some(crop.file_id);
                }
            }
            Vec::new()
        }
        Message::Cropped(file) => {
            if let Some(chosen) = open.chosen.as_mut().filter(|chosen| chosen.file.is_none()) {
                chosen.file = Some(file);
            }
            Vec::new()
        }
        Message::Cancel => {
            *form = None;
            Vec::new()
        }
        Message::Save => {
            let picked = picked_icon(app, channel_id)
                .filter(|pick| open.dropped != Some(pick.file.id))
                .cloned();
            let icon = if open.remove_icon {
                Some(None)
            } else if let Some(chosen) = &open.chosen {
                // A crop whose PNG was not named yet changes nothing.
                chosen.file.clone().map(Some)
            } else {
                picked.map(|pick| Some(pick.file))
            };
            let action = UserAction::EditGroupDm {
                channel_id,
                name: Some(open.name.clone()),
                icon,
            };
            *form = None;
            vec![action]
        }
    }
}

/// Applies a move of the crop step to `crop`: zoom, height, wheel, drag, rotate, reset. Whether
/// `message` was one (the others, cancel, skip and save, are the caller's). The community
/// icon's crop (Server administration 23) shares it.
pub fn crop_step(crop: &mut Crop, message: &Message) -> bool {
    match message {
        Message::CropZoom(zoom) => crop.set_zoom(*zoom),
        Message::CropHeight(height) => crop.set_height(*height),
        Message::CropScrolled(delta) => {
            let lines = match delta {
                mouse::ScrollDelta::Lines { y, .. } => *y,
                mouse::ScrollDelta::Pixels { y, .. } => y / 40.0,
            };
            crop.set_zoom(crop.zoom + lines * 0.1);
        }
        Message::CropPressed => crop.drag = Some(crop.pointer),
        Message::CropMoved(point) => {
            crop.pointer = *point;
            if let Some(from) = crop.drag {
                crop.move_by(*point - from);
                crop.drag = Some(*point);
            }
        }
        Message::CropReleased => crop.drag = None,
        Message::CropRotate => crop.rotate(),
        Message::CropReset => crop.reset(),
        _ => return false,
    }
    true
}

/// "Skip cropping": the file goes as picked, its picture as the preview.
fn skip(form: &mut Form, app: &App, crop: &Crop) {
    if let Some(pick) =
        picked_icon(app, form.channel_id).filter(|pick| pick.file.id == crop.file_id)
    {
        form.chosen = Some(Chosen {
            pick: crop.file_id,
            file: Some(pick.file.clone()),
            preview: Some(handle_of(&crop.original)),
        });
    }
}

impl Form {
    /// The cropped icon's preview, waiting for its file (the shell names the PNG).
    fn cropped_preview(&mut self, pick: u64, preview: Handle) {
        self.chosen = Some(Chosen {
            pick,
            file: None,
            preview: Some(preview),
        });
    }
}

fn picked_icon(
    app: &App,
    channel_id: Snowflake,
) -> Option<&flaxative_core::chat::dms::GroupIconPick> {
    app.chat
        .dms
        .icon
        .as_ref()
        .filter(|pick| pick.channel_id == channel_id)
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq)]
pub struct SettingsModel {
    pub name: String,
    /// The group's name as the DM list shows it, else "My group".
    pub placeholder: String,
    /// The group's current icon, unless "Remove icon" was pressed or another was picked.
    pub icon: Option<flaxative_core::MediaImage>,
    /// The file name of the icon picked and not saved yet.
    pub picked: Option<String>,
    /// "Change icon" with an icon (current or picked), else "Upload icon".
    pub change_label: &'static str,
    /// "Remove icon" shows while there is an icon.
    pub can_remove: bool,
    /// Why the picked icon cannot be used.
    pub icon_error: Option<String>,
    /// The picture of the icon chosen from the pick (cropped, or as picked).
    pub preview: Option<Handle>,
}

/// The modal for `form`.
#[must_use]
pub fn model(app: &App, form: &Form) -> SettingsModel {
    let channel = app.channels.by_id.get(&form.channel_id);
    let picked = (!form.remove_icon)
        .then(|| picked_icon(app, form.channel_id))
        .flatten()
        .filter(|pick| form.dropped != Some(pick.file.id))
        .map(|pick| pick.file.name.clone());
    let icon = match (&app.session.auth, channel) {
        (Auth::LoggedIn { endpoints, .. }, Some(channel)) if !form.remove_icon => {
            flaxative_core::channel_icon(
                endpoints,
                channel.id,
                channel.icon.as_deref(),
                flaxative_core::media_urls::ICON_SIZE_DEFAULT,
            )
        }
        _ => None,
    };
    let has_icon = picked.is_some() || icon.is_some();
    let placeholder = flaxative_core::selectors::dm_row(app, form.channel_id)
        .map(|row| row.name)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| NAME_PLACEHOLDER.to_owned());
    // The store's refusal with the original's message (`EditGroupModal.tsx:20-64`); a
    // picture this client cannot read is an unsupported format (`canCropFile`).
    let icon_error = match app.chat.dms.refusal {
        Some(DmRefusal::Icon(refusal @ flaxative_core::chat::dms::IconRefusal::Unsupported)) => {
            Some(refusal.title().to_owned())
        }
        Some(DmRefusal::Icon(refusal)) => Some(refusal.message()),
        _ => form.unreadable.then(|| ICON_UNSUPPORTED.to_owned()),
    };
    let preview = form
        .chosen
        .as_ref()
        .filter(|_| !form.remove_icon)
        .and_then(|chosen| chosen.preview.clone());
    SettingsModel {
        name: form.name.clone(),
        placeholder,
        icon: if picked.is_some() { None } else { icon },
        picked,
        change_label: if has_icon { CHANGE_ICON } else { UPLOAD_ICON },
        can_remove: has_icon,
        icon_error,
        preview,
    }
}

/// The modal card; `picked` is the picture of the picked icon, once read.
pub fn view<'a>(
    model: &SettingsModel,
    media: &media::State,
    picked: Option<&iced::widget::image::Handle>,
) -> Element<'a, Message> {
    let picked = model
        .preview
        .as_ref()
        .or_else(|| picked.filter(|_| model.picked.is_some()));
    let preview: Element<'a, Message> = match model
        .icon
        .as_ref()
        .and_then(|icon| media.image(icon, Animate::No))
        .or_else(|| picked.cloned())
    {
        Some(handle) => avatar::icon(avatar::Source::Image(handle), ICON_SIZE),
        None if model.icon.is_some() => avatar::icon(avatar::Source::Placeholder, ICON_SIZE),
        None => container(
            svg(icons::svg(IconName::Plus))
                .width(PLACEHOLDER_GLYPH)
                .height(PLACEHOLDER_GLYPH)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        )
        .center(ICON_SIZE)
        .style(|theme: &Theme| container::Style {
            border: border::rounded(ICON_SIZE / 2.0)
                .width(PLACEHOLDER_BORDER)
                .color(theme.colors().text_tertiary),
            ..container::Style::default()
        })
        .into(),
    };
    let buttons = row![
        crate::widgets::button::secondary(model.change_label)
            .width(iced::Length::Shrink)
            .on_press(Message::ChangeIcon)
    ]
    .push(model.can_remove.then(|| {
        crate::widgets::button::secondary(REMOVE_ICON)
            .width(iced::Length::Shrink)
            .on_press(Message::RemoveIcon)
    }))
    .spacing(8);
    let actions = column![buttons]
        .push(
            model
                .picked
                .clone()
                .filter(|_| picked.is_none())
                .map(|name| {
                    text(name)
                        .size(14)
                        .line_height(Pixels(20.0))
                        .style(palette::text::muted)
                }),
        )
        .spacing(8);
    let icon_section = column![
        text(ICON_LABEL)
            .size(14)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_MEDIUM),
        Space::new().height(LABEL_GAP - 8.0),
        row![preview, actions].spacing(ICON_GAP).align_y(Center),
    ]
    .push(model.icon_error.clone().map(error_text))
    .spacing(8);
    let name = field(
        NAME_LABEL,
        input(&model.placeholder, &model.name).on_input(Message::Name),
        None,
    );
    let footer = row![
        Space::new().width(Fill),
        crate::widgets::button::secondary(CANCEL).on_press(Message::Cancel),
        crate::widgets::button::primary(SAVE).on_press(Message::Save),
    ]
    .spacing(8)
    .align_y(Center);
    container(
        column![
            text(TITLE)
                .size(TITLE_SIZE)
                .line_height(Pixels(24.0))
                .font(FONT_SANS_SEMIBOLD),
            column![icon_section, name].spacing(SECTION_GAP),
            footer,
        ]
        .spacing(PADDING),
    )
    .width(WIDTH)
    .padding(PADDING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary.into()),
        text_color: Some(theme.colors().text_primary),
        border: border::rounded(8.0)
            .width(1.0)
            .color(theme.colors().background_header_secondary),
        ..container::Style::default()
    })
    .into()
}

/// The round mask over the crop area: `rgba(47, 49, 54, 0.6)` outside the circle of
/// diameter `side` in the middle, and its white ring.
fn crop_mask(side: f32) -> svg::Handle {
    let (width, height) = (CROP_AREA.width, CROP_AREA.height);
    let (cx, cy, r) = (width / 2.0, height / 2.0, side / 2.0);
    let ring = (r - MASK_RING / 2.0).max(0.0);
    let document = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"0 0 {width} {height}\"><path fill-rule=\"evenodd\" fill=\"rgb(47,49,54)\" \
         fill-opacity=\"0.6\" d=\"M0 0H{width}V{height}H0Z M{l} {cy}a{r} {r} 0 1 0 {d} 0a{r} \
         {r} 0 1 0 -{d} 0Z\"/><circle cx=\"{cx}\" cy=\"{cy}\" r=\"{ring}\" fill=\"none\" \
         stroke=\"white\" stroke-width=\"{MASK_RING}\"/></svg>",
        l = cx - r,
        d = 2.0 * r,
    );
    svg::Handle::from_memory(document.into_bytes())
}

/// The rectangular mask over the crop area (`.overlayRect`): `rgba(47, 49, 54, 0.6)` outside
/// the rectangle of `size` in the middle, and its white 0.3125 rem border inside it, its
/// corners rounded 0.25 rem.
fn rect_mask(size: Size) -> svg::Handle {
    let (width, height) = (CROP_AREA.width, CROP_AREA.height);
    let (left, top) = ((width - size.width) / 2.0, (height - size.height) / 2.0);
    let half = MASK_RING / 2.0;
    let document = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"0 0 {width} {height}\"><path fill-rule=\"evenodd\" fill=\"rgb(47,49,54)\" \
         fill-opacity=\"0.6\" d=\"M0 0H{width}V{height}H0Z M{left} {top}h{w}v{h}h-{w}Z\"/>\
         <rect x=\"{rx}\" y=\"{ry}\" width=\"{rw}\" height=\"{rh}\" rx=\"{radius}\" \
         fill=\"none\" stroke=\"white\" stroke-width=\"{MASK_RING}\"/></svg>",
        w = size.width,
        h = size.height,
        rx = left + half,
        ry = top + half,
        rw = (size.width - MASK_RING).max(0.0),
        rh = (size.height - MASK_RING).max(0.0),
        radius = RECT_RADIUS - half,
    );
    svg::Handle::from_memory(document.into_bytes())
}

/// "Height" (`heightSliderContainer`): a short bar, the slider over the shape's height range,
/// a tall bar.
fn height_slider<'a>(crop: &Crop) -> Element<'a, Message> {
    let bar = |height: f32, alpha: f32| {
        container(Space::new())
            .width(HEIGHT_BAR_WIDTH)
            .height(height)
            .style(move |theme: &Theme| container::Style {
                background: Some(
                    iced::Color {
                        a: alpha,
                        ..theme.colors().text_tertiary
                    }
                    .into(),
                ),
                border: border::rounded(2),
                ..container::Style::default()
            })
    };
    let (min, max) = crop.shape.height_ratios;
    column![
        text(HEIGHT)
            .size(12)
            .line_height(Pixels(16.0))
            .font(FONT_SANS_MEDIUM)
            .style(palette::text::muted),
        row![
            bar(6.0, 0.6),
            slider(min..=max, crop.height, Message::CropHeight).step(0.01_f32),
            bar(16.0, 0.9),
        ]
        .spacing(8)
        .align_y(Center),
    ]
    .spacing(4)
    .width(Fill)
    .into()
}

/// "Crop group icon" (`ImageCropModal.tsx`): the description, the picture under the round
/// mask, the zoom slider and the rotate button; "Reset", "Cancel", "Skip cropping" (when it
/// is offered) and "Save icon".
pub fn crop_view<'a>(crop: &Crop) -> Element<'a, Message> {
    crop_view_titled(crop, CROP_TITLE, CROP_DESCRIPTION)
}

/// The crop step under another `title` and `description` (`AssetCropModal.tsx`'s
/// `getTitle`, `getDescription`: the community icon's, Server administration 23).
pub fn crop_view_titled<'a>(crop: &Crop, title: &str, description: &str) -> Element<'a, Message> {
    crop_view_labelled(crop, title, description, SAVE_ICON)
}

/// The crop step under another `title`, `description` and primary button `save`
/// (`AssetCropModal.tsx`'s `getSaveLabel`: "Save avatar" for `AssetType.AVATAR`, Profile
/// plan Task 9).
pub fn crop_view_labelled<'a>(
    crop: &Crop,
    title: &str,
    description: &str,
    save: &str,
) -> Element<'a, Message> {
    crop_view_busy(crop, title, description, save, None)
}

/// The crop step while an animated picture is being cropped (#1096): `busy` replaces the
/// primary button's label ("Cropping 42%") and every button but "Cancel" is off
/// (`ImageCropModal.tsx`'s `isProcessing`).
pub fn crop_view_busy<'a>(
    crop: &Crop,
    title: &str,
    description: &str,
    save: &str,
    busy: Option<&str>,
) -> Element<'a, Message> {
    let idle = busy.is_none();
    let frame = crop.frame();
    let scaled = Size::new(
        frame.fitted.width * crop.zoom,
        frame.fitted.height * crop.zoom,
    );
    let position = Point::new(
        (CROP_AREA.width - scaled.width) / 2.0 + frame.offset.x,
        (CROP_AREA.height - scaled.height) / 2.0 + frame.offset.y,
    );
    let picture = pin(image(crop.handle.clone())
        .width(scaled.width)
        .height(scaled.height))
    .position(position)
    .width(CROP_AREA.width)
    .height(CROP_AREA.height);
    let mask = svg(if crop.shape.round {
        crop_mask(frame.size.width)
    } else {
        rect_mask(frame.size)
    })
    .width(CROP_AREA.width)
    .height(CROP_AREA.height);
    let area = mouse_area(
        container(stack![picture, mask])
            .width(CROP_AREA.width)
            .height(CROP_AREA.height)
            .clip(true)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_primary.into()),
                border: border::rounded(4),
                ..container::Style::default()
            }),
    )
    .on_press(Message::CropPressed)
    .on_move(Message::CropMoved)
    .on_release(Message::CropReleased)
    .on_scroll(Message::CropScrolled)
    .interaction(if crop.drag.is_some() {
        mouse::Interaction::Grabbing
    } else {
        mouse::Interaction::Grab
    });
    let zoom_icon = |size: f32| {
        svg(icons::svg(IconName::ImageSquare))
            .width(size)
            .height(size)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            })
    };
    let zoom = column![
        text(ZOOM)
            .size(12)
            .line_height(Pixels(16.0))
            .font(FONT_SANS_MEDIUM)
            .style(palette::text::muted),
        row![
            zoom_icon(12.0),
            slider(CROP_MIN_ZOOM..=CROP_MAX_ZOOM, crop.zoom, Message::CropZoom).step(0.01_f32),
            zoom_icon(24.0),
        ]
        .spacing(8)
        .align_y(Center),
    ]
    .spacing(4)
    .width(Fill);
    // `heightSliderEnabled`: under the zoom (the two wrap in the modal's width).
    let sliders = column![zoom]
        .push(crop.shape.has_height().then(|| height_slider(crop)))
        .spacing(16)
        .width(Fill);
    let rotate = crate::widgets::tooltip::tooltip_for(
        iced::widget::button(
            svg(icons::svg(IconName::ArrowClockwise))
                .width(20)
                .height(20)
                .style(|theme: &Theme, status| svg::Style {
                    color: Some(match status {
                        svg::Status::Hovered => theme.colors().text_primary,
                        svg::Status::Idle => theme.colors().text_tertiary,
                    }),
                }),
        )
        .padding(6)
        .style(|_theme: &Theme, _| iced::widget::button::Style::default())
        .on_press(Message::CropRotate),
        ROTATE_CLOCKWISE,
        iced::widget::tooltip::Position::Top,
    );
    let controls = row![sliders, rotate]
        .spacing(24)
        .align_y(Center)
        .padding([16.0, 24.0]);
    let body = column![
        text(description.to_owned())
            .size(14)
            .line_height(Pixels(20.0))
            .style(palette::text::muted),
        area,
        controls,
    ]
    .spacing(16);
    let mut footer: Vec<Element<'a, Message>> = vec![
        crate::widgets::button::secondary(RESET)
            .on_press_maybe((idle && crop.has_edits()).then_some(Message::CropReset))
            .into(),
        crate::widgets::button::secondary(CANCEL)
            .on_press(Message::CropCancel)
            .into(),
    ];
    if crop.skip {
        footer.push(
            crate::widgets::button::secondary(SKIP_CROPPING)
                .on_press_maybe(idle.then_some(Message::CropSkip))
                .into(),
        );
    }
    let primary = crate::widgets::button::primary(busy.unwrap_or(save))
        .on_press_maybe(idle.then_some(Message::CropSave));
    // The original's button grows with its label: a label longer than "Save icon" ("Save
    // avatar") would wrap in the 72 px minimum the icon steps are drawn with.
    footer.push(if save == SAVE_ICON {
        primary.into()
    } else {
        primary.width(iced::Length::Shrink).into()
    });
    crate::widgets::modal::card(
        title,
        Some(Message::CropCancel),
        body.into(),
        footer,
        crate::widgets::modal::SMALL,
    )
}

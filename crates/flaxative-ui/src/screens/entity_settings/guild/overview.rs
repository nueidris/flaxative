//! The community Overview tab (Server administration spec §3.3;
//! `GT/guild_overview_tab/index.tsx`, its `sections/` and `fields/`,
//! `GuildOverviewTab.module.css`).
//!
//! ```text
//! Branding
//!   Icon
//!   ( 80 px )  [Upload icon]
//!              [Remove]
//!   Name  [My awesome community            ]
//!   Detached banner            (switch)      } with the BANNER feature
//!   Banner [Upload banner] [Remove]  preview }
//! Idle settings
//!   AFK / idle channel                  [No AFK channel     v]
//!   AFK timeout                         [5 minutes          v]
//! System & welcome
//!   Destination channel                 [#general           v]
//!   Hide join messages                           (switch)
//! Default notifications
//!   (the large-community notice)
//!   Default notification settings       [All messages       v]
//! Advanced  >                           (collapsed: Text channel names, owner crown)
//! ```
//!
//! What the fields show is the store's ([`OverviewModel`]); every change is a
//! [`FieldEdit`] for it, and nothing is sent before "Save changes" on the bar. The image
//! fields take their file through the injected `Dialogs` and `LocalFiles` only: "Upload
//! icon" opens the source picker ("Change icon", `AssetSourceModal.tsx`), whose "Upload a
//! file" asks the shell for the open dialog ([`State::take_pick_request`]); the shell names
//! the picked file and answers [`Message::Picked`]. A picture the account may upload is
//! read ([`State::take_read_request`], [`Message::Read`]). An animated one (told by its
//! bytes) the community may use asks first ("Cropping animated GIF files isn't supported
//! yet. The original image will be used.", `useGuildImageAssetField.tsx`): "Continue" sends
//! it as picked. A still one goes through the crop step
//! the group icon has (`AssetCropModal.tsx` with `AssetType.GUILD_ICON`: "Crop community
//! icon", round, at most 1024 px; with `AssetType.GUILD_BANNER` for the banner: "Crop
//! banner", a 16:9 rectangle whose height may shrink to half, at most 2048 × 1152); "Save
//! icon" / "Save banner" hands its PNG to the shell ([`State::take_crop_output`]), which names
//! it for the store ([`Message::Cropped`]). A file the store would refuse (too large,
//! animated without the feature, not an image) and an SVG go to the store as picked: it
//! refuses them with the original's message, drawn as the original's "Image couldn't be
//! used" alert.
//!
//! Where the community may use animated pictures, the source picker also has the GIF
//! provider's card (#1568): it opens "Choose a GIF" (`GifPickerSelectModal.tsx`), the GIF
//! picker of the expression picker in a modal of its own. A GIF picked there is downloaded
//! from the instance's media host (`downloadGifAsImageFile`: its `gif`, `tinygif` and
//! `nanogif` files, then the GIF's own when it is a `.gif`, the media proxy's copy first;
//! [`State::take_download_request`]), within the field's limit, kept by the shell as a file
//! (`LocalFiles::keep_downloaded`) and read as a picked file is: the animated-picture
//! confirmation follows. A GIF that cannot be had says "That image is invalid. Try another
//! one." (`INVALID_IMAGE_TRY_ANOTHER_DESCRIPTOR`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use flaxative_core::admin::guild::{
    AFK_TIMEOUTS, ChannelChoice, IMAGE_REFUSED, ImageField, LARGE_GUILD_NOTIFICATIONS,
    NAME_MAX_CHARS, OverviewModel,
};
use flaxative_core::admin::{AdminAction, FieldEdit, FormAction, ImageValue};
use flaxative_core::chat::GifView;
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::{App, UserAction};
use fluxer_proto::Snowflake;
use fluxer_proto::models::MessageNotifications;
use iced::widget::image::Handle;
use iced::widget::{Column, button, column, container, image, row, space, svg, text, toggler};
use iced::{Center, ContentFit, Fill, Length, Pixels, border};
use url::Url;

use crate::Element;
use crate::screens::main::dms::group_settings::{self, Crop, CropShape};
use crate::screens::main::media::{self, Animate};
use crate::screens::main::message_actions::confirm::CLOSE;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::form::{self, Choice};
use crate::widgets::text_input::{error_text, field, input, synced};
use crate::widgets::{avatar, button as buttons, modal};

/// The section titles (`<Trans>` of each section).
pub const BRANDING: &str = "Branding";
pub const IDLE_SETTINGS: &str = "Idle settings";
pub const SYSTEM_WELCOME: &str = "System & welcome";
pub const DEFAULT_NOTIFICATIONS: &str = "Default notifications";
/// `ADVANCED_DESCRIPTOR`: the collapsed group at the end (`index.tsx`).
pub const ADVANCED: &str = "Advanced";
pub const TEXT_CHANNEL_NAMES: &str = "Text channel names";
pub const OWNER_CROWN: &str = "Community owner crown";
/// `GuildIconUploadField.tsx`.
pub const ICON: &str = "Icon";
pub const UPLOAD_ICON: &str = "Upload icon";
pub const REMOVE: &str = "Remove";
/// `BrandingSection.tsx`.
pub const NAME: &str = "Name";
pub const NAME_PLACEHOLDER: &str = "My awesome community";
pub const DETACHED_BANNER: &str = "Detached banner";
pub const DETACHED_BANNER_DESCRIPTION: &str =
    "Shows the banner in its own section below the community header.";
/// `GuildBannerUploadField.tsx`.
pub const BANNER: &str = "Banner";
pub const UPLOAD_BANNER: &str = "Upload banner";
pub const NO_BANNER: &str = "No community banner";
/// `IdleSettingsSection.tsx`.
pub const AFK_CHANNEL: &str = "AFK / idle channel";
pub const NO_AFK_CHANNEL: &str = "No AFK channel";
pub const AFK_TIMEOUT: &str = "AFK timeout";
/// `SystemWelcomeSection.tsx`.
pub const DESTINATION_CHANNEL: &str = "Destination channel";
pub const NO_SYSTEM_CHANNEL: &str = "No system channel";
pub const HIDE_JOIN_MESSAGES: &str = "Hide join messages";
/// `DefaultNotificationsSection.tsx`.
pub const NOTIFICATION_SETTINGS: &str = "Default notification settings";
pub const ALL_MESSAGES: &str = "All messages";
pub const MENTIONS_ONLY: &str = "Mentions only";
/// `TextChannelNamesSection.tsx`.
pub const FLEXIBLE_NAMES: &str = "Allow flexible text channel names";
pub const FLEXIBLE_NAMES_DESCRIPTION: &str = "Allow capital letters and spaces in text channel names. Off restricts names to lowercase with hyphens and underscores.";
/// `OwnerCrownSection.tsx`.
pub const HIDE_OWNER_CROWN: &str = "Hide community owner crown";
/// `AssetCropModal.tsx` for `AssetType.GUILD_ICON` (minimum 256 × 256).
pub const CROP_TITLE: &str = "Crop community icon";
pub const CROP_DESCRIPTION: &str = "Drag to reposition your community icon and use the scroll wheel or pinch to zoom. The recommended minimum size is 256×256 pixels.";
/// `AssetCropModal.tsx` for `AssetType.GUILD_BANNER` (minimum 960 × 540).
pub const BANNER_CROP_TITLE: &str = "Crop banner";
pub const BANNER_CROP_DESCRIPTION: &str = "Drag to reposition your banner and use the scroll wheel or pinch to zoom. The recommended minimum size is 960×540 pixels (16:9).";
pub const SAVE_BANNER: &str = "Save banner";
/// The source picker's titles (`CHANGE_ICON_DESCRIPTOR`, `CHANGE_BANNER_DESCRIPTOR`).
pub const CHANGE_ICON: &str = "Change icon";
pub const CHANGE_BANNER: &str = "Change banner";
/// `CHOOSE_A_GIF_DESCRIPTOR`: the GIF picker's modal.
pub const CHOOSE_A_GIF: &str = "Choose a GIF";
/// `INVALID_IMAGE_TRY_ANOTHER_DESCRIPTOR`: a chosen GIF that could not be downloaded.
pub const INVALID_IMAGE: &str = "That image is invalid. Try another one.";
/// The GIF provider's name on its card when the instance names none
/// (`DEFAULT_GIF_PROVIDER_INFO`'s).
pub const GIF_PROVIDER_FALLBACK: &str = "GIFs";
/// `GifPickerSelectModal.module.css`: the modal 31.125 rem wide, its picker as high.
pub const GIF_MODAL_WIDTH: f32 = 498.0;
pub const GIF_BODY_HEIGHT: f32 = 498.0;
/// The gap between the picker's header and its grid.
const GIF_HEADER_GAP: f32 = 8.0;
/// `DOWNLOAD_CANDIDATES_MAX`: at most this many files are tried.
pub const DOWNLOAD_CANDIDATES_MAX: usize = 8;
/// `GIF_IMAGE_FORMAT_KEYS`, in order.
const GIF_FORMATS: [&str; 3] = ["gif", "tinygif", "nanogif"];

/// The confirmation before an animated picture is used uncropped.
pub const CONTINUE: &str = "Continue";
pub const CANCEL: &str = "Cancel";
/// `AVATAR_RECOMMENDED_SIZE_LABEL`; the banner's minimum (`GUILD_BANNER`) and aspect
/// (`WIDE_IMAGE_ASPECT_RATIO_LABEL`).
const ICON_RECOMMENDED: &str = "512×512px";
const BANNER_MINIMUM: &str = "960×540";
const BANNER_ASPECT: &str = "16:9";
/// `formatAssetUploadExtensions('avatar', …)`: with animation (`ANIMATED_IMAGE_FORMATS`) and
/// without (`STATIC_IMAGE_FORMATS`).
pub const ANIMATED_FORMATS: &str = "PNG, JPEG, WebP, GIF, APNG, AVIF, HEIC, HEIF, JXL, SVG";
pub const STATIC_FORMATS: &str = "PNG, JPEG, WebP, AVIF, HEIC, HEIF, JXL, SVG";

/// `.container { gap: var(--spacing-10) }` between the sections.
const SECTIONS_GAP: f32 = 40.0;
/// `.brandingContent { gap: var(--spacing-5) }`.
const BRANDING_GAP: f32 = 20.0;
/// `.iconField { margin-bottom: var(--spacing-2); font-size: 0.8125rem; font-weight: 700 }`.
const FIELD_LABEL_SIZE: f32 = 13.0;
const FIELD_LABEL_GAP: f32 = 8.0;
/// `.iconPreview { 5rem }`, `.iconUploadContainer { gap: var(--spacing-4); min-height:
/// 5.25rem }`, `.iconUploadButtons { gap: var(--spacing-3) }`.
const ICON_SIZE: f32 = 80.0;
const ICON_GAP: f32 = 16.0;
const ICON_ROW_MIN: f32 = 84.0;
const BUTTONS_GAP: f32 = 12.0;
/// `Button small`: 2rem high.
const SMALL_BUTTON: f32 = 32.0;
/// The banner's preview: 16:9 (`GUILD_BANNER` crop ratio), 240 px wide.
const BANNER_PREVIEW_WIDTH: f32 = 240.0;
const BANNER_PREVIEW_HEIGHT: f32 = 135.0;
/// `CompactComboboxRow`: `.row { gap: 1rem; padding: 0.25rem 0 }`; the control's width
/// (`wide`: 18 rem, `medium`: 11–18 rem).
const ROW_GAP: f32 = 16.0;
const WIDE: f32 = 288.0;
const MEDIUM: f32 = 220.0;
/// The accordion's caret.
const CARET: f32 = 16.0;
/// The acronym of the 80 px placeholder.
const ACRONYM_SIZE: f32 = 30.0;

/// One of the two image fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    Icon,
    Banner,
}

/// A picked file the shell reads ([`State::take_read_request`]) and hands back as
/// [`Message::Read`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadRequest {
    pub slot: Slot,
    pub file: FileRef,
    pub path: PathBuf,
    /// Read at most this many bytes (the field's limit).
    pub max: usize,
}

/// The crop step of a picked icon or banner.
#[derive(Clone, Debug)]
pub struct ImageCrop {
    /// The field it crops for.
    pub slot: Slot,
    pub crop: Crop,
    /// The pick.
    pub file: FileRef,
    /// Its picture as read: the preview after "Skip cropping".
    picture: Handle,
}

/// "Choose a GIF" open for a field: the picker's scroll and hovered tile.
#[derive(Clone, Debug, PartialEq)]
pub struct GifPick {
    pub slot: Slot,
    pub picker: crate::screens::main::expressions::gifs::State,
}

/// A chosen GIF the shell downloads ([`State::take_download_request`]): the files to try
/// in order, the first that comes whole wins; then it keeps it as `name` and hands it back
/// as [`Message::Read`], or answers [`Message::GifFailed`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadRequest {
    pub slot: Slot,
    pub urls: Vec<Url>,
    /// `{id}.gif`, the id made safe (`sanitizeGifFileBaseName`).
    pub name: String,
    /// The field's limit.
    pub max: u64,
}

/// An animated picture waiting for "Continue" (it cannot be cropped).
#[derive(Clone, Debug)]
pub struct AnimatedPick {
    pub slot: Slot,
    pub file: FileRef,
    /// "GIF", "APNG" or "WebP".
    pub format: &'static str,
    picture: Option<Handle>,
}

/// What the Overview keeps between frames: the Advanced group, the image picks in flight,
/// the source picker, the crop step and the pictures of the picked files.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// "Advanced" is expanded (`defaultExpanded={false}`).
    pub advanced: bool,
    pick: Option<Slot>,
    read: Option<ReadRequest>,
    /// "Change icon" / "Change banner", while open.
    pub source: Option<Slot>,
    /// The confirmation of an animated picture, while open.
    pub animated: Option<AnimatedPick>,
    /// "Choose a GIF", while open (#1568).
    pub gif: Option<GifPick>,
    /// The chosen GIF to download, until the shell takes it.
    download: Option<DownloadRequest>,
    /// "That image is invalid. Try another one.", while open.
    pub gif_failed: bool,
    /// "Crop community icon" or "Crop banner", while open.
    pub crop: Option<ImageCrop>,
    /// The PNG of "Save icon" / "Save banner", until the shell names it.
    pending: Option<Arc<Vec<u8>>>,
    /// Its field and picture, until then.
    cropped: Option<(Slot, Handle)>,
    /// The pictures of picked files, by file id.
    previews: HashMap<u64, Handle>,
    /// The store's `admin.error` as it stood when this page last sent it an image: an
    /// error other than that one is the refusal of the image. `admin.error` is the store's
    /// general failure field; the page draws only its own refusals.
    sent_with: Option<Option<String>>,
}

impl State {
    /// The image field whose open dialog was asked for since the last call (the shell shows
    /// it with the injected `Dialogs` and names the file with `LocalFiles`).
    pub fn take_pick_request(&mut self) -> Option<Slot> {
        self.pick.take()
    }

    /// The picked file to read, once (the shell reads it with the injected
    /// `SoundFileReader`).
    pub fn take_read_request(&mut self) -> Option<ReadRequest> {
        self.read.take()
    }

    /// The chosen GIF to download, once (the shell downloads it with the injected
    /// `ImageLoader::download` and keeps it with `LocalFiles::keep_downloaded`).
    pub fn take_download_request(&mut self) -> Option<DownloadRequest> {
        self.download.take()
    }

    /// The cropped icon's or banner's PNG, once (the shell names it with `LocalFiles::keep_pasted`).
    pub fn take_crop_output(&mut self) -> Option<Arc<Vec<u8>>> {
        self.pending.take()
    }

    /// The picture of a picked file, once read.
    #[must_use]
    pub fn preview(&self, file_id: u64) -> Option<&Handle> {
        self.previews.get(&file_id)
    }

    /// "Reset": a crop or a pick in flight is dropped.
    pub fn reset(&mut self) {
        self.pick = None;
        self.read = None;
        self.source = None;
        self.animated = None;
        self.gif = None;
        self.download = None;
        self.gif_failed = false;
        self.crop = None;
        self.pending = None;
        self.cropped = None;
        self.sent_with = None;
    }

    /// Forgets the image sent last: what fails next is not its refusal (another tab opened,
    /// the alert closed).
    pub fn forget_sent(&mut self) {
        self.sent_with = None;
    }
}

/// The store's refusal of the image this page sent last, while it stands.
#[must_use]
pub fn refusal<'a>(state: &State, app: &'a App) -> Option<&'a str> {
    let error = app.admin.error.as_deref()?;
    match &state.sent_with {
        Some(before) if before.as_deref() != Some(error) => Some(error),
        _ => None,
    }
}

/// What the user did on the page.
#[derive(Clone, Debug)]
pub enum Message {
    Name(String),
    /// "Upload icon", "Upload banner": the source picker.
    Upload(Slot),
    /// The source picker's "Upload a file".
    UploadFile,
    /// The source picker's "x".
    CloseSource,
    /// The source picker's GIF card: "Choose a GIF" (#1568).
    ChooseGif,
    /// What the user did in "Choose a GIF"'s picker.
    Gif(crate::screens::main::expressions::gifs::Message),
    /// "Choose a GIF"'s "x".
    CloseGif,
    /// The chosen GIF could not be downloaded or kept.
    GifFailed,
    /// "Close" on "That image is invalid. Try another one.".
    DismissGifFailed,
    /// "Continue" on an animated picture.
    UseAnimated,
    /// "Cancel" on an animated picture.
    DropAnimated,
    /// "Remove".
    Remove(Slot),
    /// The file the open dialog answered with, as `LocalFiles` names it (`None`:
    /// cancelled).
    Picked(Slot, Option<FileRef>),
    /// The picked file was read (`None`: it could not be).
    Read {
        slot: Slot,
        file: FileRef,
        bytes: Option<Arc<Vec<u8>>>,
    },
    /// The crop step.
    Crop(group_settings::Message),
    /// The shell named the cropped PNG for the store.
    Cropped(FileRef),
    DetachedBanner(bool),
    AfkChannel(Option<Snowflake>),
    AfkTimeout(u32),
    SystemChannel(Option<Snowflake>),
    HideJoinMessages(bool),
    DefaultNotifications(MessageNotifications),
    FlexibleChannelNames(bool),
    HideOwnerCrown(bool),
    /// The "Advanced" header.
    ToggleAdvanced,
    /// "Close" on the refusal of a picked image.
    DismissError,
}

fn edit(edit: FieldEdit) -> Vec<UserAction> {
    vec![UserAction::Admin(AdminAction::Form(FormAction::Edit(edit)))]
}

fn set_image(slot: Slot, file: Option<FileRef>) -> Vec<UserAction> {
    edit(match slot {
        Slot::Icon => FieldEdit::Icon(file),
        Slot::Banner => FieldEdit::Banner(file),
    })
}

/// The open Overview's model.
fn overview(app: &App) -> Option<OverviewModel> {
    match flaxative_core::admin::guild::settings_model(app)?.page {
        flaxative_core::admin::guild::GuildPage::Overview(model) => Some(*model),
        _ => None,
    }
}

/// Whether a picked file is read before it is used: a picture within the limit, on disk,
/// not an SVG (nothing here draws it). Anything else is the store's to take or refuse as
/// picked.
fn readable(file: &FileRef, max: u64) -> bool {
    let media_type = file
        .content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    file.size <= max
        && matches!(file.source, FileSource::Path(_))
        && media_type.starts_with("image/")
        && media_type != "image/svg+xml"
}

/// The animated format of a read picture, told by its bytes (and a GIF or APNG type): a
/// GIF, an animated PNG or an animated WebP cannot be cropped.
fn animated_format(file: &FileRef, bytes: &[u8]) -> Option<&'static str> {
    let media_type = file.content_type.to_ascii_lowercase();
    if bytes.starts_with(b"GIF8") || media_type.starts_with("image/gif") {
        return Some("GIF");
    }
    if !crate::screens::settings::profile::keeps_its_bytes(bytes) {
        return media_type.starts_with("image/apng").then_some("APNG");
    }
    Some(if bytes.starts_with(b"RIFF") {
        "WebP"
    } else {
        "APNG"
    })
}

/// Applies `message` and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    if matches!(message, Message::DismissError) {
        state.sent_with = None;
    }
    let actions = apply(state, message, app);
    let sends_image = actions.iter().any(|action| {
        matches!(
            action,
            UserAction::Admin(AdminAction::Form(FormAction::Edit(
                FieldEdit::Icon(Some(_)) | FieldEdit::Banner(Some(_))
            )))
        )
    });
    if sends_image {
        state.sent_with = Some(app.admin.error.clone());
    }
    actions
}

fn apply(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::Name(name) => edit(FieldEdit::Name(name.chars().take(NAME_MAX_CHARS).collect())),
        Message::Upload(slot) => {
            let allowed = overview(app).is_some_and(|model| match slot {
                Slot::Icon => true,
                Slot::Banner => model.banner.is_some(),
            });
            if allowed {
                state.source = Some(slot);
            }
            Vec::new()
        }
        // `handlePickUpload`: the dialog opens and the source picker closes.
        Message::UploadFile => {
            state.pick = state.source.take();
            Vec::new()
        }
        Message::CloseSource => {
            state.source = None;
            Vec::new()
        }
        // `handlePickGif`: the source picker gives way to the GIF picker, which opens on its
        // default view (as the expression picker's GIFs tab does when it shows).
        Message::ChooseGif => match state.source {
            Some(slot) if gif_allowed(app, slot) => {
                state.source = None;
                state.gif = Some(GifPick {
                    slot,
                    picker: crate::screens::main::expressions::gifs::State::default(),
                });
                vec![UserAction::OpenGifView(GifView::Default)]
            }
            _ => Vec::new(),
        },
        Message::Gif(message) => gif_message(state, app, message),
        Message::CloseGif => {
            state.gif = None;
            Vec::new()
        }
        Message::GifFailed => {
            state.gif_failed = true;
            Vec::new()
        }
        Message::DismissGifFailed => {
            state.gif_failed = false;
            Vec::new()
        }
        Message::UseAnimated => match state.animated.take() {
            Some(pick) => {
                if let Some(picture) = pick.picture {
                    state.previews.insert(pick.file.id, picture);
                }
                set_image(pick.slot, Some(pick.file))
            }
            None => Vec::new(),
        },
        Message::DropAnimated => {
            state.animated = None;
            Vec::new()
        }
        Message::Remove(slot) => set_image(slot, None),
        Message::Picked(_, None) => Vec::new(),
        Message::Picked(slot, Some(file)) => picked(state, app, slot, file),
        Message::Read { slot, file, bytes } => read(state, app, slot, file, bytes),
        Message::Crop(message) => crop(state, message),
        Message::Cropped(file) => match state.cropped.take() {
            Some((slot, picture)) => {
                state.previews.insert(file.id, picture);
                set_image(slot, Some(file))
            }
            None => Vec::new(),
        },
        Message::DetachedBanner(on) => edit(FieldEdit::DetachedBanner(on)),
        Message::AfkChannel(id) => edit(FieldEdit::AfkChannel(id)),
        Message::AfkTimeout(seconds) => edit(FieldEdit::AfkTimeout(seconds)),
        Message::SystemChannel(id) => edit(FieldEdit::SystemChannel(id)),
        Message::HideJoinMessages(on) => edit(FieldEdit::HideJoinMessages(on)),
        Message::DefaultNotifications(level) => edit(FieldEdit::DefaultNotifications(level)),
        Message::FlexibleChannelNames(on) => edit(FieldEdit::FlexibleChannelNames(on)),
        Message::HideOwnerCrown(on) => edit(FieldEdit::HideOwnerCrown(on)),
        Message::ToggleAdvanced => {
            state.advanced = !state.advanced;
            Vec::new()
        }
        Message::DismissError => vec![UserAction::Admin(AdminAction::DismissError)],
    }
}

/// Whether the field `slot` may take an animated picture, so the source picker offers the
/// GIF provider (`showGifOption`): the community's feature, and an instance with GIFs.
#[must_use]
pub fn gif_allowed(app: &App, slot: Slot) -> bool {
    app.session.gif.is_some()
        && overview(app).is_some_and(|model| match slot {
            Slot::Icon => model.icon.animated,
            Slot::Banner => model.banner.is_some_and(|banner| banner.animated),
        })
}

/// The files of `gif` to download, in the original's order (`collectImageTargets`): its
/// `gif`, `tinygif` and `nanogif` formats (the media proxy's copy, then the provider's),
/// then its own file when it is a `.gif`; each once, at most [`DOWNLOAD_CANDIDATES_MAX`].
/// Only the media host's are fetched (the loader refuses the others).
#[must_use]
pub fn download_candidates(gif: &fluxer_proto::models::Gif) -> Vec<Url> {
    let is_gif = |url: &Url| url.path().to_ascii_lowercase().ends_with(".gif");
    let mut texts: Vec<&str> = Vec::new();
    for key in GIF_FORMATS {
        if let Some(format) = gif.media.get(key) {
            texts.push(&format.proxy_src);
            texts.push(&format.src);
        }
    }
    let mut urls: Vec<Url> = texts
        .into_iter()
        .filter_map(|text| Url::parse(text).ok())
        .collect();
    urls.extend(
        [&gif.proxy_src, &gif.src]
            .into_iter()
            .filter_map(|text| Url::parse(text).ok())
            .filter(is_gif),
    );
    let mut seen = Vec::new();
    urls.retain(|url| {
        let new = !seen.contains(url);
        if new {
            seen.push(url.clone());
        }
        new
    });
    urls.truncate(DOWNLOAD_CANDIDATES_MAX);
    urls
}

/// `sanitizeGifFileBaseName`: the id (else the slug) in lower case, anything but letters,
/// digits, `_` and `-` as one `-`, at most 64 characters; "gif" when nothing is left.
#[must_use]
pub fn gif_file_name(id: &str, slug: &str) -> String {
    let source = if id.is_empty() { slug } else { id };
    let mut base = String::new();
    let mut dash = false;
    for c in source.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            base.push(c);
            dash = false;
        } else if !dash {
            base.push('-');
            dash = true;
        }
    }
    let base: String = base.chars().take(64).collect();
    let base = if base.is_empty() {
        "gif".to_owned()
    } else {
        base
    };
    format!("{base}.gif")
}

/// The files to download for the GIF `pick_id` chosen in a GIF picker, and its file name: a
/// GIF of the picker's lists ([`download_candidates`], [`gif_file_name`]), or a favourite (its
/// URLs that are `.gif` files). `None` when the picker no longer has it.
#[must_use]
pub fn chosen_gif(app: &App, pick_id: &str) -> Option<(Vec<Url>, String)> {
    let gifs = &app.chat.expressions.gifs;
    gifs.find(pick_id)
        .map(|gif| (download_candidates(gif), gif_file_name(&gif.id, &gif.slug)))
        .or_else(|| {
            // A favourite is its URLs only.
            gifs.favorites.iter().find(|f| f.url == pick_id).map(|f| {
                let urls = [&f.proxy_src, &f.src]
                    .into_iter()
                    .filter_map(|text| Url::parse(text).ok())
                    .filter(|url| url.path().to_ascii_lowercase().ends_with(".gif"))
                    .collect();
                (urls, gif_file_name("", "gif"))
            })
        })
}

/// The source picker's GIF card, sending `on_press`: the instance's GIF provider by name.
pub fn gif_card<M>(app: &App, on_press: M) -> crate::widgets::asset_source::GifCard<M> {
    crate::widgets::asset_source::GifCard {
        provider: flaxative_core::selectors::gif_picker(app)
            .provider_name
            .unwrap_or_else(|| GIF_PROVIDER_FALLBACK.to_owned()),
        on_press,
    }
}

/// A message of "Choose a GIF"'s picker: the store hears its searches and views; a pick
/// closes it and asks the shell for the GIF's file.
fn gif_message(
    state: &mut State,
    app: &App,
    message: crate::screens::main::expressions::gifs::Message,
) -> Vec<UserAction> {
    use crate::screens::main::expressions::gifs::{self, Outcome};
    let Some(pick) = state.gif.as_mut() else {
        return Vec::new();
    };
    match gifs::update(&mut pick.picker, message, app) {
        Outcome::Store(actions) => actions,
        // Saved media are not GIFs of the provider: the favourites view stays as it is.
        Outcome::SavedMedia => Vec::new(),
        Outcome::Pick(pick_id) => {
            let slot = pick.slot;
            let found = chosen_gif(app, &pick_id);
            let max = overview(app).and_then(|model| match slot {
                Slot::Icon => Some(model.icon.max_size),
                Slot::Banner => model.banner.map(|banner| banner.max_size),
            });
            state.gif = None;
            match (found, max) {
                (Some((urls, name)), Some(max)) if !urls.is_empty() => {
                    state.download = Some(DownloadRequest {
                        slot,
                        urls,
                        name,
                        max,
                    });
                }
                _ => state.gif_failed = true,
            }
            Vec::new()
        }
    }
}

/// A file was picked: a picture is read first; anything else goes to the store as picked.
fn picked(state: &mut State, app: &App, slot: Slot, file: FileRef) -> Vec<UserAction> {
    let Some(model) = overview(app) else {
        return Vec::new();
    };
    let field = match slot {
        Slot::Icon => Some(&model.icon),
        Slot::Banner => model.banner.as_ref(),
    };
    let Some(field) = field else {
        return Vec::new();
    };
    let request = |file: &FileRef| match &file.source {
        FileSource::Path(path) if file.size <= field.max_size => Some(ReadRequest {
            slot,
            file: file.clone(),
            path: path.clone(),
            max: usize::try_from(field.max_size).unwrap_or(usize::MAX),
        }),
        _ => None,
    };
    if readable(&file, field.max_size) {
        state.read = request(&file);
        return Vec::new();
    }
    set_image(slot, Some(file))
}

fn read(
    state: &mut State,
    app: &App,
    slot: Slot,
    file: FileRef,
    bytes: Option<Arc<Vec<u8>>>,
) -> Vec<UserAction> {
    // An animated picture cannot be cropped: the community's feature allows it after a
    // confirmation; without it the store refuses it with the original's message.
    if let Some(format) = bytes
        .as_ref()
        .and_then(|bytes| animated_format(&file, bytes))
    {
        let picture = bytes.map(|bytes| Handle::from_bytes(bytes.as_slice().to_vec()));
        let allowed = overview(app).is_some_and(|model| match slot {
            Slot::Icon => model.icon.animated,
            Slot::Banner => model.banner.is_some_and(|banner| banner.animated),
        });
        if allowed {
            state.animated = Some(AnimatedPick {
                slot,
                file,
                format,
                picture,
            });
            return Vec::new();
        }
        if let Some(picture) = picture {
            state.previews.insert(file.id, picture);
        }
        return set_image(slot, Some(file));
    }
    let decoded = bytes.as_ref().and_then(|bytes| {
        ::image::load_from_memory(bytes)
            .ok()
            .map(|picture| (picture.to_rgba8(), bytes))
    });
    match decoded {
        Some((picture, bytes)) => {
            let shape = match slot {
                Slot::Icon => CropShape::ICON,
                Slot::Banner => CropShape::GUILD_BANNER,
            };
            state.crop = Some(ImageCrop {
                slot,
                crop: Crop::shaped(file.id, picture, shape),
                file,
                picture: Handle::from_bytes(bytes.as_slice().to_vec()),
            });
            Vec::new()
        }
        // A picture this client cannot decode goes as picked, as "Skip cropping".
        None => {
            if let Some(bytes) = bytes {
                state
                    .previews
                    .insert(file.id, Handle::from_bytes(bytes.as_slice().to_vec()));
            }
            set_image(slot, Some(file))
        }
    }
}

fn crop(state: &mut State, message: group_settings::Message) -> Vec<UserAction> {
    use group_settings::Message as Crop;
    match message {
        Crop::CropCancel => {
            state.crop = None;
            Vec::new()
        }
        Crop::CropSkip => match state.crop.take() {
            Some(open) => skip(state, open),
            None => Vec::new(),
        },
        Crop::CropSave => {
            let Some(open) = state.crop.take() else {
                return Vec::new();
            };
            // Untouched and skippable: the file goes as picked (`handleSave`).
            if open.crop.saves_as_picked() {
                return skip(state, open);
            }
            if let Some((png, picture)) = open.crop.export() {
                state.pending = Some(Arc::new(png));
                state.cropped = Some((
                    open.slot,
                    Handle::from_rgba(picture.width(), picture.height(), picture.into_raw()),
                ));
            }
            Vec::new()
        }
        other => {
            if let Some(open) = state.crop.as_mut() {
                group_settings::crop_step(&mut open.crop, &other);
            }
            Vec::new()
        }
    }
}

/// "Skip cropping": the file goes as picked, its picture as the preview.
fn skip(state: &mut State, open: ImageCrop) -> Vec<UserAction> {
    state.previews.insert(open.file.id, open.picture);
    set_image(open.slot, Some(open.file))
}

/// What Escape closes first: the crop step, the source picker, the confirmation of an
/// animated picture, then the refusal of a picked image.
pub fn escape(state: &mut State, app: &App) -> Option<Vec<UserAction>> {
    if state.crop.take().is_some()
        || state.source.take().is_some()
        || state.gif.take().is_some()
        || std::mem::take(&mut state.gif_failed)
        || state.animated.take().is_some()
    {
        return Some(Vec::new());
    }
    refusal(state, app).map(|_| {
        state.sent_with = None;
        vec![UserAction::Admin(AdminAction::DismissError)]
    })
}

/// The source picker's upload hint (`formatImageUploadRecommendedHint`,
/// `formatImageUploadMinimumHint`): the formats the field takes, the size limit, the
/// recommended or minimum size.
#[must_use]
pub fn upload_hint(slot: Slot, field: &ImageField) -> String {
    let formats = if field.animated {
        ANIMATED_FORMATS
    } else {
        STATIC_FORMATS
    };
    let max = crate::widgets::message_content::file_card::format_size(field.max_size);
    match slot {
        Slot::Icon => format!("{formats}. Max {max}. Recommended: {ICON_RECOMMENDED}"),
        Slot::Banner => {
            format!("{formats}. Max {max}. Minimum: {BANNER_MINIMUM} ({BANNER_ASPECT})")
        }
    }
}

/// The confirmation's text (`CROPPING_ANIMATED_FILES_ISN_T_SUPPORTED_YET_THE_DESCRIPTOR`).
#[must_use]
pub fn animated_notice(format: &str) -> String {
    format!(
        "Cropping animated {format} files isn't supported yet. The original image will be used."
    )
}

/// `screen` with the source picker, the confirmation of an animated picture, the crop step
/// or the refusal of a picked image over it.
pub fn over<'a, M: Clone + 'a>(
    screen: Element<'a, M>,
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
    map: fn(Message) -> M,
) -> Element<'a, M> {
    if let Some(slot) = state.source
        && let Some(model) = overview(app)
    {
        let field = match slot {
            Slot::Icon => Some(&model.icon),
            Slot::Banner => model.banner.as_ref(),
        };
        if let Some(field) = field {
            let title = match slot {
                Slot::Icon => CHANGE_ICON,
                Slot::Banner => CHANGE_BANNER,
            };
            let gif = gif_allowed(app, slot).then(|| gif_card(app, map(Message::ChooseGif)));
            let card = crate::widgets::asset_source::view(
                title,
                upload_hint(slot, field),
                map(Message::UploadFile),
                gif,
                map(Message::CloseSource),
            );
            return modal::over(screen, card, map(Message::CloseSource));
        }
    }
    if let Some(pick) = &state.gif {
        let card = gif_modal(app, pick, media).map(map);
        return modal::over(screen, card, map(Message::CloseGif));
    }
    if state.gif_failed {
        let card = modal::card(
            IMAGE_REFUSED,
            Some(map(Message::DismissGifFailed)),
            modal::description(INVALID_IMAGE.to_owned()),
            vec![
                buttons::primary(CLOSE)
                    .on_press(map(Message::DismissGifFailed))
                    .into(),
            ],
            modal::SMALL,
        );
        return modal::over(screen, card, map(Message::DismissGifFailed));
    }
    if let Some(pick) = &state.animated {
        let title = match pick.slot {
            Slot::Icon => CROP_TITLE,
            Slot::Banner => BANNER_CROP_TITLE,
        };
        let card = modal::card(
            title,
            Some(map(Message::DropAnimated)),
            modal::description(animated_notice(pick.format)),
            vec![
                buttons::secondary(CANCEL)
                    .on_press(map(Message::DropAnimated))
                    .into(),
                buttons::primary(CONTINUE)
                    .on_press(map(Message::UseAnimated))
                    .into(),
            ],
            modal::SMALL,
        );
        return modal::over(screen, card, map(Message::DropAnimated));
    }
    if let Some(open) = &state.crop {
        let card = match open.slot {
            Slot::Icon => {
                group_settings::crop_view_titled(&open.crop, CROP_TITLE, CROP_DESCRIPTION)
            }
            Slot::Banner => group_settings::crop_view_labelled(
                &open.crop,
                BANNER_CROP_TITLE,
                BANNER_CROP_DESCRIPTION,
                SAVE_BANNER,
            ),
        }
        .map(move |message| map(Message::Crop(message)));
        return modal::over(
            screen,
            card,
            map(Message::Crop(group_settings::Message::CropCancel)),
        );
    }
    if let Some(error) = refusal(state, app) {
        let card = modal::card(
            IMAGE_REFUSED,
            Some(map(Message::DismissError)),
            modal::description(error.to_owned()),
            vec![
                buttons::primary(CLOSE)
                    .on_press(map(Message::DismissError))
                    .into(),
            ],
            modal::SMALL,
        );
        return modal::over(screen, card, map(Message::DismissError));
    }
    // Closed, a stack all the same (#552).
    crate::widgets::covered::alone(screen)
}

/// The size of "Choose a GIF"'s masonry: the modal's content width less the grid's side
/// padding, and the picker's height less its header.
#[must_use]
pub fn gif_viewport() -> iced::Size {
    use crate::screens::main::expressions::{LIST_PADDING_X, SEARCH_HEIGHT};
    iced::Size::new(
        GIF_MODAL_WIDTH - 2.0 * modal::CONTENT_PADDING - 2.0 * LIST_PADDING_X,
        GIF_BODY_HEIGHT - SEARCH_HEIGHT - GIF_HEADER_GAP,
    )
}

/// "Choose a GIF" (`GifPickerSelectModal.tsx`): the GIF picker's header and grid in a
/// 31.125 rem modal.
fn gif_modal<'a>(app: &'a App, pick: &'a GifPick, media: &'a media::State) -> Element<'a, Message> {
    gif_picker_modal(app, &pick.picker, media, Message::Gif, Message::CloseGif)
}

/// "Choose a GIF" (`GifPickerSelectModal.tsx`) over the picker state `picker`: its messages
/// mapped by `on_gif`, its "x" sending `close` (the community's images, the profile's, #1097).
pub fn gif_picker_modal<'a, M: Clone + 'a>(
    app: &'a App,
    picker: &'a crate::screens::main::expressions::gifs::State,
    media: &'a media::State,
    on_gif: fn(crate::screens::main::expressions::gifs::Message) -> M,
    close: M,
) -> Element<'a, M> {
    use crate::screens::main::expressions::gifs;
    let model = flaxative_core::selectors::gif_picker(app);
    let header = gifs::header(&model).map(on_gif);
    let viewport = gif_viewport();
    let size = iced::Size::new(viewport.width, viewport.height);
    let grid = gifs::view(app, model, picker, media, size).map(on_gif);
    let body = column![header, container(grid).height(viewport.height)]
        .spacing(GIF_HEADER_GAP)
        .height(GIF_BODY_HEIGHT);
    modal::card(
        CHOOSE_A_GIF,
        Some(close),
        body.into(),
        Vec::new(),
        GIF_MODAL_WIDTH,
    )
}

/// The previews of "Choose a GIF"'s tiles in view, which load; and those that play.
#[must_use]
pub fn gif_wanted(app: &App, state: &State) -> (Vec<Url>, Vec<Url>) {
    match &state.gif {
        Some(pick) => gif_picker_wanted(app, &pick.picker),
        None => (Vec::new(), Vec::new()),
    }
}

/// The previews of a "Choose a GIF" picker's tiles in view, which load; and those that play.
#[must_use]
pub fn gif_picker_wanted(
    app: &App,
    picker: &crate::screens::main::expressions::gifs::State,
) -> (Vec<Url>, Vec<Url>) {
    use crate::screens::main::expressions::gifs;
    let model = flaxative_core::selectors::gif_picker(app);
    (
        gifs::wanted(app, picker, &model, gif_viewport()),
        gifs::playing(app, picker, &model, gif_viewport()),
    )
}

/// The Overview page of the guild `guild_id`.
pub fn view<'a>(
    app: &'a App,
    guild_id: Snowflake,
    model: &OverviewModel,
    state: &'a State,
    media: &'a media::State,
) -> Element<'a, Message> {
    let mut branding = Column::new()
        .spacing(BRANDING_GAP)
        .push(icon_field(app, guild_id, model, state, media));
    branding = branding.push(field(
        NAME,
        synced(NAME_PLACEHOLDER, &model.name).on_input(Message::Name),
        model.errors.name.clone(),
    ));
    if let Some(on) = model.detached_banner {
        branding = branding.push(switch(
            DETACHED_BANNER,
            Some(DETACHED_BANNER_DESCRIPTION),
            on,
            Message::DetachedBanner,
        ));
    }
    if let Some(banner) = &model.banner {
        branding = branding.push(banner_field(
            app,
            guild_id,
            banner,
            model.errors.banner.clone(),
            state,
            media,
        ));
    }

    let afk_choices: Vec<Choice<Option<Snowflake>>> =
        channel_choices(NO_AFK_CHANNEL, &model.afk_channels);
    let timeouts: Vec<Choice<u32>> = timeout_choices(model.afk_timeout);
    let idle = column![
        compact_row(
            AFK_CHANNEL,
            WIDE,
            form::select(
                &afk_choices,
                Some(&model.afk_channel_id),
                Message::AfkChannel
            )
            .into(),
        ),
        compact_row(
            AFK_TIMEOUT,
            MEDIUM,
            form::dropdown(&timeouts, &model.afk_timeout, MEDIUM, Message::AfkTimeout),
        ),
    ];

    let system_choices = channel_choices(NO_SYSTEM_CHANNEL, &model.system_channels);
    let system = column![
        compact_row(
            DESTINATION_CHANNEL,
            WIDE,
            form::select(
                &system_choices,
                Some(&model.system_channel_id),
                Message::SystemChannel,
            )
            .into(),
        ),
        switch(
            HIDE_JOIN_MESSAGES,
            None,
            model.hide_join_messages,
            Message::HideJoinMessages,
        ),
    ];

    let levels = [
        Choice::new(MessageNotifications::AllMessages, ALL_MESSAGES),
        Choice::new(MessageNotifications::OnlyMentions, MENTIONS_ONLY),
    ];
    let level: Element<'a, Message> = if model.notifications_forced {
        // `disabled={guild.isLargeGuild}`: the value shown, not to be changed.
        input::<Message>("", label_of(&levels, &model.default_notifications))
            .width(MEDIUM)
            .into()
    } else {
        form::dropdown(
            &levels,
            &model.default_notifications,
            MEDIUM,
            Message::DefaultNotifications,
        )
    };
    let notifications = Column::new()
        .spacing(DARK.spacing.s4)
        .push(model.notifications_forced.then(warning))
        .push(compact_row(NOTIFICATION_SETTINGS, MEDIUM, level));

    let mut page = column![
        form::section(BRANDING, None, Some(branding.into())),
        form::section(IDLE_SETTINGS, None, Some(idle.into())),
        form::section(SYSTEM_WELCOME, None, Some(system.into())),
        form::section(DEFAULT_NOTIFICATIONS, None, Some(notifications.into())),
        advanced_header(state.advanced),
    ]
    .spacing(SECTIONS_GAP)
    .width(Fill);
    if state.advanced {
        page = page.push(
            column![
                form::section(
                    TEXT_CHANNEL_NAMES,
                    None,
                    Some(switch(
                        FLEXIBLE_NAMES,
                        Some(FLEXIBLE_NAMES_DESCRIPTION),
                        model.flexible_channel_names,
                        Message::FlexibleChannelNames,
                    )),
                ),
                form::section(
                    OWNER_CROWN,
                    None,
                    Some(switch(
                        HIDE_OWNER_CROWN,
                        None,
                        model.hide_owner_crown,
                        Message::HideOwnerCrown,
                    )),
                ),
            ]
            .spacing(SECTIONS_GAP),
        );
    }
    container(page)
        .padding(iced::Padding {
            top: 24.0,
            bottom: 48.0,
            ..iced::Padding::ZERO
        })
        .into()
}

fn label_of<'c, T: PartialEq>(choices: &'c [Choice<T>], value: &T) -> &'c str {
    choices
        .iter()
        .find(|choice| choice.value == *value)
        .map_or("", |choice| choice.label.as_str())
}

/// "None" first, then the guild's channels.
fn channel_choices(none: &str, channels: &[ChannelChoice]) -> Vec<Choice<Option<Snowflake>>> {
    std::iter::once(Choice::new(None, none))
        .chain(
            channels
                .iter()
                .map(|channel| Choice::new(Some(channel.id), channel.name.clone())),
        )
        .collect()
}

/// The idle timeouts; a value that is not one of them first, in seconds (`SECONDS_DESCRIPTOR`).
fn timeout_choices(current: u32) -> Vec<Choice<u32>> {
    let mut choices: Vec<Choice<u32>> = AFK_TIMEOUTS
        .iter()
        .map(|(seconds, label)| Choice::new(*seconds, *label))
        .collect();
    if !AFK_TIMEOUTS.iter().any(|(seconds, _)| *seconds == current) {
        let label = if current == 1 {
            "1 second".to_owned()
        } else {
            format!("{current} seconds")
        };
        choices.insert(0, Choice::new(current, label));
    }
    choices
}

/// `CompactComboboxRow`: the label on the left, the control on the right.
fn compact_row<'a>(label: &str, width: f32, control: Element<'a, Message>) -> Element<'a, Message> {
    row![
        text(label.to_owned())
            .size(form::BODY_SIZE)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_MEDIUM)
            .width(Fill),
        container(control).width(width),
    ]
    .spacing(ROW_GAP)
    .align_y(Center)
    .height(Length::Shrink)
    .padding([4.0, 0.0])
    .into()
}

/// The form `Switch`: its label (and description under it) on the left, the switch on the
/// right.
fn switch<'a>(
    label: &str,
    description: Option<&str>,
    value: bool,
    on_toggle: fn(bool) -> Message,
) -> Element<'a, Message> {
    let words = column![
        text(label.to_owned())
            .size(form::BODY_SIZE)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_MEDIUM)
    ]
    .push(description.map(|description| {
        text(description.to_owned())
            .size(13)
            .line_height(Pixels(20.0))
            .style(palette::text::muted)
    }))
    .spacing(4)
    .width(Fill);
    row![words, toggler(value).size(20).on_toggle(on_toggle)]
        .spacing(ROW_GAP)
        .align_y(Center)
        .into()
}

/// `WarningAlert` with the large-community notice.
fn warning<'a>() -> Element<'a, Message> {
    container(
        row![
            svg(icons::svg(IconName::Warning))
                .width(20)
                .height(20)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().status_warning),
                }),
            text(LARGE_GUILD_NOTIFICATIONS)
                .size(14)
                .line_height(Pixels(20.0))
                .width(Fill),
        ]
        .spacing(12),
    )
    .padding(12)
    .width(Fill)
    .style(|theme: &Theme| {
        let warning = theme.colors().status_warning;
        container::Style {
            background: Some(iced::Color { a: 0.1, ..warning }.into()),
            border: border::rounded(8)
                .width(1)
                .color(iced::Color { a: 0.4, ..warning }),
            ..container::Style::default()
        }
    })
    .into()
}

/// The "Advanced" accordion's header: its title and the caret, the whole row a button.
fn advanced_header<'a>(open: bool) -> Element<'a, Message> {
    button(
        row![
            text(ADVANCED)
                .size(18)
                .line_height(1.3)
                .font(FONT_SANS_SEMIBOLD)
                .width(Fill),
            svg(icons::svg(if open {
                IconName::CaretDown
            } else {
                IconName::CaretRight
            }))
            .width(CARET)
            .height(CARET)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            }),
        ]
        .align_y(Center),
    )
    .padding(0)
    .width(Fill)
    .style(|_: &Theme, _| button::Style::default())
    .on_press(Message::ToggleAdvanced)
    .into()
}

/// `.iconField`: a field's small bold label.
fn field_label<'a>(label: &str) -> Element<'a, Message> {
    text(label.to_owned())
        .size(FIELD_LABEL_SIZE)
        .font(FONT_SANS_BOLD)
        .into()
}

/// `Button small`.
fn small(label: &str, primary: bool, on_press: Message) -> Element<'_, Message> {
    let button = if primary {
        buttons::primary(label)
    } else {
        buttons::secondary(label)
    };
    button
        .width(Length::Shrink)
        .height(SMALL_BUTTON)
        .padding([0, 12])
        .on_press(on_press)
        .into()
}

/// Whether an image field has an image to remove (`showRemove`).
fn has_image(field: &ImageField) -> bool {
    !matches!(field.value, ImageValue::Server(None))
}

/// `GuildIconUploadField`: the round preview (the picked picture, the community's icon, or
/// its acronym), "Upload icon" and "Remove".
fn icon_field<'a>(
    app: &'a App,
    guild_id: Snowflake,
    model: &OverviewModel,
    state: &'a State,
    media: &'a media::State,
) -> Element<'a, Message> {
    let picture = match &model.icon.value {
        ImageValue::Picked(file) => state.preview(file.id).cloned(),
        ImageValue::Server(Some(hash)) => crate::screens::main::status_popout::endpoints(app)
            .and_then(|endpoints| flaxative_core::guild_icon(endpoints, guild_id, Some(hash)))
            .and_then(|icon| media.image(&icon, Animate::No)),
        ImageValue::Server(None) => None,
    };
    let preview: Element<'a, Message> = match picture {
        Some(handle) => avatar::icon(avatar::Source::Image(handle), ICON_SIZE),
        None if matches!(model.icon.value, ImageValue::Picked(_)) => {
            avatar::icon(avatar::Source::Placeholder, ICON_SIZE)
        }
        None => container(
            text(crate::screens::main::acronym(&model.name))
                .size(ACRONYM_SIZE)
                .font(FONT_SANS_SEMIBOLD),
        )
        .center(ICON_SIZE)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            text_color: Some(theme.colors().text_primary),
            border: border::rounded(ICON_SIZE / 2.0),
            ..container::Style::default()
        })
        .into(),
    };
    let actions = Column::new()
        .spacing(BUTTONS_GAP)
        .push(small(UPLOAD_ICON, true, Message::Upload(Slot::Icon)))
        .push(has_image(&model.icon).then(|| small(REMOVE, false, Message::Remove(Slot::Icon))));
    // `form.formState.errors.icon` under the field (#749).
    column![
        field_label(ICON),
        container(row![preview, actions].spacing(ICON_GAP).align_y(Center))
            .height(Length::Shrink)
            .center_y(ICON_ROW_MIN),
    ]
    .push(model.errors.icon.clone().map(error_text))
    .spacing(FIELD_LABEL_GAP)
    .into()
}

/// `GuildBannerUploadField`: "Upload banner" and "Remove", and the preview (the picked
/// picture, the community's banner, or "No community banner").
fn banner_field<'a>(
    app: &'a App,
    guild_id: Snowflake,
    banner: &ImageField,
    error: Option<String>,
    state: &'a State,
    media: &'a media::State,
) -> Element<'a, Message> {
    let picture = match &banner.value {
        ImageValue::Picked(file) => state.preview(file.id).cloned(),
        ImageValue::Server(Some(hash)) => crate::screens::main::status_popout::endpoints(app)
            .and_then(|endpoints| flaxative_core::guild_banner(endpoints, guild_id, Some(hash)))
            .and_then(|image| media.image(&image, Animate::No)),
        ImageValue::Server(None) => None,
    };
    let preview: Element<'a, Message> = match picture {
        Some(handle) => image(handle)
            .width(BANNER_PREVIEW_WIDTH)
            .height(BANNER_PREVIEW_HEIGHT)
            .content_fit(ContentFit::Contain)
            .into(),
        None => text(if has_image(banner) { "" } else { NO_BANNER })
            .size(13)
            .style(palette::text::muted)
            .into(),
    };
    let preview = container(preview)
        .width(BANNER_PREVIEW_WIDTH)
        .height(BANNER_PREVIEW_HEIGHT)
        .center_x(BANNER_PREVIEW_WIDTH)
        .center_y(BANNER_PREVIEW_HEIGHT)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_tertiary.into()),
            border: border::rounded(8),
            ..container::Style::default()
        });
    let actions = row![small(UPLOAD_BANNER, true, Message::Upload(Slot::Banner))]
        .push(has_image(banner).then(|| small(REMOVE, false, Message::Remove(Slot::Banner))))
        .spacing(BUTTONS_GAP);
    column![
        field_label(BANNER),
        row![actions, space().width(Fill), preview]
            .spacing(ICON_GAP)
            .align_y(Center),
    ]
    .push(error.map(error_text))
    .spacing(FIELD_LABEL_GAP)
    .into()
}

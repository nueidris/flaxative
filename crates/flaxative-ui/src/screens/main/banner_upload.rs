//! The banner upload flow both upload hosts share (personal name banners client plan, Task
//! 7; Decision 6): community settings' Banners tab (member cosmetics plan Task 31) and the
//! "Your banner" card of the cosmetics picker (Task 8). Moved out of the Banners tab, not
//! copied: what the tab drew and did is unchanged.
//!
//! ```text
//! [Upload banner]          the host's button: Requests::ask
//!   ┌ the picked file, cut to 5:1 from the middle ┐   the host's fields and buttons
//!   └─────────────────────────────────────────────┘
//!   Cut to 5:1 from the middle, as members will see it.   (Host::preview_text)
//! ```
//!
//! - **The pick:** the host's button asks the shell for the system's open dialog
//!   ([`Requests::take_pick_request`]; it names the file with the injected `LocalFiles`).
//! - **The read:** the shell reads the picked file ([`Requests::take_read_request`], at most
//!   the upload limit) and decodes its preview off the UI thread ([`decode_preview`]): the
//!   picture cut to 5:1 from the middle ([`centre_crop`], spec Q10), as the server stores it.
//!   A file of a type the server refuses, or too large, is not read: the form says why
//!   ([`refusal`]).
//! - **The form** ([`UploadForm`]) holds the file, its preview and, from "Upload", the
//!   host's count of submits then: it closes, or can be sent again, only once a snapshot
//!   that counted the submit shows the store's answer (snapshots come over a watch channel).
//! - **The preview** ([`preview`]) is the picture at the 1x row size, 320 × 64, with a line
//!   under it; its text alternative is the host's ([`Host::preview_text`]).

use std::path::PathBuf;

use flaxative_core::chat::port::{FileRef, FileSource};
use fluxer_proto::models::NAMEPLATE_NAME_MAX;
use iced::widget::image::Handle;
use iced::widget::text::LineHeight;
use iced::widget::{column, container, image, space, text};
use iced::{ContentFit, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::palette;

/// The open dialog's filter of an upload: the types a banner may have (spec §5.2,
/// `NAMEPLATE_UPLOAD_TYPES`).
pub const IMAGE_FILTER: crate::files::FileFilter = crate::files::FileFilter {
    name: "Images",
    extensions: &["png", "apng", "jpg", "jpeg", "webp", "gif"],
};

/// The size a stored banner is cut to (spec §5.2), which the preview of an upload is drawn at.
pub const CROP_WIDTH: u32 = 640;
pub const CROP_HEIGHT: u32 = 128;
/// The preview's size on screen: the 1x picture's (320 × 64, spec §7), a member-list row's.
pub const PREVIEW_WIDTH: f32 = 320.0;
pub const PREVIEW_HEIGHT: f32 = 64.0;

/// The Banners tab's line under the preview (and its text alternative).
pub const CROP_NOTE: &str = "Cut to 5:1 from the middle, as members will see it.";
/// The "Your banner" card's (spec §8.6, word for word).
pub const PERSONAL_PREVIEW: &str = "Preview of your banner, cut to 5:1 from the middle";
/// While the file is read, and when it has no preview.
pub const READING: &str = "Reading the picture…";
pub const NO_PREVIEW: &str = "This picture has no preview. It can still be uploaded.";

const RADIUS: f32 = 8.0;
const GAP: f32 = 6.0;
const NOTE_SIZE: f32 = 13.0;

/// Who shows the flow: its texts differ, nothing else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    /// Community settings → Banners.
    BannersTab,
    /// The cosmetics picker's "Your banner" card.
    Personal,
}

impl Host {
    /// The preview's text alternative, which the line under it says once it is decoded.
    #[must_use]
    pub fn preview_text(self) -> &'static str {
        match self {
            Self::BannersTab => CROP_NOTE,
            Self::Personal => PERSONAL_PREVIEW,
        }
    }
}

/// The part of a `width` × `height` picture a stored banner keeps (spec §5.2, Q10: `fit:
/// cover`, centre crop to 5:1): the widest 5:1 rectangle that fits, in the middle, as
/// `(x, y, width, height)`. A picture of no size keeps nothing.
#[must_use]
pub fn centre_crop(width: u32, height: u32) -> (u32, u32, u32, u32) {
    if width == 0 || height == 0 {
        return (0, 0, 0, 0);
    }
    // Wider than 5:1: the full height, the middle of the width; else the full width.
    let (crop_width, crop_height) = if u64::from(width) > u64::from(height) * 5 {
        (height.saturating_mul(5), height)
    } else {
        (width, (width / 5).max(1))
    };
    (
        (width - crop_width) / 2,
        (height - crop_height) / 2,
        crop_width,
        crop_height,
    )
}

/// The preview of a picked picture: its [`centre_crop`], scaled to the stored banner's
/// [`CROP_WIDTH`] × [`CROP_HEIGHT`]. `None` for a picture of no size.
#[must_use]
pub fn crop_preview(picture: &::image::RgbaImage) -> Option<::image::RgbaImage> {
    let (x, y, width, height) = centre_crop(picture.width(), picture.height());
    if width == 0 || height == 0 {
        return None;
    }
    let cut = ::image::imageops::crop_imm(picture, x, y, width, height).to_image();
    Some(::image::imageops::resize(
        &cut,
        CROP_WIDTH,
        CROP_HEIGHT,
        ::image::imageops::FilterType::Triangle,
    ))
}

/// The largest picture side the preview decodes, and the most it allocates: a small file can
/// declare a huge picture (UI review finding 9); beyond them there is no preview.
const PREVIEW_MAX_SIDE: u32 = 4096;
const PREVIEW_MAX_ALLOC: u64 = 96 * 1024 * 1024;

/// Why a picked `file` cannot be a banner, as the store would say when it is uploaded: a
/// type the server refuses, or more than `limit` bytes (UI review finding 8).
#[must_use]
pub fn refusal(file: &FileRef, limit: u64) -> Option<String> {
    let content_type = file.content_type.to_ascii_lowercase();
    if !flaxative_core::cosmetics::actions::NAMEPLATE_UPLOAD_TYPES.contains(&content_type.as_str())
    {
        return Some(flaxative_core::chat::dms::INVALID_IMAGE_MESSAGE.to_owned());
    }
    (file.size > limit).then(|| {
        format!(
            "Banner file is too large. Choose a file smaller than {}.",
            file_size(limit)
        )
    })
}

/// `formatFileSize` in English, as the store words it: 1024-based units, at most one
/// decimal, narrow unit names.
fn file_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "kB", "MB", "GB"];
    let mut unit = 0;
    let mut divisor: u64 = 1;
    while unit < UNITS.len() - 1 && bytes / divisor >= 1024 {
        divisor *= 1024;
        unit += 1;
    }
    let tenths = (u128::from(bytes) * 10 + u128::from(divisor) / 2) / u128::from(divisor);
    let number = if tenths % 10 == 0 {
        (tenths / 10).to_string()
    } else {
        format!("{}.{}", tenths / 10, tenths % 10)
    };
    format!("{number}{}", UNITS[unit])
}

/// The preview of a picked file's `bytes`: the picture decoded, cut to 5:1 and scaled
/// ([`crop_preview`]); `None` when it does not decode. The shell runs it off the UI thread.
#[must_use]
pub fn decode_preview(bytes: &[u8]) -> Option<Handle> {
    let mut reader = ::image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = ::image::Limits::default();
    limits.max_image_width = Some(PREVIEW_MAX_SIDE);
    limits.max_image_height = Some(PREVIEW_MAX_SIDE);
    limits.max_alloc = Some(PREVIEW_MAX_ALLOC);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let cut = crop_preview(&picture.to_rgba8())?;
    Some(Handle::from_rgba(cut.width(), cut.height(), cut.into_raw()))
}

/// A picked file the shell reads ([`Requests::take_read_request`]) and hands back to the
/// host's `Read` message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadRequest {
    pub file: FileRef,
    pub path: PathBuf,
    /// Read at most this many bytes (the upload limit).
    pub max: usize,
}

/// What a host asks the shell for: the open dialog, and the read of the picked file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Requests {
    pick: bool,
    read: Option<ReadRequest>,
}

impl Requests {
    /// The host's upload button: the open dialog, once.
    pub fn ask(&mut self) {
        self.pick = true;
    }

    /// Whether the open dialog was asked for since the last call (the shell shows it with the
    /// injected `Dialogs` and names the file with `LocalFiles`).
    pub fn take_pick_request(&mut self) -> bool {
        std::mem::take(&mut self.pick)
    }

    /// The picked file to read for its preview, once.
    pub fn take_read_request(&mut self) -> Option<ReadRequest> {
        self.read.take()
    }

    /// The read not yet taken is not wanted any more (the form was cancelled).
    pub fn forget_read(&mut self) {
        self.read = None;
    }
}

/// The upload form, from the pick until the store took the banner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadForm {
    pub file: FileRef,
    /// The name the banner gets (the Banners tab's field; the personal card has none).
    pub name: String,
    /// The picture cut to 5:1, once read and decoded.
    pub preview: Option<Handle>,
    /// The file is being read.
    pub reading: bool,
    /// Why the file cannot be uploaded (its type, its size), said in place of the preview
    /// as soon as it is picked.
    pub refused: Option<String>,
    /// "Upload" was pressed: the host's count of submits then. The form closes once a
    /// snapshot that counted this submit shows it taken.
    submitted: Option<u64>,
}

impl UploadForm {
    /// The form of a picked `file`, under the upload `limit`: refused at once when the
    /// server would refuse it, else read for its preview (`requests`).
    #[must_use]
    pub fn picked(file: FileRef, limit: u64, requests: &mut Requests) -> Self {
        let refused = refusal(&file, limit);
        requests.read = match &file.source {
            FileSource::Path(path) if refused.is_none() => Some(ReadRequest {
                file: file.clone(),
                path: path.clone(),
                max: usize::try_from(limit).unwrap_or(usize::MAX),
            }),
            _ => None,
        };
        Self {
            name: suggested_name(&file),
            reading: requests.read.is_some(),
            refused,
            preview: None,
            submitted: None,
            file,
        }
    }

    /// The shell read `file` and decoded its `preview`: kept when it is this form's file.
    pub fn read(&mut self, file: &FileRef, preview: Option<Handle>) {
        if self.file.id == file.id {
            self.reading = false;
            self.preview = preview;
        }
    }

    /// The form may be sent: not sent yet, and not refused.
    #[must_use]
    pub fn can_submit(&self) -> bool {
        self.submitted.is_none() && self.refused.is_none()
    }

    /// "Upload" was pressed, the host's count of submits being `seen`.
    pub fn submit(&mut self, seen: u64) {
        self.submitted = Some(seen);
    }

    /// The count noted at the submit, while the form waits for its answer.
    #[must_use]
    pub fn submitted(&self) -> Option<u64> {
        self.submitted
    }

    /// From the press until a snapshot shows the store's answer.
    #[must_use]
    pub fn sending(&self) -> bool {
        self.submitted.is_some()
    }

    /// The store refused it: it can be sent again.
    pub fn reopen(&mut self) {
        self.submitted = None;
    }
}

/// The name a picked file suggests: its name without the extension, cut to the longest a
/// banner name may be.
fn suggested_name(file: &FileRef) -> String {
    let stem = std::path::Path::new(&file.name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    stem.trim().chars().take(NAMEPLATE_NAME_MAX).collect()
}

fn secondary(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_secondary),
    }
}

/// A picture slot of the preview's size: the picture covering it, or the empty surface.
pub fn frame<'a, M: 'a>(picture: Option<Handle>) -> Element<'a, M> {
    let content: Element<'a, M> = match picture {
        Some(handle) => image(handle)
            .content_fit(ContentFit::Cover)
            .width(PREVIEW_WIDTH)
            .height(PREVIEW_HEIGHT)
            .border_radius(crate::theme::view_corner(RADIUS))
            .into(),
        None => space().width(PREVIEW_WIDTH).height(PREVIEW_HEIGHT).into(),
    };
    container(content)
        .width(PREVIEW_WIDTH)
        .height(PREVIEW_HEIGHT)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_tertiary.into()),
            border: border::rounded(RADIUS),
            ..container::Style::default()
        })
        .into()
}

/// The line under the preview: why the file is refused, that it is being read, the host's
/// text once decoded, or that there is no preview.
#[must_use]
pub fn note_text(form: &UploadForm, host: Host) -> String {
    if let Some(refused) = &form.refused {
        return refused.clone();
    }
    if form.reading {
        READING
    } else if form.preview.is_some() {
        host.preview_text()
    } else {
        NO_PREVIEW
    }
    .to_owned()
}

/// The preview cut to 5:1 with its line under it (the danger colour for a refusal).
pub fn preview<'a, M: 'a>(form: &UploadForm, host: Host) -> Element<'a, M> {
    let refused = form.refused.is_some();
    let note = text(note_text(form, host))
        .size(NOTE_SIZE)
        .line_height(LineHeight::Relative(1.4))
        .style(move |theme: &Theme| {
            if refused {
                palette::text::danger(theme)
            } else {
                secondary(theme)
            }
        })
        .width(PREVIEW_WIDTH);
    column![frame(form.preview.clone()), note]
        .spacing(GAP)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, content_type: &str, size: u64) -> FileRef {
        FileRef {
            id: 7,
            name: name.to_owned(),
            content_type: content_type.to_owned(),
            size,
            source: FileSource::Path(PathBuf::from("/nowhere/banner.png")),
        }
    }

    /// The preview's text alternative per host: the tab's own line, the card's sentence
    /// (spec §8.6, word for word); the other lines are the same for both.
    #[test]
    fn upload_form_host_texts() {
        assert_eq!(
            Host::BannersTab.preview_text(),
            "Cut to 5:1 from the middle, as members will see it."
        );
        assert_eq!(
            Host::Personal.preview_text(),
            "Preview of your banner, cut to 5:1 from the middle"
        );
        let mut requests = Requests::default();
        let mut form = UploadForm::picked(file("moon.png", "image/png", 10), 100, &mut requests);
        for host in [Host::BannersTab, Host::Personal] {
            assert_eq!(note_text(&form, host), READING);
        }
        let read = requests.take_read_request().expect("read");
        form.read(&read.file, Some(Handle::from_rgba(1, 1, vec![0; 4])));
        assert_eq!(note_text(&form, Host::BannersTab), CROP_NOTE);
        assert_eq!(note_text(&form, Host::Personal), PERSONAL_PREVIEW);
        form.read(&read.file, None);
        for host in [Host::BannersTab, Host::Personal] {
            assert_eq!(note_text(&form, host), NO_PREVIEW);
        }
        let refused = UploadForm::picked(file("big.png", "image/png", 200), 100, &mut requests);
        assert!(requests.take_read_request().is_none());
        assert!(!refused.can_submit());
        assert_eq!(
            note_text(&refused, Host::Personal),
            "Banner file is too large. Choose a file smaller than 100B."
        );
    }

    #[test]
    fn centre_crop_keeps_the_middle_5_to_1() {
        assert_eq!(centre_crop(1000, 1000), (0, 400, 1000, 200));
        assert_eq!(centre_crop(2000, 100), (750, 0, 500, 100));
        assert_eq!(centre_crop(640, 128), (0, 0, 640, 128));
        assert_eq!(centre_crop(0, 10), (0, 0, 0, 0));
    }

    #[test]
    fn submit_and_reopen() {
        let mut requests = Requests::default();
        requests.ask();
        assert!(requests.take_pick_request());
        assert!(!requests.take_pick_request());
        let mut form = UploadForm::picked(file("moon.png", "image/png", 10), 100, &mut requests);
        assert_eq!(form.name, "moon");
        assert!(form.can_submit() && !form.sending());
        form.submit(3);
        assert_eq!(form.submitted(), Some(3));
        assert!(!form.can_submit() && form.sending());
        form.reopen();
        assert!(form.can_submit());
        requests.forget_read();
        assert!(requests.take_read_request().is_none());
    }
}

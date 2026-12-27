//! A file that is not drawn inline (`fork:fluxer_app/src/features/channel/components/embeds/attachments/AttachmentFile.tsx`,
//! `feat/theme/styles/AttachmentFile.module.css`): a 400 px card with the 3 rem icon box of
//! its extension, the name (the extension dimmed), the size, and the 2.5 rem download button,
//! or "Attachment expired" in its place.
//!
//! Text and code files of at most 128 KiB get the inline preview instead
//! ([`text_preview`](super::text_preview), #377).

use flaxative_core::theme_css::Part;
use fluxer_proto::Snowflake;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, button, center, container, row, svg, text};
use iced::{Alignment, Color, Fill, Pixels, border};

use super::attachments::{Download, Message};
use super::spoiler;
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::skin::surface;

/// `ATTACHMENT_CARD_WIDTH`.
pub const WIDTH: f32 = 400.0;
/// `ATTACHMENT_EXPIRED_DESCRIPTOR`.
pub const EXPIRED_TEXT: &str = "Attachment expired";
/// The download button's label (`DOWNLOAD_DESCRIPTOR`), its tooltip.
pub const DOWNLOAD_TEXT: &str = "Download";
/// `.attachmentContainer`: padding 0.75 rem, gap 0.75 rem, radius 0.5 rem.
const PADDING: f32 = 12.0;
const GAP: f32 = 12.0;
const RADIUS: f32 = 8.0;
/// `.iconContainer`: 3 rem; the icon 32 px.
const ICON_BOX: f32 = 48.0;
const ICON: f32 = 32.0;
/// `.downloadButton`: 2.5 rem, the icon 20 px.
const BUTTON: f32 = 40.0;
const BUTTON_ICON: f32 = 20.0;
/// The card's height: the icon box and the padding.
pub const HEIGHT: f32 = ICON_BOX + 2.0 * PADDING + 2.0;

/// What a file card shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub attachment_id: Snowflake,
    /// The name without its extension.
    pub name: String,
    /// The extension with its dot, or empty.
    pub extension: String,
    /// "37.3kB".
    pub size: String,
    pub icon: IconName,
    /// The file is gone: "Attachment expired" instead of the download button.
    pub expired: bool,
    /// Under a spoiler cover.
    pub hidden: bool,
    /// What the download button saves; `None` without one (expired, no URL, the channel's
    /// policy, or "Show the download button" off).
    pub download: Option<Download>,
}

/// The icon of a file by its extension, as `getFileTypeIcon`.
#[must_use]
pub fn icon(filename: &str) -> IconName {
    const IMAGE: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "svg", "bmp", "ico"];
    const TEXT: &[&str] = &["txt", "rtf", "md", "log"];
    const ARCHIVE: &[&str] = &["zip", "rar", "7z", "tar", "gz", "bz2", "xz"];
    const AUDIO: &[&str] = &["mp3", "wav", "ogg", "flac", "m4a", "aac", "wma"];
    const VIDEO: &[&str] = &["mp4", "webm", "mov", "avi", "mkv", "flv", "wmv"];
    const CODE: &[&str] = &[
        "js", "jsx", "ts", "tsx", "py", "java", "c", "cpp", "h", "css", "html", "json", "xml",
        "yml", "yaml", "sh", "go", "rs", "rb", "php",
    ];
    const EXCEL: &[&str] = &["xls", "xlsx", "csv"];
    const PRESENTATION: &[&str] = &["ppt", "pptx"];
    const DOCUMENT: &[&str] = &["doc", "docx"];
    // `fileName.split('.').pop()`: a name without a dot is its own "extension".
    let extension = filename
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let is = |list: &[&str]| list.contains(&extension.as_str());
    if is(IMAGE) {
        IconName::FileImage
    } else if extension == "pdf" {
        IconName::FilePdf
    } else if is(TEXT) || is(DOCUMENT) {
        IconName::FileText
    } else if is(ARCHIVE) {
        IconName::FileArchive
    } else if is(AUDIO) {
        IconName::FileAudio
    } else if is(VIDEO) {
        IconName::FileVideo
    } else if is(CODE) {
        IconName::FileCode
    } else if is(EXCEL) {
        IconName::FileXls
    } else if is(PRESENTATION) {
        IconName::FilePpt
    } else {
        IconName::File
    }
}

/// `splitFilename`: the name and its last extension with the dot; a name that starts with
/// its only dot has none.
#[must_use]
pub fn split_name(filename: &str) -> (&str, &str) {
    match filename.rfind('.') {
        None | Some(0) => (filename, ""),
        Some(dot) => filename.split_at(dot),
    }
}

/// `formatFileSize` in English: bytes, kB, MB or GB (powers of 1024), at most one decimal,
/// the narrow unit right after the number ("37.3kB").
#[must_use]
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "kB", "MB", "GB"];
    let mut unit = 0;
    let mut scaled = bytes;
    while scaled >= 1024 && unit < UNITS.len() - 1 {
        scaled /= 1024;
        unit += 1;
    }
    // File sizes are far below 2^52: exact in an f64.
    #[expect(clippy::cast_precision_loss, reason = "file sizes are far below 2^52")]
    let value = bytes as f64 / 1024_f64.powi(i32::try_from(unit).unwrap_or(0));
    let rounded = (value * 10.0).round() / 10.0;
    let number = if rounded.fract() == 0.0 {
        format!("{rounded:.0}")
    } else {
        format!("{rounded:.1}")
    };
    format!("{number}{}", UNITS[unit])
}

fn glyph<'a>(name: IconName, size: f32, color: fn(&Theme) -> Color) -> Element<'a, Message> {
    svg(icons::svg(name))
        .width(size)
        .height(size)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(color(theme)),
        })
        .into()
}

/// The card; under a spoiler, its cover.
pub fn view<'a>(model: &Model) -> Element<'a, Message> {
    let card = card(model);
    if model.hidden {
        let id = model.attachment_id;
        iced::widget::stack![card, spoiler::cover(Fill, Fill, Message::RevealSpoiler(id))].into()
    } else {
        card
    }
}

fn card<'a>(model: &Model) -> Element<'a, Message> {
    let icon_box = container(glyph(model.icon, ICON, |theme| {
        theme.colors().text_tertiary
    }))
    .center(ICON_BOX)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_tertiary.into()),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    });
    let name = row![
        text(model.name.clone())
            .size(14)
            .line_height(LineHeight::Absolute(Pixels(20.0)))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
        text(model.extension.clone())
            .size(14)
            .line_height(LineHeight::Absolute(Pixels(20.0)))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    ];
    let size = text(model.size.clone())
        .size(12)
        .line_height(LineHeight::Absolute(Pixels(16.0)))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_tertiary),
        });
    let info = Column::new()
        .push(container(name).clip(true))
        .push(size)
        .width(Fill);
    let action: Element<'a, Message> = if model.expired {
        row![
            glyph(IconName::WarningCircle, 16.0, |theme| theme
                .colors()
                .status_danger),
            text(EXPIRED_TEXT)
                .size(12)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .into()
    } else if let Some(download) = &model.download {
        crate::widgets::tooltip::tooltip_for(
            button(center(glyph(
                IconName::DownloadSimple,
                BUTTON_ICON,
                |theme| theme.colors().text_on_brand_primary,
            )))
            .width(BUTTON)
            .height(BUTTON)
            .padding(0)
            .style(|theme: &Theme, status| {
                let colors = theme.colors();
                button::Style {
                    background: Some(
                        match status {
                            button::Status::Hovered | button::Status::Pressed => {
                                colors.brand_secondary
                            }
                            button::Status::Active | button::Status::Disabled => {
                                colors.brand_primary
                            }
                        }
                        .into(),
                    ),
                    border: border::rounded(RADIUS),
                    ..button::Style::default()
                }
            })
            .on_press(Message::Download {
                url: download.url.clone(),
                filename: download.filename.clone(),
            }),
            DOWNLOAD_TEXT,
            iced::widget::tooltip::Position::Top,
        )
        .into()
    } else {
        iced::widget::space().into()
    };
    container(
        row![icon_box, info, action]
            .spacing(GAP)
            .align_y(Alignment::Center),
    )
    .padding(PADDING)
    .width(WIDTH)
    .style(surface(Part::Attachment, |theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_secondary.into()),
            border: border::rounded(RADIUS)
                .width(1)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    }))
    .into()
}

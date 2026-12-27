//! The upload tray of the composer and the progress row of a message on its way (Text chat
//! spec §3.3, §9.2; `fork:fluxer_app/src/features/channel/components/ChannelAttachmentArea.{tsx,module.css}`
//! and `MessageUploadProgress.{tsx,module.css}`).
//!
//! The tray sits in the composer's box, between the reply bar and the text: a row of
//! 12.5 rem tiles in send order (`selectors::upload_tray`), each with the file's icon, its
//! name, size and extension, and a bar of three buttons over its corner: "Spoiler
//! attachment" / "Remove spoiler", "Edit attachment" (the [edit
//! modal](crate::screens::main::modals::attachment_edit)) and "Remove attachment". A spoiler
//! tile is covered until clicked. A tile pressed and released over another moves there
//! (`UserAction::MoveAttachment`), before or after it by the half the pointer is on, with a
//! 2 px line on that side meanwhile, as `react-dnd` does in the original.
//!
//! An image file (by its type or its extension, `isEmbeddableImageFile`) of at most 10 MiB
//! (`shouldEagerlyPreviewLocalImage`) shows its picture over the whole media box, cropped to
//! fill it (`.media { object-fit: cover }`), whether it was picked, dropped or pasted (#782);
//! the others, and an image whose picture is not decoded (yet, or at all), show the
//! file-type icon. The UI reads no files: [`Previews`] asks `LocalFiles::preview` for the
//! pictures, through the shell. Videos show their icon (the original draws a frame of them).
//!
//! A pending message sent with files shows one progress card per file ([`progress_rows`]):
//! name, size, the bar of the job's progress (red once it failed) and "Cancel upload".

use std::collections::{HashMap, HashSet};

use flaxative_core::chat::{FileKind, FileRef, FileSource, UploadState};
use flaxative_core::selectors::upload_tray;
use flaxative_core::{App, UserAction};
use fluxer_proto::Snowflake;
use iced::widget::image::Handle;
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::tooltip::Position;
use iced::widget::{
    Row, button, column, container, image, mouse_area, row, scrollable, space, stack, svg, text,
};
use iced::{Center, Color, ContentFit, Fill, FillPortion, Padding, Shadow, Vector, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::theme::palette::mix;
use crate::widgets::message_content::file_card::format_size;
use crate::widgets::tooltip::tooltip_for;

/// `SPOILER_DESCRIPTOR`.
pub const SPOILER: &str = "Spoiler";
/// `SPOILER_ATTACHMENT_DESCRIPTOR`.
pub const SPOILER_ATTACHMENT: &str = "Spoiler attachment";
/// `REMOVE_SPOILER_DESCRIPTOR`.
pub const REMOVE_SPOILER: &str = "Remove spoiler";
/// `EDIT_ATTACHMENT_DESCRIPTOR`.
pub const EDIT_ATTACHMENT: &str = "Edit attachment";
/// `REMOVE_ATTACHMENT_DESCRIPTOR`.
pub const REMOVE_ATTACHMENT: &str = "Remove attachment";
/// `CANCEL_UPLOAD_DESCRIPTOR`.
pub const CANCEL_UPLOAD: &str = "Cancel upload";

/// `.upload { min-width: 12.5rem; min-height: 12.5rem; padding: 0.5rem }`.
pub const TILE: f32 = 200.0;
const TILE_PADDING: f32 = 8.0;
/// `.channelAttachmentArea { gap: 1.5rem; padding: 1.25rem 0.625rem 0.625rem }`,
/// `.scroller { margin-inline-start: 0.375rem; margin-block-end: 0.125rem }`.
const TILE_GAP: f32 = 24.0;
const TRAY_PADDING: Padding = Padding {
    top: 20.0,
    right: 10.0,
    bottom: 10.0,
    left: 16.0,
};
const TRAY_MARGIN_BOTTOM: f32 = 2.0;
/// `.iconImage { width: 6.25rem }`.
const TILE_ICON: f32 = 100.0;
/// `.filenameContainer { margin-top: 0.5rem; padding: 0 0.25rem; min-height: 2.5rem;
/// gap: 0.125rem }`.
const NAME_TOP: f32 = 8.0;
const NAME_HEIGHT: f32 = 40.0;
const NAME_GAP: f32 = 2.0;
/// `.filename { font-size: 0.8125rem; line-height: 1.2 }`; `.fileDetails { 0.6875rem }`.
const NAME_SIZE: f32 = 13.0;
const DETAILS_SIZE: f32 = 11.0;
/// The toolbar (`ActionToolbar.module.css`): 1.75 rem items 0.125 rem apart, 0.1875 rem
/// padding, a 1 px border; `.actionBarIcon { 1.125rem }`; moved by `translate(25%, -25%)`.
const BAR_ITEM: f32 = 28.0;
const BAR_GAP: f32 = 2.0;
const BAR_PADDING: f32 = 3.0;
const BAR_ICON: f32 = 18.0;
const BAR_WIDTH: f32 = 3.0 * BAR_ITEM + 2.0 * BAR_GAP + 2.0 * BAR_PADDING + 2.0;
const BAR_HEIGHT: f32 = BAR_ITEM + 2.0 * BAR_PADDING + 2.0;
const BAR_SHIFT_X: f32 = BAR_WIDTH / 4.0;
const BAR_SHIFT_Y: f32 = BAR_HEIGHT / 4.0;
/// `.dropIndicatorLeft::before { top: 0.5rem; bottom: 0.5rem; width: 0.125rem }`.
const INDICATOR_WIDTH: f32 = 2.0;
const INDICATOR_INSET: f32 = 8.0;

/// `ATTACHMENT_CARD_WIDTH`: the progress card's width.
pub const PROGRESS_WIDTH: f32 = 400.0;
/// `.container { padding: 0.75rem; gap: 0.75rem; border-radius: 0.5rem }`.
const PROGRESS_PADDING: f32 = 12.0;
/// `.iconContainer { 3rem }`, its `FileIcon` 2 rem; `.cancelButton { 2.5rem }`, its X 1.25 rem.
const PROGRESS_ICON_BOX: f32 = 48.0;
const PROGRESS_ICON: f32 = 32.0;
const CANCEL_BOX: f32 = 40.0;
const CANCEL_ICON: f32 = 20.0;
/// `.progressContainer { margin-top: 0.375rem; height: 0.25rem }`.
const BAR_TOP: f32 = 6.0;
const BAR_THICKNESS: f32 = 4.0;
/// `.progressBarFailed`, `.cancelButton:hover { background-color: rgb(239 68 68) }`.
const FAILED_RED: Color = palette::RED_500;

/// `LOCAL_MEDIA_PREVIEW_MAX_BYTES`: larger images show their icon, not their picture.
pub const PREVIEW_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// The size a preview is decoded to cover: twice the tile's media box (the tile less its
/// padding, and less the name's height below), sharp at a scale factor of 2.
pub const PREVIEW_COVER: (u32, u32) = (368, 272);

/// `PROXY_EMBEDDABLE_IMAGE_MIME_TYPES` and `PROXY_EMBEDDABLE_IMAGE_EXTENSIONS`
/// (`EmbeddableImageTypes.ts`).
const PREVIEW_TYPES: [&str; 7] = [
    "image/jpeg",
    "image/png",
    "image/gif",
    "image/webp",
    "image/avif",
    "image/svg+xml",
    "image/svg",
];
const PREVIEW_EXTENSIONS: [&str; 7] = ["jpg", "jpeg", "png", "gif", "webp", "avif", "svg"];

/// Whether the tray shows `file`'s picture (`shouldEagerlyPreviewLocalImage`): an image by
/// its type or its name's extension, of at most [`PREVIEW_MAX_BYTES`]. Text made a file never.
#[must_use]
pub fn previewable(file: &FileRef) -> bool {
    if matches!(file.source, FileSource::Text(_)) || file.size > PREVIEW_MAX_BYTES {
        return false;
    }
    let mime = file
        .content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let extension = file
        .name
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_lowercase();
    PREVIEW_TYPES.contains(&mime.as_str()) || PREVIEW_EXTENSIONS.contains(&extension.as_str())
}

/// Where a file's preview is.
#[derive(Clone, Debug)]
enum Preview {
    Loading,
    Ready(Handle),
    /// Not an image that decodes: the tile keeps its icon.
    Failed,
}

/// The pictures of the image files in the composers' trays (the original's `previewURL`),
/// by file id; in `Local::media`. The shell asks for the ones [`Previews::wanted`] names and
/// hands back what `LocalFiles::preview` answered to [`Previews::loaded`]; a file that
/// leaves every tray (removed, sent) is forgotten.
#[derive(Clone, Debug, Default)]
pub struct Previews {
    by_file: HashMap<u64, Preview>,
}

impl Previews {
    /// The image files of every draft that have no preview yet, now marked as loading so
    /// they are asked for once; the previews of files no longer in a draft are dropped.
    pub fn wanted(&mut self, app: &App) -> Vec<FileRef> {
        let files: Vec<&FileRef> = app
            .chat
            .composer
            .by_channel
            .values()
            .flat_map(|draft| draft.attachments.iter().map(|pending| &pending.file))
            // The thread create pane's starter files (#392).
            .chain(app.chat.threads.all_starter_files())
            .filter(|file| previewable(file))
            .collect();
        self.by_file
            .retain(|id, _| files.iter().any(|file| file.id == *id));
        let mut wanted = Vec::new();
        for file in files {
            if let std::collections::hash_map::Entry::Vacant(slot) = self.by_file.entry(file.id) {
                slot.insert(Preview::Loading);
                wanted.push(file.clone());
            }
        }
        wanted
    }

    /// The answer for the file `file_id`: its picture, or `None` when it has none.
    pub fn loaded(&mut self, file_id: u64, picture: Option<::image::RgbaImage>) {
        // A file removed meanwhile stays forgotten.
        let Some(slot) = self.by_file.get_mut(&file_id) else {
            return;
        };
        *slot = match picture {
            Some(picture) => {
                let picture = cover_crop(&picture);
                let (width, height) = picture.dimensions();
                Preview::Ready(Handle::from_rgba(width, height, picture.into_raw()))
            }
            None => Preview::Failed,
        };
    }

    /// Puts a picture in for the file `file_id`, as an answer would (tests, screenshots).
    pub fn insert(&mut self, file_id: u64, picture: ::image::RgbaImage) {
        self.by_file.insert(file_id, Preview::Loading);
        self.loaded(file_id, Some(picture));
    }

    /// The picture of the file `file_id`, once decoded.
    #[must_use]
    pub fn get(&self, file_id: u64) -> Option<&Handle> {
        match self.by_file.get(&file_id) {
            Some(Preview::Ready(handle)) => Some(handle),
            _ => None,
        }
    }
}

/// The middle of `picture` in the media box's proportions ([`PREVIEW_COVER`]): what
/// `object-fit: cover` shows of it, so the tile draws all of the handle and nothing of it
/// spills out of the box whatever the renderer clips.
fn cover_crop(picture: &::image::RgbaImage) -> ::image::RgbaImage {
    let (width, height) = picture.dimensions();
    let (box_width, box_height) = (u64::from(PREVIEW_COVER.0), u64::from(PREVIEW_COVER.1));
    let (wide, high) = (u64::from(width), u64::from(height));
    // Integer arithmetic: the cropped edge is at most the picture's.
    let (crop_width, crop_height) = if wide * box_height > high * box_width {
        ((high * box_width / box_height).max(1), high)
    } else {
        (wide, (wide * box_height / box_width).max(1))
    };
    let crop_width = u32::try_from(crop_width).unwrap_or(width).min(width);
    let crop_height = u32::try_from(crop_height).unwrap_or(height).min(height);
    ::image::imageops::crop_imm(
        picture,
        (width - crop_width) / 2,
        (height - crop_height) / 2,
        crop_width,
        crop_height,
    )
    .to_image()
}

/// One tile of the tray.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileView {
    /// The file's id in the store, which survives a move.
    pub file_id: u64,
    pub name: String,
    /// "37.3kB".
    pub size: String,
    /// `getFileExtension`: the last part of the name after a dot, if at most 4 long.
    pub extension: String,
    pub icon: IconName,
    pub spoiler: bool,
}

/// `getFileIcon` (`ChannelAttachmentArea.tsx`): images and videos get the plain file icon
/// (the original shows their preview instead).
#[must_use]
pub fn icon(kind: FileKind) -> IconName {
    match kind {
        FileKind::Audio => IconName::FileAudio,
        FileKind::Pdf => IconName::FilePdf,
        FileKind::Text => IconName::FileText,
        FileKind::Archive => IconName::FileZip,
        FileKind::Code => IconName::FileCode,
        FileKind::Image | FileKind::Video | FileKind::Other => IconName::File,
    }
}

/// `getFileExtension`: `filename.split('.').pop()`, lower case, kept when 1 to 4 long.
#[must_use]
pub fn extension(filename: &str) -> String {
    let last = filename
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_lowercase();
    if (1..=4).contains(&last.chars().count()) {
        last
    } else {
        String::new()
    }
}

/// The tiles of `channel`'s tray, in send order.
#[must_use]
pub fn tiles(app: &App, channel: Snowflake) -> Vec<TileView> {
    let ids: Vec<u64> = app
        .chat
        .composer
        .by_channel
        .get(&channel)
        .map(|draft| draft.attachments.iter().map(|a| a.file.id).collect())
        .unwrap_or_default();
    upload_tray(app, channel)
        .into_iter()
        .zip(ids)
        .map(|(item, file_id)| TileView {
            file_id,
            extension: extension(&item.name),
            size: format_size(item.size),
            icon: icon(item.kind),
            spoiler: item.spoiler,
            name: item.name,
        })
        .collect()
}

/// A tile being dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Drag {
    from: usize,
    /// The tile under the pointer and whether the pointer is on its right half.
    over: Option<(usize, bool)>,
}

/// The tray's view state: the tile being dragged and the spoilers uncovered.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    drag: Option<Drag>,
    revealed: HashSet<u64>,
}

impl State {
    /// Whether the spoiler of the file `file_id` was clicked open.
    #[must_use]
    pub fn revealed(&self, file_id: u64) -> bool {
        self.revealed.contains(&file_id)
    }

    /// The tile being dragged and the drop line's place: `(tile, after)`.
    #[must_use]
    pub fn drop_target(&self) -> Option<(usize, usize, bool)> {
        let drag = self.drag?;
        let (target, after) = drag.over?;
        Some((drag.from, target, after))
    }

    /// Forgets the drag (another channel, the tray changed under it).
    pub fn reset(&mut self) {
        self.drag = None;
        self.revealed.clear();
    }
}

/// What the user did on the tray.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Spoiler attachment" or "Remove spoiler" of a tile.
    ToggleSpoiler(usize),
    /// "Edit attachment" of a tile.
    Edit(usize),
    /// "Remove attachment" of a tile.
    Remove(usize),
    /// The left button went down on a tile.
    Press(usize),
    /// The pointer moved over a tile; `after` on its right half.
    Move { index: usize, after: bool },
    /// The left button came up over a tile.
    Release(usize),
    /// The left button came up anywhere over the tray (after [`Message::Release`]).
    DragEnd,
}

/// Where a tile moved from `from` lands when dropped on `target` (after it when `after`),
/// as `ChannelAttachmentArea.handleAttachmentDrop` computes it: the index it is inserted at
/// once removed.
#[must_use]
pub fn drop_index(from: usize, target: usize, after: bool) -> usize {
    let mut to = if after { target + 1 } else { target };
    if from < target && after {
        to -= 1;
    }
    to
}

/// What a tray message changes in the files of a tray.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayChange {
    /// "Spoiler attachment" / "Remove spoiler" of the tile at `index`.
    Spoiler { index: usize, spoiler: bool },
    /// "Remove attachment" of the tile at `index`.
    Remove(usize),
    /// The tile at `from` dropped so that it lands at `to`.
    Move { from: usize, to: usize },
}

/// Applies `message` (but [`Message::Edit`], which the composer handles) to the tray state
/// over `tiles` and says what it changes in the files, if anything: the drag of a tile, a
/// click that uncovers a spoiler, the bar's buttons.
pub fn apply(state: &mut State, message: Message, tiles: &[TileView]) -> Option<TrayChange> {
    match message {
        Message::ToggleSpoiler(index) => tiles.get(index).map(|tile| TrayChange::Spoiler {
            index,
            spoiler: !tile.spoiler,
        }),
        Message::Remove(index) if index < tiles.len() => {
            state.drag = None;
            Some(TrayChange::Remove(index))
        }
        Message::Remove(_) | Message::Edit(_) => None,
        Message::Press(index) => {
            state.drag = (index < tiles.len()).then_some(Drag {
                from: index,
                over: None,
            });
            None
        }
        Message::Move { index, after } => {
            if let Some(drag) = &mut state.drag {
                drag.over = (index != drag.from).then_some((index, after));
            }
            None
        }
        Message::Release(index) => {
            let drag = state.drag.take()?;
            match drag.over {
                Some((target, after)) if target == index && target < tiles.len() => {
                    Some(TrayChange::Move {
                        from: drag.from,
                        to: drop_index(drag.from, target, after),
                    })
                }
                // A click: a covered spoiler opens.
                None if drag.from == index => {
                    if let Some(tile) = tiles.get(index).filter(|tile| tile.spoiler) {
                        state.revealed.insert(tile.file_id);
                    }
                    None
                }
                _ => None,
            }
        }
        Message::DragEnd => {
            state.drag = None;
            None
        }
    }
}

/// Applies `message` (but [`Message::Edit`], which the composer handles) to the tray of
/// `channel` and says what the store has to hear.
pub fn update(
    state: &mut State,
    message: Message,
    app: &App,
    channel: Snowflake,
) -> Vec<UserAction> {
    let tiles = tiles(app, channel);
    let change = match apply(state, message, &tiles) {
        Some(change) => change,
        None => return Vec::new(),
    };
    vec![match change {
        TrayChange::Spoiler { index, spoiler } => UserAction::SetAttachmentSpoiler {
            channel_id: channel,
            index,
            spoiler,
        },
        TrayChange::Remove(index) => UserAction::RemoveAttachment {
            channel_id: channel,
            index,
        },
        TrayChange::Move { from, to } => UserAction::MoveAttachment {
            channel_id: channel,
            from,
            to,
        },
    }]
}

/// The tile of a picked file that is not in a composer's draft (the thread create pane's
/// starter files, #392): never a spoiler.
#[must_use]
pub fn file_tile(file: &FileRef) -> TileView {
    TileView {
        file_id: file.id,
        extension: extension(&file.name),
        size: format_size(file.size),
        icon: icon(FileKind::of(&file.name, &file.content_type)),
        spoiler: false,
        name: file.name.clone(),
    }
}

/// The tray of `tiles` with the divider under it; `None` when it is empty. Every tile shows
/// its icon: [`view_with`] shows the pictures of images.
pub fn view<'a>(tiles: &[TileView], state: &State) -> Option<Element<'a, Message>> {
    view_with(tiles, state, None)
}

/// [`view`] with the pictures of the image files `previews` has decoded.
pub fn view_with<'a>(
    tiles: &[TileView],
    state: &State,
    previews: Option<&Previews>,
) -> Option<Element<'a, Message>> {
    tray(tiles, state, previews, true)
}

/// [`view_with`] whose tiles' bars have "Remove attachment" only (the thread create pane's
/// starter files, which carry no spoiler or description, #392).
pub fn view_removable<'a>(
    tiles: &[TileView],
    state: &State,
    previews: Option<&Previews>,
) -> Option<Element<'a, Message>> {
    tray(tiles, state, previews, false)
}

/// The tray; `full` bars have the spoiler and edit buttons too.
fn tray<'a>(
    tiles: &[TileView],
    state: &State,
    previews: Option<&Previews>,
    full: bool,
) -> Option<Element<'a, Message>> {
    if tiles.is_empty() {
        return None;
    }
    let target = state.drop_target();
    let dragging = state.drag.map(|drag| drag.from);
    let mut list = Row::new().padding(TRAY_PADDING);
    for (index, tile) in tiles.iter().enumerate() {
        let line = target
            .filter(|(_, over, _)| *over == index)
            .map(|(_, _, after)| after);
        list = list.push(tile_view(
            index,
            tile,
            previews
                .and_then(|previews| previews.get(tile.file_id))
                .cloned(),
            state.revealed(tile.file_id),
            line,
            dragging == Some(index),
            dragging.is_some(),
            full,
        ));
    }
    let tray = mouse_area(
        scrollable(list).direction(scrollable::Direction::Horizontal(
            scrollable::Scrollbar::new().width(4).scroller_width(4),
        )),
    )
    .on_release(Message::DragEnd);
    let divider = container(space())
        .width(Fill)
        .height(1.0)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        });
    Some(
        column![
            container(tray).padding(Padding {
                bottom: TRAY_MARGIN_BOTTOM,
                ..Padding::ZERO
            }),
            divider
        ]
        .into(),
    )
}

/// One tile with its action bar over its top right corner (moved a quarter of its size
/// out, so the cell is that much larger than the tile) and, while a tile is dragged over
/// it, the drop line on the side it would land.
fn tile_view<'a>(
    index: usize,
    tile: &TileView,
    preview: Option<Handle>,
    revealed: bool,
    line: Option<bool>,
    dragged: bool,
    sorting: bool,
    full: bool,
) -> Element<'a, Message> {
    let hidden = tile.spoiler && !revealed;
    let glyph: Element<'a, Message> = if hidden {
        // `.spoiler { filter: blur(2.75rem) }` leaves only a haze of the icon: the cover.
        container(
            text(SPOILER.to_uppercase())
                .size(15.0)
                .font(FONT_SANS_SEMIBOLD)
                .style(|_: &Theme| text::Style {
                    color: Some(palette::SPOILER_LABEL),
                }),
        )
        .padding([8.0, 12.0])
        .style(|_: &Theme| container::Style {
            background: Some(palette::scrim(0.6).into()),
            border: border::rounded(20.0),
            ..container::Style::default()
        })
        .into()
    } else if let Some(preview) = preview {
        // `.media { width: 100%; height: 100%; object-fit: cover; border-radius: 0.25rem }`.
        image(preview)
            .width(Fill)
            .height(Fill)
            .content_fit(ContentFit::Cover)
            .border_radius(crate::theme::view_corner(4.0))
            .into()
    } else {
        svg(icons::svg(tile.icon))
            .width(TILE_ICON)
            .height(TILE_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().brand_primary_light),
            })
            .into()
    };
    let mut media = stack![container(glyph).center(Fill)];
    if tile.spoiler && !hidden {
        media = media.push(
            container(
                container(
                    text(SPOILER.to_uppercase())
                        .size(10.0)
                        .font(FONT_SANS_SEMIBOLD)
                        .style(|_: &Theme| text::Style {
                            color: Some(Color::BLACK),
                        }),
                )
                .padding(4.0)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().text_primary.into()),
                    border: border::rounded(4.0),
                    ..container::Style::default()
                }),
            )
            .width(Fill)
            .height(Fill)
            .align_bottom(Fill)
            .padding(Padding {
                left: 3.0,
                bottom: 6.0,
                ..Padding::ZERO
            }),
        );
    }
    let media = container(media)
        .width(Fill)
        .height(Fill)
        .style(move |theme: &Theme| container::Style {
            background: Some(
                if hidden {
                    mix(theme.colors().background_tertiary, Color::WHITE, 10.0)
                } else {
                    theme.colors().background_tertiary
                }
                .into(),
            ),
            border: border::rounded(4.0),
            ..container::Style::default()
        });
    let name = text(tile.name.clone())
        .size(NAME_SIZE)
        .line_height(LineHeight::Relative(1.2))
        .font(FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    let details = row![
        text(tile.size.clone())
            .size(DETAILS_SIZE)
            .wrapping(Wrapping::None)
            .width(Fill)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
        text(tile.extension.to_uppercase())
            .size(DETAILS_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().brand_primary_light),
            }),
    ]
    .align_y(Center);
    let names = container(
        column![
            tooltip_for(
                container(name).clip(true).width(Fill),
                &tile.name,
                Position::Top
            ),
            details
        ]
        .spacing(NAME_GAP),
    )
    .width(Fill)
    .height(NAME_HEIGHT)
    .padding([0.0, 4.0]);
    let body = column![media, names].spacing(NAME_TOP);
    let card = container(body)
        .width(TILE)
        .height(TILE)
        .padding(TILE_PADDING)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_primary.into()),
            border: border::rounded(4.0),
            ..container::Style::default()
        });
    let mut card = stack![card];
    if dragged {
        // `opacity: 0.5` while dragged.
        card = card.push(
            container(space())
                .width(TILE)
                .height(TILE)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().background_textarea.scale_alpha(0.5).into()),
                    border: border::rounded(4.0),
                    ..container::Style::default()
                }),
        );
    }
    if let Some(after) = line {
        let indicator = container(space())
            .width(INDICATOR_WIDTH)
            .height(TILE - 2.0 * INDICATOR_INSET)
            .style(|theme: &Theme| container::Style {
                background: Some(crate::theme::palette::brand_accent(theme).into()),
                border: border::rounded(1.0),
                ..container::Style::default()
            });
        let placed = container(indicator)
            .width(TILE)
            .height(TILE)
            .padding([INDICATOR_INSET, 0.0]);
        card = card.push(if after {
            placed.align_right(TILE)
        } else {
            placed
        });
    }
    let card = mouse_area(card)
        .on_press(Message::Press(index))
        .on_release(Message::Release(index))
        .on_move(move |point| Message::Move {
            index,
            after: point.x >= TILE / 2.0,
        });
    let mut cell = stack![container(card).padding(Padding {
        top: BAR_SHIFT_Y,
        ..Padding::ZERO
    })];
    // `isSortingList` hides the bars while a tile is dragged.
    if !sorting {
        cell = cell.push(
            container(action_bar(index, tile.spoiler, full))
                .width(TILE + BAR_SHIFT_X)
                .align_right(TILE + BAR_SHIFT_X),
        );
    }
    container(cell)
        .width(TILE + TILE_GAP)
        .height(TILE + BAR_SHIFT_Y)
        .into()
}

/// `AttachmentActionBar`: spoiler, edit, remove (remove alone unless `full`).
fn action_bar<'a>(index: usize, spoiler: bool, full: bool) -> Element<'a, Message> {
    let (spoiler_icon, spoiler_label) = if spoiler {
        (IconName::EyeSlash, REMOVE_SPOILER)
    } else {
        (IconName::Eye, SPOILER_ATTACHMENT)
    };
    let mut bar = Row::new().spacing(BAR_GAP);
    if full {
        bar = bar
            .push(bar_button(
                spoiler_icon,
                spoiler_label,
                Message::ToggleSpoiler(index),
                false,
            ))
            .push(bar_button(
                IconName::Pencil,
                EDIT_ATTACHMENT,
                Message::Edit(index),
                false,
            ));
    }
    let bar = bar.push(bar_button(
        IconName::Trash,
        REMOVE_ATTACHMENT,
        Message::Remove(index),
        true,
    ));
    container(bar)
        .padding(BAR_PADDING)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                border: border::rounded(8.0)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                shadow: palette::action_toolbar_shadow(theme),
                ..container::Style::default()
            }
        })
        .into()
}

/// `.attachmentActionBarButton`: `--text-tertiary` (the remove button
/// `color-mix(--status-danger 78%, --text-primary)`), on `--background-modifier-hover` when
/// hovered.
fn bar_button<'a>(
    icon: IconName,
    label: &str,
    on_press: Message,
    danger: bool,
) -> Element<'a, Message> {
    let glyph = svg(icons::svg(icon))
        .width(BAR_ICON)
        .height(BAR_ICON)
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            svg::Style {
                color: Some(if danger {
                    mix(colors.status_danger, colors.text_primary, 22.0)
                } else if matches!(status, svg::Status::Hovered) {
                    colors.text_primary
                } else {
                    colors.text_tertiary
                }),
            }
        });
    let control = button(container(glyph).center(Fill))
        .width(BAR_ITEM)
        .height(BAR_ITEM)
        .padding(0)
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then(|| {
                    if danger {
                        mix(colors.background_modifier_hover, colors.status_danger, 6.0)
                    } else {
                        colors.background_modifier_hover
                    }
                    .into()
                }),
                border: border::rounded(6.0),
                ..button::Style::default()
            }
        })
        .on_press(on_press);
    tooltip_for(control, label, Position::Top).into()
}

/// One file of a message on its way.
#[derive(Clone, Debug, PartialEq)]
pub struct ProgressRow {
    pub name: String,
    pub size: String,
    /// The job's progress, 0 to 1.
    pub progress: f32,
    /// The upload failed: the bar turns red.
    pub failed: bool,
}

/// The progress cards of the pending message sent with `nonce`; empty when no files are on
/// their way with it.
#[must_use]
pub fn progress_rows(app: &App, nonce: &str) -> Vec<ProgressRow> {
    let Some(job) = app.chat.uploads.jobs.get(nonce) else {
        return Vec::new();
    };
    let failed = job.state == UploadState::Failed;
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "a fraction for a progress bar"
    )]
    let progress = if job.total == 0 {
        0.0
    } else {
        ((job.sent as f64 / job.total as f64) as f32).clamp(0.0, 1.0)
    };
    job.files
        .iter()
        .enumerate()
        .map(|(index, file)| ProgressRow {
            name: job
                .draft
                .attachments
                .get(index)
                .map_or_else(|| file.name.clone(), |sent| sent.filename.clone()),
            size: format_size(file.size),
            progress,
            failed,
        })
        .collect()
}

/// The cards of `rows`; "Cancel upload" publishes `cancel`.
pub fn progress_view<'a, M: Clone + 'a>(rows: &[ProgressRow], cancel: &M) -> Element<'a, M> {
    let mut cards = column![].spacing(8.0);
    for row in rows {
        cards = cards.push(progress_card(row, cancel.clone()));
    }
    cards.into()
}

fn progress_card<'a, M: Clone + 'a>(model: &ProgressRow, cancel: M) -> Element<'a, M> {
    let icon = container(
        svg(icons::svg(IconName::File))
            .width(PROGRESS_ICON)
            .height(PROGRESS_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .center_x(PROGRESS_ICON_BOX)
    .center_y(PROGRESS_ICON_BOX)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_tertiary.into()),
        border: border::rounded(8.0),
        ..container::Style::default()
    });
    // Whole percents, as `Math.round`.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a percentage between 0 and 100"
    )]
    let percent = (model.progress * 100.0).round().clamp(0.0, 100.0) as u16;
    let failed = model.failed;
    let fill = container(space())
        .width(FillPortion(percent.max(1)))
        .height(BAR_THICKNESS)
        .style(move |theme: &Theme| container::Style {
            background: Some(
                if failed {
                    FAILED_RED
                } else {
                    crate::theme::palette::brand_accent(theme)
                }
                .into(),
            ),
            border: border::rounded(BAR_THICKNESS),
            ..container::Style::default()
        });
    let mut bar = Row::new();
    if percent > 0 {
        bar = bar.push(fill);
    }
    if percent < 100 {
        bar = bar.push(space().width(FillPortion(100 - percent)));
    }
    let track = container(bar)
        .width(Fill)
        .height(BAR_THICKNESS)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_tertiary.into()),
            border: border::rounded(BAR_THICKNESS),
            ..container::Style::default()
        });
    let content = column![
        text(model.name.clone())
            .size(14.0)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
        text(model.size.clone())
            .size(12.0)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
        container(track).padding(Padding {
            top: BAR_TOP,
            ..Padding::ZERO
        }),
    ];
    let cancel = tooltip_for(
        button(
            container(
                svg(icons::svg(IconName::X))
                    .width(CANCEL_ICON)
                    .height(CANCEL_ICON)
                    .style(|theme: &Theme, status| svg::Style {
                        color: Some(match status {
                            svg::Status::Hovered => Color::WHITE,
                            svg::Status::Idle => theme.colors().text_tertiary,
                        }),
                    }),
            )
            .center(Fill),
        )
        .width(CANCEL_BOX)
        .height(CANCEL_BOX)
        .padding(0)
        .style(|theme: &Theme, status| button::Style {
            background: Some(
                if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                    FAILED_RED
                } else {
                    theme.colors().background_tertiary
                }
                .into(),
            ),
            border: border::rounded(8.0),
            ..button::Style::default()
        })
        .on_press(cancel),
        CANCEL_UPLOAD,
        Position::Top,
    );
    container(
        row![icon, container(content).width(Fill).clip(true), cancel]
            .spacing(PROGRESS_PADDING)
            .align_y(Center),
    )
    .width(PROGRESS_WIDTH)
    .padding(PROGRESS_PADDING)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_secondary.into()),
            border: border::rounded(8.0)
                .width(1.0)
                .color(colors.background_modifier_accent),
            shadow: Shadow {
                color: palette::shadow(0.05),
                offset: Vector::new(0.0, 1.0),
                blur_radius: 2.0,
            },
            ..container::Style::default()
        }
    })
    .into()
}

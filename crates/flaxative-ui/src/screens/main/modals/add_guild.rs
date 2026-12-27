//! "Create or join a community" (Daily use spec §3.6): the add button at the end of the
//! guild rail and the modal it opens
//! (`fork:fluxer_app/src/features/app/components/layout/sidebar_nav/{AddGuildButton,GuildListActionButton}.tsx`,
//! `GuildsLayout.module.css` `.createGuildButtonIcon`,
//! `feat/guild/components/modals/{AddGuildModal.tsx,AddGuildModal.module.css,add_guild_modal/*}`).
//!
//! ```text
//! rail:  ( + )   44 px, a dashed ring; tooltip "Create or join a community";
//!                right press: "Create community" (House), "Join community" (Link)
//!
//! | Add a community                                 x |   .root.small, 27.5 rem
//! | Create a new community or join an existing one.   |
//! | +---------------------+ +---------------------+   |
//! | |        (house)      | |        (link)       |   |   .actionButton tiles
//! | |   Create community  | |    Join community   |   |
//! | +---------------------+ +---------------------+   |
//! | +-----------------------------------------------+ |
//! | |      (download)  Import Discord template      | |   the wide tile (#1533)
//! | +-----------------------------------------------+ |
//!
//! | Create a community                              x |
//! | Create a community for you and your friends to chat.
//! | Community icon                                    |
//! | ( 80 px )  [Upload icon] [Remove icon]            |   round preview, cover-cropped
//! | Community name                                    |
//! | [                                              ]  |
//! |                          [Back] [Create community]|
//! ```
//!
//! What the views hold is the store's ([`flaxative_core::invites::add_guild`]); this module
//! keeps the view's own state ([`State`]): the add button's menu, whether the open dialog
//! was asked for, and the preview of the picked icon. "Upload icon" opens the injected
//! `Dialogs` (the shell takes [`State::take_pick_request`], names the file with
//! `LocalFiles` and answers with [`Message::IconPicked`]). A still picture within the size
//! limit is read first ([`State::take_icon_request`], [`Message::IconRead`]) and goes through
//! the crop step the community settings' icon has (`AssetCropModal.tsx` with
//! `AssetType.GUILD_ICON`: "Crop community icon", round, at most 1024 px; #604): "Save icon"
//! hands its PNG to the shell ([`State::take_crop_output`]), which names it for the store
//! ([`Message::Cropped`]); "Skip cropping" sends the file as picked. Anything else (an
//! animated or unsupported file, one too large) goes to the store as picked, which checks it
//! is a static image under the size limit. The chosen icon is drawn round and cover-cropped as
//! the original's `.iconImage` (`background-size: cover`). Under the name, the
//! note about the instance's community guidelines (`app_public.legal.guidelines_url`), its
//! link opened in the browser, when the instance has them (#604). An icon the store
//! refuses shows its message under the icon (`.iconError`) instead of the original's error
//! modal.
//!
//! "Import Discord template" (#1533, `TemplateImportForm.tsx`) has three views: the link
//! (with what "Next" sends, and to whom), the paste fallback (the document is read from the
//! clipboard whole, [`State::take_paste_request`], never drawn in a field), and the preview:
//! the template's name and counts, then, in one scrolled box, the channels as a channel list
//! shows them, the roles highest first with their colours, and what is left out; under it the
//! icon and the name of the new community, the outcome when creating did not simply open it,
//! and the progress while it is out.

use std::sync::Arc;

use flaxative_core::chat::FileRef;
use flaxative_core::chat::port::FileSource;
use flaxative_core::invites::{
    AddGuildBody, AddGuildView, GuidelinesNote, ImportPreview, add_guild,
};
use flaxative_core::menus::{MenuItem, MenuModel};
use flaxative_core::template_import::{PlanChannel, PlanRole};
use flaxative_core::{AddGuildAction, AddGuildStep, App, UserAction};
use iced::widget::image::Handle;
use iced::widget::text::{LineHeight, Span};
use iced::widget::{Space, button, column, container, image, row, scrollable, span, svg, text};
use iced::{Center, ContentFit, Fill, Length, Pixels, Point, border};

use super::super::dms::IconRequest;
use super::super::dms::group_settings::{self, Crop};
use super::super::menus;
use super::super::model::acronym;
use super::super::threads::crumb;
use crate::Element;
use crate::screens::entity_settings::guild::overview::{CROP_DESCRIPTION, CROP_TITLE};
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme};
use crate::widgets::context_menu::{self, Menu};
use crate::widgets::text_input::{field, synced};
use crate::widgets::{button as buttons, modal};

/// `CREATE_OR_JOIN_A_COMMUNITY_DESCRIPTOR`: the add button's label and tooltip.
pub const TOOLTIP: &str = "Create or join a community";
/// The add button's menu rows (`CREATE_COMMUNITY_DESCRIPTOR`, `JOIN_COMMUNITY_DESCRIPTOR`).
const CREATE_COMMUNITY: &str = "Create community";
const JOIN_COMMUNITY: &str = "Join community";

/// `.iconText { height: 1.25rem; width: 1.25rem }`: the add button's bold plus.
const PLUS_ICON: f32 = 20.0;
/// `.createGuildButtonIcon { border: 0.125rem dashed }`.
const RING_WIDTH: f32 = 2.0;
/// The dashes of the ring: as a browser draws a 2 px dashed border, dashes and gaps of
/// about three widths and one.
const DASH: f32 = 6.0;
const DASH_GAP: f32 = 4.0;
/// `.content { gap: 1rem }`; `.landingContainer { gap: 1.5rem }`; `.formContainer { gap:
/// 0.75rem }`; `.iconSection { gap: 1rem }`.
const CONTENT_GAP: f32 = 16.0;
/// `.guidelines { font-size: 0.75rem }`, on 1 rem lines.
const GUIDELINES_SIZE: f32 = 12.0;
const GUIDELINES_LINE: f32 = 16.0;
const LANDING_GAP: f32 = 24.0;
const FORM_GAP: f32 = 12.0;
/// `.actionButtons { gap: 0.75rem }`, `.actionButton { gap: 0.75rem; padding: 1.5rem 1rem;
/// border-radius: 0.5rem }`, `.actionIcon { 3rem }` with a 1.5 rem glyph, `.actionLabel {
/// font-size: 0.875rem; font-weight: 600 }`.
const TILE_GAP: f32 = 12.0;
const TILE_PADDING: [f32; 2] = [24.0, 16.0];
const TILE_RADIUS: f32 = 8.0;
const TILE_ICON: f32 = 48.0;
const TILE_GLYPH: f32 = 24.0;
const TILE_LABEL: f32 = 14.0;
/// `.iconLabel { margin-bottom: 0.5rem; font-size: 0.875rem; font-weight: 500 }`.
const ICON_LABEL_GAP: f32 = 8.0;
/// `.iconImage`, `.iconPlaceholder { 5rem }`; `.iconPreview { gap: 1rem }`; `.iconButtons {
/// gap: 0.5rem }`.
const ICON_SIZE: f32 = 80.0;
const ICON_GAP: f32 = 16.0;
const ICON_BUTTONS_GAP: f32 = 8.0;
/// The acronym in the 80 px placeholder: `GuildAcronym`'s size for a 48 px icon, scaled.
const ACRONYM_SIZE: f32 = 30.0;
/// `Button small`: 2rem high.
const SMALL_BUTTON: f32 = 32.0;
/// `.iconError { margin-top: 0.5rem; font-size: 0.875rem }`.
const ICON_ERROR_SIZE: f32 = 14.0;

/// The crop step of a picked icon (#604).
#[derive(Clone, Debug, PartialEq)]
pub struct IconCrop {
    pub crop: Crop,
    /// The pick.
    pub file: FileRef,
    /// Its picture as read: the preview after "Skip cropping".
    picture: Handle,
}

/// The view's half of "Create or join a community".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The add button's menu, open at this point of the window.
    pub menu: Option<Point>,
    /// "Upload icon" was pressed: the shell shows the open dialog.
    pick: bool,
    /// The chosen icon's file id and its picture once read.
    preview: Option<(u64, Option<Handle>)>,
    /// "Paste from clipboard" was pressed: the shell reads the clipboard.
    paste: bool,
    /// A picked still picture to read for the crop step, and the pick waiting for it.
    read: Option<IconRequest>,
    reading: Option<FileRef>,
    /// "Crop community icon", while open (#604).
    pub crop: Option<IconCrop>,
    /// The PNG of "Save icon", until the shell names it, and its picture.
    pending: Option<Arc<Vec<u8>>>,
    cropped: Option<Handle>,
}

impl State {
    /// Whether the open dialog was asked for since the last call (the shell then shows it
    /// with the injected `Dialogs`).
    pub fn take_pick_request(&mut self) -> bool {
        std::mem::take(&mut self.pick)
    }

    /// Whether the clipboard is to be read for the template document since the last call
    /// (the shell reads it and answers with [`Message::DocumentPasted`]).
    pub fn take_paste_request(&mut self) -> bool {
        std::mem::take(&mut self.paste)
    }

    /// The picked icon to read, once per picked file: a still picture for its crop step, or
    /// the store's icon for its preview (the shell reads it with the injected
    /// `SoundFileReader` and answers with [`Message::IconRead`]). Only a file on disk is
    /// read: the icon comes from the open dialog.
    pub fn take_icon_request(&mut self, app: &App) -> Option<IconRequest> {
        if let Some(request) = self.read.take() {
            return Some(request);
        }
        let file = picked(app)?;
        if self.preview.as_ref().is_some_and(|(id, _)| *id == file.id) {
            return None;
        }
        let FileSource::Path(path) = &file.source else {
            return None;
        };
        self.preview = Some((file.id, None));
        Some(IconRequest {
            file_id: file.id,
            path: path.clone(),
        })
    }

    /// The cropped icon's PNG, once (the shell names it with `LocalFiles::keep_pasted` and
    /// answers with [`Message::Cropped`]).
    pub fn take_crop_output(&mut self) -> Option<Arc<Vec<u8>>> {
        self.pending.take()
    }

    /// Escape: closes the crop step, if it is open.
    pub fn close_crop(&mut self) -> bool {
        self.crop.take().is_some()
    }

    /// Drops the crop step and the picks in flight.
    fn drop_picks(&mut self) {
        self.read = None;
        self.reading = None;
        self.crop = None;
        self.pending = None;
        self.cropped = None;
    }

    /// The preview of the picked icon, once read.
    #[must_use]
    pub fn icon_picture(&self, app: &App) -> Option<&Handle> {
        let (id, picture) = self.preview.as_ref()?;
        let file = picked(app)?;
        (file.id == *id).then_some(picture.as_ref()).flatten()
    }
}

/// The icon the create view holds.
fn picked(app: &App) -> Option<&FileRef> {
    app.invites.add_guild.as_ref()?.icon.as_ref()
}

/// What the user did with the add button or in the modal.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A click on the add button: the landing view.
    Open,
    /// A right press on the add button, at this point of the window.
    OpenMenu(Point),
    /// A click outside the menu, or Escape.
    CloseMenu,
    /// A row of the menu, by its index among the drawn rows.
    MenuPick(usize),
    /// A tile of the landing view.
    Show(AddGuildStep),
    Back,
    /// The X, a click beside the card, Escape.
    Close,
    Name(String),
    /// "Upload icon" / "Change icon".
    UploadIcon,
    /// The file the open dialog answered with, as `LocalFiles` names it (`None`: cancelled).
    IconPicked(Option<FileRef>),
    RemoveIcon,
    /// "Create community".
    Create,
    InviteLink(String),
    /// "Join community".
    Join,
    /// The picked icon was read for its crop step or its preview (`None`: it could not be).
    IconRead {
        file_id: u64,
        bytes: Option<Arc<Vec<u8>>>,
    },
    /// The crop step (#604).
    Crop(group_settings::Message),
    /// The shell named the cropped PNG for the store.
    Cropped(FileRef),
    /// "Template link".
    TemplateLink(String),
    /// "Next" under the template link.
    FetchTemplate,
    /// "Open template document".
    OpenTemplateDocument,
    /// "Paste from clipboard".
    PasteDocument,
    /// The clipboard's text (`None`: none).
    DocumentPasted(Option<String>),
    /// "Go to community" after a partial import.
    OpenCreated,
    /// "Remove these from @everyone", ticked or not.
    StripPowers(bool),
    /// The community guidelines link of the create view's note (#604).
    OpenGuidelines(String),
}

/// The create view's note under the name (`.guidelines`: 0.75 rem, `--text-primary-muted`;
/// `.guidelinesLink`: `--text-link`, underlined on hover), the link opening the guidelines
/// (#604).
fn guidelines_note<'a>(note: &GuidelinesNote) -> Element<'a, Message> {
    let spans: Vec<Span<'a, Message>> = vec![
        span(note.before.clone()),
        span(note.link.clone())
            .link(Message::OpenGuidelines(note.url.clone()))
            .color(crate::theme::view_theme().colors().text_link),
        span(note.after.clone()),
    ];
    let rich: iced::widget::text::Rich<'a, Message, Message, Theme> =
        iced::widget::rich_text(spans)
            .on_link_click(std::convert::identity)
            .size(GUIDELINES_SIZE)
            .line_height(LineHeight::Absolute(Pixels(GUIDELINES_LINE)))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            });
    rich.into()
}

/// The add button's menu (`AddGuildButton.tsx`, `handleContextMenu`): "Create community"
/// and "Join community", each opening its view.
#[must_use]
pub fn menu() -> MenuModel {
    MenuModel {
        groups: vec![vec![
            MenuItem::action(
                "create-community",
                CREATE_COMMUNITY,
                UserAction::AddGuild(AddGuildAction::Open(AddGuildStep::Create)),
            ),
            MenuItem::action(
                "join-community",
                JOIN_COMMUNITY,
                UserAction::AddGuild(AddGuildAction::Open(AddGuildStep::Join)),
            ),
        ]],
    }
}

/// The modal the store has open.
#[must_use]
pub fn model(app: &App) -> Option<AddGuildView> {
    add_guild(app).modal
}

/// Applies `message` and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let action = match message {
        Message::Open => AddGuildAction::Open(AddGuildStep::Landing),
        Message::OpenMenu(position) => {
            state.menu = Some(position);
            return Vec::new();
        }
        Message::CloseMenu => {
            state.menu = None;
            return Vec::new();
        }
        Message::MenuPick(row) => {
            if state.menu.take().is_none() {
                return Vec::new();
            }
            return menus::action_at(&menu(), row, None)
                .map(|(_, action)| action)
                .into_iter()
                .collect();
        }
        Message::Show(step) => AddGuildAction::Open(step),
        Message::Back => {
            state.drop_picks();
            AddGuildAction::Back
        }
        Message::Close => {
            state.preview = None;
            state.pick = false;
            state.paste = false;
            state.drop_picks();
            AddGuildAction::Close
        }
        Message::Name(name) => AddGuildAction::SetName(name),
        // `ExternalLink`: the system browser, as the report's guidelines link.
        Message::OpenGuidelines(url) => {
            return url::Url::parse(&url)
                .ok()
                .map(UserAction::OpenUrl)
                .into_iter()
                .collect();
        }
        Message::UploadIcon => {
            if model(app).is_some() {
                state.pick = true;
            }
            return Vec::new();
        }
        Message::IconPicked(Some(file)) => {
            state.drop_picks();
            match (&file.source, croppable(&file)) {
                (FileSource::Path(path), true) => {
                    state.read = Some(IconRequest {
                        file_id: file.id,
                        path: path.clone(),
                    });
                    state.reading = Some(file);
                    return Vec::new();
                }
                _ => AddGuildAction::SetIcon(Some(file)),
            }
        }
        Message::IconPicked(None) => return Vec::new(),
        Message::RemoveIcon => {
            state.preview = None;
            state.drop_picks();
            AddGuildAction::SetIcon(None)
        }
        Message::Create => AddGuildAction::Create,
        Message::InviteLink(link) => AddGuildAction::SetInviteLink(link),
        Message::Join => AddGuildAction::Join,
        Message::IconRead { file_id, bytes } => return icon_read(state, file_id, bytes),
        Message::Crop(message) => return crop(state, message),
        Message::Cropped(file) => match state.cropped.take() {
            Some(picture) => {
                state.preview = Some((file.id, Some(picture)));
                AddGuildAction::SetIcon(Some(file))
            }
            None => return Vec::new(),
        },
        Message::TemplateLink(link) => AddGuildAction::SetTemplateLink(link),
        Message::FetchTemplate => AddGuildAction::FetchTemplate,
        Message::OpenTemplateDocument => AddGuildAction::OpenTemplateDocument,
        Message::PasteDocument => {
            if model(app).is_some() {
                state.paste = true;
            }
            return Vec::new();
        }
        Message::DocumentPasted(Some(text)) => {
            return vec![
                UserAction::AddGuild(AddGuildAction::SetTemplateDocument(text)),
                UserAction::AddGuild(AddGuildAction::ReadTemplateDocument),
            ];
        }
        Message::DocumentPasted(None) => return Vec::new(),
        Message::OpenCreated => AddGuildAction::OpenCreated,
        Message::StripPowers(on) => AddGuildAction::SetStripPowers(on),
    };
    vec![UserAction::AddGuild(action)]
}

/// Whether a picked icon goes through the crop step: a still raster picture the store takes
/// (`check_group_icon`'s types but SVG), within the size limit.
fn croppable(file: &FileRef) -> bool {
    let media_type = file
        .content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    file.size <= flaxative_core::invites::GUILD_ICON_MAX_SIZE
        && media_type != "image/svg+xml"
        && flaxative_core::chat::dms::GROUP_ICON_TYPES.contains(&media_type.as_str())
}

/// The picked file was read: a pick waiting for its crop step opens it (one this client
/// cannot decode goes as picked, as "Skip cropping"); the store's icon gets its preview.
fn icon_read(state: &mut State, file_id: u64, bytes: Option<Arc<Vec<u8>>>) -> Vec<UserAction> {
    if let Some(file) = state.reading.take_if(|file| file.id == file_id) {
        let decoded = bytes
            .as_ref()
            .and_then(|bytes| ::image::load_from_memory(bytes).ok());
        let picture = bytes.map(|bytes| Handle::from_bytes(bytes.as_ref().clone()));
        return match (decoded, picture) {
            (Some(decoded), Some(picture)) => {
                state.crop = Some(IconCrop {
                    crop: Crop::new(file.id, decoded.to_rgba8()),
                    file,
                    picture,
                });
                Vec::new()
            }
            (_, picture) => {
                state.preview = Some((file.id, picture));
                vec![UserAction::AddGuild(AddGuildAction::SetIcon(Some(file)))]
            }
        };
    }
    if state.preview.as_ref().is_some_and(|(id, _)| *id == file_id) {
        let picture = bytes.map(|bytes| Handle::from_bytes(bytes.as_ref().clone()));
        state.preview = Some((file_id, picture));
    }
    Vec::new()
}

/// The crop step's buttons and moves (`AssetCropModal.tsx`, as the community settings').
fn crop(state: &mut State, message: group_settings::Message) -> Vec<UserAction> {
    use group_settings::Message as Crop;
    match message {
        Crop::CropCancel => {
            state.crop = None;
            Vec::new()
        }
        Crop::CropSkip => state
            .crop
            .take()
            .map(|open| skip(state, open))
            .unwrap_or_default(),
        Crop::CropSave => {
            let Some(open) = state.crop.take() else {
                return Vec::new();
            };
            // Untouched and skippable: the file goes as picked (`handleSave`).
            if !open.crop.has_edits() && open.crop.skip {
                return skip(state, open);
            }
            if let Some((png, picture)) = open.crop.export() {
                state.pending = Some(Arc::new(png));
                state.cropped = Some(Handle::from_rgba(
                    picture.width(),
                    picture.height(),
                    picture.into_raw(),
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
fn skip(state: &mut State, open: IconCrop) -> Vec<UserAction> {
    state.preview = Some((open.file.id, Some(open.picture)));
    vec![UserAction::AddGuild(AddGuildAction::SetIcon(Some(
        open.file,
    )))]
}

/// The add button at the end of the rail: a 44 px circle with a dashed
/// `--background-modifier-accent` ring around the bold plus; while hovered, or while its
/// menu is open (`.contextMenuHover`), the ring is `--text-primary`. It stays round
/// (`.createGuildButtonIcon` only changes its border colour). A click publishes `open`;
/// the tooltip and the right press are the rail's.
pub fn rail_button<'a, M: Clone + 'a>(open: M, menu_open: bool) -> Element<'a, M> {
    let size = DARK.layout.guild_icon;
    let face = move |hovered: bool| -> Element<'a, M> {
        let lit = ring_lit(hovered, menu_open);
        let ring = svg(svg::Handle::from_memory(ring_svg(size).into_bytes()))
            .width(size)
            .height(size)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(if lit {
                    theme.colors().text_primary
                } else {
                    theme.colors().background_modifier_accent
                }),
            });
        let plus = container(
            svg(icons::svg(IconName::Plus))
                .width(PLUS_ICON)
                .height(PLUS_ICON)
                .style(|theme: &Theme, _| svg::Style {
                    color: Some(theme.colors().text_primary),
                }),
        )
        .center(size);
        iced::widget::stack![ring, plus].into()
    };
    button(iced::widget::hover(face(false), face(true)))
        .width(size)
        .height(size)
        .padding(0)
        .style(|_: &Theme, _| button::Style::default())
        .on_press(open)
        .into()
}

/// Whether the add button's ring has its hover colour: while hovered, or while its menu is
/// open (`.createGuildButton.contextMenuHover`).
#[must_use]
pub fn ring_lit(hovered: bool, menu_open: bool) -> bool {
    hovered || menu_open
}

/// The dashed, fully round ring of a `size` px add button: an SVG drawn in
/// `currentColor`, since iced's borders have no dashes.
#[must_use]
pub fn ring_svg(size: f32) -> String {
    let inset = RING_WIDTH / 2.0;
    let side = size - RING_WIDTH;
    let radius = side / 2.0;
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {size} {size}\">\
         <rect x=\"{inset}\" y=\"{inset}\" width=\"{side}\" height=\"{side}\" rx=\"{radius}\" \
         fill=\"none\" stroke=\"currentColor\" stroke-width=\"{RING_WIDTH}\" \
         stroke-dasharray=\"{DASH} {DASH_GAP}\"/></svg>"
    )
}

/// `base` with the add button's menu over it, while it is open.
pub fn menu_over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    state: &State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let Some(anchor) = state.menu else {
        return crate::widgets::covered::alone(base);
    };
    let pick = wrap.clone();
    context_menu::view(
        base,
        Menu {
            items: menus::items(&menu(), move |message| match message {
                menus::Message::Pick(row) => pick(Message::MenuPick(row)),
                _ => pick(Message::CloseMenu),
            }),
            anchor,
            open_submenu: None,
            on_submenu: Box::new({
                let wrap = wrap.clone();
                move |_| wrap(Message::CloseMenu)
            }),
            on_close: wrap(Message::CloseMenu),
        },
    )
}

/// `base` with the modal of `view` over it; its messages go through `wrap`.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    view: &AddGuildView,
    state: &'a State,
    app: &'a App,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    let screen = modal::over(base, card(view, state, app).map(wrap.clone()), close);
    match &state.crop {
        // "Crop community icon" over the modal (#604).
        Some(open) => {
            let crop_wrap = wrap.clone();
            let card = group_settings::crop_view_titled(&open.crop, CROP_TITLE, CROP_DESCRIPTION)
                .map(move |message| crop_wrap(Message::Crop(message)));
            modal::over(
                screen,
                card,
                wrap(Message::Crop(group_settings::Message::CropCancel)),
            )
        }
        None => screen,
    }
}

/// The card: `Modal.Root size="small"`, the title with the X, the view, its footer.
pub fn card<'a>(view: &AddGuildView, state: &'a State, app: &'a App) -> Element<'a, Message> {
    let (content, footer): (Element<'a, Message>, Vec<Element<'a, Message>>) = match &view.body {
        AddGuildBody::Landing {
            text,
            create,
            join,
            import,
        } => (
            column![
                modal::description(text.clone()),
                column![
                    row![
                        tile(IconName::House, create, AddGuildStep::Create),
                        tile(IconName::Link, join, AddGuildStep::Join),
                    ]
                    .spacing(TILE_GAP),
                    tile(IconName::DownloadSimple, import, AddGuildStep::Import),
                ]
                .spacing(TILE_GAP),
            ]
            .spacing(LANDING_GAP)
            .into(),
            Vec::new(),
        ),
        AddGuildBody::ImportLink {
            text: description,
            label,
            value,
            placeholder,
            error,
            note,
            back,
            submit,
            submitting,
        } => {
            let submit = buttons::primary(&submit.label)
                .width(Length::Shrink)
                .on_press_maybe((submit.enabled && !submitting).then_some(Message::FetchTemplate));
            (
                column![
                    modal::description(description.clone()),
                    field(
                        label,
                        synced(placeholder, value)
                            .on_input(Message::TemplateLink)
                            .on_submit(Message::FetchTemplate),
                        error.clone(),
                    ),
                    small_text(note.clone()),
                ]
                .spacing(FORM_GAP)
                .into(),
                vec![
                    buttons::secondary(back).on_press(Message::Back).into(),
                    submit.into(),
                ],
            )
        }
        AddGuildBody::ImportPaste {
            text: description,
            open,
            label,
            paste,
            pasted,
            error,
            back,
        } => {
            let status: Option<Element<'a, Message>> = match (error, pasted) {
                (Some(error), _) => Some(danger_text(error.clone())),
                (None, Some(pasted)) => Some(small_text(pasted.clone())),
                (None, None) => None,
            };
            (
                column![
                    modal::description(description.clone()),
                    small_button(open).on_press(Message::OpenTemplateDocument),
                    column![
                        text(label.clone())
                            .size(14)
                            .line_height(LineHeight::Absolute(Pixels(20.0)))
                            .font(FONT_SANS_MEDIUM),
                        small_button(paste).on_press(Message::PasteDocument),
                    ]
                    .spacing(ICON_LABEL_GAP)
                    .push(status),
                ]
                .spacing(FORM_GAP)
                .into(),
                vec![buttons::secondary(back).on_press(Message::Back).into()],
            )
        }
        AddGuildBody::ImportPreview(preview) => import_preview(preview, state, app),

        AddGuildBody::Create {
            text: description,
            icon_label,
            icon_button,
            remove_icon,
            icon_error,
            name_label,
            name,
            name_error,
            back,
            submit,
            submitting,
            guidelines,
            ..
        } => {
            let preview: Element<'a, Message> = match state.icon_picture(app) {
                Some(picture) => image(picture.clone())
                    .width(ICON_SIZE)
                    .height(ICON_SIZE)
                    .content_fit(ContentFit::Cover)
                    .border_radius(crate::theme::view_corner(ICON_SIZE / 2.0))
                    .into(),
                None => placeholder(name),
            };
            let mut icon_buttons = row![small_button(icon_button).on_press(Message::UploadIcon)]
                .spacing(ICON_BUTTONS_GAP);
            if let Some(remove) = remove_icon {
                icon_buttons =
                    icon_buttons.push(small_button(remove).on_press(Message::RemoveIcon));
            }
            let icon_section = column![
                text(icon_label.clone())
                    .size(14)
                    .line_height(LineHeight::Absolute(Pixels(20.0)))
                    .font(FONT_SANS_MEDIUM),
                row![preview, icon_buttons]
                    .spacing(ICON_GAP)
                    .align_y(Center),
            ]
            .spacing(ICON_LABEL_GAP)
            .push(icon_error.as_ref().map(|error| {
                text(error.message.clone())
                    .size(ICON_ERROR_SIZE)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().status_danger),
                    })
            }));
            let name_input = field(
                name_label,
                synced("", name)
                    .on_input(Message::Name)
                    .on_submit(Message::Create),
                name_error.clone(),
            );
            let submit = buttons::primary(&submit.label)
                .width(Length::Shrink)
                .on_press_maybe((submit.enabled && !submitting).then_some(Message::Create));
            (
                column![
                    modal::description(description.clone()),
                    column![icon_section, name_input]
                        .push(guidelines.as_deref().map(guidelines_note))
                        .spacing(CONTENT_GAP),
                ]
                .spacing(FORM_GAP)
                .into(),
                vec![
                    buttons::secondary(back).on_press(Message::Back).into(),
                    submit.into(),
                ],
            )
        }
        AddGuildBody::Join {
            text,
            label,
            value,
            placeholder,
            back,
            submit,
            submitting,
        } => {
            let submit = buttons::primary(&submit.label)
                .width(Length::Shrink)
                .on_press_maybe((submit.enabled && !submitting).then_some(Message::Join));
            (
                column![
                    modal::description(text.clone()),
                    field(
                        label,
                        synced(placeholder, value)
                            .on_input(Message::InviteLink)
                            .on_submit(Message::Join),
                        None,
                    ),
                ]
                .spacing(FORM_GAP)
                .into(),
                vec![
                    buttons::secondary(back).on_press(Message::Back).into(),
                    submit.into(),
                ],
            )
        }
    };
    modal::card(
        &view.title,
        Some(Message::Close),
        content,
        footer,
        modal::SMALL,
    )
}

/// A landing tile (`ActionButton`): the 48 px brand disc with the glyph over the label, in
/// a `--background-secondary` box with a `--background-modifier-accent` border,
/// `--background-secondary-alt` while hovered.
fn tile<'a>(icon: IconName, label: &str, step: AddGuildStep) -> Element<'a, Message> {
    let disc = container(
        svg(icons::svg(icon))
            .width(TILE_GLYPH)
            .height(TILE_GLYPH)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().brand_primary_fill),
            }),
    )
    .center(TILE_ICON)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().brand_primary.into()),
        border: border::rounded(TILE_ICON / 2.0),
        ..container::Style::default()
    });
    let content = column![
        disc,
        text(label.to_owned())
            .size(TILE_LABEL)
            .font(FONT_SANS_SEMIBOLD)
            .align_x(Center),
    ]
    .spacing(TILE_GAP)
    .align_x(Center);
    button(container(content).center_x(Fill))
        .width(Fill)
        .padding(TILE_PADDING)
        .style(|theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(
                    if hovered {
                        colors.background_secondary_alt
                    } else {
                        colors.background_secondary
                    }
                    .into(),
                ),
                text_color: colors.text_primary,
                border: border::rounded(TILE_RADIUS)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..button::Style::default()
            }
        })
        .on_press(Message::Show(step))
        .into()
}

/// `.iconPlaceholder`: the 80 px `--background-tertiary` disc with its border and, once
/// there is a name, the name's acronym.
fn placeholder<'a>(name: &str) -> Element<'a, Message> {
    let name = name.trim();
    let content: Element<'a, Message> = if name.is_empty() {
        Space::new().into()
    } else {
        text(acronym(name))
            .size(ACRONYM_SIZE)
            .font(FONT_SANS_MEDIUM)
            .align_x(Center)
            .into()
    };
    container(content)
        .center(ICON_SIZE)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                text_color: Some(colors.text_primary),
                border: border::rounded(ICON_SIZE / 2.0)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}

/// `Button variant="secondary" small`.
fn small_button<'a>(label: &str) -> button::Button<'a, Message, Theme> {
    buttons::secondary(label)
        .width(Length::Shrink)
        .height(SMALL_BUTTON)
        .padding([0, 12])
}

/// The preview of an import: the template, what it creates and leaves out, then the new
/// community's icon and name (the create form's), the outcome and the progress.
fn import_preview<'a>(
    preview: &ImportPreview,
    state: &'a State,
    app: &'a App,
) -> (Element<'a, Message>, Vec<Element<'a, Message>>) {
    let header = column![
        text(preview.template_label.to_uppercase())
            .size(SECTION_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .style(muted),
        text(preview.template_name.clone())
            .size(16)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(text::Wrapping::WordOrGlyph),
        small_text(preview.stats.clone()),
    ]
    .spacing(2);

    let mut list = column![section(&preview.channels_label)].spacing(LIST_GAP);
    for channel in preview.channels.iter().take(LIST_ROWS_MAX) {
        list = list.push(channel_row(channel));
    }
    if preview.channels.len() > LIST_ROWS_MAX {
        list = list.push(small_text(format!(
            "and {} more",
            preview.channels.len() - LIST_ROWS_MAX
        )));
    }
    if !preview.roles.is_empty() {
        list = list.push(Space::new().height(SECTION_GAP));
        list = list.push(section(&preview.roles_label));
        for role in preview.roles.iter().take(LIST_ROWS_MAX) {
            list = list.push(role_row(role));
        }
        if preview.roles.len() > LIST_ROWS_MAX {
            list = list.push(small_text(format!(
                "and {} more",
                preview.roles.len() - LIST_ROWS_MAX
            )));
        }
    }
    list = list.push(Space::new().height(SECTION_GAP));
    list = list.push(section(&preview.left_out_label));
    for line in &preview.left_out {
        list = list.push(
            row![
                text("•").size(14).style(muted),
                text(line.clone())
                    .size(14)
                    .line_height(LineHeight::Absolute(Pixels(18.0)))
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .style(muted)
                    .width(Fill),
            ]
            .spacing(6),
        );
    }
    let contents = container(
        scrollable(container(list).padding([8, 12]).width(Fill))
            .id(PREVIEW_SCROLL)
            .height(Length::Fixed(if preview.warning.is_some() {
                PREVIEW_HEIGHT_WARNED
            } else {
                PREVIEW_HEIGHT
            })),
    )
    .id(PREVIEW_BOX)
    .width(Fill)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_secondary_alt.into()),
            border: border::rounded(TILE_RADIUS)
                .width(1.0)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    });

    let icon_preview: Element<'a, Message> = match state.icon_picture(app) {
        Some(picture) => image(picture.clone())
            .width(ICON_SIZE)
            .height(ICON_SIZE)
            .content_fit(ContentFit::Cover)
            .border_radius(crate::theme::view_corner(ICON_SIZE / 2.0))
            .into(),
        None => placeholder(&preview.name),
    };
    // The icon beside the name and its buttons: the preview's card stays within a 600 px
    // window, the outcome included.
    let mut icon_buttons = row![small_button(&preview.icon_button).on_press(Message::UploadIcon)]
        .spacing(ICON_BUTTONS_GAP);
    if let Some(remove) = &preview.remove_icon {
        icon_buttons = icon_buttons.push(small_button(remove).on_press(Message::RemoveIcon));
    }
    let name_input = field(
        &preview.name_label,
        synced("", &preview.name)
            .on_input(Message::Name)
            .on_submit(Message::Create),
        preview.name_error.clone(),
    );
    let icon_section = row![
        icon_preview,
        column![name_input, icon_buttons]
            .spacing(ICON_LABEL_GAP)
            .push(
                preview
                    .icon_error
                    .as_ref()
                    .map(|error| danger_text(error.message.clone())),
            )
            .width(Fill),
    ]
    .spacing(ICON_GAP);
    let content = column![header]
        .push(powers_warning(preview))
        .push(contents)
        .push(icon_section)
        .spacing(FORM_GAP)
        .push(preview.outcome.clone().map(danger_text))
        .push(preview.progress.clone().map(small_text));

    let back = buttons::secondary(&preview.back)
        .on_press_maybe((!preview.submitting).then_some(Message::Back));
    let action = match &preview.open_created {
        Some(open) => buttons::primary(open)
            .width(Length::Shrink)
            .on_press(Message::OpenCreated),
        None => buttons::primary(&preview.submit.label)
            .width(Length::Shrink)
            .on_press_maybe(preview.submit.enabled.then_some(Message::Create)),
    };
    (content.into(), vec![back.into(), action.into()])
}

/// The warning about powerful permissions for everyone, with "Remove these from @everyone",
/// and the roles that carry Administrator: in the theme's warning colour, above the list.
/// Only the roles line, in the muted colour, when no permission of everyone is powerful.
fn powers_warning<'a>(preview: &ImportPreview) -> Option<Element<'a, Message>> {
    let administrators = preview.administrators.clone();
    let Some(warning) = &preview.warning else {
        return administrators.map(small_text);
    };
    let strip = warning.strip;
    let glyph = svg(icons::svg(IconName::Warning))
        .width(ROW_GLYPH)
        .height(ROW_GLYPH)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().status_warning),
        });
    let line = row![
        glyph,
        text(warning.text.clone())
            .size(14)
            .font(FONT_SANS_SEMIBOLD)
            .line_height(LineHeight::Absolute(Pixels(18.0)))
            .wrapping(text::Wrapping::WordOrGlyph)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_warning),
            })
            .width(Fill),
    ]
    .spacing(8);
    let toggle = button(
        row![
            check_square(strip),
            text(warning.strip_label.clone())
                .size(14)
                .font(FONT_SANS_MEDIUM)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary),
                }),
        ]
        .spacing(8)
        .align_y(Center),
    )
    .padding(0)
    .style(|_: &Theme, _| button::Style::default())
    .on_press(Message::StripPowers(!strip));
    let body = column![line, toggle]
        .spacing(8)
        .push(administrators.map(small_text));
    Some(
        container(body)
            .id(POWERS_WARNING)
            .padding([8, 12])
            .width(Fill)
            .style(|theme: &Theme| {
                let colors = theme.colors();
                container::Style {
                    background: Some(colors.background_secondary_alt.into()),
                    border: border::rounded(TILE_RADIUS)
                        .width(1.0)
                        .color(colors.status_warning),
                    ..container::Style::default()
                }
            })
            .into(),
    )
}

/// A 16 px checkbox square: `--brand-primary` with a tick when ticked.
fn check_square<'a>(checked: bool) -> Element<'a, Message> {
    let tick: Element<'a, Message> = if checked {
        svg(icons::svg(IconName::Check))
            .width(CHECK_SIZE - 4.0)
            .height(CHECK_SIZE - 4.0)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_on_brand_primary),
            })
            .into()
    } else {
        Space::new().into()
    };
    container(tick)
        .id(STRIP_CHECK)
        .center(Length::Fixed(CHECK_SIZE))
        .style(move |theme: &Theme| {
            let colors = theme.colors();
            let (background, edge) = if checked {
                (colors.brand_primary, colors.brand_primary)
            } else {
                (
                    colors.background_tertiary,
                    colors.background_modifier_accent,
                )
            };
            container::Style {
                background: Some(background.into()),
                border: border::rounded(4.0).width(1.0).color(edge),
                ..container::Style::default()
            }
        })
        .into()
}

/// The warning's box and its checkbox.
pub const POWERS_WARNING: &str = "add-guild-template-powers";
pub const STRIP_CHECK: &str = "add-guild-template-strip";
const CHECK_SIZE: f32 = 16.0;
/// The list's height under the warning, so the card stays within a 600 px window.
pub const PREVIEW_HEIGHT_WARNED: f32 = 96.0;

/// The scrolled list of the preview, and the box around it.
pub const PREVIEW_SCROLL: &str = "add-guild-template-preview";
pub const PREVIEW_BOX: &str = "add-guild-template-preview-box";
/// Each role's colour dot in the preview.
pub const ROLE_DOT: &str = "add-guild-template-role-dot";
/// How tall the preview's box is.
pub const PREVIEW_HEIGHT: f32 = 168.0;
/// The most rows of channels, and of roles, the preview draws (a template may hold 500
/// channels); the rest are counted.
pub const LIST_ROWS_MAX: usize = 200;
/// The preview's rows: a 16 px glyph, nested rows 16 px in.
const LIST_GAP: f32 = 2.0;
const ROW_GLYPH: f32 = 16.0;
const NESTED_INDENT: f32 = 16.0;
const SECTION_GAP: f32 = 6.0;
const SECTION_SIZE: f32 = 12.0;
/// A role's colour dot.
const DOT: f32 = 10.0;

fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}

fn small_text<'a>(content: String) -> Element<'a, Message> {
    text(content)
        .size(ICON_ERROR_SIZE)
        .line_height(LineHeight::Absolute(Pixels(18.0)))
        .wrapping(text::Wrapping::WordOrGlyph)
        .style(muted)
        .into()
}

fn danger_text<'a>(content: String) -> Element<'a, Message> {
    text(content)
        .size(ICON_ERROR_SIZE)
        .line_height(LineHeight::Absolute(Pixels(18.0)))
        .wrapping(text::Wrapping::WordOrGlyph)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().status_danger),
        })
        .into()
}

fn section<'a>(label: &str) -> Element<'a, Message> {
    text(label.to_uppercase())
        .size(SECTION_SIZE)
        .font(FONT_SANS_SEMIBOLD)
        .style(muted)
        .into()
}

/// A channel of the preview: its glyph and name, a category in capitals, nested ones in.
fn channel_row<'a>(channel: &PlanChannel) -> Element<'a, Message> {
    let category = channel.kind == fluxer_proto::ChannelType::GuildCategory;
    let glyph = svg(icons::svg(crumb::icon_of(channel.icon())))
        .width(ROW_GLYPH)
        .height(ROW_GLYPH)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    let name = if category {
        channel.name.to_uppercase()
    } else {
        channel.name.clone()
    };
    let label = text(name)
        .size(if category { SECTION_SIZE } else { 14.0 })
        .font(if category {
            FONT_SANS_SEMIBOLD
        } else {
            FONT_SANS_MEDIUM
        })
        .wrapping(text::Wrapping::None)
        .width(Fill);
    let indent = if channel.nested { NESTED_INDENT } else { 0.0 };
    row![Space::new().width(indent), glyph, label]
        .spacing(6)
        .align_y(Center)
        .height(20)
        .into()
}

/// A role of the preview: its colour dot and name.
fn role_row<'a>(role: &PlanRole) -> Element<'a, Message> {
    let color = menus::role_color(role.color);
    let dot = container(Space::new().width(DOT).height(DOT))
        .id(ROLE_DOT)
        .style(move |_: &Theme| container::Style {
            background: Some(color.into()),
            border: border::rounded(DOT / 2.0),
            ..container::Style::default()
        });
    row![
        dot,
        text(role.name.clone())
            .size(14)
            .font(FONT_SANS_MEDIUM)
            .wrapping(text::Wrapping::None)
            .width(Fill),
    ]
    .spacing(8)
    .align_y(Center)
    .height(20)
    .into()
}

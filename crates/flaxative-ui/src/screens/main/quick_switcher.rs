//! The quick switcher (Daily use spec §3.7; `fork:fluxer_app/src/features/search/components/quick_switcher/QuickSwitcherModal.{tsx,module.css}`,
//! `search/utils/QuickSwitcherModalUtils.tsx`, `channel/components/ChannelOriginIcon.{tsx,module.css}`).
//!
//! ```text
//!            +-------------------------------------------+
//!            | [ Search for channels, people, or comm… ] |  36 rem wide, radius .75 rem
//!            |-------------------------------------------|
//!            | Previous channels                         |  section header .6875 rem/600
//!            | (G#) general                       Forked |  rows 2.25 rem: icon, title,
//!            | (G#) random  (2)  TOPICS           Forked |  mentions, category, guild
//!            | Unread channels                           |
//!            | …                                         |  the scroller is 20 rem high
//!            |-------------------------------------------|
//!            | Start searches with @ # ! * to narrow …   |  the tokens have tooltips
//!            +-------------------------------------------+
//! ```
//!
//! What it lists, the highlighted row, the keys and what a selection does are the store's
//! (`flaxative_core::switcher`); this module draws [`flaxative_core::switcher::SwitcherModel`] and
//! keeps what only the window knows: which row the pointer is over (a row the pointer moved
//! onto becomes the highlighted one, by moving the store's selection there; a row that slid
//! under a still pointer does not, as `isKeyboardNavigating` in the original), the list's
//! scroll offset (the highlighted row is kept in view after a key; another query starts at
//! the top), and where the keyboard focus goes when it opens and closes.

use flaxative_core::selectors::members::status_of;
use flaxative_core::switcher::{
    SwitcherIcon, SwitcherModel, SwitcherRow, SwitcherRowKind, SwitcherSection, switcher,
};
use flaxative_core::{App, Avatar, MediaImage, SwitcherAction, UserAction};
use fluxer_proto::Snowflake;
use iced::widget::scrollable::{AbsoluteOffset, Direction, Scrollbar, Viewport};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{
    Column, Row, container, image, mouse_area, opaque, scrollable, space, stack, svg, text,
};
use iced::{Center, Element as IcedElement, Fill, Padding, Pixels, Point, Shadow, Vector, border};

use super::media::{self, Animate};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS, FONT_SANS_BOLD, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::emoji_text;
use crate::widgets::glass::OnGlass as _;
use crate::widgets::{avatar, badge, tooltip};

/// The search field's widget id: it takes the keyboard focus when the switcher opens.
pub const INPUT_ID: &str = "quick-switcher-input";
/// The results' scroller.
pub const LIST_ID: &str = "quick-switcher-results";

/// The footer (`Trans`: "Start searches with {@} {#} {!} {*} to narrow down results.").
pub const FOOTER_START: &str = "Start searches with";
pub const FOOTER_END: &str = "to narrow down results.";
/// `PREFIX_HINTS`: the footer's tokens and their tooltips.
pub const PREFIX_HINTS: [(&str, &str); 4] = [
    ("@", "People"),
    ("#", "Text channels"),
    ("!", "Voice channels"),
    ("*", "Communities"),
];

/// `.modalRoot`, `.container { max-width: 36rem; border-radius: 0.75rem }`.
pub const WIDTH: f32 = 576.0;
const RADIUS: f32 = 12.0;
/// `.header { padding: 0.75rem }`.
const HEADER_PADDING: f32 = 12.0;
/// The header: the 40 px search field in its padding.
pub const HEADER_HEIGHT: f32 = HEADER_PADDING + 40.0 + HEADER_PADDING;
/// `.scrollerContainer { height: 20rem }`.
pub const SCROLLER_HEIGHT: f32 = 320.0;
/// `.option { height: 2.25rem; padding: 0 0.5rem }`, `.option + .option { margin-top: 0.125rem }`.
pub const ROW_HEIGHT: f32 = 36.0;
pub const ROW_GAP: f32 = 2.0;
const ROW_PADDING: f32 = 8.0;
/// `.optionContent { gap: 0.625rem }`, `.optionText { gap: 0.75rem }`,
/// `.optionPrimary { gap: 0.375rem }`.
const CONTENT_GAP: f32 = 10.0;
const TEXT_GAP: f32 = 12.0;
const PRIMARY_GAP: f32 = 6.0;
/// `--qs-title-size: 0.8125rem`, `--qs-subtext-size: 0.75rem`, `--qs-category-size:
/// 0.5625rem`, `--qs-meta-size: 0.75rem`; every line 1 rem.
const TITLE_SIZE: f32 = 13.0;
const SUBTEXT_SIZE: f32 = 12.0;
const CATEGORY_SIZE: f32 = 9.0;
const META_SIZE: f32 = 12.0;
const LINE: f32 = 16.0;
/// `.optionMeta { max-width: 10rem }`.
const META_MAX: f32 = 160.0;
/// `.optionIcon { width: 1.25rem; padding: 0.125rem }`; avatars and guild icons 1.5 rem.
const ICON: f32 = 20.0;
pub const AVATAR: f32 = 24.0;
/// `ChannelOriginIcon`: the badge is 0.5625 of the icon, its glyph 0.375.
const BADGE: f32 = AVATAR * 0.5625;
const BADGE_GLYPH: f32 = AVATAR * 0.375;
/// `.section { padding: 0 var(--spacing-1); margin-bottom: 0.25rem }`, the first one's
/// `padding-top` and the last one's `padding-bottom` `--spacing-1`.
const SECTION_PADDING: f32 = 4.0;
const SECTION_GAP: f32 = 4.0;
/// `.sectionHeader { padding: 0.25rem 0.5rem; margin-bottom: 0.125rem; font-size: 0.6875rem }`.
const SECTION_HEADER_SIZE: f32 = 11.0;
pub const SECTION_HEADER_HEIGHT: f32 = 4.0 + LINE + 4.0;
const SECTION_HEADER_GAP: f32 = 2.0;
/// `.emptyState { font-size: 0.875rem; line-height: 1.25rem }`, `.emptyStateHint`.
const EMPTY_SIZE: f32 = 14.0;
const EMPTY_HINT_SIZE: f32 = 12.0;
/// `.footer { padding: 0.5rem 0.75rem; font-size: 0.6875rem }`, `.footerCode { height:
/// 1.25rem; min-width: 1.25rem; border-radius: 0.25rem; padding: 0 0.25rem }`.
const FOOTER_SIZE: f32 = 11.0;
const TOKEN_HEIGHT: f32 = 20.0;
/// Room left above and below the highlighted row when the list scrolls to it
/// (`SELECTED_ROW_SCROLL_PADDING`).
const REVEAL_PADDING: f32 = 10.0;

/// What the user did in the switcher.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The query changed.
    Edit(String),
    /// The pointer is at this position in the card (it moved, or the card did).
    Pointer(Point),
    /// Row `index` was clicked.
    Select(usize),
    /// A click on the backdrop.
    Close,
    /// The results were scrolled to this offset.
    Scrolled(f32),
}

/// What only the window knows of the switcher.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The row the pointer last moved onto.
    hovered: Option<usize>,
    /// Where the pointer was last seen in the card.
    pointer: Option<Point>,
    /// The row the pointer has asked the store to highlight, until a snapshot shows it
    /// there: the next pointer move counts from it, not from the older snapshot.
    target: Option<usize>,
    /// The results' scroll offset.
    scroll: f32,
    /// What the last store showed: open, the query and the highlighted row.
    was_open: bool,
    query: String,
    selected: Option<usize>,
}

/// Where the keyboard focus goes after a store change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// The switcher opened: into its search field.
    Input,
    /// It closed: back to the composer.
    Composer,
}

/// What [`State::sync`] asks of the window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sync {
    pub focus: Option<Focus>,
    /// Scroll the results to this offset.
    pub scroll: Option<f32>,
}

impl State {
    /// A key moved the highlight: the next pointer move counts from the store's.
    pub fn keyed(&mut self) {
        self.target = None;
    }

    /// Follows the store: where the focus goes when the switcher opens or closes, and where
    /// the results scroll (to the top for another query, to the highlighted row after a
    /// key).
    pub fn sync(&mut self, app: &App) -> Sync {
        let open = app.switcher.open;
        let mut sync = Sync::default();
        if open != self.was_open {
            self.was_open = open;
            sync.focus = Some(if open { Focus::Input } else { Focus::Composer });
            *self = Self {
                was_open: open,
                ..Self::default()
            };
            if open {
                sync.scroll = Some(0.0);
                self.selected = switcher(app).selected;
            }
            return sync;
        }
        if !open {
            return sync;
        }
        if app.switcher.query != self.query {
            app.switcher.query.clone_into(&mut self.query);
            self.hovered = None;
            self.target = None;
            self.selected = switcher(app).selected;
            self.scroll = 0.0;
            sync.scroll = Some(0.0);
            return sync;
        }
        let model = switcher(app);
        if self.target.is_some() && model.selected == self.target {
            self.target = None;
        }
        if model.selected != self.selected {
            self.selected = model.selected;
            // The pointer's row is in view already.
            if let Some(index) = model.selected.filter(|index| self.hovered != Some(*index)) {
                let (top, bottom) = row_span(&model, index);
                let wanted = reveal(self.scroll, top, bottom);
                if (wanted - self.scroll).abs() > f32::EPSILON {
                    self.scroll = wanted;
                    sync.scroll = Some(wanted);
                }
            }
        }
        sync
    }
}

/// Applies `message` and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::Edit(query) => {
            state.hovered = None;
            vec![UserAction::Switcher(SwitcherAction::Edit(query))]
        }
        Message::Pointer(position) => {
            // The first sighting after opening is where the pointer rests, not a move.
            let moved = state.pointer.is_some_and(|before| before != position);
            state.pointer = Some(position);
            if !moved {
                return Vec::new();
            }
            let model = switcher(app);
            let Some(index) = row_at(&model, position.y - HEADER_HEIGHT, state.scroll) else {
                return Vec::new();
            };
            if state.hovered == Some(index) {
                return Vec::new();
            }
            state.hovered = Some(index);
            let from = state.target.or(model.selected);
            state.target = Some(index);
            hover_steps(from, index)
        }
        Message::Select(index) => vec![UserAction::Switcher(SwitcherAction::Select(Some(index)))],
        Message::Close => vec![UserAction::Switcher(SwitcherAction::Close)],
        Message::Scrolled(offset) => {
            state.scroll = offset;
            Vec::new()
        }
    }
}

/// The keys that move the store's selection from `selected` to `index` (the pointer's row
/// becomes the highlighted one, `QuickSwitcherCommands.select`).
#[must_use]
pub fn hover_steps(selected: Option<usize>, index: usize) -> Vec<UserAction> {
    let from = selected.unwrap_or(0);
    let (action, count) = if index >= from {
        (SwitcherAction::Down, index - from)
    } else {
        (SwitcherAction::Up, from - index)
    };
    std::iter::repeat_n(UserAction::Switcher(action), count).collect()
}

/// The row at `y` below the top of the results (`scroll` scrolled), if any.
#[must_use]
pub fn row_at(model: &SwitcherModel, y: f32, scroll: f32) -> Option<usize> {
    if !(0.0..SCROLLER_HEIGHT).contains(&y) {
        return None;
    }
    let y = y + scroll;
    let count: usize = model
        .sections
        .iter()
        .map(|section| section.rows.len())
        .sum();
    (0..count).find(|&index| {
        let (top, bottom) = row_span(model, index);
        (top..bottom).contains(&y)
    })
}

/// Where row `index` is in the results' content: its top and bottom offsets.
#[must_use]
pub fn row_span(model: &SwitcherModel, index: usize) -> (f32, f32) {
    let mut y = 0.0;
    let mut row = 0;
    for (number, section) in model.sections.iter().enumerate() {
        y += if number == 0 {
            SECTION_PADDING
        } else {
            SECTION_GAP
        };
        if header_of(model, number, section).is_some() {
            y += SECTION_HEADER_HEIGHT + SECTION_HEADER_GAP;
        }
        for position in 0..section.rows.len() {
            if position > 0 {
                y += ROW_GAP;
            }
            if row == index {
                return (y, y + ROW_HEIGHT);
            }
            y += ROW_HEIGHT;
            row += 1;
        }
    }
    (y, y)
}

/// The offset that shows `top..bottom` with [`REVEAL_PADDING`] around it, scrolling as
/// little as possible from `scroll`.
fn reveal(scroll: f32, top: f32, bottom: f32) -> f32 {
    if top - REVEAL_PADDING < scroll {
        (top - REVEAL_PADDING).max(0.0)
    } else if bottom + REVEAL_PADDING > scroll + SCROLLER_HEIGHT {
        bottom + REVEAL_PADDING - SCROLLER_HEIGHT
    } else {
        scroll
    }
}

/// The header of section `number`: its own, or for the first section the prefix mode's
/// ("Searching text channels").
fn header_of<'m>(
    model: &'m SwitcherModel,
    number: usize,
    section: &'m SwitcherSection,
) -> Option<&'m str> {
    section.header.as_deref().or_else(|| {
        (number == 0)
            .then_some(model.mode_header.as_deref())
            .flatten()
    })
}

/// The pictures the open switcher shows: the users' avatars, the groups' pictures, the
/// guilds' icons, and the icons of the guilds of the channel rows.
#[must_use]
pub fn images(app: &App) -> Vec<MediaImage> {
    if !app.switcher.open {
        return Vec::new();
    }
    let mut images = Vec::new();
    let avatar = |avatar: &Avatar, images: &mut Vec<MediaImage>| {
        if let Avatar::Remote(image) = avatar {
            images.push(image.clone());
        }
    };
    for row in switcher(app)
        .sections
        .iter()
        .flat_map(|section| &section.rows)
    {
        match &row.icon {
            SwitcherIcon::User(picture) => avatar(picture, &mut images),
            SwitcherIcon::Group(flaxative_core::selectors::DmAvatar::User(picture)) => {
                avatar(picture, &mut images);
            }
            SwitcherIcon::Group(flaxative_core::selectors::DmAvatar::GroupIcon(icon)) => {
                images.push(icon.clone());
            }
            SwitcherIcon::Group(flaxative_core::selectors::DmAvatar::Cluster(members)) => {
                for member in members {
                    avatar(member, &mut images);
                }
            }
            SwitcherIcon::Guild { icon, .. } => images.extend(icon.clone()),
            SwitcherIcon::Channel(_) => images.extend(channel_guild_icon(app, &row.kind)),
            SwitcherIcon::Link => {}
        }
    }
    images
}

/// The icon of the guild of a channel row (`ChannelOriginIcon`).
fn channel_guild_icon(app: &App, kind: &SwitcherRowKind) -> Option<MediaImage> {
    let guild_id = channel_guild(kind)?;
    let record = app.guilds.by_id.get(&guild_id)?;
    let endpoints = super::status_popout::endpoints(app)?;
    flaxative_core::guild_icon(endpoints, guild_id, record.guild.icon.as_deref())
}

fn channel_guild(kind: &SwitcherRowKind) -> Option<Snowflake> {
    match *kind {
        SwitcherRowKind::TextChannel { guild_id, .. } => guild_id,
        SwitcherRowKind::VoiceChannel { guild_id, .. } => Some(guild_id),
        _ => None,
    }
}

/// `base` with the switcher over it while the store has it open: the card centred over the
/// dimmed screen; a click on the backdrop closes it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &'a App,
    media: &'a media::State,
    on: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    // Always a stack with `base` first, open or not: the switcher opening or closing then
    // leaves the screen's widget state alone (the scroll positions; the hovered message,
    // which sees the pointer leave under the backdrop, #646).
    if !app.switcher.open {
        return stack![base].into();
    }
    let model = switcher(app);
    let close = on(Message::Close);
    let card = view(&model, app, media).map(on);
    let backdrop = opaque(
        mouse_area(
            container(space().width(Fill).height(Fill))
                .style(crate::widgets::modal::backdrop_style),
        )
        .on_press(close),
    );
    stack![base, stack![backdrop, container(opaque(card)).center(Fill)]].into()
}

/// `.optionActive`: `--background-modifier-accent`, `--background-modifier-hover` in the
/// light theme (`QuickSwitcherModal.module.css:17-23,236-237`).
fn option_active(theme: &Theme) -> iced::Color {
    if crate::theme::palette::is_light(theme) {
        theme.colors().background_modifier_hover
    } else {
        theme.colors().background_modifier_accent
    }
}

/// `.inputBackground`: `--background-primary`, `--background-secondary` in the light theme
/// (`QuickSwitcherModal.module.css:256-263`).
fn input_background(theme: &Theme) -> iced::Color {
    if crate::theme::palette::is_light(theme) {
        theme.colors().background_secondary
    } else {
        theme.colors().background_primary
    }
}

/// The card.
pub fn view<'a>(
    model: &SwitcherModel,
    app: &'a App,
    media: &'a media::State,
) -> Element<'a, Message> {
    let input = crate::widgets::text_input::synced(&model.placeholder, &app.switcher.query)
        .id(INPUT_ID)
        .on_input(Message::Edit)
        .style(|theme: &Theme, status| iced::widget::text_input::Style {
            background: input_background(theme).into(),
            ..crate::theme::palette::text_input::default(theme, status)
        });
    let header = container(input).padding(HEADER_PADDING);
    let count: usize = model
        .sections
        .iter()
        .map(|section| section.rows.len())
        .sum();
    let body: Option<Element<'a, Message>> = if count == 0 {
        model.empty.as_ref().map(|(title, hint)| {
            container(
                Column::new()
                    .push(
                        text(title.clone())
                            .size(EMPTY_SIZE)
                            .line_height(Pixels(20.0))
                            .font(FONT_SANS_MEDIUM)
                            .style(muted),
                    )
                    .push(
                        text(hint.clone())
                            .size(EMPTY_HINT_SIZE)
                            .line_height(Pixels(LINE))
                            .style(muted),
                    )
                    .spacing(4)
                    .align_x(Center),
            )
            .center_x(Fill)
            .center_y(SCROLLER_HEIGHT)
            .into()
        })
    } else {
        Some(results(model, app, media))
    };
    let card = Column::new()
        .push(header)
        .push(body)
        .push(footer())
        .width(Fill);
    let card = mouse_area(card).on_move(Message::Pointer);
    container(card)
        .max_width(WIDTH)
        .clip(true)
        .style(crate::theme::skin::surface(
            flaxative_core::theme_css::Part::Modal,
            |theme: &Theme| {
                let colors = theme.colors();
                container::Style {
                    background: Some(colors.background_secondary.into()),
                    text_color: Some(colors.text_primary),
                    border: border::rounded(RADIUS)
                        .width(1.0)
                        .color(colors.background_header_secondary),
                    shadow: Shadow {
                        color: palette::shadow(0.3),
                        offset: Vector::new(0.0, 12.0),
                        blur_radius: 32.0,
                    },
                    ..container::Style::default()
                }
            },
        ))
        .on_glass(flaxative_core::theme_css::Part::Modal, RADIUS)
}

fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}

/// The sections in their scroller.
fn results<'a>(
    model: &SwitcherModel,
    app: &'a App,
    media: &'a media::State,
) -> Element<'a, Message> {
    let mut list = Column::new();
    let mut index = 0;
    let last = model.sections.len().saturating_sub(1);
    for (number, section) in model.sections.iter().enumerate() {
        let mut block = Column::new();
        if let Some(header) = header_of(model, number, section) {
            block = block.push(
                container(
                    text(header.to_owned())
                        .size(SECTION_HEADER_SIZE)
                        .line_height(Pixels(LINE))
                        .font(FONT_SANS_SEMIBOLD)
                        .wrapping(Wrapping::None)
                        .style(|theme: &Theme| text::Style {
                            color: Some(theme.colors().text_tertiary),
                        }),
                )
                .padding([4.0, 8.0])
                .height(SECTION_HEADER_HEIGHT),
            );
            block = block.push(space().height(SECTION_HEADER_GAP));
        }
        let rows = section
            .rows
            .iter()
            .fold(Column::new().spacing(ROW_GAP), |rows, row| {
                let element = result_row(row, index, model.selected == Some(index), app, media);
                index += 1;
                rows.push(element)
            });
        block = block.push(rows);
        list = list.push(container(block).padding(Padding {
            top: if number == 0 { SECTION_PADDING } else { 0.0 },
            right: SECTION_PADDING,
            bottom: if number == last { SECTION_PADDING } else { 0.0 },
            left: SECTION_PADDING,
        }));
    }
    scrollable(list.spacing(SECTION_GAP).width(Fill))
        .id(LIST_ID)
        .height(SCROLLER_HEIGHT)
        .direction(Direction::Vertical(
            Scrollbar::new().width(8).scroller_width(4).margin(2),
        ))
        .on_scroll(|viewport: Viewport| Message::Scrolled(viewport.absolute_offset().y))
        .into()
}

/// One result (`ResultRow`): the icon, the title, the mention badge, the subtitle and the
/// guild at the right. A channel, voice channel or group with unread messages is drawn
/// highlighted (`optionHighlight`).
fn result_row<'a>(
    row: &SwitcherRow,
    index: usize,
    active: bool,
    app: &'a App,
    media: &'a media::State,
) -> Element<'a, Message> {
    let highlight = (row.unread || row.mentions > 0)
        && matches!(
            row.kind,
            SwitcherRowKind::TextChannel { .. }
                | SwitcherRowKind::VoiceChannel { .. }
                | SwitcherRowKind::GroupDm { .. }
        );
    let is_channel = matches!(
        row.kind,
        SwitcherRowKind::TextChannel { .. } | SwitcherRowKind::VoiceChannel { .. }
    );
    let names = media::name_images(app, media);
    let title = emoji_text::name(&row.title, names.as_ref())
        .size(TITLE_SIZE)
        .line_height(LINE)
        .font(if highlight {
            FONT_SANS_BOLD
        } else {
            FONT_SANS_SEMIBOLD
        })
        .style(move |theme: &Theme| text::Style {
            color: Some(if highlight {
                theme.colors().text_primary
            } else {
                theme.colors().text_secondary
            }),
        });
    let mut primary = Row::new()
        .push(container(title).clip(true))
        .spacing(PRIMARY_GAP)
        .align_y(Center);
    if row.mentions > 0 {
        primary = primary.push(badge::mention(row.mentions));
    }
    if let Some(subtitle) = &row.subtitle {
        let (size, font) = if is_channel {
            (CATEGORY_SIZE, FONT_SANS_SEMIBOLD)
        } else {
            (SUBTEXT_SIZE, FONT_SANS)
        };
        primary = primary.push(
            container(
                emoji_text::name(subtitle, names.as_ref())
                    .size(size)
                    .line_height(LINE)
                    .font(font)
                    .style(move |theme: &Theme| text::Style {
                        color: Some(if highlight && !is_channel {
                            theme.colors().text_primary
                        } else {
                            theme.colors().text_primary_muted
                        }),
                    }),
            )
            .clip(true),
        );
    }
    let mut words = Row::new()
        .push(container(primary).width(Fill).clip(true))
        .spacing(TEXT_GAP)
        .align_y(Center);
    if let Some(meta) = &row.meta {
        words = words.push(
            container(
                emoji_text::name(meta, names.as_ref())
                    .size(META_SIZE)
                    .line_height(LINE)
                    .style(muted),
            )
            .max_width(META_MAX)
            .clip(true),
        );
    }
    let content = Row::new()
        .push(icon(row, highlight, app, media))
        .push(words)
        .spacing(CONTENT_GAP)
        .align_y(Center);
    let body = container(content)
        .height(ROW_HEIGHT)
        .width(Fill)
        .center_y(ROW_HEIGHT)
        .padding([0.0, ROW_PADDING])
        .style(move |theme: &Theme| container::Style {
            background: active.then(|| option_active(theme).into()),
            border: border::rounded(theme.tokens().radii.sm),
            ..container::Style::default()
        });
    mouse_area(body)
        .on_press(Message::Select(index))
        .interaction(iced::mouse::Interaction::Pointer)
        .into()
}

/// A row's icon (`renderIcon`).
fn icon<'a>(
    row: &SwitcherRow,
    highlight: bool,
    app: &'a App,
    media: &'a media::State,
) -> Element<'a, Message> {
    let backdrop = crate::theme::view_color(|colors| colors.background_secondary);
    match &row.icon {
        SwitcherIcon::User(picture) => {
            let status = match row.kind {
                SwitcherRowKind::User { user_id, .. } => Some(status_of(app, user_id)),
                _ => None,
            };
            avatar::view_on(media.avatar(picture, Animate::No), AVATAR, status, backdrop)
        }
        SwitcherIcon::Group(picture) => {
            let channel_id = match row.kind {
                SwitcherRowKind::GroupDm { channel_id } => channel_id,
                _ => Snowflake(0),
            };
            super::dms::picture(
                channel_id,
                picture,
                None,
                AVATAR,
                backdrop,
                media,
                Animate::No,
            )
        }
        SwitcherIcon::Guild { name, icon, .. } => guild_picture(
            icon.as_ref()
                .and_then(|icon| media.image(icon, Animate::No)),
            name,
        ),
        SwitcherIcon::Channel(channel) => {
            let glyph = icons::for_channel(*channel);
            match channel_guild(&row.kind).and_then(|guild_id| app.guilds.by_id.get(&guild_id)) {
                Some(record) => {
                    let picture = channel_guild_icon(app, &row.kind)
                        .and_then(|icon| media.image(&icon, Animate::No));
                    origin_icon(guild_picture(picture, &record.guild.name), glyph, highlight)
                }
                None => glyph_icon(glyph, highlight, AVATAR),
            }
        }
        SwitcherIcon::Link => container(glyph_icon(IconName::ArrowRightBold, highlight, ICON))
            .center(AVATAR)
            .into(),
    }
}

/// A glyph in the row's icon colour (`--qs-icon-colour`, `--qs-icon-highlight-colour`).
fn glyph_icon<'a>(glyph: IconName, highlight: bool, size: f32) -> Element<'a, Message> {
    svg(icons::svg(glyph))
        .width(size)
        .height(size)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(if highlight {
                theme.colors().text_primary
            } else {
                theme.colors().text_primary_muted
            }),
        })
        .into()
}

/// A guild's round icon at 1.5 rem, or its initials until the picture is there.
fn guild_picture<'a>(picture: Option<image::Handle>, name: &str) -> Element<'a, Message> {
    let content: Element<'a, Message> = match picture {
        Some(handle) => image(handle).width(AVATAR).height(AVATAR).into(),
        None => container(
            text(super::acronym(name))
                .size(AVATAR * 0.4)
                .font(FONT_SANS_SEMIBOLD),
        )
        .center(AVATAR)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_primary.into()),
            text_color: Some(theme.colors().text_primary),
            ..container::Style::default()
        })
        .into(),
    };
    container(content)
        .width(AVATAR)
        .height(AVATAR)
        .clip(true)
        .style(|_: &Theme| container::Style {
            border: border::rounded(AVATAR / 2.0),
            ..container::Style::default()
        })
        .into()
}

/// `ChannelBadgedIcon`: the guild's icon with the channel's glyph in a round badge at its
/// bottom right (`--background-tertiary`; its cutout is a ring of the card's colour).
fn origin_icon<'a>(
    guild: Element<'a, Message>,
    glyph: IconName,
    highlight: bool,
) -> Element<'a, Message> {
    let badge = container(glyph_icon(glyph, highlight, BADGE_GLYPH))
        .center(BADGE)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_tertiary.into()),
            border: border::rounded(BADGE / 2.0)
                .width(1.5)
                .color(theme.colors().background_secondary),
            ..container::Style::default()
        });
    let corner = container(badge)
        .width(AVATAR)
        .height(AVATAR)
        .align_right(AVATAR)
        .align_bottom(AVATAR);
    IcedElement::from(stack![guild, corner].width(AVATAR).height(AVATAR))
}

/// The footer: "Start searches with @ # ! * to narrow down results.", each prefix a token
/// with its tooltip.
fn footer<'a>() -> Element<'a, Message> {
    let words = |content: &'static str| {
        text(content)
            .size(FOOTER_SIZE)
            .line_height(Pixels(TOKEN_HEIGHT))
            .style(muted)
    };
    let mut line = Row::new()
        .push(words(FOOTER_START))
        .spacing(4)
        .align_y(Center);
    for (symbol, label) in PREFIX_HINTS {
        let token = container(
            text(symbol)
                .size(FOOTER_SIZE)
                .line_height(Pixels(TOKEN_HEIGHT))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        )
        .center(TOKEN_HEIGHT)
        .padding([0.0, 4.0])
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_primary.into()),
            border: border::rounded(4.0)
                .width(1.0)
                .color(theme.colors().background_modifier_accent),
            ..container::Style::default()
        });
        line = line.push(tooltip::tooltip_for(token, label, Position::Top));
    }
    let line = line.push(words(FOOTER_END));
    column_footer(line.into())
}

fn column_footer<'a>(line: Element<'a, Message>) -> Element<'a, Message> {
    let rule = container(space().height(1.0).width(Fill)).style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_modifier_accent.into()),
        ..container::Style::default()
    });
    Column::new()
        .push(rule)
        .push(
            container(line)
                .padding([8.0, 12.0])
                .width(Fill)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.colors().background_secondary.into()),
                    ..container::Style::default()
                }),
        )
        .into()
}

/// The scroll task's offset for [`Sync::scroll`].
#[must_use]
pub fn scroll_offset(y: f32) -> AbsoluteOffset<Option<f32>> {
    AbsoluteOffset {
        x: None,
        y: Some(y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `QuickSwitcherModal.module.css:17-23,256-263` (#1209).
    #[test]
    fn the_light_theme_has_the_switchers_light_rows_and_input() {
        let light = &Theme::LIGHT;
        assert_eq!(
            option_active(light),
            light.colors().background_modifier_hover
        );
        assert_eq!(input_background(light), light.colors().background_secondary);
        for theme in [Theme::DARK, Theme::DARK_LEGACY, Theme::COAL] {
            assert_eq!(
                option_active(&theme),
                theme.colors().background_modifier_accent
            );
            assert_eq!(input_background(&theme), theme.colors().background_primary);
        }
    }
}

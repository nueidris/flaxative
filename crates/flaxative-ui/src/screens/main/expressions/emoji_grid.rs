//! The emoji tab (`feat/channel/components/EmojiPicker.{tsx,module.css}`,
//! `emoji_picker/{EmojiPickerConstants.ts,EmojiPickerCategoryList.tsx,EmojiPickerInspector.tsx,
//! EmojiPickerSearchBar.tsx,VirtualRow.tsx}`, `pickers/shared/PickerRowLayout.ts`): the search
//! bar with the skin tone button, the category rail on the left, the grid and the inspector
//! footer.
//!
//! The grid is virtualised as the original's: rows of [`columns`] 48 px cells under 32 px
//! section headers ([`layout`]); only the rows in view are built and only their images are
//! asked for ([`wanted`]). The sections come from `flaxative_core::selectors::emoji_picker`.

use std::ops::Range;

use flaxative_core::chat::EmojiRef as CoreEmoji;
use flaxative_core::selectors::{EmojiCell, EmojiPickerModel, SectionIcon};
use flaxative_core::{App, Auth};
use flaxative_emoji::{Category, SkinTone};
use fluxer_proto::{Endpoints, Snowflake};
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{
    Column, Row, button, column, container, image, mouse_area, row, scrollable, space, svg, text,
    text_input,
};
use iced::{Center, Fill, Pixels, Size};
use url::Url;

use super::{Banner, Message as PickerMessage, State as PickerState, Tab, grid_id};
use crate::Element;
use crate::screens::main::media;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::emoji::{self, EmojiImages, EmojiRef};
use crate::widgets::tooltip::tooltip_for;

/// `EMOJI_ROW_HEIGHT` and `EMOJI_GRID_TRACK_WIDTH`: a cell.
pub const CELL: f32 = 48.0;
/// `.emojiImage { width: 83.33%; max-width: 2.5rem }`: the emoji in its cell.
pub const EMOJI_SIZE: f32 = 40.0;
/// `EMOJI_PICKER_CUSTOM_EMOJI_SIZE`: the size a cell's custom emoji is asked for
/// (`EmojiRenderer.tsx`: `size=48`). Not the 240 of an enlarged emoji: a screen of animated
/// emoji at 240 px is several hundred MiB of frames (#619).
pub const EMOJI_RUNG: u16 = 48;
/// `EMOJIS_PER_ROW`: before the width is known.
pub const DEFAULT_COLUMNS: usize = 9;
/// `EMOJIS_PER_ROW_MIN`.
pub const MIN_COLUMNS: usize = 5;
/// `PICKER_CATEGORY_HEADER_HEIGHT`.
pub const HEADER_HEIGHT: f32 = 32.0;
/// `.caretIcon { width: 0.75rem }`.
const CARET: f32 = 12.0;
/// `PICKER_CATEGORY_HEADER_GAP` (the header's `marginBottom: 0.5rem`).
pub const HEADER_GAP: f32 = 8.0;
/// `EMOJI_SECTION_GAP`: after a section's last row.
pub const SECTION_GAP: f32 = 12.0;
/// The premium banner in the list (`PremiumUpsellBanner.module.css`): its card and its
/// `margin-bottom: var(--spacing-3)`.
pub const BANNER_HEIGHT: f32 = 104.0;
/// `.categoryListIcon { width: 1.625rem }` with a 1.5 rem icon.
const RAIL_BUTTON: f32 = 26.0;
const RAIL_ICON: f32 = 24.0;
/// `.headerIcon { width: 1rem }`.
const HEADER_ICON: f32 = 16.0;
/// `.inspectorEmoji { width: 2rem }`.
pub const INSPECTOR_EMOJI: f32 = 32.0;
/// `.skinTonePickerButton { width: 1.5rem }`.
pub const SKIN_BUTTON: f32 = 24.0;

/// `FIND_THE_EMOJI_OF_YOUR_DREAMS_DESCRIPTOR`.
pub const PLACEHOLDER: &str = "Find the emoji of your dreams";
/// `NO_EMOJIS_MATCH_YOUR_SEARCH_DESCRIPTOR`.
pub const NO_MATCH: &str = "No emojis match that search";
/// `FREQUENTLY_USED_DESCRIPTOR`, the rail's tooltip.
pub const FREQUENTLY_USED: &str = "Frequently used";

/// `getEmojiGridColumns`: as many 48 px cells as fit, at least 5; 9 before the width is
/// known.
#[must_use]
pub fn columns(width: f32) -> usize {
    if width <= 0.0 {
        return DEFAULT_COLUMNS;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a positive width over 48 px cells: a small count"
    )]
    let fit = (width / CELL).floor() as usize;
    fit.max(MIN_COLUMNS)
}

/// The grid's width in a popout `popout_width` wide: less the rail, the borders and the
/// list's padding.
#[must_use]
pub fn grid_width(popout_width: f32) -> f32 {
    (popout_width - super::GRID_CHROME).max(0.0)
}

/// One row of the virtual list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridRow {
    /// A section's title.
    Header { section: usize },
    /// The cells `start..end` of a section.
    Cells {
        section: usize,
        start: usize,
        end: usize,
    },
}

/// The rows of the grid and where each starts (`buildRowOffsets`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub rows: Vec<GridRow>,
    /// The top of each row, and the total height last (`rows.len() + 1` values).
    pub offsets: Vec<f32>,
}

impl Layout {
    /// The height of every row together.
    #[must_use]
    pub fn height(&self) -> f32 {
        self.offsets.last().copied().unwrap_or(0.0)
    }

    /// Where `section` starts (its header, or its first row).
    #[must_use]
    pub fn section_offset(&self, section: usize) -> Option<f32> {
        self.rows
            .iter()
            .position(|row| match row {
                GridRow::Header { section: at } | GridRow::Cells { section: at, .. } => {
                    *at == section
                }
            })
            .map(|index| self.offsets[index])
    }

    /// `findRowForOffset`.
    fn row_at(&self, pixel: f32) -> usize {
        let Some(last) = self.rows.len().checked_sub(1) else {
            return 0;
        };
        if pixel <= 0.0 {
            return 0;
        }
        if pixel >= self.offsets[last + 1] {
            return last;
        }
        self.offsets[..=last]
            .partition_point(|offset| *offset <= pixel)
            .saturating_sub(1)
    }

    /// The rows that show with the list scrolled to `top` (in list coordinates) in a
    /// viewport `height` high (`getRowWindow` without lead rows).
    #[must_use]
    pub fn visible(&self, top: f32, height: f32) -> Range<usize> {
        if self.rows.is_empty() || height <= 0.0 {
            return 0..0;
        }
        let top = if top.is_finite() { top.max(0.0) } else { 0.0 };
        self.row_at(top)..self.row_at(top + height) + 1
    }
}

/// [`Layout`] of `model` with `columns` cells per row. Search results have no header.
#[must_use]
pub fn layout(model: &EmojiPickerModel, columns: usize) -> Layout {
    let columns = columns.max(1);
    let mut rows = Vec::new();
    for (index, section) in model.sections.iter().enumerate() {
        if section.icon != SectionIcon::Search {
            rows.push(GridRow::Header { section: index });
        }
        // A folded section shows its header alone (#414).
        let mut start = if section.collapsed {
            section.items.len()
        } else {
            0
        };
        while start < section.items.len() {
            let end = (start + columns).min(section.items.len());
            rows.push(GridRow::Cells {
                section: index,
                start,
                end,
            });
            start = end;
        }
    }
    let mut offsets = Vec::with_capacity(rows.len() + 1);
    let mut running = 0.0;
    offsets.push(running);
    for (index, row) in rows.iter().enumerate() {
        match row {
            GridRow::Header { .. } => running += HEADER_HEIGHT + HEADER_GAP,
            GridRow::Cells { .. } => {
                running += CELL;
                if matches!(rows.get(index + 1), Some(GridRow::Header { .. })) {
                    running += SECTION_GAP;
                }
            }
        }
        offsets.push(running);
    }
    Layout { rows, offsets }
}

/// The rail's entries: frequently used, the guilds, the categories (no favourites, no
/// search), as `(section index, icon)`.
#[must_use]
pub fn rail(model: &EmojiPickerModel) -> Vec<(usize, SectionIcon)> {
    model
        .sections
        .iter()
        .enumerate()
        .filter(|(_, section)| {
            matches!(
                section.icon,
                SectionIcon::FrequentlyUsed | SectionIcon::Guild(_) | SectionIcon::Category(_)
            )
        })
        .map(|(index, section)| (index, section.icon))
        .collect()
}

/// The emoji tab's view state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The search text.
    pub query: String,
    /// How far the list is scrolled.
    pub scroll_y: f32,
    /// The cell under the pointer, as `(section, item)`: the inspector's and the search
    /// bar's placeholder.
    pub hovered: Option<(usize, usize)>,
}

/// What the user did in the emoji tab.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Query(String),
    /// The list scrolled to this offset.
    Scrolled(f32),
    /// A rail entry: scroll to this section.
    Jump(usize),
    Hover(Option<(usize, usize)>),
    /// A cell was clicked.
    Pick(usize, usize),
    /// A section header was clicked: fold or unfold it (#414).
    ToggleSection(usize),
    /// An arrow key moves the selection (`usePickerGridKeyboard`, #414).
    Arrow(Arrow),
    /// Enter in the search field: pick the selected emoji, else the first (#414).
    Submit,
}

/// An arrow key of the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrow {
    Up,
    Down,
    Left,
    Right,
}

impl Arrow {
    /// The arrow of a key, if it is one.
    #[must_use]
    pub fn of(key: &iced::keyboard::Key) -> Option<Self> {
        use iced::keyboard::key::Named;
        match key {
            iced::keyboard::Key::Named(Named::ArrowUp) => Some(Self::Up),
            iced::keyboard::Key::Named(Named::ArrowDown) => Some(Self::Down),
            iced::keyboard::Key::Named(Named::ArrowLeft) => Some(Self::Left),
            iced::keyboard::Key::Named(Named::ArrowRight) => Some(Self::Right),
            _ => None,
        }
    }
}

/// The rows of cells of `layout`, each `(section, start, end, index in layout.rows)`.
fn cell_rows(layout: &Layout) -> Vec<(usize, usize, usize, usize)> {
    layout
        .rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| match *row {
            GridRow::Cells {
                section,
                start,
                end,
            } => Some((section, start, end, index)),
            GridRow::Header { .. } => None,
        })
        .collect()
}

/// Where `arrow` moves the selection from `from` (`(section, item)`, `None` before the
/// first move): the cell and its row's index in `layout.rows`, as `usePickerGridKeyboard`
/// steps (down and up keep the column, cut to the row's length; left and right wrap to the
/// row before or after; nothing goes past the first or the last cell).
#[must_use]
pub fn step(
    layout: &Layout,
    from: Option<(usize, usize)>,
    arrow: Arrow,
) -> Option<((usize, usize), usize)> {
    step_rows(&cell_rows(layout), from, arrow)
}

/// [`step`] over a grid's rows of cells, each `(section, start, end, index of the row)`
/// (the sticker grid's too, #414).
#[must_use]
pub fn step_rows(
    rows: &[(usize, usize, usize, usize)],
    from: Option<(usize, usize)>,
    arrow: Arrow,
) -> Option<((usize, usize), usize)> {
    let last = rows.len().checked_sub(1)?;
    let len = |row: usize| rows[row].2 - rows[row].1;
    let at = from.and_then(|(section, item)| {
        rows.iter()
            .position(|(s, start, end, _)| *s == section && (*start..*end).contains(&item))
            .map(|row| (row, item - rows[row].1))
    });
    let (row, column) = match (arrow, at) {
        (Arrow::Down | Arrow::Up | Arrow::Left, None) => (0, 0),
        (Arrow::Right, None) => (0, 0),
        (Arrow::Down, Some((row, column))) => {
            let row = (row + 1).min(last);
            (row, column.min(len(row) - 1))
        }
        (Arrow::Up, Some((row, column))) => match row.checked_sub(1) {
            Some(row) => (row, column.min(len(row) - 1)),
            None => (0, 0),
        },
        (Arrow::Left, Some((row, column))) => match column.checked_sub(1) {
            Some(column) => (row, column),
            None => match row.checked_sub(1) {
                Some(row) => (row, len(row) - 1),
                None => (0, 0),
            },
        },
        (Arrow::Right, Some((row, column))) => {
            if column + 1 < len(row) {
                (row, column + 1)
            } else if row < last {
                (row + 1, 0)
            } else {
                (last, len(last) - 1)
            }
        }
    };
    let (section, start, _, index) = rows[row];
    Some(((section, start + column), index))
}

/// Applies what only changes the tab's state (picks and jumps are the picker's).
pub fn update(state: &mut State, message: Message) {
    match message {
        Message::Query(query) => {
            state.query = query;
            state.scroll_y = 0.0;
            state.hovered = None;
        }
        Message::Scrolled(y) => state.scroll_y = y,
        Message::Hover(hovered) => state.hovered = hovered,
        Message::Jump(_)
        | Message::Pick(..)
        | Message::ToggleSection(_)
        | Message::Arrow(_)
        | Message::Submit => {}
    }
}

/// The widget's form of a store emoji.
#[must_use]
pub fn to_widget(emoji: &CoreEmoji) -> EmojiRef {
    match emoji {
        CoreEmoji::Unicode(text) => EmojiRef::Unicode(text.clone()),
        CoreEmoji::Custom { id, name, animated } => EmojiRef::Custom {
            id: *id,
            name: name.clone(),
            animated: *animated,
        },
    }
}

/// The skin tone button's emoji: the clapping hands in the tone (`EMOJI_CLAP + skinTone`).
#[must_use]
pub fn clap(tone: SkinTone) -> EmojiRef {
    EmojiRef::Unicode(format!("\u{1F44F}{}", tone.modifier().unwrap_or("")))
}

/// The images of the rows in view (`viewport` is the grid's width and visible height;
/// `offset` is what is above the rows in the list: the banner), the hovered cell's and the
/// skin tone button's.
#[must_use]
pub fn wanted(
    model: &EmojiPickerModel,
    state: &State,
    endpoints: &Endpoints,
    viewport: Size,
    offset: f32,
    tone: SkinTone,
) -> Vec<Url> {
    let layout = layout(model, columns(viewport.width));
    let top = state.scroll_y - super::LIST_PADDING_TOP - offset;
    let mut urls = Vec::new();
    for row in &layout.rows[layout.visible(top, viewport.height)] {
        if let GridRow::Cells {
            section,
            start,
            end,
        } = row
        {
            for cell in &model.sections[*section].items[*start..*end] {
                urls.extend(emoji::url_at(
                    &to_widget(&cell.emoji),
                    endpoints,
                    EMOJI_RUNG,
                    false,
                ));
            }
        }
    }
    if let Some(cell) = hovered(model, state) {
        urls.extend(emoji::url(
            &to_widget(&cell.emoji),
            endpoints,
            INSPECTOR_EMOJI,
            false,
        ));
    }
    urls.extend(emoji::url(&clap(tone), endpoints, SKIN_BUTTON, false));
    urls
}

/// The animated variants to play: those of the animated custom emoji of the rows in view
/// when `grid` ("Animate emoji" is on: `EmojiPicker.tsx`, `useShouldAnimate({kind:
/// 'emoji'})`), and the hovered cell's in the inspector, which animates while hovered
/// (`EmojiPickerInspector.tsx`).
#[must_use]
pub fn wanted_animated(
    model: &EmojiPickerModel,
    state: &State,
    endpoints: &Endpoints,
    viewport: Size,
    offset: f32,
    grid: bool,
) -> Vec<Url> {
    let animated = |cell: &EmojiCell, url: fn(&EmojiRef, &Endpoints) -> Option<Url>| {
        matches!(cell.emoji, CoreEmoji::Custom { animated: true, .. })
            .then(|| url(&to_widget(&cell.emoji), endpoints))
            .flatten()
    };
    let mut urls = Vec::new();
    if grid {
        let layout = layout(model, columns(viewport.width));
        let top = state.scroll_y - super::LIST_PADDING_TOP - offset;
        for row in &layout.rows[layout.visible(top, viewport.height)] {
            if let GridRow::Cells {
                section,
                start,
                end,
            } = row
            {
                for cell in &model.sections[*section].items[*start..*end] {
                    urls.extend(animated(cell, |emoji, endpoints| {
                        emoji::url_at(emoji, endpoints, EMOJI_RUNG, true)
                    }));
                }
            }
        }
    }
    if let Some(cell) = hovered(model, state) {
        urls.extend(animated(cell, |emoji, endpoints| {
            emoji::url(emoji, endpoints, INSPECTOR_EMOJI, true)
        }));
    }
    urls
}

fn hovered<'m>(model: &'m EmojiPickerModel, state: &State) -> Option<&'m EmojiCell> {
    let (section, item) = state.hovered?;
    model.sections.get(section)?.items.get(item)
}

/// `allNamesString`: the names as `:name:`, space-separated.
#[must_use]
pub fn names_string(cell: &EmojiCell) -> String {
    cell.names
        .iter()
        .map(|name| format!(":{name}:"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn endpoints(app: &App) -> Option<&Endpoints> {
    match &app.session.auth {
        Auth::LoggedIn { endpoints, .. } => Some(endpoints),
        _ => None,
    }
}

/// The search bar (`EmojiPickerSearchBar.tsx`): the field, its placeholder the hovered
/// emoji's names, and the skin tone button.
pub fn search_bar<'a>(
    app: &'a App,
    state: &'a PickerState,
    media: &'a media::State,
) -> Element<'a, PickerMessage> {
    let model_hover = state.emoji.hovered.and_then(|_| {
        let model = super::emoji_model(app, state);
        hovered(&model, &state.emoji).map(names_string)
    });
    let placeholder = model_hover.unwrap_or_else(|| PLACEHOLDER.to_owned());
    let field = search_field_with(
        &placeholder,
        &state.emoji.query,
        |query| PickerMessage::Emoji(Message::Query(query)),
        Some(PickerMessage::Emoji(Message::Submit)),
    );
    let tone = app.chat.expressions.skin_tone;
    row![field, super::skin_tone::button(app, tone, media)]
        .spacing(12.0)
        .align_y(Center)
        .into()
}

/// The picker's search field (`PickerSearchInput.{tsx,module.css}`): a magnifying glass, the
/// input and, with text in it, the clear button.
pub fn search_field<'a, M: Clone + 'a>(
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> M + Clone + 'a,
) -> Element<'a, M> {
    search_field_with(placeholder, value, on_input, None)
}

/// [`search_field`], with `on_submit` for Enter (the emoji grid's pick, #414).
pub fn search_field_with<'a, M: Clone + 'a>(
    placeholder: &str,
    value: &str,
    on_input: impl Fn(String) -> M + Clone + 'a,
    on_submit: Option<M>,
) -> Element<'a, M> {
    let glass = svg(icons::svg(IconName::MagnifyingGlass))
        .width(18.0)
        .height(18.0)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    let mut input = crate::widgets::text_input::synced_plain(placeholder, value)
        .id(super::SEARCH_ID)
        .on_input(on_input.clone());
    if let Some(on_submit) = on_submit {
        input = input.on_submit(on_submit);
    }
    let input = input
        .size(16.0)
        .line_height(Pixels(20.0))
        .padding([8.0, 4.0])
        .style(|theme: &Theme, _status| {
            let colors = theme.colors();
            text_input::Style {
                background: iced::Color::TRANSPARENT.into(),
                border: iced::Border::default(),
                icon: colors.text_primary_muted,
                placeholder: colors.text_primary_muted,
                value: colors.text_primary,
                selection: colors.text_selection,
            }
        });
    let clear: Option<Element<'a, M>> = (!value.is_empty()).then(|| {
        button(svg(icons::svg(IconName::X)).width(18.0).height(18.0).style(
            |theme: &Theme, status| svg::Style {
                color: Some(if matches!(status, svg::Status::Hovered) {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            },
        ))
        .padding(4.0)
        .on_press(on_input(String::new()))
        .style(|_: &Theme, _| button::Style::default())
        .into()
    });
    container(
        row![glass, input]
            .push(clear)
            .spacing(4.0)
            .align_y(Center)
            .padding([0.0, 10.0]),
    )
    .height(super::SEARCH_HEIGHT)
    .width(Fill)
    .align_y(Center)
    .style(|theme: &Theme| {
        // `color-mix(in srgb, var(--form-surface-background) 85%, black)`.
        let surface = palette::form_surface(theme);
        container::Style {
            background: Some(
                iced::Color {
                    r: surface.r * 0.85,
                    g: surface.g * 0.85,
                    b: surface.b * 0.85,
                    a: surface.a,
                }
                .into(),
            ),
            border: iced::border::rounded(theme.tokens().radii.md),
            ..container::Style::default()
        }
    })
    .into()
}

/// The icon of a rail entry or a section header.
fn section_icon<'a, M: 'a>(
    app: &'a App,
    icon: SectionIcon,
    size: f32,
    media: &'a media::State,
) -> Option<Element<'a, M>> {
    let glyph = |name: IconName| -> Element<'a, M> {
        svg(icons::svg(name))
            .width(size)
            .height(size)
            .style(|theme: &Theme, status| svg::Style {
                color: Some(if matches!(status, svg::Status::Hovered) {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            })
            .into()
    };
    Some(match icon {
        SectionIcon::Favorites => glyph(IconName::StarFill),
        SectionIcon::FrequentlyUsed => glyph(IconName::Clock),
        SectionIcon::Category(category) => glyph(category_icon(category)),
        SectionIcon::Guild(guild) => guild_icon(app, guild, size, media),
        SectionIcon::Search => return None,
    })
}

/// `UnicodeEmojis.getCategoryIcon` (Text chat spec §3.4).
#[must_use]
pub const fn category_icon(category: Category) -> IconName {
    match category {
        Category::People => IconName::Smiley,
        Category::Nature => IconName::Leaf,
        Category::Food => IconName::BowlFood,
        Category::Activity => IconName::GameController,
        Category::Travel => IconName::Bicycle,
        Category::Objects => IconName::Magnet,
        Category::Symbols => IconName::Heart,
        Category::Flags => IconName::Flag,
    }
}

/// A guild's icon at `size` (`GuildIcon`), or its initials until the picture is there.
pub fn guild_icon<'a, M: 'a>(
    app: &'a App,
    guild: Snowflake,
    size: f32,
    media: &'a media::State,
) -> Element<'a, M> {
    guild_icon_with(app, guild, size, media, false)
}

/// [`guild_icon`] with the picture itself cut round, as the guild rail draws it (the title
/// bar's centre, #1500).
pub fn guild_icon_round<'a, M: 'a>(
    app: &'a App,
    guild: Snowflake,
    size: f32,
    media: &'a media::State,
) -> Element<'a, M> {
    guild_icon_with(app, guild, size, media, true)
}

fn guild_icon_with<'a, M: 'a>(
    app: &'a App,
    guild: Snowflake,
    size: f32,
    media: &'a media::State,
    round: bool,
) -> Element<'a, M> {
    let record = app.guilds.by_id.get(&guild);
    let picture = endpoints(app)
        .zip(record)
        .and_then(|(endpoints, record)| {
            flaxative_core::guild_icon(endpoints, guild, record.guild.icon.as_deref())
        })
        .and_then(|icon| media.image(&icon, media::Animate::No));
    let content: Element<'a, M> = match picture {
        Some(handle) if round => image(handle)
            .width(size)
            .height(size)
            .border_radius(crate::theme::view_corner(size / 2.0))
            .into(),
        Some(handle) => image(handle).width(size).height(size).into(),
        None => {
            let name = record
                .map(|record| record.guild.name.as_str())
                .unwrap_or("");
            container(
                text(crate::screens::main::acronym(name))
                    .size((size * 0.4).max(7.0))
                    .font(FONT_SANS_SEMIBOLD),
            )
            .center(size)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_secondary.into()),
                text_color: Some(theme.colors().text_primary),
                ..container::Style::default()
            })
            .into()
        }
    };
    container(content)
        .width(size)
        .height(size)
        .clip(true)
        .style(move |_: &Theme| container::Style {
            border: iced::border::rounded(size / 2.0),
            ..container::Style::default()
        })
        .into()
}

/// The category rail (`EmojiPickerCategoryList.tsx`): one button per entry, its tooltip on
/// the left. `label(index)` names an entry; `jump(index)` is its message.
pub fn rail_view<'a, M: Clone + 'a>(
    app: &'a App,
    entries: Vec<(usize, SectionIcon, String)>,
    media: &'a media::State,
    jump: impl Fn(usize) -> M,
) -> Element<'a, M> {
    let mut list = Column::new().spacing(8.0).align_x(Center).width(Fill);
    for (index, icon, label) in entries {
        let Some(glyph) = section_icon(app, icon, RAIL_ICON, media) else {
            continue;
        };
        let entry = button(container(glyph).center(RAIL_BUTTON))
            .width(RAIL_BUTTON)
            .height(RAIL_BUTTON)
            .padding(0)
            .on_press(jump(index))
            .style(|theme: &Theme, status| button::Style {
                background: matches!(status, button::Status::Hovered | button::Status::Pressed)
                    .then(|| theme.colors().background_modifier_hover.into()),
                border: iced::border::rounded(6.0),
                ..button::Style::default()
            });
        list = list.push(tooltip_for(entry, &label, Position::Left));
    }
    container(
        scrollable(list.padding([8.0, 0.0]))
            .direction(Direction::Vertical(Scrollbar::hidden()))
            .height(Fill),
    )
    .width(super::RAIL_WIDTH)
    .height(Fill)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_primary.into()),
            // `box-shadow: inset -1px 0 0 var(--background-modifier-accent)`, drawn by
            // the divider beside it.
            ..container::Style::default()
        }
    })
    .into()
}

/// A section header (`PickerCategoryHeaderRow.tsx`): its icon and title; with `toggle`
/// (folded, the message), a button that folds or unfolds the section, the caret after the
/// title pointing right while folded (#414).
pub fn header_row<'a, M: Clone + 'a>(
    app: &'a App,
    icon: SectionIcon,
    label: &str,
    media: &'a media::State,
    toggle: Option<(bool, M)>,
) -> Element<'a, M> {
    let title = text(label.to_owned())
        .size(14.0)
        .line_height(Pixels(16.8))
        .font(FONT_SANS_BOLD)
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    let mut line = row![]
        .push(section_icon(app, icon, HEADER_ICON, media))
        .push(title)
        .spacing(8.0)
        .align_y(Center);
    if let Some((folded, _)) = &toggle {
        // `.caretIcon`: 0.75 rem, `--text-primary-muted`, 0.5 rem after the title.
        let caret = svg(icons::svg(if *folded {
            IconName::CaretRight
        } else {
            IconName::CaretDown
        }))
        .width(CARET)
        .height(CARET)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_primary_muted),
        });
        line = line.push(caret);
    }
    let header = container(line)
        .width(Fill)
        .height(HEADER_HEIGHT)
        .padding([0.0, 12.0])
        .align_y(Center);
    let header: Element<'a, M> = match toggle {
        Some((_, on_press)) => button(header)
            .padding(0)
            .width(Fill)
            .on_press(on_press)
            .style(|_: &Theme, _| button::Style::default())
            .into(),
        None => header.into(),
    };
    column![header, space().height(HEADER_GAP)].into()
}

/// The empty state over the list (`.emptyState`): an icon and a line.
pub fn empty_state<'a, M: 'a>(title: &str, description: Option<&str>) -> Element<'a, M> {
    let muted = |theme: &Theme| text::Style {
        color: Some(theme.colors().text_primary_muted.scale_alpha(0.7)),
    };
    let mut content = column![
        svg(icons::svg(IconName::SmileySad))
            .width(42.0)
            .height(42.0)
            .opacity(0.7_f32)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
        text(title.to_owned()).size(14.0).style(muted),
    ]
    .spacing(8.0)
    .align_x(Center);
    if let Some(description) = description {
        content = content.push(text(description.to_owned()).size(13.0).style(muted));
    }
    container(content).center(Fill).into()
}

/// The premium banner (`PremiumUpsellBanner.{tsx,module.css}`, `PlutoniumUpsell`): the text,
/// the locked guilds' icons, the close button.
pub fn banner_view<'a>(
    app: &'a App,
    banner: Banner,
    media: &'a media::State,
) -> Element<'a, PickerMessage> {
    let mut icons_row = Row::new().spacing(4.0).align_y(Center);
    for guild in &banner.guilds {
        icons_row = icons_row.push(guild_icon(app, *guild, 20.0, media));
    }
    if banner.more > 0 {
        icons_row = icons_row.push(
            container(text(format!("+{}", banner.more)).size(12.0))
                .padding([2.0, 8.0])
                .style(|_: &Theme| container::Style {
                    background: Some(palette::white(0.15).into()),
                    text_color: Some(palette::white(0.85)),
                    border: iced::border::rounded(999.0),
                    ..container::Style::default()
                }),
        );
    }
    let close = button(svg(icons::svg(IconName::X)).width(14.0).height(14.0).style(
        |_: &Theme, _| svg::Style {
            color: Some(iced::Color::WHITE),
        },
    ))
    .padding(2.0)
    .on_press(PickerMessage::DismissBanner)
    .style(|_: &Theme, _| button::Style::default());
    let card = container(
        row![
            column![
                text(banner.text)
                    .size(14.0)
                    .line_height(Pixels(20.0))
                    .style(|_: &Theme| text::Style {
                        color: Some(iced::Color::WHITE),
                    }),
                icons_row,
            ]
            .spacing(8.0)
            .width(Fill),
            close,
        ]
        .spacing(8.0),
    )
    .padding(12.0)
    .width(Fill)
    .height(BANNER_HEIGHT - 12.0)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().plutonium.into()),
        border: iced::border::rounded(8.0),
        ..container::Style::default()
    });
    column![card, space().height(12.0)].into()
}

/// The inspector footer (`EmojiPickerInspector.tsx`): the hovered emoji, its names and,
/// for a custom one, its guild.
fn inspector<'a>(
    app: &'a App,
    cell: Option<&EmojiCell>,
    images: Option<EmojiImages<'a>>,
) -> Element<'a, PickerMessage> {
    let content: Element<'a, PickerMessage> = match (cell, images) {
        (Some(cell), Some(images)) => {
            let source = match &cell.emoji {
                CoreEmoji::Custom { id, .. } => app
                    .chat
                    .expressions
                    .emoji_guild(*id)
                    .and_then(|guild| app.guilds.by_id.get(&guild))
                    .map(|record| record.guild.name.clone()),
                CoreEmoji::Unicode(_) => None,
            };
            inspector_row(
                emoji::view(&to_widget(&cell.emoji), INSPECTOR_EMOJI, &images, true),
                names_string(cell),
                source,
            )
        }
        _ => space().into(),
    };
    inspector_frame(content)
}

/// The inspector's row: a 2 rem picture, the name and, under it, "from **guild**".
pub fn inspector_row<'a, M: 'a>(
    picture: Element<'a, M>,
    name: String,
    source: Option<String>,
) -> Element<'a, M> {
    let mut lines = column![
        text(name)
            .size(16.0)
            .line_height(Pixels(19.2))
            .wrapping(Wrapping::None)
    ]
    .spacing(2.0);
    if let Some(source) = source {
        lines = lines.push(
            row![
                text("from ").size(12.0).style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
                text(source).size(12.0).font(FONT_SANS_SEMIBOLD),
            ]
            .align_y(Center),
        );
    }
    row![picture, lines].spacing(8.0).align_y(Center).into()
}

/// `.inspector`: 3 rem high, a border on top.
pub fn inspector_frame<'a, M: 'a>(content: Element<'a, M>) -> Element<'a, M> {
    column![
        container(space().height(1.0).width(Fill)).style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        }),
        container(content)
            .height(super::INSPECTOR_HEIGHT - 1.0)
            .width(Fill)
            .padding([0.0, 16.0])
            .align_y(Center)
            .clip(true)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_primary.into()),
                ..container::Style::default()
            }),
    ]
    .into()
}

/// The emoji tab under the header: rail, list, inspector. `viewport` is the grid's width
/// and visible height.
pub fn view<'a>(
    app: &'a App,
    model: EmojiPickerModel,
    banner: Option<Banner>,
    state: &'a PickerState,
    media: &'a media::State,
    viewport: Size,
) -> Element<'a, PickerMessage> {
    let tab = &state.emoji;
    let images = endpoints(app).map(|endpoints| EmojiImages {
        images: &media.images,
        endpoints,
        elapsed: media.elapsed,
    });
    let columns = columns(viewport.width);
    let layout = layout(&model, columns);
    let banner_height = if banner.is_some() { BANNER_HEIGHT } else { 0.0 };
    let top = tab.scroll_y - super::LIST_PADDING_TOP - banner_height;
    let range = layout.visible(top, viewport.height);
    #[expect(clippy::cast_precision_loss, reason = "a handful of columns")]
    let cell_width = (viewport.width / columns as f32).min(CELL);

    let animate = crate::screens::main::media::animate_emoji(app);
    let mut list = Column::new().width(Fill);
    list = list.push(space().height(super::LIST_PADDING_TOP));
    if let Some(banner) = banner {
        list = list.push(banner_view(app, banner, media));
    }
    list = list.push(space().height(layout.offsets.get(range.start).copied().unwrap_or(0.0)));
    for row in &layout.rows[range.clone()] {
        match *row {
            GridRow::Header { section: index } => {
                let section = &model.sections[index];
                list = list.push(header_row(
                    app,
                    section.icon,
                    &section.label,
                    media,
                    Some((
                        section.collapsed,
                        PickerMessage::Emoji(Message::ToggleSection(index)),
                    )),
                ));
            }
            GridRow::Cells {
                section,
                start,
                end,
            } => {
                let mut cells = Row::new().height(CELL);
                for item in start..end {
                    let cell = &model.sections[section].items[item];
                    cells = cells.push(cell_view(
                        cell,
                        (section, item),
                        tab.hovered == Some((section, item)),
                        cell_width,
                        images.as_ref(),
                        animate,
                    ));
                }
                list = list.push(cells);
            }
        }
    }
    let after = layout.height() - layout.offsets.get(range.end).copied().unwrap_or(0.0);
    list = list.push(space().height(after.max(0.0)));

    let empty = model
        .sections
        .iter()
        .all(|section| section.items.is_empty());
    let scroller: Element<'a, PickerMessage> = if empty {
        empty_state(NO_MATCH, None)
    } else {
        scrollable(container(list).padding([0.0, super::LIST_PADDING_X]))
            .id(grid_id(Tab::Emojis))
            .direction(Direction::Vertical(
                Scrollbar::new().width(4.0).scroller_width(4.0).margin(2.0),
            ))
            .on_scroll(|viewport| {
                PickerMessage::Emoji(Message::Scrolled(viewport.absolute_offset().y))
            })
            .height(Fill)
            .into()
    };
    let grid = container(scroller)
        .width(Fill)
        .height(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_tertiary.into()),
            ..container::Style::default()
        });
    let hovered_cell = hovered(&model, tab).cloned();
    let entries = rail(&model)
        .into_iter()
        .map(|(index, icon)| {
            let label = match icon {
                SectionIcon::FrequentlyUsed => FREQUENTLY_USED.to_owned(),
                _ => model.sections[index].label.clone(),
            };
            (index, icon, label)
        })
        .collect();
    row![
        rail_view(app, entries, media, |index| PickerMessage::Emoji(
            Message::Jump(index)
        )),
        rail_divider(),
        column![grid, inspector(app, hovered_cell.as_ref(), images)].width(Fill),
    ]
    .into()
}

/// The rail's right edge (`box-shadow: inset -0.0625rem 0 0 var(--background-modifier-accent)`).
pub fn rail_divider<'a, M: 'a>() -> Element<'a, M> {
    container(space().width(1.0).height(Fill))
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        })
        .into()
}

/// A cell (`EmojiRenderer`): the emoji at 83 % of the cell, the hover background.
fn cell_view<'a>(
    cell: &EmojiCell,
    at: (usize, usize),
    hovered: bool,
    width: f32,
    images: Option<&EmojiImages<'a>>,
    animate: bool,
) -> Element<'a, PickerMessage> {
    let size = width.min(CELL);
    let picture: Element<'a, PickerMessage> = match images {
        Some(images) => emoji::view_at(
            &to_widget(&cell.emoji),
            size * 0.8333,
            EMOJI_RUNG,
            images,
            animate,
        ),
        None => space().into(),
    };
    let cell_button = button(container(picture).center(size))
        .width(size)
        .height(size)
        .padding(0)
        .on_press(PickerMessage::Emoji(Message::Pick(at.0, at.1)))
        .style(move |theme: &Theme, status| button::Style {
            background: (hovered
                || matches!(status, button::Status::Hovered | button::Status::Pressed))
            .then(|| theme.colors().background_modifier_selected.into()),
            border: iced::border::rounded(6.0),
            ..button::Style::default()
        });
    container(mouse_area(cell_button).on_enter(PickerMessage::Emoji(Message::Hover(Some(at)))))
        .width(width)
        .height(CELL)
        .center_x(width)
        .into()
}

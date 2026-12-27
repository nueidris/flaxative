//! The members page of a community (Server administration 28; spec §3.5 "Members page",
//! §8): `fork:fluxer_app/src/features/channel/components/GuildMembersPage.{tsx,module.css}`
//! and `guild_members_page/{MembersTableView,MembersTableToolbar,MembersTableHeaderRow,
//! MemberTableRow,MembersTableFooter,MembersTableEmptyState,RolesFilterMenuContent}.tsx`, in
//! the main area in place of a channel, under its own header ("Members", [`header`]).
//!
//! ```text
//! Recent members  Showing 25 of 40 total members      [Q Search by username or ID] [Sort]
//! +--------------------------------------------------------------------------------------+
//! | NAME              MEMBER SINCE ▾   JOINED FLUXER   JOIN METHOD       ROLES ▾          |
//! |======================================================================================|
//! | (av) Juniper      1 month ago      1 year ago      (Invite (forked)) [• Members] +1 ⋮ |
//! | ...                                                                                  |
//! |--------------------------------------------------------------------------------------|
//! | Rows per page [25 ▾]                                          (1) (2)                |
//! +--------------------------------------------------------------------------------------+
//! ```
//!
//! Everything shown is the store's [`MembersPageModel`] (`admin::members::page_model`);
//! every change of the search field, a filter, the sort, the page or its size is a
//! [`MembersPageAction`], and the store sends the search. What this view keeps is which of
//! its menus is open (the sort, a column's filter, the rows per page, a row's "+n" roles) and
//! the "Custom date range" modal's fields ([`date_range`]). A row's "…" and a right click
//! on a row open the member menu of Server administration 27
//! ([`menus::Target::User`](super::menus::Target) with the community's context); a click on
//! a row opens the member's full profile (`UserProfileCommands.openUserProfile`).
//!
//! [`header`]: super::header::members_page

pub mod date_range;
mod table;
mod toolbar;

pub use table::{JUMP_ID, column_widths, page_jump_field, progress_offset};

use flaxative_core::admin::AdminAction;
use flaxative_core::admin::members::{
    self as core_members, CLEAR_ALL, CUSTOM_RANGE, DateFilter, JOINED_FILTERS, MemberPageSort,
    MembersFilter, MembersPageAction, MembersPageModel, MembersPageState, PAGE_SIZES, SORT_OPTIONS,
};
use flaxative_core::menus::UserMenuContext;
use flaxative_core::theme_css::Part;
use flaxative_core::ui::MainArea;
use flaxative_core::{App, Avatar, ProfileTab, UserAction, member_avatar, user_avatar};
use fluxer_proto::Snowflake;
use iced::widget::text::Wrapping;
use iced::widget::{button, container, row, space, text};
use iced::{Center, Fill, Length, Padding, Pixels, Point, Rectangle, border};
use time::UtcOffset;

use super::menus::{self, role_color};
use super::{Message as MainMessage, media};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::widgets::context_menu::{self, Item, Menu};
use crate::widgets::panel::panel;

/// The header's label (`MEMBERS_DESCRIPTOR`).
pub const MEMBERS: &str = "Members";
/// The filter of the roles menu (`RolesFilterMenuContent.tsx`) and the "+n" menu
/// (`MemberTableRow.tsx`): a role without a colour has a `--text-tertiary` dot.
const NO_COLOR: u32 = 0;
/// The avatar of a row (`StatusAwareAvatar size={32}`).
pub(crate) const AVATAR: f32 = 32.0;

/// The page's own state: the open menu and the date range modal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub popup: Option<Popup>,
    /// "Custom date range", while it is open.
    pub date_range: Option<date_range::Form>,
    /// The pager's "…" that became a page-number field (its place among the pager's
    /// buttons), and the page and page count it opened on (`activeEllipsis`).
    pub jump: Option<Jump>,
    /// The page-number field is to take the keyboard focus, once ([`table::JUMP_ID`]).
    focus_jump: bool,
}

/// An open page-number field of the pager.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Jump {
    /// Its place among the pager's buttons.
    pub slot: usize,
    current: Option<u32>,
    total: Option<u32>,
}

/// A menu of the page, with where it opened (window coordinates).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Popup {
    /// The toolbar's "Sort" (`handleSortMenuOpen`).
    Sort(Point),
    /// A column's funnel (`openDateRangeFilter`, `handleRolesFilterOpen`).
    Filter(MembersFilter, Point),
    /// The footer's rows-per-page select.
    PageSize(Point),
    /// A row's "+n": every role of the member, read-only (`handleOverflowRolesClick`).
    Roles { user_id: Snowflake, anchor: Point },
}

/// What the user did on the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The search field.
    Query(String),
    /// The "Sort" button, at its bounds.
    OpenSort(Rectangle),
    /// A column's funnel, at its bounds.
    OpenFilter {
        filter: MembersFilter,
        bounds: Rectangle,
    },
    /// The rows-per-page select, at its bounds.
    OpenPageSize(Rectangle),
    /// A row's "+n", at its bounds.
    OpenRoles {
        user_id: Snowflake,
        bounds: Rectangle,
    },
    /// A click outside the open menu.
    ClosePopup,
    /// "Newest first" or "Oldest first".
    Sort(MemberPageSort),
    /// A preset of the "Member since" filter.
    Joined(DateFilter),
    /// "Custom range...": the date range modal.
    CustomRange,
    /// A role's checkbox of the roles filter.
    ToggleRole(Snowflake),
    /// "Clear all" of the roles filter.
    ClearRoles,
    /// A choice of the rows-per-page select.
    PageSize(u32),
    /// A page button (from 0).
    Page(u32),
    /// A "…" of the pager (its place among the buttons): its page-number field.
    OpenJump(usize),
    /// The page-number field: Enter with the page typed (from 1; `None` for nothing
    /// usable), or a press elsewhere (`None`).
    JumpTo(Option<u32>),
    /// A right click on a row, where the cursor is: the member menu.
    RowMenu { user_id: Snowflake, position: Point },
    /// A row's "…", at its bounds: the member menu under it.
    RowMore {
        user_id: Snowflake,
        bounds: Rectangle,
    },
    /// A click on a row: the member's profile.
    OpenProfile(Snowflake),
    /// Something in "Custom date range".
    DateRange(date_range::Message),
}

impl State {
    /// Closes the date range modal, else the open menu; whether one was open (the window's
    /// Escape).
    pub fn close(&mut self) -> bool {
        // An open calendar closes first, the modal stays (#1548).
        if let Some(form) = self.date_range.as_mut()
            && (form.after_picker.open || form.before_picker.open)
        {
            form.after_picker.open = false;
            form.before_picker.open = false;
            return true;
        }
        self.date_range.take().is_some()
            || self.popup.take().is_some()
            || self.jump.take().is_some()
    }

    /// Whether the page-number field is to take the keyboard focus now; once.
    pub fn take_focus(&mut self) -> bool {
        std::mem::take(&mut self.focus_jump)
    }

    /// Forgets the menus and the modal once the page is no longer shown, and a "+n" menu
    /// whose member is no longer a row.
    pub fn sync(&mut self, app: &App) {
        let Some(model) = core_members::page_model(app).filter(|_| shown(app)) else {
            *self = Self::default();
            return;
        };
        if let Some(Popup::Roles { user_id, .. }) = self.popup
            && !model.rows.iter().any(|row| row.user == user_id)
        {
            self.popup = None;
        }
        // Another page, or another page count, closes the field (`useEffect([currentPage,
        // totalPages])`).
        if let Some(jump) = self.jump
            && (jump.current, jump.total) != pager(&model)
        {
            self.jump = None;
        }
    }
}

/// The current page and the page count of the pager (from 0 and 1).
fn pager(model: &core_members::MembersPageModel) -> (Option<u32>, Option<u32>) {
    let current = model.pages.iter().find_map(|button| match button {
        core_members::PageButton::Page {
            index,
            current: true,
        } => Some(*index),
        _ => None,
    });
    let total = model.pages.iter().rev().find_map(|button| match button {
        core_members::PageButton::Page { index, .. } => Some(index + 1),
        core_members::PageButton::Ellipsis => None,
    });
    (current, total)
}

/// Whether the main area shows the members page.
#[must_use]
pub fn shown(app: &App) -> bool {
    matches!(app.ui.main_area(), MainArea::MembersPage(_)) && app.admin.members_page.is_some()
}

/// The member menu of a row: `menus::user` with the community's context.
#[must_use]
pub fn row_target(guild_id: Snowflake, user_id: Snowflake) -> menus::Target {
    menus::Target::User(UserMenuContext {
        user_id,
        guild_id: Some(guild_id),
        channel_id: None,
        message: None,
    })
}

fn page(action: MembersPageAction) -> UserAction {
    UserAction::Admin(AdminAction::MembersPage(action))
}

/// Applies `message` and says what the store is told. A row's menu ([`Message::RowMenu`],
/// [`Message::RowMore`]) is the member menu's and opened by the main screen. `utc_offset`
/// is the one dates are typed in.
pub fn update(
    state: &mut State,
    message: Message,
    app: &App,
    utc_offset: UtcOffset,
) -> Vec<UserAction> {
    let Some(model) = core_members::page_model(app) else {
        *state = State::default();
        return Vec::new();
    };
    match message {
        Message::Query(query) => vec![page(MembersPageAction::Query(query))],
        Message::OpenSort(bounds) => toggle(state, Popup::Sort(below_right(bounds))),
        Message::OpenFilter { filter, bounds } => {
            toggle(state, Popup::Filter(filter, below_right(bounds)))
        }
        Message::OpenPageSize(bounds) => toggle(state, Popup::PageSize(below(bounds))),
        Message::OpenRoles { user_id, bounds } => toggle(
            state,
            Popup::Roles {
                user_id,
                anchor: below_right(bounds),
            },
        ),
        Message::ClosePopup => {
            state.popup = None;
            Vec::new()
        }
        Message::Sort(sort) => {
            state.popup = None;
            (sort != model.sort)
                .then(|| page(MembersPageAction::Sort(sort)))
                .into_iter()
                .collect()
        }
        Message::Joined(filter) => {
            state.popup = None;
            vec![page(MembersPageAction::SetJoined(filter))]
        }
        Message::CustomRange => {
            state.popup = None;
            state.date_range = Some(date_range::Form::open(
                model.joined,
                utc_offset,
                app.notif_settings.now().unix_millis().div_euclid(1000),
            ));
            Vec::new()
        }
        // The roles filter stays open while roles are ticked (`closeOnSelect={false}`).
        Message::ToggleRole(role) => {
            let mut roles: Vec<Snowflake> = model
                .role_filter
                .iter()
                .filter(|row| row.checked)
                .map(|row| row.role)
                .collect();
            match roles.iter().position(|id| *id == role) {
                Some(index) => {
                    roles.remove(index);
                }
                None => roles.push(role),
            }
            vec![page(MembersPageAction::SetRoles(roles))]
        }
        Message::ClearRoles => {
            if model.role_filter.iter().any(|row| row.checked) {
                vec![page(MembersPageAction::SetRoles(Vec::new()))]
            } else {
                Vec::new()
            }
        }
        Message::PageSize(size) => {
            state.popup = None;
            (size != model.page_size)
                .then(|| page(MembersPageAction::PageSize(size)))
                .into_iter()
                .collect()
        }
        // `handlePageSelect`: nothing while a search is on its way or for the current page.
        Message::OpenJump(slot) => {
            if !model.searching
                && matches!(
                    model.pages.get(slot),
                    Some(core_members::PageButton::Ellipsis)
                )
            {
                let (current, total) = pager(&model);
                state.jump = Some(Jump {
                    slot,
                    current,
                    total,
                });
                state.focus_jump = true;
            }
            Vec::new()
        }
        Message::JumpTo(number) => {
            state.jump = None;
            let (current, total) = pager(&model);
            match (number, total) {
                (Some(number), Some(total))
                    if (1..=total).contains(&number)
                        && current != Some(number - 1)
                        && !model.searching =>
                {
                    vec![page(MembersPageAction::Page(number - 1))]
                }
                _ => Vec::new(),
            }
        }
        Message::Page(index) => {
            let current = model.pages.iter().any(|button| {
                matches!(button, core_members::PageButton::Page { index: at, current: true } if *at == index)
            });
            if model.searching || current {
                Vec::new()
            } else {
                vec![page(MembersPageAction::Page(index))]
            }
        }
        Message::OpenProfile(user_id) => vec![UserAction::OpenProfileModal {
            user_id,
            guild_id: Some(model.guild_id),
            tab: ProfileTab::default(),
        }],
        Message::DateRange(message) => {
            date_range::update(&mut state.date_range, message, utc_offset)
        }
        Message::RowMenu { .. } | Message::RowMore { .. } => {
            state.popup = None;
            Vec::new()
        }
    }
}

/// Opens `popup`, or closes it when the same one is open (its button pressed again).
fn toggle(state: &mut State, popup: Popup) -> Vec<UserAction> {
    let same = match (state.popup, popup) {
        (Some(Popup::Sort(_)), Popup::Sort(_)) | (Some(Popup::PageSize(_)), Popup::PageSize(_)) => {
            true
        }
        (Some(Popup::Filter(open, _)), Popup::Filter(filter, _)) => open == filter,
        (Some(Popup::Roles { user_id: open, .. }), Popup::Roles { user_id, .. }) => open == user_id,
        _ => false,
    };
    state.popup = (!same).then_some(popup);
    Vec::new()
}

/// `openFromElementBottomRight`: the button's bottom-right corner, where the menu's
/// top-right corner goes ([`context_menu::top_right_anchor`]).
pub(crate) fn below_right(bounds: Rectangle) -> Point {
    Point::new(bounds.x + bounds.width, bounds.y + bounds.height)
}

fn below(bounds: Rectangle) -> Point {
    Point::new(bounds.x, bounds.y + bounds.height)
}

/// The avatars the rows show, for the image loader.
#[must_use]
pub fn avatars(app: &App) -> Vec<Avatar> {
    let Some(model) = core_members::page_model(app).filter(|_| shown(app)) else {
        return Vec::new();
    };
    model
        .rows
        .iter()
        .filter_map(|row| row_avatar(app, model.guild_id, row.user))
        .collect()
}

/// A row's picture: the member's avatar for the community when the store has the user,
/// else the default avatar of the id (`BaseAvatar` with `avatar: null`).
pub(crate) fn row_avatar(app: &App, guild_id: Snowflake, user_id: Snowflake) -> Option<Avatar> {
    let endpoints = app.session.endpoints.as_ref()?;
    let member = app
        .guilds
        .by_id
        .get(&guild_id)
        .and_then(|record| record.members.get(&user_id));
    let user = app
        .users
        .get(user_id)
        .or_else(|| member.and_then(|member| member.user.full()));
    Some(match user {
        Some(user) => match member {
            Some(member) => member_avatar(
                endpoints,
                guild_id,
                user,
                member.avatar.as_deref(),
                AVATAR as u16,
            ),
            None => user_avatar(endpoints, user, AVATAR as u16),
        },
        None => Avatar::Default(flaxative_core::media_urls::default_avatar_index(user_id)),
    })
}

/// Whether the progress bar under the column headers shows: a search on its way, or the
/// server indexing (`MembersTableProgressSlot`).
#[must_use]
pub fn progress(model: &MembersPageModel) -> bool {
    matches!(
        model.state,
        MembersPageState::Loading | MembersPageState::Indexing
    )
}

/// The page under the header: `.content { padding: 1rem 1.25rem; gap: 0.75rem }`, the
/// toolbar above the table. `menu_user` is the member whose menu is open (its row stays
/// highlighted); `now` and `utc_offset` date the tooltips.
pub fn view<'a>(
    app: &'a App,
    model: &MembersPageModel,
    state: &State,
    media: &'a media::State,
    menu_user: Option<Snowflake>,
    utc_offset: UtcOffset,
) -> Element<'a, Message> {
    let active = match state.popup {
        Some(Popup::Roles { user_id, .. }) => Some(user_id),
        _ => menu_user,
    };
    panel(
        Part::MembersPage,
        |theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary_lighter.into()),
            ..container::Style::default()
        },
        container(
            iced::widget::column![
                toolbar::view(model),
                table::view(app, model, media, active, utc_offset, state.jump),
            ]
            .spacing(12),
        )
        .width(Fill)
        .height(Fill)
        .padding([16.0, 20.0]),
    )
}

/// `base` with the page's open menu and its date range modal over it.
pub fn over<'a>(
    base: Element<'a, MainMessage>,
    app: &App,
    state: &State,
) -> Element<'a, MainMessage> {
    let wrap = MainMessage::MembersPage;
    let base = match (state.popup, core_members::page_model(app)) {
        (Some(popup), Some(model)) if shown(app) => {
            let (items, anchor) = popup_items(&model, popup);
            if items.is_empty() {
                crate::widgets::covered::alone(base)
            } else {
                context_menu::view(
                    base,
                    Menu {
                        items,
                        anchor,
                        open_submenu: None,
                        on_submenu: Box::new(move |_| wrap(Message::ClosePopup)),
                        on_close: wrap(Message::ClosePopup),
                    },
                )
            }
        }
        // Each layer a stack, open or not (#552).
        _ => crate::widgets::covered::alone(base),
    };
    match &state.date_range {
        Some(form) if shown(app) => {
            date_range::over(base, form, move |message| wrap(Message::DateRange(message)))
        }
        _ => crate::widgets::covered::alone(base),
    }
}

/// The rows of `popup` and the anchor of its card: under its button, the right edges
/// aligned (`openFromElementBottomRight`), except the rows-per-page select, which opens
/// under its left edge.
fn popup_items<'a>(model: &MembersPageModel, popup: Popup) -> (Vec<Item<'a, MainMessage>>, Point) {
    let wrap = MainMessage::MembersPage;
    let (items, corner, top_right): (Vec<Item<'a, MainMessage>>, Point, bool) = match popup {
        Popup::Sort(anchor) => (
            SORT_OPTIONS
                .iter()
                .map(|(sort, label)| radio(label, model.sort == *sort, wrap(Message::Sort(*sort))))
                .collect(),
            anchor,
            true,
        ),
        Popup::Filter(MembersFilter::MemberSince, anchor) => {
            let preset = JOINED_FILTERS
                .iter()
                .any(|(filter, _)| *filter == model.joined);
            let mut items: Vec<Item<'a, MainMessage>> = JOINED_FILTERS
                .iter()
                .map(|(filter, label)| {
                    radio(
                        label,
                        model.joined == *filter,
                        wrap(Message::Joined(*filter)),
                    )
                })
                .collect();
            items.push(radio(CUSTOM_RANGE, !preset, wrap(Message::CustomRange)));
            (items, anchor, true)
        }
        Popup::Filter(MembersFilter::Roles, anchor) => {
            let mut items = vec![
                Item::Action {
                    label: CLEAR_ALL.to_owned(),
                    on_press: wrap(Message::ClearRoles),
                    danger: false,
                    hint: None,
                    disabled: !model.role_filter.iter().any(|row| row.checked),
                    icon: None,
                },
                Item::Separator,
            ];
            items.extend(model.role_filter.iter().map(|row| Item::Check {
                label: row.name.clone(),
                checked: row.checked,
                disabled: false,
                swatch: Some(swatch(row.color)),
                on_toggle: wrap(Message::ToggleRole(row.role)),
            }));
            (items, anchor, true)
        }
        Popup::PageSize(anchor) => (
            PAGE_SIZES
                .iter()
                .map(|size| {
                    radio(
                        &size.to_string(),
                        model.page_size == *size,
                        wrap(Message::PageSize(*size)),
                    )
                })
                .collect(),
            anchor,
            false,
        ),
        Popup::Roles { user_id, anchor } => (
            model
                .rows
                .iter()
                .find(|row| row.user == user_id)
                .map(|row| {
                    row.roles
                        .iter()
                        .map(|role| read_only_role(&role.name, role.color))
                        .collect()
                })
                .unwrap_or_default(),
            anchor,
            true,
        ),
    };
    let anchor = if top_right {
        context_menu::top_right_anchor(corner, &items)
    } else {
        corner
    };
    (items, anchor)
}

/// A role's dot: its colour, else `--text-tertiary`.
fn swatch(color: u32) -> iced::Color {
    if color == NO_COLOR {
        crate::theme::view_color(|colors| colors.text_tertiary)
    } else {
        role_color(color)
    }
}

/// `.item { padding: 0.3125rem 0.5rem; border-radius: 0.375rem; gap: 0.5rem }`.
const ITEM_PADDING: Padding = Padding {
    top: 5.0,
    right: 8.0,
    bottom: 5.0,
    left: 8.0,
};
const ITEM_RADIUS: f32 = 6.0;
const ITEM_GAP: f32 = 8.0;
const ITEM_SIZE: f32 = 13.0;
const ITEM_LINE_HEIGHT: f32 = 18.0;
/// `RadioButton.module.css` `.radioButton { 1rem }`, its dot, in an 18 px indicator.
const RADIO_SIZE: f32 = 16.0;
const RADIO_DOT: f32 = 6.0;
const INDICATOR_SIZE: f32 = 18.0;
/// `.readonlyRoleDot { 0.75rem }`.
const ROLE_DOT: f32 = 12.0;

/// `MenuItemRadio`: the label, the radio at the row's end; a click picks it.
fn radio<'a>(label: &str, selected: bool, on_select: MainMessage) -> Item<'a, MainMessage> {
    let content = row![
        container(
            text(label.to_owned())
                .size(ITEM_SIZE)
                .line_height(Pixels(ITEM_LINE_HEIGHT))
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None)
        )
        .width(Fill)
        .clip(true),
        radio_indicator(selected),
    ]
    .spacing(ITEM_GAP)
    .align_y(Center);
    Item::Custom {
        content: button(container(content).height(Fill).align_y(Center))
            .width(Fill)
            .height(Fill)
            .padding(ITEM_PADDING)
            .on_press(on_select)
            .style(|theme: &Theme, status| {
                let colors = theme.colors();
                let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
                button::Style {
                    background: hovered.then(|| colors.background_modifier_hover.into()),
                    text_color: colors.text_primary,
                    border: border::rounded(ITEM_RADIUS),
                    ..button::Style::default()
                }
            })
            .into(),
        height: context_menu::ITEM_HEIGHT,
    }
}

/// `.radioButton`: a ring, `--brand-primary` with a dot when selected.
fn radio_indicator<'a>(selected: bool) -> Element<'a, MainMessage> {
    let dot: Element<'a, MainMessage> = if selected {
        container(space().width(RADIO_DOT).height(RADIO_DOT))
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().brand_primary_fill.into()),
                border: border::rounded(RADIO_DOT / 2.0),
                ..container::Style::default()
            })
            .into()
    } else {
        space().into()
    };
    container(
        container(dot)
            .center(Length::Fixed(RADIO_SIZE))
            .style(move |theme: &Theme| {
                let colors = theme.colors();
                let (background, border_color) = if selected {
                    (colors.brand_primary, colors.brand_primary_foreground)
                } else {
                    (
                        colors.background_tertiary,
                        colors.background_modifier_accent,
                    )
                };
                container::Style {
                    background: Some(background.into()),
                    border: border::rounded(RADIO_SIZE / 2.0)
                        .width(1.0)
                        .color(border_color),
                    ..container::Style::default()
                }
            }),
    )
    .center(Length::Fixed(INDICATOR_SIZE))
    .into()
}

/// A role of the "+n" menu (`.readonlyRoleItem`): its dot and name, nothing to click.
fn read_only_role<'a>(name: &str, color: u32) -> Item<'a, MainMessage> {
    let dot = container(space().width(ROLE_DOT).height(ROLE_DOT)).style(move |_: &Theme| {
        container::Style {
            background: Some(swatch(color).into()),
            border: border::rounded(ROLE_DOT / 2.0),
            ..container::Style::default()
        }
    });
    let content = row![
        dot,
        container(
            text(name.to_owned())
                .size(ITEM_SIZE)
                .line_height(Pixels(ITEM_LINE_HEIGHT))
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary),
                })
        )
        .width(Fill)
        .clip(true),
    ]
    .spacing(ITEM_GAP)
    .align_y(Center);
    Item::Custom {
        content: container(content)
            .width(Fill)
            .height(Fill)
            .align_y(Center)
            .padding(ITEM_PADDING)
            .into(),
        height: context_menu::ITEM_HEIGHT,
    }
}

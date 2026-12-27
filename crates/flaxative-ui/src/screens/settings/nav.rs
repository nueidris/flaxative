//! The settings navigation: every tab, under its group's heading
//! (`SettingsModalLayout.module.css`, `.desktopSidebar` and `.sidebar*`), and under the
//! list, the client info footer ([`super::client_info`], `.sidebarFooter`) when there is one.
//!
//! The settings search's field ([`super::search`]) is its header.
//!
//! Its pieces are shared with the community and channel settings
//! ([`crate::screens::entity_settings`]), which draw the same column: [`panel`] (the
//! column, an optional header above the scrolling list, an optional footer), [`group`] (a
//! heading, or none, over its rows), [`row`] (one row: an optional icon, the label, an
//! optional trailing icon; selected, or a danger row).

use flaxative_core::settings_tabs::{GROUPS, TABS};
use flaxative_core::theme_css::Part;
use flaxative_core::{App, SettingsTab};
use iced::advanced::widget::operation::{
    Operation, Outcome as OperationOutcome, Scrollable, scrollable::AbsoluteOffset,
};
use iced::widget::text::Wrapping;
use iced::widget::{Column, Id, button, container, row as row_of, scrollable, space, svg, text};
use iced::{Center, Color, Fill, Padding, Pixels, Rectangle, Task, Vector, border};

use super::{Message, SettingsModel, State};
use crate::Element;
use crate::images::Images;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::skin::surface;
use crate::theme::{Theme, palette};
use crate::widgets::{avatar, key_press};

/// `.desktopSidebar { flex: 0 0 clamp(15.75rem, 24svw, 20rem) }`: the lower bound.
pub const WIDTH: f32 = 252.0;
/// `.sidebarCategoryTitle { font-size: 0.6875rem; line-height: 1rem }`.
const GROUP_SIZE: f32 = 11.0;
const GROUP_LINE_HEIGHT: f32 = 16.0;
/// `.sidebarCategoryTitle { padding: 0.25rem 0.625rem 0.1875rem; margin-bottom: 0.0625rem }`.
const GROUP_PADDING: Padding = Padding {
    top: 4.0,
    right: 10.0,
    bottom: 4.0,
    left: 10.0,
};
/// `.sidebarCategory { margin-bottom: 0.5rem }`.
const GROUP_MARGIN: f32 = 8.0;
/// `.sidebarItem { font-size: 0.8125rem; line-height: 1.125rem; min-height: 2.125rem }`.
const ITEM_SIZE: f32 = 13.0;
const ITEM_LINE_HEIGHT: f32 = 18.0;
const ITEM_HEIGHT: f32 = 34.0;
/// `--settings-sidebar-item-padding-inline: 0.625rem`.
const ITEM_PADDING_X: f32 = 10.0;
/// `--settings-control-radius: 0.5rem`.
const ITEM_RADIUS: f32 = 8.0;
/// `.sidebarNavList { gap: 0.1875rem }`.
const ITEM_GAP: f32 = 3.0;
/// `--settings-sidebar-item-icon-size: 1.25rem`.
const ICON_SIZE: f32 = 20.0;
/// `--settings-sidebar-item-icon-gap: 0.5rem`.
const ICON_GAP: f32 = 8.0;
/// `.externalTabIcon`: 16 px (`ArrowSquareOutIcon size={remFromPx(16)}`), 6 px after the
/// label (`.externalTabLabel { gap: 0.375rem }`).
const TRAILING_SIZE: f32 = 16.0;
const TRAILING_GAP: f32 = 6.0;
/// `.desktopSidebarInner { padding: 1rem 0.75rem 0 }`.
const INNER_PADDING: Padding = Padding {
    top: 16.0,
    right: 12.0,
    bottom: 0.0,
    left: 12.0,
};

/// How a [`row`] is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowLook {
    /// The open tab (`.sidebarItemSelected`).
    pub selected: bool,
    /// A destructive row (`.sidebarItemDanger`): "Delete community", "Delete channel".
    pub danger: bool,
    /// A row that leaves the settings (the community's "Members"): the
    /// `ArrowSquareOutIcon` after the label (`.externalTabIcon`).
    pub external: bool,
}

/// A group of the navigation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavGroup {
    /// The group's heading.
    pub label: &'static str,
    pub items: Vec<NavItem>,
}

/// A tab in the navigation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavItem {
    pub tab: SettingsTab,
    pub label: &'static str,
    /// The open tab.
    pub selected: bool,
}

/// The navigation with `selected` marked: the groups in display order, each with its tabs
/// in display order.
#[must_use]
pub fn model(selected: SettingsTab) -> Vec<NavGroup> {
    GROUPS
        .into_iter()
        .map(|group| NavGroup {
            label: group.label(),
            items: TABS
                .into_iter()
                .filter(|tab| tab.group() == group)
                .map(|tab| NavItem {
                    tab,
                    label: tab.label(),
                    selected: tab == selected,
                })
                .collect(),
        })
        .collect()
}

/// [`model`] with only the tabs `flaxative_core`'s rule lists
/// ([`SettingsTab::listed_with`]): the Billing group where the instance offers premium
/// features (Settings spec §4.3), "Embed debugger" and "Design system" in developer mode
/// (`UserSettingsModal.tsx:51`, `SettingsContextMenu.tsx:93-100`; spec §12). A group left
/// without a tab loses its heading too.
#[must_use]
pub fn model_for(
    selected: SettingsTab,
    premium_features: bool,
    developer_mode: bool,
) -> Vec<NavGroup> {
    let mut groups = model(selected);
    for group in &mut groups {
        group
            .items
            .retain(|item| item.tab.listed_with(premium_features, developer_mode));
    }
    groups.retain(|group| !group.items.is_empty());
    groups
}

/// A tab listed only in developer mode ([`SettingsTab::developer_only`]).
#[must_use]
pub const fn developer_only(tab: SettingsTab) -> bool {
    tab.developer_only()
}

/// Draws the navigation, the settings search's field at its top, empty.
pub fn view<'a>(groups: &[NavGroup]) -> Element<'a, Message> {
    view_with_footer(groups, None)
}

/// Draws the navigation with `footer` under the scrolling list of tabs.
pub fn view_with_footer<'a>(
    groups: &[NavGroup],
    footer: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    view_with_search(groups, &super::search::State::default(), footer)
}

/// Draws the navigation with the settings search's field holding `search`'s query at its top
/// (`DesktopSettingsView.tsx:501-510`), and `footer` under the list. The caller gives the
/// `groups` a search leaves ([`super::search::filter_nav`]); a query with none says "No
/// settings found" in their place.
pub fn view_with_search<'a>(
    groups: &[NavGroup],
    search: &super::search::State,
    footer: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    view_with_account(groups, search, None, footer)
}

/// [`view_with_search`] with `account` named over the search's field: the account the
/// settings are of, when the client has several (multi-instance spec §6.5, plan Task 22),
/// in the groups' heading style. With `None` the column is [`view_with_search`]'s.
pub fn view_with_account<'a>(
    groups: &[NavGroup],
    search: &super::search::State,
    account: Option<&str>,
    footer: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut list = Column::new();
    for nav_group in groups {
        list = list.push(group(
            Some(nav_group.label),
            nav_group.items.iter().map(|nav_item| item(*nav_item)),
        ));
    }
    if groups.is_empty() && search.active() {
        list = list.push(super::search::nav_no_results());
    }
    let field = super::search::field(search);
    let header = match account {
        Some(account) => Column::new()
            .push(account_title(account))
            .push(field)
            .spacing(ITEM_GAP)
            .into(),
        None => field,
    };
    panel(Some(header), list.into(), footer)
}

/// The link and anchor for one rendered settings section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SectionLink {
    pub id: &'static str,
    pub label: &'static str,
}

// The native Themes page has a CSS editor/import section and the same base-theme controls.
pub(super) const CUSTOM_CSS: SectionLink = SectionLink {
    id: "custom-css",
    label: "Custom CSS theme",
};
pub(super) const BASE_THEME: SectionLink = SectionLink {
    id: "base-theme",
    label: "Base theme",
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SectionTree {
    collapsed: Option<SettingsTab>,
    selected: Option<(SettingsTab, &'static str)>,
}

impl SectionTree {
    pub(super) fn sync(&mut self, active: Option<SettingsTab>) {
        if self.collapsed != active {
            self.collapsed = None;
        }
        if self.selected.map(|(tab, _)| tab) != active {
            self.selected = None;
        }
    }

    pub(super) fn toggle(&mut self, tab: SettingsTab) {
        self.collapsed = (self.collapsed != Some(tab)).then_some(tab);
    }

    pub(super) fn select(&mut self, tab: SettingsTab, id: &'static str) {
        self.selected = Some((tab, id));
    }

    fn expanded(&self, tab: SettingsTab) -> bool {
        self.collapsed != Some(tab)
    }
}

/// The account management pages reached through the Account tree. The core tab and search
/// registries stay unchanged: search/deep links can still open these pages directly.
const NESTED_ACCOUNT_TABS: [SettingsTab; 3] = [
    SettingsTab::AuthorizedApps,
    SettingsTab::BlockedUsers,
    SettingsTab::Devices,
];

pub(super) fn account_parent(tab: SettingsTab) -> Option<SettingsTab> {
    NESTED_ACCOUNT_TABS
        .contains(&tab)
        .then_some(SettingsTab::AccountSecurity)
}

/// The desktop dialog's nav, using the same search, metadata, page messages, and shared rows.
pub(super) fn settings_view<'a>(
    groups: &[NavGroup],
    model: &SettingsModel,
    state: &State,
    app: &App,
    images: Option<&Images>,
    footer: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let query = state.search.active();
    let private = flaxative_core::settings::streamer::masks(app).personal_information;
    let profile = app.session.user().map(|user| {
        let (name, face, status) = if private {
            ("Profile", avatar::Source::Placeholder, None)
        } else {
            let face = crate::screens::main::media::user_avatar(app, user.id, None);
            let source = match (&face, images) {
                (flaxative_core::Avatar::Default(index), _) => avatar::Source::Default(*index),
                (_, Some(images)) => {
                    avatar::source(images, &face, false, std::time::Duration::ZERO)
                }
                _ => avatar::Source::Placeholder,
            };
            let name = user
                .global_name
                .as_deref()
                .filter(|name| !name.is_empty())
                .unwrap_or(&user.username);
            let status = flaxative_core::selectors::members::status_of(app, user.id);
            (name, source, Some(status))
        };
        profile_tile(name, face, status, model.tab == SettingsTab::MyProfile)
    });
    let has_profile_tile = profile.is_some();
    let header: Element<'_, Message> = Column::new()
        .push(
            model
                .header
                .as_deref()
                .filter(|_| !private)
                .map(account_title),
        )
        .push(super::search::field(&state.search))
        .push(profile)
        .spacing(ITEM_GAP)
        .into();

    let active = account_parent(model.tab).unwrap_or(model.tab);
    let links: Vec<_> = if model.tab == SettingsTab::Themes && state.custom_theme.is_some() {
        vec![CUSTOM_CSS, BASE_THEME]
    } else {
        model.section_links.iter().flatten().copied().collect()
    };
    let mut list = Column::new();
    for nav_group in groups {
        let mut children = Vec::new();
        for &item in &nav_group.items {
            if !query
                && (account_parent(item.tab).is_some()
                    || (has_profile_tile && item.tab == SettingsTab::MyProfile))
            {
                continue;
            }
            if query {
                children.push(primary_item(item, false, false, false));
                continue;
            }
            let selected = item.tab == active;
            // Inactive tabs can lack a section until the server's data is available.
            let account_group = item.tab == SettingsTab::AccountSecurity && !private;
            let expandable = account_group
                || if selected {
                    item.tab == model.tab && links.len() > 1
                } else {
                    item.tab.sections().len() > 1
                        || matches!(
                            item.tab,
                            SettingsTab::AdvancedSettings | SettingsTab::DesktopSettings
                        )
                };
            let expanded = selected && expandable && state.tree.expanded(model.tab);
            children.push(primary_item(
                NavItem { selected, ..item },
                expandable,
                expanded,
                expandable && item.tab == model.tab,
            ));
            if expanded {
                let mut subitems = Vec::new();
                if item.tab == model.tab {
                    subitems.extend(links.iter().enumerate().map(|(index, link)| {
                        let selected = state
                            .tree
                            .selected
                            .filter(|(tab, _)| *tab == model.tab)
                            .map_or(index == 0, |(_, id)| id == link.id);
                        subitem(
                            link.label,
                            selected,
                            Message::JumpToSection(model.tab, link.id),
                            key_press::id(&format!("settings-section-{}", link.id)),
                        )
                    }));
                }
                if account_group {
                    for tab in NESTED_ACCOUNT_TABS {
                        // Account already shows the same Blocked users controls as its own
                        // section. Don't duplicate the label unless the nested page is active.
                        if tab == SettingsTab::BlockedUsers && model.tab != tab {
                            continue;
                        }
                        subitems.push(subitem(
                            tab.label(),
                            tab == model.tab,
                            Message::SelectTab(tab),
                            key_press::id(&format!("settings-tab-{}", tab.id())),
                        ));
                    }
                }
                children.push(subtree(subitems));
            }
        }
        if !children.is_empty() {
            list = list.push(group(Some(nav_group.label), children));
        }
    }
    if groups.is_empty() && query {
        list = list.push(super::search::nav_no_results());
    }
    panel_contents(Some(header), list.into(), footer).into()
}

fn profile_tile<'a>(
    name: &str,
    face: avatar::Source,
    status: Option<fluxer_proto::UserStatus>,
    selected: bool,
) -> Element<'a, Message> {
    let hint = row_of![
        svg(icons::svg(IconName::PencilSimple))
            .width(12)
            .height(12)
            .style(palette::svg::icon_muted),
        text("Edit your profile")
            .size(12)
            .wrapping(Wrapping::None)
            .style(palette::text::muted),
    ]
    .spacing(4)
    .align_y(Center);
    let words = Column::new()
        .push(
            text(name.to_owned())
                .size(15)
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(Wrapping::None),
        )
        .push(hint)
        .spacing(2)
        .width(Fill);
    let content = row_of![avatar::view(face, 40.0, status), words]
        .width(Fill)
        .spacing(10)
        .align_y(Center);
    let edit = Message::SelectTab(SettingsTab::MyProfile);
    let tile = button(content)
        .width(Fill)
        .padding([6, 8])
        .clip(true)
        .on_press(edit.clone())
        .style(move |theme, status| item_style(theme, status, selected));
    container(key_press::key_press(
        tile,
        edit,
        key_press::id("settings-profile"),
        ITEM_RADIUS,
        true,
    ))
    .padding(Padding {
        bottom: 8.0,
        ..Padding::ZERO
    })
    .into()
}

/// Icons from the bundled set; the original uses Phosphor settings tab icons too.
fn tab_icon(tab: SettingsTab) -> IconName {
    match tab {
        SettingsTab::MyProfile => IconName::User,
        SettingsTab::AccountSecurity => IconName::Shield,
        SettingsTab::Accounts => IconName::Users,
        SettingsTab::PrivacySafety => IconName::EyeSlash,
        SettingsTab::LinkedAccounts => IconName::Link,
        SettingsTab::AuthorizedApps | SettingsTab::Applications => IconName::AppWindow,
        SettingsTab::BlockedUsers => IconName::Prohibit,
        SettingsTab::Devices | SettingsTab::DesktopSettings => IconName::Desktop,
        SettingsTab::Plutonium => IconName::Atom,
        SettingsTab::GiftInventory => IconName::StarFill,
        SettingsTab::Appearance => IconName::ImageSquare,
        SettingsTab::Themes => IconName::ImagesSquare,
        SettingsTab::Notifications => IconName::Bell,
        SettingsTab::ChatSettings => IconName::ChatCircle,
        SettingsTab::VoiceVideo => IconName::Microphone,
        SettingsTab::Accessibility => IconName::UserCircle,
        SettingsTab::Language => IconName::Globe,
        SettingsTab::Keybinds => IconName::ArrowBendUpLeftBold,
        SettingsTab::AdvancedSettings => IconName::Gear,
        SettingsTab::EmbedDebugger => IconName::FileCode,
        SettingsTab::ComponentGallery => IconName::ImageFill,
    }
}

fn primary_item<'a>(
    item: NavItem,
    expandable: bool,
    expanded: bool,
    toggle_on_click: bool,
) -> Element<'a, Message> {
    let action = if toggle_on_click {
        Message::ToggleSections(item.tab)
    } else {
        Message::SelectTab(item.tab)
    };
    // An Account ancestor can be highlighted with a nested page selected. Its title opens
    // Account, rather than sending a collapse action meant for the child.
    let look = RowLook {
        selected: item.selected,
        ..RowLook::default()
    };
    let caret = expandable.then_some(if expanded {
        IconName::CaretDown
    } else {
        IconName::CaretRight
    });
    let body = item_row(
        item.label,
        Some(tab_icon(item.tab)),
        look,
        caret,
        action.clone(),
    );
    key_press::key_press(
        body,
        action,
        key_press::id(&format!("settings-tab-{}", item.tab.id())),
        ITEM_RADIUS,
        true,
    )
}

const SUBITEM_HEIGHT: f32 = 30.0;
const SUBITEM_GAP: f32 = 2.0;
const SUBITEM_RADIUS: f32 = 6.0;

fn subitem<'a>(label: &str, selected: bool, action: Message, key: Id) -> Element<'a, Message> {
    let button = button(
        text(label.to_owned())
            .width(Fill)
            .size(ITEM_SIZE)
            .line_height(Pixels(ITEM_LINE_HEIGHT))
            .wrapping(Wrapping::None)
            .font(if selected {
                FONT_SANS_SEMIBOLD
            } else {
                FONT_SANS_MEDIUM
            }),
    )
    .width(Fill)
    .height(SUBITEM_HEIGHT)
    .padding([4, 8])
    .clip(true)
    .on_press(action.clone())
    .style(move |theme: &Theme, status| {
        let mut style = item_style(theme, status, selected);
        style.border.radius = SUBITEM_RADIUS.into();
        if !selected && status == button::Status::Active {
            style.text_color = theme.colors().text_tertiary;
        }
        style
    });
    key_press::key_press(button, action, key, SUBITEM_RADIUS, true)
}

fn subtree<'a>(rows: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    let height = rows.iter().fold(-SUBITEM_GAP, |height, _| {
        height + SUBITEM_HEIGHT + SUBITEM_GAP
    });
    let line = container(space().width(2).height(height.max(0.0))).style(|theme: &Theme| {
        container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            border: border::rounded(1.0),
            ..container::Style::default()
        }
    });
    container(
        row_of![
            line,
            Column::with_children(rows).spacing(SUBITEM_GAP).width(Fill)
        ]
        .spacing(8),
    )
    .padding(Padding {
        left: 19.0,
        bottom: 4.0,
        ..Padding::ZERO
    })
    .width(Fill)
    .into()
}

pub(super) fn section_id(id: &str) -> Id {
    Id::from(format!("settings-section:{id}"))
}

/// Scroll the existing page scroller to an anchor. The operation reads content rather than
/// viewport coordinates, so it works even after scrolling or changing the zoom.
pub(crate) fn scroll_to_section<M: Send + 'static>(id: &'static str) -> Task<M> {
    let locate = LocateSection {
        anchor: section_id(id),
        page: Id::new(super::search::PAGE_ID),
        content: None,
        section: None,
    };
    iced::advanced::widget::operate(locate).then(|y| {
        iced::widget::operation::scroll_to(
            super::search::PAGE_ID,
            AbsoluteOffset {
                x: None,
                y: Some(y),
            },
        )
    })
}

struct LocateSection {
    anchor: Id,
    page: Id,
    content: Option<Rectangle>,
    section: Option<Rectangle>,
}

impl Operation<f32> for LocateSection {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<f32>)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        _bounds: Rectangle,
        content: Rectangle,
        _translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if id == Some(&self.page) {
            self.content = Some(content);
        }
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&self.anchor)
            && self
                .content
                .is_some_and(|content| content.contains(bounds.center()))
        {
            self.section = Some(bounds);
        }
    }

    fn finish(&self) -> OperationOutcome<f32> {
        match (self.content, self.section) {
            (Some(content), Some(section)) => {
                OperationOutcome::Some((section.y - content.y).max(0.0))
            }
            _ => OperationOutcome::None,
        }
    }
}

/// The space around a [`panel`]'s list under its header (`.desktopSidebarInner` without its
/// top, which is the header's): a list that scrolls itself ([`panel_self_scrolled`]) puts
/// it inside its scrollable.
pub const LIST_PADDING: Padding = Padding {
    top: 0.0,
    ..INNER_PADDING
};

/// [`panel`] for a `list` that is its own scrollable (the Roles tab's list of roles, which
/// scrolls itself while a role is dragged near its edges): `header` above `list`, which
/// fills the rest of the column and puts [`LIST_PADDING`] around its rows itself.
pub fn panel_self_scrolled<'a, M: 'a>(
    header: Element<'a, M>,
    list: Element<'a, M>,
) -> Element<'a, M> {
    container(
        Column::new()
            .push(container(header).padding(INNER_PADDING))
            .push(container(list).width(Fill).height(Fill)),
    )
    .width(WIDTH)
    .height(Fill)
    .style(surface(Part::SettingsSidebar, palette::container::tertiary))
    .into()
}

/// The navigation column (`.desktopSidebar`): `header` above the scrolling `list`, then
/// `footer` under it.
pub fn panel<'a, M: 'a>(
    header: Option<Element<'a, M>>,
    list: Element<'a, M>,
    footer: Option<Element<'a, M>>,
) -> Element<'a, M> {
    container(panel_contents(header, list, footer))
        .width(WIDTH)
        .height(Fill)
        .style(surface(
            Part::SettingsSidebar,
            palette::container::form_surface,
        ))
        .into()
}

/// Nav contents, without the surface and fixed width of the legacy entity panels.
fn panel_contents<'a, M: 'a>(
    header: Option<Element<'a, M>>,
    list: Element<'a, M>,
    footer: Option<Element<'a, M>>,
) -> Column<'a, M, Theme> {
    // `.desktopSidebarInner { padding: 1rem 0.75rem 0 }`: around the header when there is
    // one, else around the list.
    let (header, list_padding) = match header {
        Some(header) => (
            Some(container(header).padding(INNER_PADDING)),
            Padding {
                top: 0.0,
                ..INNER_PADDING
            },
        ),
        None => (None, INNER_PADDING),
    };
    Column::new()
        .push(header)
        .push(
            scrollable(container(list).padding(list_padding))
                .width(Fill)
                .height(Fill),
        )
        .push(footer)
        .width(Fill)
        .height(Fill)
}

/// A group of rows (`.sidebarCategory`): its heading when it has one, then `rows`.
pub fn group<'a, M: 'a>(
    label: Option<&str>,
    rows: impl IntoIterator<Item = Element<'a, M>>,
) -> Element<'a, M> {
    let mut items = Column::new().push(label.map(group_title)).spacing(ITEM_GAP);
    for row in rows {
        items = items.push(row);
    }
    container(items)
        .padding(Padding {
            bottom: GROUP_MARGIN,
            ..Padding::ZERO
        })
        .into()
}

/// `.sidebarCategoryTitle`: small, semibold, uppercase, `--text-tertiary`.
fn group_title<'a, M: 'a>(label: &str) -> Element<'a, M> {
    container(
        text(label.to_uppercase())
            .size(GROUP_SIZE)
            .line_height(Pixels(GROUP_LINE_HEIGHT))
            .font(FONT_SANS_SEMIBOLD)
            .style(palette::text::muted),
    )
    .padding(GROUP_PADDING)
    .into()
}

/// The account named over the search's field: the groups' heading style, as the host or
/// username the rail labels it with (not upper-cased: a host or a username is a name).
fn account_title<'a, M: 'a>(label: &str) -> Element<'a, M> {
    container(
        text(label.to_owned())
            .size(GROUP_SIZE)
            .line_height(Pixels(GROUP_LINE_HEIGHT))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(palette::text::muted),
    )
    .padding(GROUP_PADDING)
    .into()
}

/// `.sidebarItem`: one tab; `.sidebarItemSelected` when it is the open one.
fn item<'a>(item: NavItem) -> Element<'a, Message> {
    row(
        item.label,
        None,
        RowLook {
            selected: item.selected,
            ..RowLook::default()
        },
        Message::SelectTab(item.tab),
    )
}

/// `.sidebarItem`: one row of the navigation, `icon` before its label
/// (`.sidebarItemIcon`), drawn as `look` says; a click sends `on_press`.
pub fn row<'a, M: Clone + 'a>(
    label: &str,
    icon: Option<IconName>,
    look: RowLook,
    on_press: M,
) -> Element<'a, M> {
    item_row(label, icon, look, None, on_press)
}

fn item_row<'a, M: Clone + 'a>(
    label: &str,
    icon: Option<IconName>,
    look: RowLook,
    caret: Option<IconName>,
    on_press: M,
) -> Element<'a, M> {
    let label = text(label.to_owned())
        .size(ITEM_SIZE)
        .line_height(Pixels(ITEM_LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None)
        .align_y(Center)
        .height(Fill);
    let content: Element<'a, M> = if icon.is_none() && !look.external && caret.is_none() {
        label.into()
    } else {
        let glyph = move |name: IconName, size: f32| {
            svg(icons::svg(name))
                .width(size)
                .height(size)
                .style(move |theme: &Theme, status| svg::Style {
                    color: Some(icon_color(theme, status, look)),
                })
        };
        row_of![]
            .push(icon.map(|name| glyph(name, ICON_SIZE)))
            .push(label.width(Fill))
            .push(look.external.then(|| {
                container(
                    svg(icons::svg(IconName::ArrowSquareOutBold))
                        .width(TRAILING_SIZE)
                        .height(TRAILING_SIZE)
                        .style(palette::svg::icon_muted),
                )
                .padding(Padding {
                    left: TRAILING_GAP,
                    ..Padding::ZERO
                })
            }))
            .push(caret.map(|name| glyph(name, 14.0)))
            .spacing(ICON_GAP)
            .align_y(Center)
            .height(Fill)
            .into()
    };
    button(content)
        .width(Fill)
        .height(ITEM_HEIGHT)
        .padding(Padding {
            left: ITEM_PADDING_X,
            right: ITEM_PADDING_X,
            ..Padding::ZERO
        })
        .clip(true)
        .on_press(on_press)
        .style(move |theme: &Theme, status| row_style(theme, status, look))
        .into()
}

/// `--settings-danger-text`: `color-mix(in srgb, var(--status-danger) 78%,
/// var(--text-primary) 22%)`.
fn danger_text(theme: &Theme) -> Color {
    let colors = theme.colors();
    palette::mix(colors.text_primary, colors.status_danger, 78.0)
}

/// `.sidebarItemIcon`: `--text-tertiary`, `--text-primary` when selected or hovered, the
/// danger text on a danger row.
fn icon_color(theme: &Theme, status: svg::Status, look: RowLook) -> Color {
    let colors = theme.colors();
    if look.danger {
        danger_text(theme)
    } else if look.selected || status == svg::Status::Hovered {
        colors.text_primary
    } else {
        colors.text_tertiary
    }
}

fn row_style(theme: &Theme, status: button::Status, look: RowLook) -> button::Style {
    if look.danger {
        let colors = theme.colors();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        return button::Style {
            // `--settings-danger-background`: `color-mix(in srgb, var(--status-danger) 6%,
            // var(--surface-interactive-hover-bg))`.
            background: hovered.then(|| {
                palette::mix(colors.background_modifier_hover, colors.status_danger, 6.0).into()
            }),
            text_color: danger_text(theme),
            border: border::rounded(ITEM_RADIUS),
            ..button::Style::default()
        };
    }
    item_style(theme, status, look.selected)
}

fn item_style(theme: &Theme, status: button::Status, selected: bool) -> button::Style {
    let colors = theme.colors();
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let background = if selected {
        // `--settings-sidebar-selected-background` (`--surface-interactive-selected-bg`).
        Some(colors.background_modifier_selected)
    } else if hovered {
        // `--settings-hover-background` (`--surface-interactive-hover-bg`).
        Some(colors.background_modifier_hover)
    } else {
        None
    };
    button::Style {
        background: background.map(Into::into),
        text_color: if selected || hovered {
            colors.text_primary
        } else {
            colors.text_primary_muted
        },
        border: border::rounded(ITEM_RADIUS),
        ..button::Style::default()
    }
}

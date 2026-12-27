//! The Roles tab's list of roles (Server administration spec §3.4, §8;
//! `GT/GuildRolesTab.tsx`, `GT/guild_roles_tab/{RoleSidebar,RoleItem}.tsx`,
//! `GuildRolesTab.module.css`, `AM/RoleContextMenu.tsx`), drawn in the settings sidebar in
//! place of the tabs (`SettingsSidebar.setOverride(…, {defaultOn: true})`):
//!
//! ```text
//! [ <- Back to settings ]       the shell's way back to the tabs
//! ROLES
//! [ +  Create role      ]
//! (o) Admins          [lock]    the colour dot, the name, a lock on a locked role
//! (o) Moderators      [lock]
//! (o) Helpers                   a drag moves a role (widgets::reorder)
//! (o) @everyone
//! ```
//!
//! What the list holds is the store's ([`RolesModel`]): the roles highest first with their
//! unsaved edits, which ones are locked and which may be dragged. A click selects a role, a
//! drop of a draggable row is a [`RoleMove`] for the store (which refuses what the original
//! refuses), a right press opens the role's menu ([`roles::context_menu`]) at the pointer.
//! "Back to settings" shows the tabs again, with "Back to roles" above them
//! (`DesktopEntitySettingsView.tsx`); that choice and the open menu are this screen's own
//! state ([`State`]).
//!
//! The editor beside the list is [`role_editor`](super::role_editor). Not built here, as the
//! plan leaves them to sub-project 10 (spec §3.1 rows 18–19): the role icon slot and the
//! "Custom hoist order" mode.

use flaxative_core::admin::AdminAction;
use flaxative_core::admin::roles::{
    self, CREATE_ROLE, ROLE_LOCKED, RoleAction, RoleEdit, RoleMove, RoleMoveTarget, RoleRow,
    RolesModel,
};
use flaxative_core::menus::{MenuItemKind, MenuModel, MenuRow};
use flaxative_core::{App, UserAction};
use fluxer_proto::{Permissions, Snowflake};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{button, column, container, row, scrollable, space, svg, text};
use iced::{Center, Color, Fill, Padding, Pixels, Point, border};

use crate::Element;
use crate::screens::main::message_actions::row_input;
use crate::screens::settings::nav;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::context_menu::{self, Item, Menu};
use crate::widgets::reorder::{self, Accepts, Drop, DropTarget};
use crate::widgets::tooltip::tooltip_for;

/// `ROLES_DESCRIPTOR`: the list's title.
pub const ROLES: &str = "Roles";
/// `BACK_TO_SETTINGS_DESCRIPTOR`: above the list, back to the tabs.
pub const BACK_TO_SETTINGS: &str = "Back to settings";
/// `BACK_TO_ROLES_DESCRIPTOR` (`DesktopGuildSettingsView.tsx`): above the tabs while the Roles
/// tab is open, back to the list.
pub const BACK_TO_ROLES: &str = "Back to roles";
/// `DEFAULT_ROLE_COLOR_HEX` (`PermissionComponents.tsx`): the dot of a role without colour.
pub const DEFAULT_ROLE_COLOR: u32 = 0x0099_aab5;

/// `.leftTitle { font-size: 0.75rem; margin-bottom: 0.25rem; color: var(--text-tertiary) }`,
/// padded `6px 8px` (its `letter-spacing: 0.02em`, a quarter of a pixel, is left out: iced
/// text has no letter spacing).
const TITLE_SIZE: f32 = 12.0;
const TITLE_PADDING_Y: f32 = 6.0;
const TITLE_MARGIN: f32 = 4.0;
/// Every block of the list is inset `8px` from the sidebar's list (`.sidebarButtonWrapper
/// { padding: 0 0.5rem 0.5rem }`, the title's `6px 8px`, the blocks under it
/// `padding: 0 8px 8px 8px`), the buttons `gap: 8px`.
const BLOCK_INSET: f32 = 8.0;
const BLOCK_GAP: f32 = 8.0;
/// `Button small`: `height: 2.125rem; padding: 0.375rem 0.625rem`; its icon 1 rem, 0.375 rem
/// from the label (`.iconWrapper`); the label 13 px semibold.
pub(super) const SMALL_HEIGHT: f32 = 34.0;
const SMALL_PADDING_X: f32 = 10.0;
const BUTTON_ICON: f32 = 16.0;
const BUTTON_ICON_GAP: f32 = 6.0;
const BUTTON_LABEL_SIZE: f32 = 13.0;
/// `Button` (not small): `height: 2.25rem`.
const BUTTON_HEIGHT: f32 = 36.0;
/// `.overwriteItem { gap: 0.5rem; border-radius: 0.25rem; padding: 0.375rem 0.5rem }`,
/// `.roleButton { min-height: 2rem }`.
const ROW_GAP: f32 = 8.0;
const ROW_RADIUS: f32 = 4.0;
const ROW_PADDING: Padding = Padding {
    top: 6.0,
    right: 8.0,
    bottom: 6.0,
    left: 8.0,
};
const ROW_HEIGHT: f32 = 32.0;
/// `.roleDot { 0.75rem }`, `.lockIcon { 1rem }`.
const DOT: f32 = 12.0;
const LOCK: f32 = 16.0;
/// `.overwriteName { font-size: 0.875rem; line-height: 1.2 }`.
const NAME_SIZE: f32 = 14.0;
/// The menu rows' icons (`ContextMenuIcons.tsx`).
fn menu_icon(id: &str) -> Option<IconName> {
    match id {
        // `CopyIdIcon`: `SnowflakeIcon` regular.
        "copy-role-id" => Some(IconName::Snowflake),
        // `CopyIcon`: `CopySimpleIcon` fill.
        "duplicate-role" => Some(IconName::CopySimple),
        // `DeleteIcon`: `TrashIcon` fill.
        "delete-role" => Some(IconName::Trash),
        _ => None,
    }
}

/// The list's own state: the open menu and whether the tabs are shown instead.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// The role whose menu is open, and where the pointer opened it (window coordinates).
    pub menu: Option<(Snowflake, Point)>,
    /// "Back to settings" was pressed: the tabs show, with "Back to roles" above them
    /// (`SettingsSidebar.dismissOverride`).
    pub dismissed: bool,
}

/// What the user did in the list or the editor.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// "Back to settings".
    BackToSettings,
    /// "Back to roles".
    BackToRoles,
    /// A row.
    Select(Snowflake),
    /// "Create role".
    Create,
    /// A row dropped somewhere in the list (`None`: a drop that names the list's head,
    /// which is neither draggable nor a target, so never sent).
    Dropped(Option<Drop<Snowflake>>),
    /// A right press on a row, at `Point` in the window.
    OpenMenu(Snowflake, Point),
    /// A click outside the menu.
    CloseMenu,
    /// The menu's hover over its rows (it has no submenu): nothing.
    Submenu,
    /// A row of the menu, by its index among the drawn rows (separators included).
    MenuPick(usize),
    /// The editor's fields.
    Name(String),
    Color(u32),
    Hoist(bool),
    Mentionable(bool),
    /// Include or remove this role from a member-selectable section.
    ToggleSelfAssignable(bool),
    /// Edit the verified advanced section configuration as one staged replacement.
    SelfAssignableSections(Vec<fluxer_proto::models::SelfAssignableRoleSectionUpdate>),
    /// The editor's "Delete role": asks first.
    Delete,
    /// A permission switch of the editor (Server administration 26).
    TogglePermission(Permissions),
    /// The editor's "Clear permissions".
    ClearPermissions,
    /// The editor's permission search.
    SearchPermissions(String),
}

fn role_action(action: RoleAction) -> Vec<UserAction> {
    vec![UserAction::Admin(AdminAction::Role(action))]
}

/// Applies `message` and says what the store has to be told. The editor's fields send
/// nothing for a role the user may not edit.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let model = roles::model(app);
    let editor = model.as_ref().and_then(|model| model.editor.as_ref());
    let editable = editor.filter(|editor| editor.can_edit);
    let edit = |edit: RoleEdit| match editable {
        Some(_) => role_action(RoleAction::Edit(edit)),
        None => Vec::new(),
    };
    match message {
        Message::BackToSettings => {
            state.dismissed = true;
            state.menu = None;
            Vec::new()
        }
        Message::BackToRoles => {
            state.dismissed = false;
            Vec::new()
        }
        Message::Select(role) => role_action(RoleAction::Select(role)),
        Message::Create => match &model {
            Some(model) if model.can_create => role_action(RoleAction::Create),
            _ => Vec::new(),
        },
        Message::Dropped(None) => Vec::new(),
        Message::Dropped(Some(dropped)) => {
            match model.as_ref().and_then(|model| role_move(model, &dropped)) {
                Some(mv) => role_action(RoleAction::Move(mv)),
                None => Vec::new(),
            }
        }
        Message::OpenMenu(role, position) => {
            state.menu = Some((role, position));
            Vec::new()
        }
        Message::CloseMenu => {
            state.menu = None;
            Vec::new()
        }
        Message::Submenu => Vec::new(),
        Message::MenuPick(index) => {
            let Some((role, _)) = state.menu.take() else {
                return Vec::new();
            };
            let menu = roles::context_menu(app, role);
            match menu.flatten().get(index) {
                Some(MenuRow::Item(item)) => match &item.kind {
                    MenuItemKind::Action(action) => vec![action.clone()],
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            }
        }
        Message::Name(name) => {
            if editor.is_some_and(|editor| editor.is_everyone) {
                return Vec::new();
            }
            edit(RoleEdit {
                name: Some(name),
                ..RoleEdit::default()
            })
        }
        Message::Color(color) => edit(RoleEdit {
            color: Some(color),
            ..RoleEdit::default()
        }),
        Message::Hoist(hoist) => edit(RoleEdit {
            hoist: Some(hoist),
            ..RoleEdit::default()
        }),
        Message::Mentionable(mentionable) => edit(RoleEdit {
            mentionable: Some(mentionable),
            ..RoleEdit::default()
        }),
        Message::ToggleSelfAssignable(allow) => {
            if editor.is_some_and(|editor| editor.can_edit_self_assignable) {
                role_action(RoleAction::SetSelfAssignable(allow))
            } else {
                Vec::new()
            }
        }
        Message::SelfAssignableSections(sections) => {
            if editor.is_some_and(|editor| editor.can_edit_self_assignable_sections) {
                role_action(RoleAction::SetSelfAssignableSections(sections))
            } else {
                Vec::new()
            }
        }
        Message::Delete => match editor {
            Some(editor) if editor.can_delete => role_action(RoleAction::Delete {
                role_id: editor.role_id,
                confirmed: false,
            }),
            _ => Vec::new(),
        },
        // Only a switch the store would flip: an editable role, a row that is shown and
        // not disabled.
        Message::TogglePermission(permission) => {
            let switchable = editable.is_some_and(|editor| {
                editor
                    .groups
                    .iter()
                    .flat_map(|group| &group.rows)
                    .any(|row| row.permission == permission && row.disabled.is_none())
            });
            if switchable {
                role_action(RoleAction::TogglePermission(permission))
            } else {
                Vec::new()
            }
        }
        Message::ClearPermissions => match editable {
            Some(_) => role_action(RoleAction::ClearPermissions),
            None => Vec::new(),
        },
        // Searching changes nothing: a locked role's list can be searched too.
        Message::SearchPermissions(query) => match editor {
            Some(_) => role_action(RoleAction::Search(query)),
            None => Vec::new(),
        },
    }
}

/// The store's move for a drop: above the row the gap is above, below the row it is below.
/// Below the last row (@everyone) is nowhere.
fn role_move(model: &RolesModel, dropped: &Drop<Snowflake>) -> Option<RoleMove> {
    if !model
        .list
        .iter()
        .any(|row| row.id == dropped.dragged && row.draggable)
    {
        return None;
    }
    let target = match dropped.target {
        DropTarget::Before(id) => RoleMoveTarget::Above(id),
        DropTarget::After(id) => RoleMoveTarget::Below(id),
        DropTarget::Onto(_) | DropTarget::End => return None,
    };
    Some(RoleMove {
        role: dropped.dragged,
        target,
    })
}

/// Whether the list takes `dragged` at `target` (`RoleReorderStateMachine.ts`
/// `canRoleDropOnTarget` and `getResultBlockedReason`): never below @everyone, never right
/// above a locked role (so never among the locked roles, which are all above the ones the
/// user may drag), never at the list's head. The store checks the move again.
fn can_drop(list: &[RoleRow], target: &DropTarget<Option<Snowflake>>) -> bool {
    let index = |id: &Option<Snowflake>| list.iter().position(|row| Some(row.id) == *id);
    match target {
        DropTarget::Before(id) => index(id).is_some_and(|at| !list[at].locked),
        DropTarget::After(id) => index(id).is_some_and(|at| {
            !list[at].is_everyone && list.get(at + 1).is_none_or(|next| !next.locked)
        }),
        DropTarget::Onto(_) | DropTarget::End => false,
    }
}

/// A drop of the list (whose head is the row `None`) as a drop between roles.
fn role_drop(dropped: Drop<Option<Snowflake>>) -> Option<Drop<Snowflake>> {
    let target = match dropped.target {
        DropTarget::Before(id) => DropTarget::Before(id?),
        DropTarget::After(id) => DropTarget::After(id?),
        DropTarget::Onto(id) => DropTarget::Onto(id?),
        DropTarget::End => DropTarget::End,
    };
    Some(Drop {
        dragged: dropped.dragged?,
        target,
    })
}

/// The sidebar while the Roles tab is open: "Back to settings", the title and "Create role"
/// (the list's head, a row that takes nothing), then the roles. The whole list is the
/// reorder list's scrollable (the shell's `sidebar_override` scrolls itself), as the
/// original's sidebar is one scroller: dragging a role near its top or bottom edge scrolls
/// it (`RoleDragAutoScroll`, `useDragAutoScroll`).
pub fn sidebar<'a>(model: &RolesModel, _state: &State) -> Element<'a, Message> {
    let below = |content: Element<'a, Message>, bottom: f32| {
        container(content).padding(Padding {
            bottom,
            ..Padding::ZERO
        })
    };
    let back = below(
        sidebar_button(
            BACK_TO_SETTINGS,
            Some(IconName::ArrowLeftFill),
            None,
            BUTTON_HEIGHT,
            Some(Message::BackToSettings),
        ),
        BLOCK_GAP,
    );
    let title = container(
        text(ROLES.to_uppercase())
            .size(TITLE_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .padding(Padding {
        top: TITLE_PADDING_Y,
        bottom: TITLE_PADDING_Y + TITLE_MARGIN,
        ..Padding::ZERO
    });
    let create = below(
        sidebar_button(
            CREATE_ROLE,
            Some(IconName::Plus),
            None,
            SMALL_HEIGHT,
            model.can_create.then_some(Message::Create),
        ),
        BLOCK_GAP,
    );
    let head: Element<'a, Message> = column![back, title, create].into();
    let rows: Vec<reorder::Row<'a, Option<Snowflake>, Message>> =
        std::iter::once(reorder::Row::new(None, head))
            .chain(model.list.iter().map(|role| {
                reorder::Row::new(Some(role.id), role_row(role))
                    .draggable(role.draggable)
                    .accepts(Accepts::Gap)
            }))
            .collect();
    let list = model.list.clone();
    let padding = nav::LIST_PADDING;
    reorder::List::new(rows, |dropped| Message::Dropped(role_drop(dropped)))
        .can_drop(move |_, target| can_drop(&list, target))
        .padding(Padding {
            top: padding.top,
            right: padding.right + BLOCK_INSET,
            bottom: padding.bottom + BLOCK_GAP,
            left: padding.left + BLOCK_INSET,
        })
        .into()
}

/// The tabs' column while the Roles tab is open and the list was left: "Back to roles"
/// above `tabs` (the shell's groups and danger row, as the caller draws them), scrolling as
/// the shell's own tabs do.
pub fn dismissed_sidebar<'a, M: Clone + 'a>(tabs: Element<'a, M>, on_back: M) -> Element<'a, M> {
    let content = column![
        container(sidebar_button(
            BACK_TO_ROLES,
            None,
            Some(IconName::ArrowRightFill),
            BUTTON_HEIGHT,
            Some(on_back),
        ))
        .padding(Padding {
            right: BLOCK_INSET,
            bottom: BLOCK_GAP,
            left: BLOCK_INSET,
            top: 0.0,
        }),
        tabs,
    ];
    scrollable(container(content).padding(nav::LIST_PADDING))
        .height(Fill)
        .into()
}

/// A secondary `Button` filling the sidebar's width, `left` or `right` icon beside its
/// centred label; without `on_press` it is disabled.
pub(crate) fn sidebar_button<'a, M: Clone + 'a>(
    label: &str,
    left: Option<IconName>,
    right: Option<IconName>,
    height: f32,
    on_press: Option<M>,
) -> Element<'a, M> {
    let glyph = |name: IconName| {
        svg(icons::svg(name))
            .width(BUTTON_ICON)
            .height(BUTTON_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            })
    };
    let content = row![]
        .push(left.map(glyph))
        .push(
            text(label.to_owned())
                .size(BUTTON_LABEL_SIZE)
                .line_height(Pixels(18.0))
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(Wrapping::None),
        )
        .push(right.map(glyph))
        .spacing(BUTTON_ICON_GAP)
        .align_y(Center);
    button(container(content).center_x(Fill).center_y(Fill))
        .width(Fill)
        .height(height)
        .padding([0.0, SMALL_PADDING_X])
        .on_press_maybe(on_press)
        .style(palette::button::secondary)
        .into()
}

/// `RoleItem`: the colour dot, the name and, on a locked role, the lock with its tooltip;
/// `.overwriteItemSelected` on the selected role. A right press opens its menu.
fn role_row<'a>(role: &RoleRow) -> Element<'a, Message> {
    let selected = role.selected;
    let color = if role.color == 0 {
        DEFAULT_ROLE_COLOR
    } else {
        role.color
    };
    let dot = container(space().width(DOT).height(DOT)).style(move |_: &Theme| container::Style {
        background: Some(rgb(color).into()),
        border: border::rounded(DOT / 2.0),
        ..container::Style::default()
    });
    // `role.name || ' '`.
    let name = if role.name.is_empty() {
        "\u{a0}".to_owned()
    } else {
        role.name.clone()
    };
    let lock: Option<Element<'a, Message>> = role.locked.then(|| {
        tooltip_for(
            svg(icons::svg(IconName::Lock))
                .width(LOCK)
                .height(LOCK)
                .style(move |theme: &Theme, _| svg::Style {
                    // `.overwriteItemSelected .lockIcon { color: inherit }`.
                    color: Some(if selected {
                        theme.colors().brand_primary_fill
                    } else {
                        theme.colors().text_primary_muted
                    }),
                }),
            ROLE_LOCKED,
            Position::Top,
        )
        .into()
    });
    let content = row![
        dot,
        text(name)
            .size(NAME_SIZE)
            .line_height(1.2)
            .wrapping(Wrapping::None)
            .width(Fill),
    ]
    .push(lock)
    .spacing(ROW_GAP)
    .align_y(Center);
    let id = role.id;
    let item = button(container(content).center_y(Fill))
        .width(Fill)
        .height(ROW_HEIGHT)
        .padding(ROW_PADDING)
        .on_press(Message::Select(id))
        .style(move |theme: &Theme, status| row_style(theme, status, selected));
    row_input(
        item.into(),
        move |position| Message::OpenMenu(id, position),
        None,
    )
}

/// `.overwriteItem`: transparent, `--background-modifier-hover` when hovered;
/// `.overwriteItemSelected`: `--brand-primary` with `--brand-primary-fill` text.
pub(crate) fn row_style(theme: &Theme, status: button::Status, selected: bool) -> button::Style {
    let colors = theme.colors();
    let (background, text_color) = if selected {
        (Some(colors.brand_primary), colors.brand_primary_fill)
    } else {
        match status {
            button::Status::Hovered | button::Status::Pressed => {
                (Some(colors.background_modifier_hover), colors.text_primary)
            }
            button::Status::Active | button::Status::Disabled => (None, colors.text_primary),
        }
    };
    button::Style {
        background: background.map(Into::into),
        text_color,
        border: border::rounded(ROW_RADIUS),
        ..button::Style::default()
    }
}

/// `0xRRGGBB` as a colour.
pub(crate) fn rgb(value: u32) -> Color {
    palette::server_color(value)
}

/// The menu's rows for `model`, each picking its index.
fn menu_items<'a>(model: &MenuModel) -> Vec<Item<'a, Message>> {
    model
        .flatten()
        .into_iter()
        .enumerate()
        .map(|(index, row)| match row {
            MenuRow::Separator => Item::Separator,
            MenuRow::Item(item) => Item::Action {
                label: item.label.clone(),
                on_press: Message::MenuPick(index),
                danger: item.danger,
                hint: item.hint.clone(),
                disabled: matches!(item.kind, MenuItemKind::Disabled),
                icon: menu_icon(item.id.as_str()),
            },
        })
        .collect()
}

/// `base` with the open role menu over it (`AM/RoleContextMenu.tsx`): always a stack with
/// `base` first, so opening it leaves the screen's widget state alone.
pub fn menu_over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let Some((role, position)) = state.menu else {
        return iced::widget::stack![base].into();
    };
    let model = roles::context_menu(app, role);
    if model.is_empty() {
        return iced::widget::stack![base].into();
    }
    let items = menu_items(&model)
        .into_iter()
        .map(|item| map_item(item, &wrap))
        .collect();
    let hover = wrap(Message::Submenu);
    context_menu::view(
        base,
        Menu {
            items,
            anchor: position,
            open_submenu: None,
            on_submenu: Box::new(move |_| hover.clone()),
            on_close: wrap(Message::CloseMenu),
        },
    )
}

/// `item` sending `wrap` of its message.
fn map_item<'a, M: 'a>(item: Item<'a, Message>, wrap: &impl Fn(Message) -> M) -> Item<'a, M> {
    match item {
        Item::Action {
            label,
            on_press,
            danger,
            hint,
            disabled,
            icon,
        } => Item::Action {
            label,
            on_press: wrap(on_press),
            danger,
            hint,
            disabled,
            icon,
        },
        // The role menu has only actions and separators.
        Item::Toggle { .. }
        | Item::Check { .. }
        | Item::Submenu { .. }
        | Item::HintedSubmenu { .. }
        | Item::Custom { .. }
        | Item::Wide { .. }
        | Item::Separator => Item::Separator,
    }
}

//! Right-click menus as data (Daily use spec §3.2): every context menu is a [`MenuModel`]
//! built by a pure selector of this module and drawn by `flaxative-ui`'s
//! `widgets::context_menu`. The item lists are tested here, the drawing in the UI.
//!
//! Daily use 11a lands the types, Daily use 11b the builders as stubs that return empty
//! menus (`channel`, `category`, `guild`, `user`, `dm`, `mute::item`); Daily use 12, 17
//! and 18 fill them; Server administration 20 adds the administration rows (spec §3.1
//! rows 36, 59–61, 63–68). Items whose feature is not built are left out,
//! never shown disabled (a row is [`MenuItemKind::Disabled`] only where the original
//! disables it, such as a category's "Mark as read" with nothing unread).

use std::borrow::Cow;

use crate::event::UserAction;

pub mod channel;
pub mod dm;
pub mod guild;
pub mod media;
pub mod mute;
pub mod user;

pub use channel::{can_edit_channel, category, channel, with_shift};
pub use dm::dm;
pub use guild::{channel_list, guild};
pub use media::{media, text_preview};
pub use user::{
    RelationshipButton, RelationshipButtonKind, UserMenuContext, manage_roles,
    self_assignable_roles, profile_more, relationship_button, user,
};

/// A context menu: groups of rows, a separator between two groups
/// (`AM/MenuGroup.tsx:22-23`). Build it with every group the original has, empty ones
/// included, and draw [`MenuModel::flatten`].
#[derive(Clone, Debug, Default)]
pub struct MenuModel {
    pub groups: Vec<Vec<MenuItem>>,
}

impl MenuModel {
    /// The rows to draw, in order: empty groups are dropped, and separators never lead,
    /// trail or follow one another (`ContextMenu.module.css:244-253`).
    #[must_use]
    pub fn flatten(&self) -> Vec<MenuRow<'_>> {
        let mut rows = Vec::new();
        for group in self.groups.iter().filter(|group| !group.is_empty()) {
            if !rows.is_empty() {
                rows.push(MenuRow::Separator);
            }
            rows.extend(group.iter().map(MenuRow::Item));
        }
        rows
    }

    /// Whether the menu has no row at all (then it is not opened).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.groups.iter().all(Vec::is_empty)
    }
}

/// The dedicated Favorites list menu. Its Hide muted channels switch is stored in the
/// account's synced `favorites` preferences, separate from guild sidebar notification prefs.
#[must_use]
pub fn favorites(app: &crate::App) -> MenuModel {
    let Some(prefs) = app
        .user_settings
        .queue
        .prefs()
    else {
        return MenuModel::default();
    };
    let hidden = prefs.favorites.hide_muted_channels;
    MenuModel {
        groups: vec![vec![MenuItem {
            id: "hide-muted-channels".into(),
            label: "Hide muted channels".to_owned(),
            kind: MenuItemKind::Toggle {
                checked: hidden,
                action: crate::UserAction::Settings(
                    crate::settings::SettingsAction::SetFavoriteHideMutedChannels(!hidden),
                ),
            },
            danger: false,
            hint: None,
        }]],
    }
}

/// One row of [`MenuModel::flatten`].
#[derive(Clone, Copy, Debug)]
pub enum MenuRow<'a> {
    Item(&'a MenuItem),
    Separator,
}

/// One row of a menu.
#[derive(Clone, Debug)]
pub struct MenuItem {
    /// Which item this is, for tests and for the UI to find a row (e.g. to give it an icon).
    pub id: MenuItemId,
    /// The original's English label, already filled in ("Mute @ada").
    pub label: String,
    pub kind: MenuItemKind,
    /// Drawn in the danger colour ("Leave community", "Block").
    pub danger: bool,
    /// A line of smaller text under the label ("Muted until …").
    pub hint: Option<String>,
}

impl MenuItem {
    /// A plain row that sends `action` when clicked.
    #[must_use]
    pub fn action(id: impl Into<MenuItemId>, label: impl Into<String>, action: UserAction) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind: MenuItemKind::Action(action),
            danger: false,
            hint: None,
        }
    }

    /// The same row drawn in the danger colour.
    #[must_use]
    pub fn with_danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// The same row with a hint under its label.
    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

/// What a row does.
#[derive(Clone, Debug)]
pub enum MenuItemKind {
    /// Sends the action when clicked.
    Action(UserAction),
    /// A checkbox row ("Hide muted channels"); a click sends `action`, which flips it.
    Toggle { checked: bool, action: UserAction },
    /// A checkbox row drawn faded that does nothing: a role of "Roles ▸" the user may not
    /// give or take (`ManageRolesMenuItem`'s `disabled={!canToggle}` checkbox).
    DisabledToggle { checked: bool },
    /// A row with a caret opening `items`. A click on the row sends `on_press` when there
    /// is one ("Mute channel" mutes until turned back on, `ContextMenu.tsx:485-497`), and
    /// otherwise opens the submenu.
    Submenu {
        items: Vec<MenuItem>,
        on_press: Option<UserAction>,
    },
    /// Drawn faded; does nothing.
    Disabled,
}

/// The identity of a menu row: a short kebab-case name such as `"mark-read"` or
/// `"copy-channel-id"`, chosen by the builder that makes the row.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MenuItemId(pub Cow<'static, str>);

impl MenuItemId {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&'static str> for MenuItemId {
    fn from(id: &'static str) -> Self {
        Self(Cow::Borrowed(id))
    }
}

impl From<String> for MenuItemId {
    fn from(id: String) -> Self {
        Self(Cow::Owned(id))
    }
}

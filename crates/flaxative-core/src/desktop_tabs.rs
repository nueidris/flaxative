//! The machine-wide location-tab state used by the native desktop shell.
//!
//! A tab names an account and a channel. The account continues to own its composer,
//! unread state, and navigation history; a tab is only a saved location in that account.
//! Keeping this model in core lets the native shell persist and restore tabs without
//! duplicating an account's live `App` state.

use fluxer_proto::{ChannelType, Snowflake};

use crate::client::AccountKey;

/// The shipped desktop limit for simultaneously open location tabs.
pub const MAX_DESKTOP_TABS: usize = 9;

/// One saved channel location in the native window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopTab {
    pub id: u64,
    pub account: AccountKey,
    pub channel: Snowflake,
    pub group: Option<u64>,
    pub pinned: bool,
}

/// A named visual grouping of location tabs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopTabGroup {
    pub id: u64,
    pub name: String,
    /// Stable theme-independent color token (for example `blue` or `rose`).
    pub color: String,
    pub collapsed: bool,
}

/// Which half of the native conversation split has input focus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DesktopTabSide {
    #[default]
    Left,
    Right,
}

/// The two existing tab locations shown together. Ratio is the right pane's width in
/// thousandths of the available conversation area, clamped to 200..=800.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesktopTabSplit {
    pub left: u64,
    pub right: u64,
    pub ratio: u16,
}

/// Persistable native location-tab state. `active` is an id rather than an index so that
/// reorder and close operations cannot silently select a different location.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesktopTabs {
    /// Whether the experimental location-tab strip is enabled. Missing values in older
    /// settings files intentionally remain off so adopting the stored tab model does not
    /// change the stable single-pane layout.
    pub enabled: bool,
    pub tabs: Vec<DesktopTab>,
    pub groups: Vec<DesktopTabGroup>,
    pub active: Option<u64>,
    pub next_id: u64,
    /// Saved split relationship; focus is transient like keyboard focus elsewhere.
    pub split: Option<DesktopTabSplit>,
    pub split_focus: DesktopTabSide,
    /// Whether the live split layout is narrow enough to show one pane only. Transient;
    /// the UI reports crossings as the window is resized.
    pub split_is_narrow: bool,
    /// Whether the narrow layout currently hides the left pane.
    pub split_narrow_right: bool,
    /// Transient intent carried between opening the quick switcher and selecting a route.
    pub pending_new_tab: bool,
}

/// Mutations of the machine-wide native tab strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesktopTabAction {
    SetEnabled(bool),
    BeginNew,
    CancelNew,
    OpenCurrent,
    Select(u64),
    /// An ordinary channel-row click in the account already shown, not an expected tab route.
    NavigateOrdinary { account: AccountKey, channel: Snowflake },
    Close(u64),
    Move { id: u64, right: bool },
    CreateGroup,
    ToggleGroup(u64),
    Ungroup(u64),
    CloseGroup(u64),
    TogglePin(u64),
    AssignActive(Option<u64>),
    OpenSplit { left: u64, right: u64 },
    ToggleSplit,
    ExitSplit,
    ReverseSplit,
    FocusSplit(DesktopTabSide),
    SetSplitRatio(u16),
    SetSplitNarrow(bool),
}

/// Conversation types shared by ordinary tab navigation and the reusable split pane.
#[must_use]
pub fn conversation_channel(kind: ChannelType) -> bool {
    matches!(kind,
        ChannelType::GuildText
            | ChannelType::GuildAnnouncement
            | ChannelType::AnnouncementThread
            | ChannelType::PublicThread
            | ChannelType::PrivateThread
            | ChannelType::Dm
            | ChannelType::GroupDm
            | ChannelType::DmPersonalNotes)
}

/// A pure ordinary-navigation decision, before the account's main selection changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OrdinaryRoute {
    SameMain,
    FocusRight,
    UseExisting(u64),
    InsertAdjacent,
    ReplaceActive,
    RefuseCap,
    NoOwnedActive,
}

/// A one-shot, account-scoped window response, not part of the stored tab layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrdinaryRouteNotice {
    FocusComposer,
    CapRefused,
}

impl DesktopTabs {
    /// A structurally valid split that is actually visible in the active strip.
    pub fn shown_split(&self) -> Option<DesktopTabSplit> {
        let split = self.split?;
        (self.enabled && self.active == Some(split.left) && self.same_account(split.left, split.right))
            .then_some(split)
    }

    /// Plan a same-account ordinary channel selection without changing either account or tab.
    /// The caller validates the selected conversation and the existing pair's permissions/type.
    pub(crate) fn plan_ordinary(
        &self,
        account: AccountKey,
        channel: Snowflake,
        valid_pair: bool,
    ) -> OrdinaryRoute {
        // Preserve existing first navigation when the experimental strip was enabled
        // without a selected channel. This is not an account-switch seeding exception.
        if self.tabs.is_empty() && self.active.is_none() {
            return OrdinaryRoute::InsertAdjacent;
        }
        let Some(active) = self.tabs.iter().find(|tab| Some(tab.id) == self.active && tab.account == account) else {
            return OrdinaryRoute::NoOwnedActive;
        };
        if active.channel == channel {
            return OrdinaryRoute::SameMain;
        }
        if valid_pair
            && let Some(split) = self.shown_split()
            && self.tabs.iter().any(|tab| tab.id == split.right && tab.account == account && tab.channel == channel)
        {
            return OrdinaryRoute::FocusRight;
        }
        let destination = |tab: &&DesktopTab| tab.id != active.id && tab.account == account && tab.channel == channel;
        if let Some(holder) = self.tabs.iter().filter(destination).find(|tab| tab.pinned) {
            return OrdinaryRoute::UseExisting(holder.id);
        }
        if active.pinned {
            if let Some(holder) = self.tabs.iter().find(destination) {
                return OrdinaryRoute::UseExisting(holder.id);
            }
            return if self.tabs.len() < MAX_DESKTOP_TABS {
                OrdinaryRoute::InsertAdjacent
            } else {
                OrdinaryRoute::RefuseCap
            };
        }
        OrdinaryRoute::ReplaceActive
    }

    /// An accepted new ordinary main route keeps the active left tab, and resets its pane focus.
    pub(crate) fn replace_ordinary_active(&mut self, account: AccountKey, channel: Snowflake) -> Option<u64> {
        let active = self.tabs.iter().find(|tab| Some(tab.id) == self.active && tab.account == account && !tab.pinned)?;
        let id = active.id;
        self.navigate(account, channel)?;
        self.normalize_split();
        self.select(id);
        Some(id)
    }

    /// Open a location, selecting an existing identical tab instead of duplicating it.
    /// Returns the selected tab id, or `None` when the shipped tab limit is reached.
    pub fn open(&mut self, account: AccountKey, channel: Snowflake) -> Option<u64> {
        if let Some(tab) = self
            .tabs
            .iter()
            .find(|tab| tab.account == account && tab.channel == channel)
        {
            self.active = Some(tab.id);
            return Some(tab.id);
        }
        if self.tabs.len() >= MAX_DESKTOP_TABS {
            return None;
        }
        let id = self.allocate_id();
        self.tabs.push(DesktopTab {
            id,
            account,
            channel,
            group: None,
            pinned: false,
        });
        self.active = Some(id);
        Some(id)
    }

    /// Follow normal channel navigation in the active tab. The explicit new-tab flow is
    /// the only operation that adds a second location; ordinary navigation reuses this tab.
    pub fn navigate(&mut self, account: AccountKey, channel: Snowflake) -> Option<u64> {
        if let Some(active) = self.active
            && let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == active)
        {
            tab.account = account;
            tab.channel = channel;
            return Some(active);
        }
        self.open(account, channel)
    }

    /// Follow channel navigation in the pane that currently has input focus.
    pub fn navigate_focused(&mut self, account: AccountKey, channel: Snowflake) -> Option<u64> {
        if let Some(split) = self.split
            && self.active == Some(split.left)
            && self.split_focus == DesktopTabSide::Right
            && let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == split.right)
        {
            tab.account = account;
            tab.channel = channel;
            let id = tab.id;
            self.normalize_split();
            return Some(id);
        }
        self.navigate(account, channel)
    }

    /// Open a distinct tab at a chosen location, matching the quick-switcher new-tab flow.
    pub fn open_new(&mut self, account: AccountKey, channel: Snowflake) -> Option<u64> {
        if self.tabs.len() >= MAX_DESKTOP_TABS {
            return None;
        }
        let id = self.allocate_id();
        let index = self
            .active
            .and_then(|active| self.tabs.iter().position(|tab| tab.id == active))
            .map_or(self.tabs.len(), |index| index + 1);
        let group = self
            .active
            .and_then(|active| self.tabs.iter().find(|tab| tab.id == active))
            .and_then(|tab| tab.group);
        self.tabs.insert(
            index,
            DesktopTab {
                id,
                account,
                channel,
                group,
                pinned: false,
            },
        );
        self.active = Some(id);
        Some(id)
    }

    /// Close a tab and select its right neighbor, falling back to its left neighbor.
    pub fn close(&mut self, id: u64) -> bool {
        if self.tabs.len() <= 1 {
            return false;
        }
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        if self.tabs[index].pinned {
            return false;
        }
        let was_active = self.active == Some(id);
        self.tabs.remove(index);
        if was_active {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|left| self.tabs.get(left)))
                .map(|tab| tab.id);
        }
        self.normalize_split();
        true
    }

    /// Pin or unpin one location tab.
    pub fn toggle_pin(&mut self, id: u64) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return false;
        };
        tab.pinned = !tab.pinned;
        true
    }

    /// Duplicate the active location immediately after it, as the desktop strip does.
    pub fn duplicate_active(&mut self) -> Option<u64> {
        let source = self.tabs.iter().find(|tab| Some(tab.id) == self.active)?.clone();
        if self.tabs.len() >= MAX_DESKTOP_TABS {
            return None;
        }
        let id = self.allocate_id();
        let index = self.tabs.iter().position(|tab| tab.id == source.id)? + 1;
        self.tabs.insert(
            index,
            DesktopTab {
                id,
                account: source.account,
                channel: source.channel,
                group: source.group,
                pinned: false,
            },
        );
        self.active = Some(id);
        Some(id)
    }

    /// Select a tab that exists.
    pub fn select(&mut self, id: u64) -> bool {
        if let Some(split) = self.split
            && (split.left == id || split.right == id)
        {
            self.active = Some(split.left);
            self.split_focus = if id == split.right {
                DesktopTabSide::Right
            } else {
                DesktopTabSide::Left
            };
            self.split_narrow_right =
                self.split_is_narrow && self.split_focus == DesktopTabSide::Right;
            return true;
        }
        if self.tabs.iter().any(|tab| tab.id == id) {
            self.active = Some(id);
            self.split_focus = DesktopTabSide::Left;
            true
        } else {
            false
        }
    }

    /// Move a tab one slot left or right, constrained to its current group.
    pub fn move_one(&mut self, id: u64, right: bool) -> bool {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return false;
        };
        let neighbor = if right {
            index.checked_add(1)
        } else {
            index.checked_sub(1)
        };
        let Some(neighbor) = neighbor.filter(|next| *next < self.tabs.len()) else {
            return false;
        };
        if self.tabs[index].group != self.tabs[neighbor].group {
            return false;
        }
        self.tabs.swap(index, neighbor);
        true
    }

    /// Remove every tab for an account that was removed from the client.
    pub fn remove_account(&mut self, account: AccountKey) {
        let old_active = self.active;
        self.tabs.retain(|tab| tab.account != account);
        if !self.tabs.iter().any(|tab| Some(tab.id) == old_active) {
            self.active = self.tabs.first().map(|tab| tab.id);
        }
        self.prune_groups();
        self.normalize_split();
        self.pending_new_tab = false;
    }

    /// Open an existing tab beside another one. Both tabs must belong to one account;
    /// official Fluxer split view is scoped to a single logged-in session.
    pub fn open_split(&mut self, left: u64, right: u64) -> bool {
        if left == right || !self.same_account(left, right) {
            return false;
        }
        self.split = Some(DesktopTabSplit {
            left,
            right,
            ratio: 500,
        });
        self.active = Some(left);
        self.split_focus = DesktopTabSide::Right;
        self.split_is_narrow = false;
        self.split_narrow_right = false;
        true
    }

    /// End split view while leaving both location tabs open.
    pub fn exit_split(&mut self) -> bool {
        let changed = self.split.take().is_some();
        self.split_focus = DesktopTabSide::Left;
        self.split_is_narrow = false;
        self.split_narrow_right = false;
        changed
    }

    /// Swap the two tabs and their pane proportions. The pane that was focused remains
    /// focused on its moved side.
    pub fn reverse_split(&mut self) -> bool {
        let Some(split) = self.split else {
            return false;
        };
        if !self.same_account(split.left, split.right) {
            return false;
        }
        self.split = Some(DesktopTabSplit {
            left: split.right,
            right: split.left,
            ratio: 1000 - split.ratio,
        });
        self.active = Some(split.right);
        self.split_focus = match self.split_focus {
            DesktopTabSide::Left => DesktopTabSide::Right,
            DesktopTabSide::Right => DesktopTabSide::Left,
        };
        self.split_narrow_right =
            self.split_is_narrow && self.split_focus == DesktopTabSide::Right;
        true
    }

    /// Set the right pane's fraction in thousandths, respecting upstream's 20–80% range.
    pub fn set_split_ratio(&mut self, ratio: u16) -> bool {
        let Some(split) = self.split.as_mut() else {
            return false;
        };
        let ratio = ratio.clamp(200, 800);
        let changed = split.ratio != ratio;
        split.ratio = ratio;
        changed
    }

    /// The focused split tab, or the active tab outside split view.
    #[must_use]
    pub fn focused_tab(&self) -> Option<u64> {
        match self.split {
            Some(split) if self.active == Some(split.left) && self.split_focus == DesktopTabSide::Right => {
                Some(split.right)
            }
            _ => self.active,
        }
    }

    fn same_account(&self, left: u64, right: u64) -> bool {
        let Some(left) = self.tabs.iter().find(|tab| tab.id == left) else {
            return false;
        };
        let Some(right) = self.tabs.iter().find(|tab| tab.id == right) else {
            return false;
        };
        left.account == right.account && left.channel != right.channel
    }

    fn normalize_split(&mut self) {
        if let Some(split) = self.split {
            if !self.same_account(split.left, split.right) {
                self.split = None;
                self.split_focus = DesktopTabSide::Left;
                self.split_is_narrow = false;
                self.split_narrow_right = false;
            } else if let Some(split) = &mut self.split {
                split.ratio = split.ratio.clamp(200, 800);
            }
        }
    }

    /// Put a tab into a group. `None` removes it from its group.
    pub fn set_group(&mut self, tab: u64, group: Option<u64>) -> bool {
        if group.is_some_and(|id| !self.groups.iter().any(|item| item.id == id)) {
            return false;
        }
        let Some(index) = self.tabs.iter().position(|item| item.id == tab) else {
            return false;
        };
        let mut item = self.tabs.remove(index);
        let old_group = item.group;
        item.group = group;
        // A tab removed from the middle of a group belongs after its remaining tabs.
        let destination = group.or(old_group)
            .and_then(|group| {
                self.tabs
                    .iter()
                    .rposition(|candidate| candidate.group == Some(group))
                    .map(|last| last + 1)
            })
            .unwrap_or(index.min(self.tabs.len()));
        self.tabs.insert(destination, item);
        self.prune_groups();
        true
    }

    /// Remove a group while keeping its tabs open as ungrouped locations.
    pub fn ungroup(&mut self, group: u64) -> bool {
        if !self.groups.iter().any(|item| item.id == group) {
            return false;
        }
        for tab in &mut self.tabs {
            if tab.group == Some(group) {
                tab.group = None;
            }
        }
        self.prune_groups();
        true
    }

    /// A group can close atomically only if it has no pinned tabs and another tab remains.
    pub fn can_close_group(&self, group: u64) -> bool {
        let mut members = self.tabs.iter().filter(|tab| tab.group == Some(group)).peekable();
        members.peek().is_some()
            && members.all(|tab| !tab.pinned)
            && self.tabs.iter().any(|tab| tab.group != Some(group))
    }

    /// Close all unpinned tabs in a group when at least one other tab remains open.
    pub fn close_group(&mut self, group: u64) -> bool {
        if !self.can_close_group(group) {
            return false;
        }
        let Some(index) = self.tabs.iter().position(|tab| tab.group == Some(group)) else {
            return false;
        };
        let was_active = self.active.is_some_and(|active| {
            self.tabs.iter().any(|tab| tab.id == active && tab.group == Some(group))
        });
        self.tabs.retain(|tab| tab.group != Some(group));
        if was_active {
            self.active = self
                .tabs
                .get(index)
                .or_else(|| index.checked_sub(1).and_then(|left| self.tabs.get(left)))
                .map(|tab| tab.id);
        }
        self.prune_groups();
        self.normalize_split();
        true
    }

    /// Add a group with a unique id and a non-empty name.
    pub fn add_group(&mut self, name: String, color: String) -> Option<u64> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let id = self.allocate_id();
        self.groups.push(DesktopTabGroup {
            id,
            name: name.to_owned(),
            color,
            collapsed: false,
        });
        Some(id)
    }

    /// Keep loaded state internally consistent after reading a settings file.
    pub fn normalize(&mut self) {
        let mut ids = std::collections::BTreeSet::new();
        self.tabs.retain(|tab| ids.insert(tab.id));
        self.tabs.truncate(MAX_DESKTOP_TABS);
        for group in &mut self.groups {
            group.name = group.name.trim().to_owned();
            if !matches!(
                group.color.as_str(),
                "grey" | "blue" | "teal" | "green" | "yellow" | "orange" | "red" | "pink" | "purple"
            ) {
                group.color = "grey".to_owned();
            }
        }
        let mut group_ids = std::collections::BTreeSet::new();
        self.groups
            .retain(|group| !group.name.is_empty() && group_ids.insert(group.id));
        for tab in &mut self.tabs {
            if tab.group.is_some_and(|group| !group_ids.contains(&group)) {
                tab.group = None;
            }
        }
        if !self.tabs.iter().any(|tab| Some(tab.id) == self.active) {
            self.active = self.tabs.first().map(|tab| tab.id);
        }
        self.normalize_split();
        if let Some(split) = self.split {
            self.active = Some(split.left);
        }
        let max_id = self
            .tabs
            .iter()
            .map(|tab| tab.id)
            .chain(self.groups.iter().map(|group| group.id))
            .max()
            .unwrap_or(0);
        self.next_id = self.next_id.max(max_id.saturating_add(1));
        self.prune_groups();
    }

    fn allocate_id(&mut self) -> u64 {
        let occupied: std::collections::BTreeSet<_> = self
            .tabs
            .iter()
            .map(|tab| tab.id)
            .chain(self.groups.iter().map(|group| group.id))
            .collect();
        let mut id = self.next_id.max(1);
        while occupied.contains(&id) {
            id = id.wrapping_add(1).max(1);
        }
        self.next_id = id.wrapping_add(1).max(1);
        id
    }

    fn prune_groups(&mut self) {
        self.groups
            .retain(|group| self.tabs.iter().any(|tab| tab.group == Some(group.id)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_strip_is_off_by_default() {
        assert!(!DesktopTabs::default().enabled);
    }

    fn channel(id: u64) -> Snowflake {
        Snowflake::from(id)
    }

    #[test]
    fn opens_deduplicates_caps_and_closes_to_neighbor() {
        let mut tabs = DesktopTabs::default();
        let first = tabs.open(AccountKey::FIRST, channel(10)).unwrap();
        let second = tabs.open(AccountKey::FIRST, channel(11)).unwrap();
        assert_eq!(tabs.open(AccountKey::FIRST, channel(10)), Some(first));
        assert_eq!(tabs.active, Some(first));
        assert!(tabs.close(first));
        assert_eq!(tabs.active, Some(second));
        for channel_id in 12..(12 + MAX_DESKTOP_TABS as u64 - 1) {
            tabs.open(AccountKey::FIRST, channel(channel_id));
        }
        assert_eq!(tabs.tabs.len(), MAX_DESKTOP_TABS);
        assert_eq!(tabs.open(AccountKey::FIRST, channel(999)), None);
    }

    #[test]
    fn account_removal_and_normalization_keep_valid_active_tab_and_groups() {
        let mut tabs = DesktopTabs::default();
        let id = tabs.open(AccountKey::FIRST, channel(10)).unwrap();
        let group = tabs.add_group(" Work ".to_owned(), "blue".to_owned()).unwrap();
        assert!(tabs.set_group(id, Some(group)));
        tabs.active = Some(999);
        tabs.normalize();
        assert_eq!(tabs.active, Some(id));
        assert_eq!(tabs.groups[0].name, "Work");
        tabs.remove_account(AccountKey::FIRST);
        assert!(tabs.tabs.is_empty());
        assert!(tabs.groups.is_empty());
        assert_eq!(tabs.active, None);
    }

    #[test]
    fn reorder_does_not_cross_group_boundary() {
        let mut tabs = DesktopTabs::default();
        let a = tabs.open(AccountKey::FIRST, channel(1)).unwrap();
        let b = tabs.open(AccountKey::FIRST, channel(2)).unwrap();
        let group = tabs.add_group("Group".to_owned(), "blue".to_owned()).unwrap();
        assert!(tabs.set_group(b, Some(group)));
        assert!(!tabs.move_one(a, true));
    }

    #[test]
    fn group_context_actions_ungroup_or_close_without_closing_last_locations() {
        let mut tabs = DesktopTabs::default();
        let first = tabs.open(AccountKey::FIRST, channel(1)).unwrap();
        let second = tabs.open(AccountKey::FIRST, channel(2)).unwrap();
        let third = tabs.open(AccountKey::FIRST, channel(3)).unwrap();
        let group = tabs.add_group("Work".to_owned(), "blue".to_owned()).unwrap();
        assert!(tabs.set_group(first, Some(group)));
        assert!(tabs.set_group(second, Some(group)));
        assert!(tabs.select(first));
        assert!(tabs.close_group(group));
        assert_eq!(tabs.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(), vec![third]);
        assert_eq!(tabs.active, Some(third));
        assert!(tabs.groups.is_empty());

        let group = tabs.add_group("Keep open".to_owned(), "teal".to_owned()).unwrap();
        assert!(tabs.set_group(third, Some(group)));
        assert!(!tabs.close_group(group), "closing the final group would leave no tab");
        assert!(tabs.ungroup(group));
        assert_eq!(tabs.tabs[0].group, None);
        assert!(tabs.groups.is_empty());
    }

    #[test]
    fn ungrouping_middle_tab_keeps_remaining_group_contiguous() {
        let mut tabs = DesktopTabs::default();
        let first = tabs.open(AccountKey::FIRST, channel(1)).unwrap();
        let middle = tabs.open(AccountKey::FIRST, channel(2)).unwrap();
        let last = tabs.open(AccountKey::FIRST, channel(3)).unwrap();
        let outside = tabs.open(AccountKey::FIRST, channel(4)).unwrap();
        let group = tabs.add_group("Work".to_owned(), "blue".to_owned()).unwrap();
        for id in [first, middle, last] {
            assert!(tabs.set_group(id, Some(group)));
        }
        assert!(tabs.set_group(middle, None));
        assert_eq!(tabs.tabs.iter().map(|tab| tab.id).collect::<Vec<_>>(), vec![first, last, middle, outside]);
        assert_eq!(tabs.tabs.iter().map(|tab| tab.group).collect::<Vec<_>>(), vec![Some(group), Some(group), None, None]);
    }

    #[test]
    fn mixed_pinned_group_close_is_atomic() {
        let mut tabs = DesktopTabs::default();
        let first = tabs.open(AccountKey::FIRST, channel(1)).unwrap();
        let second = tabs.open(AccountKey::FIRST, channel(2)).unwrap();
        let outside = tabs.open(AccountKey::FIRST, channel(3)).unwrap();
        let group = tabs.add_group("Work".to_owned(), "blue".to_owned()).unwrap();
        assert!(tabs.set_group(first, Some(group)));
        assert!(tabs.set_group(second, Some(group)));
        assert!(tabs.toggle_pin(second));
        assert!(tabs.select(first));
        let before = tabs.tabs.iter().map(|tab| (tab.id, tab.group, tab.pinned)).collect::<Vec<_>>();
        let groups = tabs.groups.iter().map(|group| group.id).collect::<Vec<_>>();
        let active = tabs.active;
        assert!(!tabs.can_close_group(group));
        assert!(!tabs.close_group(group));
        assert_eq!(tabs.tabs.iter().map(|tab| (tab.id, tab.group, tab.pinned)).collect::<Vec<_>>(), before);
        assert_eq!(tabs.groups.iter().map(|group| group.id).collect::<Vec<_>>(), groups);
        assert_eq!(tabs.active, active);
        assert!(tabs.tabs.iter().any(|tab| tab.id == outside));
    }

    #[test]
    fn new_location_duplicates_active_and_pinned_tab_cannot_close() {
        let mut tabs = DesktopTabs::default();
        let original = tabs.open(AccountKey::FIRST, channel(1)).unwrap();
        let duplicate = tabs.open_new(AccountKey::FIRST, channel(1)).unwrap();
        assert_ne!(original, duplicate);
        assert_eq!(tabs.active, Some(duplicate));
        assert!(tabs.toggle_pin(duplicate));
        assert!(!tabs.close(duplicate));
        assert!(tabs.toggle_pin(duplicate));
        assert!(tabs.close(duplicate));
        assert_eq!(tabs.active, Some(original));
    }

    #[test]
    fn navigation_at_the_tab_limit_follows_the_active_location() {
        let mut tabs = DesktopTabs::default();
        let mut ids = Vec::new();
        for channel_id in 1..=MAX_DESKTOP_TABS as u64 {
            ids.push(tabs.open(AccountKey::FIRST, channel(channel_id)).unwrap());
        }
        let active = tabs.active.unwrap();
        assert_eq!(tabs.navigate(AccountKey::FIRST, channel(99)), Some(active));
        assert_eq!(tabs.tabs.len(), MAX_DESKTOP_TABS);
        assert_eq!(tabs.tabs.last().unwrap().channel, channel(99));
        assert_eq!(tabs.active, Some(active));
    }

    #[test]
    fn ordinary_navigation_reuses_the_active_tab() {
        let mut tabs = DesktopTabs::default();
        let id = tabs.open(AccountKey::FIRST, channel(1)).unwrap();
        assert_eq!(tabs.navigate(AccountKey::FIRST, channel(2)), Some(id));
        assert_eq!(tabs.tabs.len(), 1);
        assert_eq!(tabs.tabs[0].channel, channel(2));
        assert_eq!(tabs.active, Some(id));
    }

    #[test]
    fn ordinary_route_planner_protects_pins_and_scopes_holders_to_the_account() {
        let mut tabs = DesktopTabs::default();
        let key = AccountKey::FIRST;
        let other = AccountKey::from_stored(2).unwrap();
        assert_eq!(tabs.plan_ordinary(key, channel(1), false), OrdinaryRoute::InsertAdjacent);
        let pin = tabs.open(key, channel(1)).unwrap();
        tabs.toggle_pin(pin);
        let foreign = tabs.open(other, channel(2)).unwrap();
        tabs.select(pin);
        assert_eq!(tabs.plan_ordinary(key, channel(1), false), OrdinaryRoute::SameMain);
        assert_eq!(tabs.plan_ordinary(key, channel(2), false), OrdinaryRoute::InsertAdjacent);
        assert_eq!(tabs.plan_ordinary(other, channel(2), false), OrdinaryRoute::NoOwnedActive);
        let local = tabs.open_new(key, channel(2)).unwrap();
        assert_ne!(local, foreign);
        tabs.select(pin);
        assert_eq!(tabs.plan_ordinary(key, channel(2), false), OrdinaryRoute::UseExisting(local));
        tabs.select(local);
        assert_eq!(tabs.plan_ordinary(key, channel(1), false), OrdinaryRoute::UseExisting(pin));
        assert_eq!(tabs.plan_ordinary(key, channel(3), false), OrdinaryRoute::ReplaceActive);
        while tabs.tabs.len() < MAX_DESKTOP_TABS {
            tabs.open_new(key, channel(2)).unwrap();
        }
        tabs.select(pin);
        let before = tabs.clone();
        assert_eq!(tabs.plan_ordinary(key, channel(9), false), OrdinaryRoute::RefuseCap);
        assert_eq!(tabs.plan_ordinary(key, channel(2), false), OrdinaryRoute::UseExisting(local));
        assert_eq!(tabs, before);
    }

    #[test]
    fn ordinary_route_planner_uses_the_visible_right_holder_and_refocuses_new_main() {
        let mut tabs = DesktopTabs::default();
        tabs.enabled = true;
        let key = AccountKey::FIRST;
        let left = tabs.open(key, channel(1)).unwrap();
        let right = tabs.open(key, channel(2)).unwrap();
        tabs.toggle_pin(right);
        tabs.open_split(left, right);
        tabs.split_is_narrow = true;
        tabs.split_narrow_right = true;
        assert_eq!(tabs.plan_ordinary(key, channel(2), true), OrdinaryRoute::FocusRight);
        assert_eq!(tabs.plan_ordinary(key, channel(1), true), OrdinaryRoute::SameMain);
        assert_eq!(tabs.plan_ordinary(key, channel(3), true), OrdinaryRoute::ReplaceActive);
        assert_eq!(tabs.replace_ordinary_active(key, channel(3)), Some(left));
        assert_eq!(tabs.tabs[0].channel, channel(3));
        assert_eq!(tabs.tabs[1].channel, channel(2));
        assert_eq!(tabs.split_focus, DesktopTabSide::Left);
        assert!(!tabs.split_narrow_right);
        assert_eq!(tabs.shown_split().unwrap().right, right);
        tabs.replace_ordinary_active(key, channel(2));
        assert!(tabs.shown_split().is_none());
    }

    #[test]
    fn split_lifecycle_keeps_tabs_and_clamps_ratio() {
        let mut tabs = DesktopTabs::default();
        let left = tabs.open(AccountKey::FIRST, channel(1)).unwrap();
        let right = tabs.open(AccountKey::FIRST, channel(2)).unwrap();
        assert!(tabs.open_split(left, right));
        assert_eq!(tabs.active, Some(left));
        assert_eq!(tabs.focused_tab(), Some(right));
        assert!(tabs.set_split_ratio(900));
        assert_eq!(tabs.split.unwrap().ratio, 800);
        assert!(tabs.reverse_split());
        assert_eq!(tabs.split.unwrap().ratio, 200);
        assert_eq!(tabs.active, Some(right));
        assert!(tabs.exit_split());
        assert_eq!(tabs.tabs.len(), 2);
        assert_eq!(tabs.active, Some(right));
    }

    #[test]
    fn split_rejects_other_accounts_and_close_clears_pair() {
        let mut tabs = DesktopTabs::default();
        let left = tabs.open(AccountKey::FIRST, channel(1)).unwrap();
        let right = tabs.open(AccountKey::FIRST, channel(2)).unwrap();
        let other = tabs.open(AccountKey::from_stored(2).unwrap(), channel(3)).unwrap();
        assert!(!tabs.open_split(left, other));
        assert!(tabs.open_split(left, right));
        assert!(tabs.close(right));
        assert_eq!(tabs.split, None);
        assert_eq!(tabs.active, Some(left));
    }

    #[test]
    fn narrow_visibility_tracks_the_focused_split_tab() {
        let mut tabs = DesktopTabs::default();
        let left = tabs.open(AccountKey::FIRST, channel(1)).unwrap();
        let right = tabs.open(AccountKey::FIRST, channel(2)).unwrap();
        assert!(tabs.open_split(left, right));
        tabs.split_is_narrow = true;
        tabs.split_narrow_right = true;
        assert!(tabs.select(left));
        assert!(!tabs.split_narrow_right);
        assert!(tabs.select(right));
        assert!(tabs.split_narrow_right);
    }
}

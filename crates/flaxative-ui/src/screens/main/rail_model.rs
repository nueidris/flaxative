//! [`RailModel`]: what the guild rail shows, one [`RailGroup`] per account (multi-instance
//! spec §6.1).
//!
//! With one account the rail is that account's alone, as before: [`RailModel::solo`] makes
//! it from the same parts as [`MainModel`](super::MainModel) (`home`, `rail_dms`, `guilds`),
//! with no label and no add button, so the main screen draws exactly what it drew before
//! (multi-instance plan Task 19). [`rail_model`] makes the rail of a whole client: with one
//! account that same group, with several one group per account in rail order, each with its
//! label, and the "Add an account" button under them (plan Task 20).

use flaxative_core::machine::AccountHealth;
use flaxative_core::machine::settings::AccountRecord;
use flaxative_core::selectors::DmRowModel;
use flaxative_core::selectors::accounts::{group_label, home_mentions};
use flaxative_core::{AccountKey, App, ClientSnapshot};

use super::model::rail_parts;
use super::{GuildRailItem, HomeItem};

/// The guild rail: a group per account, in rail order, and whether the "Add an account"
/// button shows under them.
#[derive(Clone, Debug, PartialEq)]
pub struct RailModel {
    pub groups: Vec<RailGroup>,
    pub add_button: bool,
}

/// One account's part of the rail.
#[derive(Clone, Debug, PartialEq)]
pub struct RailGroup {
    pub key: AccountKey,
    /// What the group is called over its first icon, and the longer name its tooltip
    /// shows; `None` with one account, which has no label.
    pub label: Option<(String, Option<String>)>,
    /// The account is the one in front.
    pub front: bool,
    /// Account-synced visibility, default on until a readable snapshot arrives.
    pub show_favorites: bool,
    /// The DM button.
    pub home: HomeItem,
    /// The DMs and group DMs with unread messages, under the DM button.
    pub rail_dms: Vec<DmRowModel>,
    /// The guilds, in display order.
    pub guilds: Vec<GuildRailItem>,
    /// How the account's connection stands (spec §6.4).
    pub health: AccountHealth,
    /// The mentions the DM button carries when the account is not in front
    /// (`flaxative_core::selectors::accounts::home_mentions`).
    pub home_mentions: u32,
    /// The group is collapsed to its label and DM button (#1576): `rail_dms` and `guilds`
    /// are empty, and the DM button carries the badge of all they would show
    /// ([`RailGroup::collapse`]). Never with one account, whose rail has no label.
    pub collapsed: bool,
}

impl RailModel {
    /// The rail of one account, `app`, on its own: one group, in front, no label and no add
    /// button. What [`crate::view`] draws.
    #[must_use]
    pub fn solo(app: &App) -> RailModel {
        let (home, rail_dms, guilds) = rail_parts(app);
        RailModel {
            groups: vec![RailGroup {
                key: AccountKey::FIRST,
                label: None,
                front: true,
                show_favorites: show_favorites(app),
                home,
                rail_dms,
                guilds,
                health: flaxative_core::client::health(app),
                home_mentions: home_mentions(app),
                collapsed: false,
            }],
            add_button: false,
        }
    }

    /// Whether the rail is grouped by account: from two accounts on (spec §6.1). One
    /// account's rail is today's, without label, health mark or add button.
    #[must_use]
    pub fn grouped(&self) -> bool {
        self.groups.len() > 1
    }

    /// The group in front; the first when none is.
    #[must_use]
    pub fn front(&self) -> Option<&RailGroup> {
        self.groups
            .iter()
            .find(|group| group.front)
            .or_else(|| self.groups.first())
    }
}

/// The rail of the client `snapshot` (spec §6.1, plan Task 20).
///
/// - With one account it is [`RailModel::solo`] of that account, under its key: today's rail.
/// - With several, one group per account in rail order. Each group is labelled as the
///   accounts are told apart (`flaxative_core::selectors::accounts::group_label`: the
///   instance's host, or the username when another account is on the same instance) and
///   carries the account's health. The client's own account list
///   ([`Machine::accounts`](flaxative_core::machine::Machine::accounts)) gives both when it
///   lists the account; otherwise they are worked out from the account's store.
/// - Only the front group shows what is selected. A group that is not in front carries its
///   account's total mention count on its home button
///   (`flaxative_core::selectors::accounts::home_mentions`).
/// - A group whose token was rejected has only its home button (spec §6.4).
/// - A group the client's list says is collapsed (#1576) has its label and its home button
///   only, which carries the badge of everything the group hides ([`RailGroup::collapse`]).
/// - The add button ends the rail from two accounts on.
#[must_use]
pub fn rail_model(snapshot: &ClientSnapshot) -> RailModel {
    if let [(key, app)] = snapshot.accounts.as_slice() {
        let mut rail = RailModel::solo(app);
        if let Some(group) = rail.groups.first_mut() {
            group.key = *key;
        }
        return rail;
    }
    let front = snapshot
        .front
        .filter(|front| snapshot.accounts.iter().any(|(key, _)| key == front))
        .or_else(|| snapshot.accounts.first().map(|(key, _)| *key));
    let records = store_records(snapshot);
    let groups = snapshot
        .accounts
        .iter()
        .map(|(key, app)| {
            let brief = snapshot
                .machine
                .accounts
                .iter()
                .find(|brief| brief.key == *key);
            let label = brief.map_or_else(
                || group_label(&records, *key),
                |brief| (brief.label.clone(), brief.tooltip.clone()),
            );
            let health =
                brief.map_or_else(|| flaxative_core::client::health(app), |brief| brief.health);
            let mut group = group(*key, app, Some(*key) == front, label, health);
            // A rejected group is its DM button alone already (spec §6.4): not collapsed.
            if brief.is_some_and(|brief| brief.collapsed) && health != AccountHealth::Rejected {
                group.collapse();
            }
            group
        })
        .collect();
    RailModel {
        groups,
        add_button: true,
    }
}

/// What the accounts are called when the client's list does not name them: from the
/// stores, as the client names an account it has no record of.
fn store_records(snapshot: &ClientSnapshot) -> Vec<AccountRecord> {
    snapshot
        .accounts
        .iter()
        .map(|(key, app)| {
            let user = app.session.user();
            AccountRecord {
                key: *key,
                instance: app.session.instance.clone(),
                user_id: user.map(|user| user.id),
                username: user.map(|user| user.username.clone()),
                avatar: user.and_then(|user| user.avatar.clone()),
                collapsed: false,
            }
        })
        .collect()
}

/// What the rail's group of account `key` is called (spec §6.1), as [`rail_model`] labels
/// it: the client's list first, else worked out from the stores. `None` with fewer than two
/// accounts, whose rail has no label, and for an account the snapshot does not list.
/// Whatever names an account elsewhere in the window (the call panel, the ring; plan Task
/// 30) uses this, so it says what the rail says.
#[must_use]
pub fn account_label(snapshot: &ClientSnapshot, key: AccountKey) -> Option<String> {
    if snapshot.accounts.len() < 2 || !snapshot.accounts.iter().any(|(listed, _)| *listed == key) {
        return None;
    }
    let label = match snapshot
        .machine
        .accounts
        .iter()
        .find(|brief| brief.key == key)
    {
        Some(brief) => brief.label.clone(),
        None => group_label(&store_records(snapshot), key).0,
    };
    Some(label)
}

/// The account's own (not the shared appearance account's) Favorites visibility.
#[must_use]
pub(crate) fn show_favorites(app: &App) -> bool {
    flaxative_core::selectors::settings_pages::accessibility(app).show_favorites
}

/// Account `key`'s group of a grouped rail.
fn group(
    key: AccountKey,
    app: &App,
    front: bool,
    label: (String, Option<String>),
    health: AccountHealth,
) -> RailGroup {
    let (mut home, mut rail_dms, mut guilds) = rail_parts(app);
    let mentions = home_mentions(app);
    if !front {
        // One selection in the window: the front account's.
        home.selected = false;
        for guild in &mut guilds {
            guild.selected = false;
        }
        home.mentions = mentions;
    }
    if health == AccountHealth::Rejected {
        // Signed out remotely: only the home button (spec §6.4).
        rail_dms.clear();
        guilds.clear();
    }
    RailGroup {
        key,
        label: Some(label),
        front,
        show_favorites: show_favorites(app),
        home,
        rail_dms,
        guilds,
        health,
        home_mentions: mentions,
        collapsed: false,
    }
}

impl RailGroup {
    /// Collapses the group (#1576): its unread DMs and its guilds are hidden, and the DM
    /// button takes their badge: the unread pill when any of them (or a DM) is unread, and
    /// the sum of their mention counts. The DM button's own count already holds the DMs'
    /// mentions (the listed DMs' are among them), so only the guilds' are added. A selected
    /// guild's bar goes with it. The DM button never takes a number (unread counts spec §8.4,
    /// §15 D12): what the guilds' count tabs said becomes the plain pill.
    pub fn collapse(&mut self) {
        self.home.unread = self.home.unread
            || self.rail_dms.iter().any(|dm| dm.unread)
            || self.guilds.iter().any(|guild| guild.unread);
        self.home.mentions = self
            .guilds
            .iter()
            .map(|guild| guild.mentions)
            .fold(self.home.mentions, u32::saturating_add);
        self.rail_dms.clear();
        self.guilds.clear();
        self.collapsed = true;
    }
}

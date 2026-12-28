//! Adding, removing, ordering and fronting accounts (multi-instance spec §6.2–§6.5, §10.2;
//! plan Task 16), and who an account is.
//!
//! - [`ClientAction::StartAdding`] makes the account being added with a fresh key, on the
//!   instance given, else the front account's. Its login is today's flow, run on that
//!   account. Once it reaches a user: when that user is signed in already (the same origin
//!   and user id), nothing is added and that account comes to the front; else the account is
//!   appended, saved, connected and brought to the front ([`Client::follow_record`]).
//!   [`ClientAction::CancelAdding`] discards it and stores nothing; its key is burnt.
//! - [`ClientAction::Remove`] signs the account out (the server's logout, the token's
//!   deletion), drops it, saves the list and moves the front to its neighbour; removing the
//!   last one starts adding an account on its instance (the login screen). Storage then
//!   deletes its folder, its cache and its keyring entries.
//! - An account the server deletes (official fluxer #4953) is dropped the same way, but
//!   without the server's logout, its sessions being revoked already: when the deletion asked
//!   for here succeeds, or when its own gateway reports its user's `pending_deletion_at`
//!   ([`Client::confirms_deletion`]). A refused token or a disabled account only signs out.
//! - "Log out" (`UserAction::Logout`, from the user settings, the tray, a keybind, or
//!   [`ClientAction::LogOut`] from the Accounts tab) is the account's own, as in the
//!   one-account build: the server's logout, the token's deletion (storage empties its
//!   cache). The account stays listed, signed out, with its record (its user) and its half
//!   of the settings; it stays where it was (in front, it shows its login screen). Changed
//!   by Charles on 2026-11-25: before, "Log out" of a listed account was a removal (spec
//!   §10.2 as first written).
//! - [`ClientAction::StartOn`] is the command line's instance (`--instance`, #1360): the
//!   account on it comes to the front, else an account is being added there, as
//!   `StartAdding` does; every other account is left as it is, listed and connected.
//! - [`ClientAction::Move`] moves an account one place in the rail and saves the list;
//!   [`ClientAction::BringToFront`] puts it in front and saves the front.
//! - [`ClientAction::SetCollapsed`] collapses or expands an account's rail group (#1576): the
//!   record keeps it and the list is saved; the briefs carry it to the rail. The front does
//!   not move. A client that keeps no records ([`Client::new`]) has nothing to keep it in.
//!   What the user does that takes the front account into a community (a click, a keybind,
//!   the quick switcher, a notification, another account brought to the front) opens that
//!   account's group when it is collapsed, and saves it so, so the selection always shows.
//! - A rejected token, like "Log out", keeps the account and its data. A login on it as its
//!   own user is accepted into it; as another user, or on another instance than its
//!   record's, it is treated as adding (spec §6.4): the attempt moves to a new account, and
//!   the signed-out one stays as it was. A record that never had a user (an upgraded install signed out) is on
//!   whatever instance its login screen is on, and a login there takes it over, its half and
//!   cache included: no record is ever dropped but by the user's own removal (review of
//!   #1408, F1) or by the account's deletion on the server.
//!
//! Identities are compared by origin (scheme, host and port) and user id, never by host
//! alone (spec §11). Two installations under different paths of one origin can therefore not
//! be told apart where accounts, their files and their tokens are kept: a sign-in as a user
//! listed on another path of that origin is refused, and the listed account stays as it was
//! ([`Client::refuse_ambiguous_login`], #29).

use std::sync::Arc;

use fluxer_proto::{GatewayEvent, Snowflake};
use url::{Origin, Url};

use crate::app::{App, CoreConfig, same_installation};
use crate::client::health::listed_health;
use crate::client::{Account, AccountKey, Client, ClientAction};
use crate::desktop_tabs::{DesktopTabAction, DesktopTabSide, OrdinaryRoute, OrdinaryRouteNotice};
use crate::effect::{ApiRequest, Effect};
use crate::event::{ApiResult, CoreEvent, PersistResult, UserAction};
use crate::ids::EffectId;
use crate::machine::settings::{AccountLocal, AccountRecord};
use crate::machine::{AccountBrief, Scope, effect_scope};
use crate::persist::{LocalSettings, PersistOp};
use crate::selectors::accounts::group_label;

/// Effects as [`Client::apply`] returns them.
type Out = Vec<(Option<AccountKey>, Effect)>;

/// Whether `app` has a request to delete the account on its way, other than `refused`.
fn deletion_out(app: &App, refused: Option<EffectId>) -> bool {
    let sudo = &app.admin.sudo;
    // `kept_requests` goes through `sent` in the same order.
    sudo.sent
        .keys()
        .zip(sudo.kept_requests())
        .any(|(id, request)| {
            Some(*id) != refused && matches!(request, ApiRequest::DeleteAccount { .. })
        })
}

impl Client {
    fn desktop_tabs_enabled(&self) -> bool {
        self.machine
            .settings
            .as_ref()
            .is_some_and(|settings| settings.desktop_tabs.enabled)
    }

    /// Makes the selected location visible in the active native tab after the account's
    /// existing reducer has accepted the selection.
    pub(super) fn follow_selected_tab(
        &mut self,
        key: AccountKey,
        channel: Snowflake,
        out: &mut Out,
    ) {
        if self.front != Some(key) || !self.desktop_tabs_enabled()
            || self.expected_tab_route_owner == Some(key)
        {
            return;
        }
        let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() else {
            return;
        };
        let before = settings.desktop_tabs.clone();
        if settings.desktop_tabs.pending_new_tab {
            if settings.desktop_tabs.open_new(key, channel).is_none() {
                settings.desktop_tabs.navigate(key, channel);
            }
            settings.desktop_tabs.pending_new_tab = false;
        } else {
            settings.desktop_tabs.navigate(key, channel);
        }
        if before == settings.desktop_tabs {
            return;
        }
        out.push((None, Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
            settings.clone(),
        )))));
        self.share_machine(None, out);
    }

    /// An ordinary channel-row click, distinct from a tab activation or a generated follow-up.
    /// Only the account already on screen can consume it.
    fn ordinary_tab_route(&mut self, key: AccountKey, channel: Snowflake, out: &mut Out) {
        if self.front != Some(key) || self.adding.is_some() {
            return;
        }
        let Some(account) = self.account(key) else { return; };
        let Some(target) = account.app.channels.by_id.get(&channel) else { return; };
        if account.app.session.user().is_none() || !crate::selectors::sidebar::can_view(&account.app, target) {
            return;
        }
        // The optional strip and explicit pending chooser keep their existing behavior.
        // Other channel types (including voice/stage) retain their own navigation path.
        // A pending chooser started after this row was drawn belongs to that chooser.
        if self.machine.settings.as_ref().is_some_and(|settings| settings.desktop_tabs.pending_new_tab) {
            return;
        }
        if !self.desktop_tabs_enabled()
            || !crate::desktop_tabs::conversation_channel(target.r#type)
        {
            self.route(key, CoreEvent::User(UserAction::SelectChannel(channel)), out);
            return;
        }
        let Some(settings) = self.machine.settings.as_ref() else { return; };
        let valid_pair = settings.desktop_tabs.split.is_some_and(|split|
            self.split_tabs_eligible(split.left, split.right)
                && [split.left, split.right].into_iter().all(|id| {
                    settings.desktop_tabs.tabs.iter().find(|tab| tab.id == id)
                        .filter(|tab| tab.account == key)
                        .and_then(|tab| account.app.channels.by_id.get(&tab.channel))
                        .is_some_and(|c| crate::selectors::sidebar::can_view(&account.app, c))
                }));
        let valid_shown_pair = valid_pair && settings.desktop_tabs.shown_split().is_some_and(|split| {
            settings.desktop_tabs.tabs.iter().find(|tab| tab.id == split.left)
                .is_some_and(|left| account.app.ui.selected_channel == Some(left.channel))
        });
        let plan = settings.desktop_tabs.plan_ordinary(key, channel, valid_shown_pair);
        match plan {
            OrdinaryRoute::NoOwnedActive => {
                // A first account without a saved tab is a separate switch policy, not permission
                // to overwrite a location belonging to another account.
                return;
            }
            OrdinaryRoute::RefuseCap => {
                self.ordinary_route_notice(key, OrdinaryRouteNotice::CapRefused, out);
                return;
            }
            OrdinaryRoute::FocusRight => {
                self.desktop_tab_action(&DesktopTabAction::FocusSplit(DesktopTabSide::Right), out);
                self.ordinary_route_notice(key, OrdinaryRouteNotice::FocusComposer, out);
                return;
            }
            OrdinaryRoute::SameMain if account.app.ui.selected_channel == Some(channel)
                && account.app.ui.selected_guild == target.guild_id => return,
            _ => {}
        }
        // Work out the layout on a clone. Publish it only after the actual account selection
        // succeeds: sharing a new wide/left focus while the old main channel still owns the
        // account could otherwise make a previously hidden channel appear read.
        let before = settings.desktop_tabs.clone();
        let mut tabs = before.clone();
        match plan {
            OrdinaryRoute::UseExisting(id) => {
                // Selecting the right half of an invalid saved pair must not activate an
                // unrelated left route.
                if tabs.split.is_some_and(|pair| pair.left == id || pair.right == id) && !valid_pair {
                    tabs.exit_split();
                }
                tabs.select(id);
            }
            OrdinaryRoute::InsertAdjacent => {
                let Some(id) = tabs.open_new(key, channel) else { return; };
                tabs.select(id);
            }
            OrdinaryRoute::ReplaceActive => {
                if tabs.replace_ordinary_active(key, channel).is_none() { return; }
            }
            OrdinaryRoute::SameMain => {} // reconcile an already-saved location
            _ => return,
        }
        let Some(active) = tabs.tabs.iter().find(|tab| Some(tab.id) == tabs.active && tab.account == key) else { return; };
        let selected = active.channel;
        // An existing right tab of a valid recalled pair can select its left as the main.
        // Resolve that actual selected location in this same account before dispatching.
        let Some(selected_guild) = self.account(key).and_then(|owner|
            owner.app.channels.by_id.get(&selected)
                .filter(|c| crate::selectors::sidebar::can_view(&owner.app, c))
                .map(|c| c.guild_id)) else { return; };
        let previous = self.expected_tab_route_owner.replace(key);
        self.route(key, CoreEvent::User(UserAction::Navigate(crate::event::NavAction::OpenLocation {
            guild: selected_guild,
            channel: selected,
        })), out);
        self.expected_tab_route_owner = previous;
        if self.front != Some(key) || !self.account(key).is_some_and(|owner|
            owner.app.ui.selected_channel == Some(selected) && owner.app.ui.selected_guild == selected_guild)
        {
            return;
        }
        if before != tabs {
            let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() else { return; };
            if settings.desktop_tabs != before { return; }
            settings.desktop_tabs = tabs;
            out.push((None, Effect::Persist(PersistOp::SaveMachineSettings(Box::new(settings.clone())))));
        }
        self.ordinary_route_notice(key, OrdinaryRouteNotice::FocusComposer, out);
    }

    fn ordinary_route_notice(&mut self, key: AccountKey, notice: OrdinaryRouteNotice, out: &mut Out) {
        let ui = &mut Arc::make_mut(&mut self.machine).ui;
        let sequence = ui.ordinary_tab_notice.map_or(1, |(_, sequence, _)| sequence.wrapping_add(1));
        ui.ordinary_tab_notice = Some((key, sequence, notice));
        self.share_machine(None, out);
    }

    pub(super) fn cancel_new_tab(&mut self, key: AccountKey) {
        if self.front == Some(key)
            && let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut()
        {
            settings.desktop_tabs.pending_new_tab = false;
        }
    }

    pub(super) fn activate_account_tab(&mut self, key: AccountKey, out: &mut Out) {
        if !self.desktop_tabs_enabled() {
            return;
        }
        let Some(account) = self.accounts.iter().find(|account| account.key == key) else {
            return;
        };
        let channel = account.app.ui.selected_channel;
        let (selected, changed) = {
            let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() else {
                return;
            };
            let before = settings.desktop_tabs.clone();
            let selected = if settings.desktop_tabs.pending_new_tab {
                channel
                    .and_then(|channel| settings.desktop_tabs.open_new(key, channel).map(|id| (id, channel)))
                    .or_else(|| {
                        settings
                            .desktop_tabs
                            .tabs
                            .iter()
                            .rev()
                            .find(|tab| tab.account == key)
                            .map(|tab| (tab.id, tab.channel))
                    })
            } else {
                settings
                    .desktop_tabs
                    .tabs
                    .iter()
                    .rev()
                    .find(|tab| tab.account == key)
                    .map(|tab| (tab.id, tab.channel))
                    .or_else(|| {
                        channel.and_then(|channel| {
                            settings
                                .desktop_tabs
                                .navigate(key, channel)
                                .map(|id| (id, channel))
                        })
                    })
            };
            settings.desktop_tabs.pending_new_tab = false;
            let Some((id, selected_channel)) = selected else { return };
            settings.desktop_tabs.select(id);
            (Some((id, selected_channel)), (before != settings.desktop_tabs).then(|| settings.clone()))
        };
        let Some((id, channel)) = selected else { return };
        if let Some(settings) = changed {
            out.push((None, Effect::Persist(PersistOp::SaveMachineSettings(Box::new(settings)))));
            self.share_machine(None, out);
        }
        self.route(key, CoreEvent::User(UserAction::SelectChannel(channel)), out);
    }

    /// The account being added, if one is.
    #[must_use]
    pub fn adding(&self) -> Option<&Account> {
        self.adding.as_ref()
    }

    /// The store on screen, if any (see [`Client::shown`]).
    fn shown_app(&self) -> Option<Arc<App>> {
        self.adding
            .as_ref()
            .or_else(|| {
                self.front
                    .and_then(|front| self.accounts.iter().find(|account| account.key == front))
            })
            .or_else(|| self.accounts.first())
            .map(|account| Arc::clone(&account.app))
    }

    /// What is done to the accounts themselves.
    pub(super) fn act(&mut self, action: &ClientAction) -> Out {
        let mut out = Vec::new();
        match action {
            ClientAction::DesktopTab(action) => self.desktop_tab_action(action, &mut out),
            ClientAction::BringToFront(key) => {
                self.bring_to_front(*key, &mut out);
                self.activate_account_tab(*key, &mut out);
            }
            ClientAction::StartAdding { instance } => {
                let instance = instance.clone().unwrap_or_else(|| self.adding_instance());
                self.start_adding(instance, &mut out);
            }
            ClientAction::StartOn { instance } => self.start_on(instance.clone(), &mut out),
            ClientAction::CancelAdding => self.cancel_adding(&mut out),
            ClientAction::Remove(key) => self.remove(*key, &mut out),
            ClientAction::LogOut(key) => {
                // The account's own "Log out", as the user settings' of the account in
                // front: through the same path as any event of the account.
                if self.accounts.iter().any(|account| account.key == *key) {
                    self.account_event(*key, CoreEvent::User(UserAction::Logout), &mut out);
                }
            }
            ClientAction::Move { key, up } => self.move_account(*key, *up, &mut out),
            ClientAction::SetCollapsed { key, collapsed } => {
                self.set_collapsed(*key, *collapsed, &mut out);
            }
            ClientAction::NotificationClicked {
                key,
                channel_id,
                message_id,
                scope,
            } => self.notification_clicked(*key, *channel_id, *message_id, *scope, &mut out),
        }
        out
    }

    /// Applies a native tab-strip action, saves the machine settings, and routes selected
    /// locations through the account's existing channel-selection reducer.
    pub(super) fn desktop_tab_action(&mut self, action: &DesktopTabAction, out: &mut Out) {
        let mut selected = None;
        let mut begin_new = false;
        let before = self.machine.settings.as_ref().map(|settings| settings.desktop_tabs.clone());
        match action {
            DesktopTabAction::NavigateOrdinary { account, channel } => {
                self.ordinary_tab_route(*account, *channel, out);
                return;
            }
            DesktopTabAction::SetEnabled(enabled) => {
                let current = self.front.and_then(|key| {
                    self.account(key).and_then(|account| account.app.ui.selected_channel.map(|channel| (key, channel)))
                });
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                    settings.desktop_tabs.enabled = *enabled;
                    if !enabled {
                        settings.desktop_tabs.pending_new_tab = false;
                    } else if settings.desktop_tabs.tabs.is_empty()
                        && let Some((key, channel)) = current
                    {
                        settings.desktop_tabs.open(key, channel);
                    }
                }
            }
            DesktopTabAction::BeginNew => {
                if !self.desktop_tabs_enabled() { return; }
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                    begin_new = settings.desktop_tabs.tabs.len() < crate::desktop_tabs::MAX_DESKTOP_TABS;
                    settings.desktop_tabs.pending_new_tab = begin_new;
                }
            }
            DesktopTabAction::CancelNew => {
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                    settings.desktop_tabs.pending_new_tab = false;
                }
            }
            DesktopTabAction::OpenCurrent => {
                if !self.desktop_tabs_enabled() { return; }
                let Some(key) = self.front else { return };
                let Some(account) = self.accounts.iter().find(|account| account.key == key) else {
                    return;
                };
                let Some(channel) = account.app.ui.selected_channel else { return };
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                    settings.desktop_tabs.duplicate_active();
                    if settings.desktop_tabs.active.is_none() {
                        settings.desktop_tabs.open(key, channel);
                    }
                }
            }
            DesktopTabAction::Select(id) => {
                if !self.desktop_tabs_enabled() { return; }
                let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() else { return };
                let Some(tab) = settings.desktop_tabs.tabs.iter().find(|tab| tab.id == *id).cloned() else {
                    return;
                };
                settings.desktop_tabs.select(*id);
                let location = settings
                    .desktop_tabs
                    .active
                    .and_then(|active| settings.desktop_tabs.tabs.iter().find(|tab| tab.id == active))
                    .unwrap_or(&tab);
                selected = Some((location.account, location.channel, location.id));
            }
            DesktopTabAction::Close(id) => {
                if !self.desktop_tabs_enabled() { return; }
                let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() else { return };
                if settings.desktop_tabs.close(*id) {
                    selected = settings
                        .desktop_tabs
                        .active
                        .and_then(|active| settings.desktop_tabs.tabs.iter().find(|tab| tab.id == active))
                        .map(|tab| (tab.account, tab.channel, tab.id));
                }
            }
            DesktopTabAction::Move { id, right } => {
                if !self.desktop_tabs_enabled() { return; }
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                    settings.desktop_tabs.move_one(*id, *right);
                }
            }
            DesktopTabAction::CreateGroup => {
                if !self.desktop_tabs_enabled() { return; }
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                    let number = settings.desktop_tabs.groups.len() + 1;
                    if let Some(group) = settings
                        .desktop_tabs
                        .add_group(format!("Group {number}"), "blue".to_owned())
                    {
                        if let Some(active) = settings.desktop_tabs.active {
                            settings.desktop_tabs.set_group(active, Some(group));
                        }
                    }
                }
            }
            DesktopTabAction::ToggleGroup(id) => {
                if !self.desktop_tabs_enabled() { return; }
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut()
                    && let Some(group) = settings.desktop_tabs.groups.iter_mut().find(|group| group.id == *id)
                {
                    group.collapsed = !group.collapsed;
                }
            }
            DesktopTabAction::Ungroup(id) => {
                if !self.desktop_tabs_enabled() { return; }
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                    settings.desktop_tabs.ungroup(*id);
                }
            }
            DesktopTabAction::CloseGroup(id) => {
                if !self.desktop_tabs_enabled() { return; }
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut()
                    && settings.desktop_tabs.close_group(*id)
                {
                    selected = settings
                        .desktop_tabs
                        .active
                        .and_then(|active| settings.desktop_tabs.tabs.iter().find(|tab| tab.id == active))
                        .map(|tab| (tab.account, tab.channel, tab.id));
                }
            }
            DesktopTabAction::TogglePin(id) => {
                if !self.desktop_tabs_enabled() { return; }
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                    settings.desktop_tabs.toggle_pin(*id);
                }
            }
            DesktopTabAction::AssignActive(group) => {
                if !self.desktop_tabs_enabled() { return; }
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut()
                    && let Some(active) = settings.desktop_tabs.active
                {
                    settings.desktop_tabs.set_group(active, *group);
                }
            }
            DesktopTabAction::OpenSplit { left, right } => {
                if !self.desktop_tabs_enabled() { return; }
                let initially_narrow = self.split_initially_narrow();
                if self.split_tabs_eligible(*left, *right)
                    && let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut()
                    && settings.desktop_tabs.open_split(*left, *right)
                    && let Some(tab) = settings.desktop_tabs.tabs.iter().find(|tab| tab.id == *left)
                {
                    settings.desktop_tabs.split_is_narrow = initially_narrow;
                    settings.desktop_tabs.split_narrow_right = initially_narrow;
                    selected = Some((tab.account, tab.channel, *left));
                }
            }
            DesktopTabAction::ToggleSplit => {
                if !self.desktop_tabs_enabled() { return; }
                let initially_narrow = self.split_initially_narrow();
                let Some(settings) = self.machine.settings.as_ref() else { return };
                if settings.desktop_tabs.split.is_some()
                    && settings.desktop_tabs.active == settings.desktop_tabs.split.map(|split| split.left)
                {
                    if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                        settings.desktop_tabs.exit_split();
                    }
                } else if let Some((left, right)) = self.split_partner() {
                    let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() else { return };
                    if settings.desktop_tabs.open_split(left, right) {
                        settings.desktop_tabs.split_is_narrow = initially_narrow;
                        settings.desktop_tabs.split_narrow_right = initially_narrow;
                        if let Some(tab) = settings.desktop_tabs.tabs.iter().find(|tab| tab.id == left) {
                            selected = Some((tab.account, tab.channel, left));
                        }
                    }
                }
            }
            DesktopTabAction::ExitSplit => {
                if !self.desktop_tabs_enabled() { return; }
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                    settings.desktop_tabs.exit_split();
                }
            }
            DesktopTabAction::ReverseSplit => {
                if !self.desktop_tabs_enabled() { return; }
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut()
                    && settings.desktop_tabs.reverse_split()
                    && let Some(split) = settings.desktop_tabs.split
                    && let Some(tab) = settings.desktop_tabs.tabs.iter().find(|tab| tab.id == split.left)
                {
                    selected = Some((tab.account, tab.channel, split.left));
                }
            }
            DesktopTabAction::FocusSplit(side) => {
                if !self.desktop_tabs_enabled() { return; }
                let read_target = if *side == DesktopTabSide::Right {
                    self.machine.settings.as_ref().and_then(|settings| {
                        let split = settings.desktop_tabs.split?;
                        let tab = settings
                            .desktop_tabs
                            .tabs
                            .iter()
                            .find(|tab| tab.id == split.right)?;
                        let account = self.accounts.iter().find(|account| account.key == tab.account)?;
                        let at_bottom = account
                            .app
                            .chat
                            .nav
                            .at_bottom
                            .get(&tab.channel)
                            == Some(&true);
                        let at_present = account
                            .app
                            .messages
                            .by_channel
                            .get(&tab.channel)
                            .is_some_and(|history| {
                                history.is_loaded()
                                    && !history.away_from_present
                                    && history.loading_around.is_none()
                            });
                        (at_bottom
                            && at_present
                            && crate::read_state::unread(&account.app, tab.channel))
                            .then_some((tab.account, tab.channel))
                    })
                } else {
                    None
                };
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                    settings.desktop_tabs.split_focus = *side;
                    settings.desktop_tabs.split_narrow_right = settings.desktop_tabs.split_is_narrow
                        && *side == DesktopTabSide::Right;
                }
                if let Some((key, channel)) = read_target {
                    self.route(key, CoreEvent::User(UserAction::MarkRead(channel)), out);
                }
            }
            DesktopTabAction::SetSplitRatio(ratio) => {
                if !self.desktop_tabs_enabled() { return; }
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
                    settings.desktop_tabs.set_split_ratio(*ratio);
                }
            }
            DesktopTabAction::SetSplitNarrow(narrow) => {
                if !self.desktop_tabs_enabled() { return; }
                if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut()
                    && settings.desktop_tabs.split.is_some()
                {
                    settings.desktop_tabs.split_is_narrow = *narrow;
                    settings.desktop_tabs.split_narrow_right = *narrow
                        && settings.desktop_tabs.split_focus == DesktopTabSide::Right;
                }
            }
        }
        if let (Some(before), Some(settings)) = (before, self.machine.settings.as_ref())
            && before != settings.desktop_tabs
        {
            out.push((None, Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
                settings.clone(),
            )))));
        }
        self.share_machine(None, out);
        if let Some((key, channel, _)) = selected {
            if self.accounts.iter().any(|account| account.key == key) {
                self.bring_to_front(key, out);
                self.route(key, CoreEvent::User(UserAction::SelectChannel(channel)), out);
            }
        }
        if begin_new
            && let Some(key) = self.front
        {
            self.route(
                key,
                CoreEvent::User(UserAction::Switcher(crate::SwitcherAction::Open)),
                out,
            );
        }
    }

    fn split_tabs_eligible(&self, left: u64, right: u64) -> bool {
        let Some(settings) = self.machine.settings.as_ref() else {
            return false;
        };
        let (Some(left), Some(right)) = (
            settings.desktop_tabs.tabs.iter().find(|tab| tab.id == left),
            settings.desktop_tabs.tabs.iter().find(|tab| tab.id == right),
        ) else {
            return false;
        };
        if left.account != right.account || left.channel == right.channel {
            return false;
        }
        let Some(account) = self.account(left.account) else {
            return false;
        };
        [left.channel, right.channel].into_iter().all(|channel_id| {
            account.app.channels.by_id.get(&channel_id).is_some_and(|channel| {
                crate::desktop_tabs::conversation_channel(channel.r#type)
            })
        })
    }

    fn split_partner(&self) -> Option<(u64, u64)> {
        let settings = self.machine.settings.as_ref()?;
        let active = settings.desktop_tabs.active?;
        let index = settings.desktop_tabs.tabs.iter().position(|tab| tab.id == active)?;
        settings
            .desktop_tabs
            .tabs
            .iter()
            .skip(index + 1)
            .chain(settings.desktop_tabs.tabs[..index].iter().rev())
            .find(|tab| self.split_tabs_eligible(active, tab.id))
            .map(|tab| (active, tab.id))
    }

    fn split_initially_narrow(&self) -> bool {
        self.machine.settings.as_ref().is_some_and(|settings| {
            settings
                .window
                .w
                .saturating_sub(u32::from(settings.sidebar_width))
                .saturating_sub(120)
                < 560
        })
    }

    /// The instance an account being added starts on when nothing names one: the front
    /// account's, else the one last signed out of, else the client's start one (the command
    /// line's; none named without it, #1556, and the login screen asks for one).
    fn adding_instance(&self) -> Url {
        self.front
            .and_then(|front| self.accounts.iter().find(|account| account.key == front))
            .or_else(|| self.accounts.first())
            .map(|account| account.app.session.instance.clone())
            .or_else(|| {
                self.stored
                    .as_ref()
                    .and_then(|stored| stored.last_instance.clone())
            })
            .unwrap_or_else(|| self.default_instance.clone())
    }

    /// Puts listed account `key` in front and saves the front; nothing for an account the
    /// client does not list or the one in front already.
    pub(super) fn bring_to_front(&mut self, key: AccountKey, out: &mut Out) {
        if self.front == Some(key) || !self.accounts.iter().any(|a| a.key == key) {
            return;
        }
        self.leave_front_voice_note(out);
        self.front = Some(key);
        Arc::make_mut(&mut self.machine).front = Some(key);
        self.share_machine(None, out);
        self.save_accounts(out);
    }

    /// The account in front is about to leave the window (another account, or the
    /// add-account screen, is shown): a voice message it records is discarded and its modal
    /// closed (voice messages spec §5.7 "session switch", review finding 1), through its own
    /// reducers so that the one-recorder rule and the call's hold are released on the
    /// machine.
    fn leave_front_voice_note(&mut self, out: &mut Out) {
        let Some(front) = self.front else {
            return;
        };
        let recording = self
            .accounts
            .iter()
            .any(|account| account.key == front && account.app.chat.voice_note.busy());
        if recording {
            out.extend(self.apply(crate::client::ClientEvent::Account(
                front,
                CoreEvent::User(UserAction::VoiceNote(
                    crate::chat::voice_note::VoiceNoteAction::LeaveFront,
                )),
            )));
        }
    }

    /// Starts adding an account on `instance` under a fresh key; one being added already is
    /// discarded (its key is burnt), unless it shows a new recovery key, which nothing may
    /// discard before its "Done" (#1350, review of #1468 S1): then nothing starts and this
    /// returns false.
    pub(super) fn start_adding(&mut self, instance: Url, out: &mut Out) -> bool {
        if self.adding_shows_new_kit() {
            tracing::info!("an account being added shows its new recovery key; it is kept");
            return false;
        }
        if let Some(adding) = self.adding.as_ref().map(|adding| adding.key) {
            self.withdraw_browser(adding, out);
        }
        if let Some(discarded) = self.adding.take() {
            tracing::debug!(account = %discarded.key, "the account being added is discarded");
        }
        // The add-account screen takes the window: the front account's recording goes.
        self.leave_front_voice_note(out);
        let key = self.take_key();
        let source = self.shown_app();
        let app = self.fresh_app(key, instance, source.as_deref(), out);
        tracing::info!(account = %key, "adding an account");
        self.adding = Some(Account { key, app });
        true
    }

    /// Whether account `key` waits for the browser with a code.
    pub(super) fn browser_waiting(&self, key: AccountKey) -> bool {
        self.accounts
            .iter()
            .chain(self.adding.as_ref())
            .any(|account| account.key == key && account.app.session.browser.is_waiting())
    }

    /// Once account `key`'s browser sign-in is accepted: every other account's is cancelled,
    /// its code withdrawn and its form saying why, so the client polls for one at a time,
    /// well under the server's 60 status polls a minute per address (#1534).
    pub(super) fn one_browser_sign_in(&mut self, key: AccountKey, out: &mut Out) {
        let others: Vec<AccountKey> = self
            .accounts
            .iter()
            .chain(self.adding.as_ref())
            .filter(|account| account.key != key)
            .map(|account| account.key)
            .collect();
        for other in others {
            self.end_browser(other, true, out);
        }
    }

    /// Before account `key` is dropped: a browser sign-in it waits for is cancelled, which
    /// withdraws its code on the server (#1534), so no browser can still approve it. The
    /// effects go out under its key, whose link sends them before it stops.
    pub(super) fn withdraw_browser(&mut self, key: AccountKey, out: &mut Out) {
        self.end_browser(key, false, out);
    }

    /// Ends account `key`'s browser sign-in, whether it waits, confirms its web app or still
    /// discovers its instance for it; `superseded` says why on its form.
    fn end_browser(&mut self, key: AccountKey, superseded: bool, out: &mut Out) {
        let busy = self
            .accounts
            .iter()
            .chain(self.adding.as_ref())
            .any(|account| {
                let session = &account.app.session;
                account.key == key
                    && (matches!(session.auth, crate::session::Auth::Browser)
                        || (matches!(session.auth, crate::session::Auth::Discovering)
                            && session.browser.pending_start
                            && !session.is_restoring()))
            });
        if busy {
            let action = if superseded {
                crate::browser_signin::BrowserAction::Superseded
            } else {
                crate::browser_signin::BrowserAction::Cancel
            };
            self.deliver(key, CoreEvent::User(UserAction::BrowserSignIn(action)), out);
        }
    }

    /// Whether the account being added shows a new recovery key (#1350): it is kept until its
    /// "Done", whatever would discard it.
    pub(super) fn adding_shows_new_kit(&self) -> bool {
        self.adding
            .as_ref()
            .is_some_and(|adding| adding.app.session.recovery.new_kit.is_some())
    }

    /// The command line's instance (#1360; spec §6.3, §6.4, §10): the account on its origin
    /// comes to the front (the front one when it is on it, else the first in rail order),
    /// giving up an account being added; with none, an account is being added on it (one
    /// being added there already is kept), and the front account stays behind it. Every
    /// other account stays listed and connected; no record, token or file of one changes.
    fn start_on(&mut self, instance: Url, out: &mut Out) {
        let origin = instance.origin();
        let on = |account: &Account| account.app.session.instance.origin() == origin;
        let target = self
            .front
            .and_then(|front| self.accounts.iter().find(|account| account.key == front))
            .filter(|account| on(account))
            .or_else(|| self.accounts.iter().find(|account| on(account)))
            .map(|account| account.key);
        if let Some(key) = target {
            tracing::info!(account = %key, "the command line's instance: its account comes to the front");
            self.cancel_adding(out);
            self.bring_to_front(key, out);
            return;
        }
        if self.adding.as_ref().is_some_and(on) {
            return;
        }
        // The front account is only a login screen (an upgraded install that was signed out:
        // its record names no user and it has no token): the instance is picked on it, as on
        // that login screen, which is what the one-account build did. Its record and its data
        // (its half, its cache) go with it: a login on whatever instance that screen is on
        // then takes the record over (review of #1408, F1).
        if self.adding.is_none()
            && let Some(key) = self.empty_front()
        {
            tracing::info!(account = %key, "the command line's instance is picked on the login screen");
            // Its record follows ([`Client::follow_unnamed_record`]).
            self.deliver(key, CoreEvent::User(UserAction::SetInstance(instance)), out);
            return;
        }
        tracing::info!("the command line's instance has no account: adding one there");
        self.start_adding(instance, out);
    }

    /// The front account (else the first) when it is only a login screen: logged out, no
    /// token (and its keyring read did not fail, review of #1408 F4), and a record that names
    /// no user.
    fn empty_front(&self) -> Option<AccountKey> {
        let stored = self.stored.as_ref()?;
        let account = self
            .front
            .and_then(|front| self.accounts.iter().find(|account| account.key == front))
            .or_else(|| self.accounts.first())?;
        let session = &account.app.session;
        let unnamed = stored
            .accounts
            .iter()
            .any(|record| record.key == account.key && record.user_id.is_none());
        (unnamed
            && !self.token_unreadable.contains(&account.key)
            && session.token().is_none()
            && session.user().is_none()
            && matches!(session.auth, crate::session::Auth::LoggedOut { .. }))
        .then_some(account.key)
    }

    /// Back out of adding: the account being added is discarded and nothing is stored. With
    /// no account listed there is nothing to go back to: the login screen stays.
    pub(super) fn cancel_adding(&mut self, out: &mut Out) {
        if self.accounts.is_empty() {
            tracing::debug!("cancel adding: no account to go back to");
            return;
        }
        if self.adding_shows_new_kit() {
            tracing::info!("an account being added shows its new recovery key; it is kept");
            return;
        }
        if let Some(adding) = self.adding.as_ref().map(|adding| adding.key) {
            self.withdraw_browser(adding, out);
        }
        if let Some(discarded) = self.adding.take() {
            tracing::info!(account = %discarded.key, "adding an account cancelled");
        }
    }

    /// Signs account `key` out and forgets it (spec §10.2): the server's logout and the
    /// token's deletion come first, under its key; then it leaves the client and the list,
    /// which is saved, and the front moves to its neighbour. The last one gone, an account
    /// is being added on its instance. Removing the account being added cancels it, as
    /// [`ClientAction::CancelAdding`] does.
    pub(super) fn remove(&mut self, key: AccountKey, out: &mut Out) {
        if self.adding.as_ref().is_some_and(|adding| adding.key == key) {
            // As "Back": with no account listed there is nothing to go back to, and the
            // login screen stays (a client always has an account or one being added).
            self.cancel_adding(out);
            return;
        }
        let Some(at) = self.accounts.iter().position(|account| account.key == key) else {
            tracing::debug!(account = %key, "remove: no such account");
            return;
        };
        self.withdraw_browser(key, out);
        let app = &self.accounts[at].app;
        if app.session.user().is_some() {
            // The account's own "Log out": the server's logout, the gateway, the token.
            self.deliver(key, CoreEvent::User(UserAction::Logout), out);
        } else {
            // Signed out already (a rejected token) or never signed in: the token, if any
            // is left, goes.
            if app.session.token().is_some() {
                self.deliver(key, CoreEvent::User(UserAction::Logout), out);
            }
            out.push((Some(key), Effect::Persist(PersistOp::ClearToken)));
        }
        self.forget(key, out);
    }

    /// The listed account `key`, signed out by now, leaves the client and the list, which is
    /// saved; when it was in front, its neighbour comes forward. The other accounts stay as
    /// they were. The last one gone, an account is being added on its instance.
    pub(super) fn forget(&mut self, key: AccountKey, out: &mut Out) {
        let Some(at) = self.accounts.iter().position(|account| account.key == key) else {
            return;
        };
        self.awaiting_deletion.remove(&key);
        self.token_unreadable.remove(&key);
        let was_front = self.front == Some(key) || self.front.is_none();
        let removed = self.accounts.remove(at);
        let instance = removed.app.session.instance.clone();
        tracing::info!(account = %key, "the account is removed");
        let machine = Arc::make_mut(&mut self.machine);
        if machine.voice.owner == Some(key) {
            machine.voice.owner = None;
        }
        if was_front {
            let neighbour = self
                .accounts
                .get(at)
                .or_else(|| {
                    at.checked_sub(1)
                        .and_then(|before| self.accounts.get(before))
                })
                .map(|account| account.key);
            self.front = neighbour;
            machine.front = neighbour;
        }
        if let Some(stored) = self.stored.as_mut() {
            stored.accounts.retain(|record| record.key != key);
            if stored.accounts.is_empty() {
                stored.last_instance = Some(instance.clone());
            }
        }
        if let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() {
            let before = settings.desktop_tabs.clone();
            settings.desktop_tabs.remove_account(key);
            // The new tab the account in front is choosing a channel for is not this one's.
            settings.desktop_tabs.pending_new_tab = before.pending_new_tab && !was_front;
            if before != settings.desktop_tabs {
                out.push((None, Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
                    settings.clone(),
                )))));
            }
        }
        if was_front
            && self.desktop_tabs_enabled()
            && let Some((active_key, channel)) =
                self.machine.settings.as_ref().and_then(|settings| {
                    settings.desktop_tabs.active.and_then(|active| {
                        settings
                            .desktop_tabs
                            .tabs
                            .iter()
                            .find(|tab| tab.id == active)
                            .map(|tab| (tab.account, tab.channel))
                    })
                })
            && self.accounts.iter().any(|account| account.key == active_key)
        {
            self.front = Some(active_key);
            Arc::make_mut(&mut self.machine).front = Some(active_key);
            self.route(
                active_key,
                CoreEvent::User(UserAction::SelectChannel(channel)),
                out,
            );
        }
        self.share_machine(None, out);
        self.save_accounts(out);
        if self.accounts.is_empty() && self.adding.is_none() {
            let key = self.take_key();
            let app = self.fresh_app(key, instance, Some(&removed.app), out);
            tracing::info!(account = %key, "the last account is removed; adding an account");
            self.adding = Some(Account { key, app });
        }
    }

    /// Moves account `key` one place up (towards the top of the rail) or down, and saves.
    fn move_account(&mut self, key: AccountKey, up: bool, out: &mut Out) {
        let Some(at) = self.accounts.iter().position(|account| account.key == key) else {
            return;
        };
        let to = if up {
            at.checked_sub(1)
        } else {
            Some(at + 1).filter(|to| *to < self.accounts.len())
        };
        let Some(to) = to else {
            return;
        };
        self.accounts.swap(at, to);
        self.save_accounts(out);
    }

    /// Collapses or expands listed account `key`'s rail group and saves the list; nothing
    /// when it is so already, or for an account without a record.
    fn set_collapsed(&mut self, key: AccountKey, collapsed: bool, out: &mut Out) {
        if !self.accounts.iter().any(|account| account.key == key) {
            return;
        }
        let Some(record) = self
            .stored
            .as_mut()
            .and_then(|stored| stored.accounts.iter_mut().find(|record| record.key == key))
        else {
            return;
        };
        if record.collapsed == collapsed {
            return;
        }
        record.collapsed = collapsed;
        self.save_accounts(out);
    }

    /// The front account and the community it has selected, if any.
    pub(super) fn front_selection(&self) -> Option<(AccountKey, Option<Snowflake>)> {
        let front = self.front?;
        let account = self.accounts.iter().find(|account| account.key == front)?;
        let guild = account
            .app
            .ui
            .selected_guild
            .filter(|id| account.app.guilds.by_id.contains_key(id));
        Some((front, guild))
    }

    /// After something the user did (#1576): when it took the front account into a
    /// community (another one, or another account) and that account's rail group is
    /// collapsed, the group opens and the list is saved, as a press on its label would, so
    /// the selection always shows. Only with several accounts, whose rail has groups.
    pub(super) fn open_to_selection(
        &mut self,
        before: Option<(AccountKey, Option<Snowflake>)>,
        out: &mut Out,
    ) {
        if !self.several() {
            return;
        }
        let after = self.front_selection();
        let Some((key, Some(_))) = after else {
            return;
        };
        if after == before {
            return;
        }
        self.set_collapsed(key, false, out);
    }

    /// Emits the account list as the client has it (rail order, front, next key), for a
    /// client that keeps records.
    pub(super) fn save_accounts(&mut self, out: &mut Out) {
        let next_key = self.next_key;
        let front = self.front;
        let order: Vec<AccountKey> = self.accounts.iter().map(|account| account.key).collect();
        let Some(stored) = self.stored.as_mut() else {
            return;
        };
        stored
            .accounts
            .sort_by_key(|record| order.iter().position(|key| *key == record.key));
        stored.front = front;
        stored.next_key = next_key;
        if !stored.accounts.is_empty() {
            stored.last_instance = None;
        }
        out.push((
            None,
            Effect::Persist(PersistOp::SaveAccounts(stored.clone())),
        ));
    }

    /// A new account's store under `key` on `instance`: logged out, on the client's machine
    /// and clock, with a new half of the settings and the machine's half as loaded (only the
    /// account's part of the load is taken: the machine's was done at the start).
    ///
    /// `source` is the store the new one takes what the one audio engine was told from
    /// (#1345: still kept by each account).
    pub(super) fn fresh_app(
        &mut self,
        key: AccountKey,
        instance: Url,
        source: Option<&App>,
        out: &mut Out,
    ) -> Arc<App> {
        let mut app = App::new(CoreConfig::new(instance.clone()));
        app.set_key(key);
        app.notif_settings.set_clock(self.machine.clock);
        app.machine = Arc::clone(&self.machine);
        if let Some(source) = source {
            app.voice.engine = source.voice.engine.clone();
        }
        if let Some(settings) = self.machine.settings.clone() {
            let event = CoreEvent::Persisted(PersistResult::Loaded {
                token: None,
                settings: LocalSettings::join(settings, AccountLocal::new(instance)),
                cached_ready: None,
            });
            let output = app.apply_account(event, &mut self.next_id);
            out.extend(
                output
                    .effects
                    .into_iter()
                    .filter(|effect| effect_scope(effect) == Scope::Account)
                    .map(|effect| (Some(key), effect)),
            );
            app.machine = Arc::clone(&self.machine);
        }
        Arc::new(app)
    }

    /// The instance and user of listed account `key`: its record's (a client without
    /// records: its session's); `None` while that is not known.
    fn placement(&self, key: AccountKey) -> Option<(&Url, Snowflake)> {
        match &self.stored {
            Some(stored) => stored
                .accounts
                .iter()
                .find(|record| record.key == key)
                .and_then(|record| Some((&record.instance, record.user_id?))),
            None => self.account(key).and_then(|account| {
                let session = &account.app.session;
                Some((&session.instance, session.user()?.id))
            }),
        }
    }

    /// Who listed account `key` is: the origin and user of its [`Client::placement`].
    fn identity(&self, key: AccountKey) -> Option<(Origin, Snowflake)> {
        self.placement(key)
            .map(|(instance, user)| (instance.origin(), user))
    }

    /// The store and the recorded user of listed account `key`, while its session is on the
    /// record's instance.
    fn on_recorded_instance(&self, key: AccountKey) -> Option<(&App, Snowflake)> {
        let account = self.accounts.iter().find(|account| account.key == key)?;
        let (instance, user) = self.placement(key)?;
        same_installation(instance, &account.app.session.instance).then_some((&*account.app, user))
    }

    /// The user listed account `key` is signed in as, when it is the one its record names.
    fn signed_in_as_recorded(&self, key: AccountKey) -> Option<Snowflake> {
        self.on_recorded_instance(key)
            .filter(|(app, user)| app.session.user().is_some_and(|me| me.id == *user))
            .map(|(_, user)| user)
    }

    /// Whether listed account `key`, signed in as its record's user, waits for the answer of
    /// its deletion while it takes `event`, which is not that request's own refusal.
    pub(super) fn deletion_pending(&self, key: AccountKey, event: &CoreEvent) -> bool {
        let refused = match event {
            CoreEvent::EffectFailed { id, .. } => Some(*id),
            _ => None,
        };
        self.accounts
            .iter()
            .any(|account| account.key == key && deletion_out(&account.app, refused))
            && self.signed_in_as_recorded(key).is_some()
    }

    /// Whether `event` says that the server deletes listed account `key` (official fluxer
    /// #4953), which is then forgotten: its gateway reports its own user's pending deletion,
    /// or the deletion the user asked for succeeded. Both must be about the user and the
    /// instance its record names. A refused token says nothing of the kind.
    /// Returns None for unrelated events, Some(false) for stale deletion signals.
    pub(super) fn confirms_deletion(&self, key: AccountKey, event: &CoreEvent) -> Option<bool> {
        match event {
            CoreEvent::Gateway(GatewayEvent::UserUpdate(updated))
                if updated.pending_deletion_at.is_some() =>
            {
                Some(self.signed_in_as_recorded(key) == Some(updated.id))
            }
            CoreEvent::Api(ApiResult::AccountDeleted(_)) => Some(
                self.deletion_pending(key, event)
                    || (self.awaiting_deletion.contains(&key)
                        && self.on_recorded_instance(key).is_some()),
            ),
            _ => None,
        }
    }

    /// The listed account that is `user` on `instance`'s origin under another base URL: a
    /// session of `user` on `instance` would share its identity, its files and its token.
    pub(super) fn other_installation(
        &self,
        instance: &Url,
        user: Snowflake,
    ) -> Option<AccountKey> {
        self.accounts
            .iter()
            .map(|account| account.key)
            .find(|key| {
                self.placement(*key).is_some_and(|(listed, known)| {
                    known == user
                        && listed.origin() == instance.origin()
                        && !same_installation(listed, instance)
                })
            })
    }

    /// Whether a login of `user` on `origin` belongs in listed account `key`: its record
    /// names that user there, or names no user at all (or the client keeps no records). A
    /// record without a user is on whatever instance its login screen is on
    /// ([`Client::follow_unnamed_record`]), so its login takes it over and its data stays
    /// (review of #1408, F1).
    fn login_fits(&self, key: AccountKey, origin: &Origin, user: Snowflake) -> bool {
        let Some(stored) = &self.stored else {
            return true;
        };
        let Some(record) = stored.accounts.iter().find(|record| record.key == key) else {
            return true;
        };
        match record.user_id {
            None => true,
            Some(known) => record.instance.origin() == *origin && known == user,
        }
    }

    /// Before account `key` takes the answer `result` that would sign it in: a user signed
    /// in already on that origin comes to the front instead (the answer goes to that account
    /// when it is signed out), and a login that does not belong in a listed account (another
    /// user, or another instance than its record's) is moved to a new account being added.
    /// A user listed on another path of that origin is refused before any of it
    /// ([`Client::refuse_ambiguous_login`]). Returns whether the answer was handled here.
    pub(super) fn divert_login(
        &mut self,
        key: AccountKey,
        event: &CoreEvent,
        out: &mut Out,
    ) -> bool {
        if self.refuse_ambiguous_login(key, event, out) {
            return true;
        }
        let CoreEvent::Api(result) = event else {
            return false;
        };
        if !matches!(
            result,
            ApiResult::Login(_)
                | ApiResult::LoginAnswered { .. }
                | ApiResult::LoginTotp(_)
                | ApiResult::LoginTotpAnswered { .. }
                | ApiResult::Registered(_)
                | ApiResult::AccountRecovered(_)
                | ApiResult::PasswordReset(_)
                | ApiResult::BrowserSignInStatus { .. }
                | ApiResult::SignInCodeVerified { .. }
        ) {
            return false;
        }
        let Some(account) = self.account(key) else {
            return false;
        };
        let Some(user) = account.app.session.login_answer_user(result) else {
            return false;
        };
        let user = user.id;
        // A new password (a recovery kit, a reset link: #1350) ended every session of that
        // account on the server.
        let ends_sessions = account.app.session.answer_ends_sessions(result);
        let session = account.app.session.clone();
        let origin = session.instance.origin();
        // A browser sign-in's answer used its code (#1534): the account it leaves forgets the
        // hand-off, so going back to its form does not withdraw a code that no longer exists.
        let used_hand_off = matches!(result, ApiResult::BrowserSignInStatus { .. });
        let adding = self.adding.as_ref().is_some_and(|adding| adding.key == key);
        let signed_in = self
            .accounts
            .iter()
            .map(|account| account.key)
            .find(|other| *other != key && self.identity(*other) == Some((origin.clone(), user)));
        if signed_in.is_some() && ends_sessions {
            // Every account of that user on this instance is signed out first, as the server
            // has done (#1350): its token is refused from now on. The account then takes the
            // answer as a signed-out one does below.
            self.end_sessions_of(&origin, user, key, out);
        }
        if let Some(other) = signed_in {
            tracing::info!(account = %other, from = %key, "that user is signed in already; it comes to the front");
            if adding {
                self.adding = None;
            } else {
                // The attempt on `key` ends; the account stays as it was.
                if used_hand_off {
                    self.forget_hand_off(key);
                }
                self.end_attempt(key, out);
                self.close_recovery_of(key);
            }
            // A link kept for `key` goes with the login, or is dropped (#1381).
            let run_now = self.hand_over_link(key, other, out);
            if let Some(target) = self.accounts.iter_mut().find(|a| a.key == other)
                && target.app.session.user().is_none()
            {
                // Signed out (a rejected token): the same user signing in is accepted into it.
                Arc::make_mut(&mut target.app).session = session;
                self.deliver(other, event.clone(), out);
            } else if let Some(token) = session.login_answer_token(result)
                && !self.token_held(&token)
            {
                // The login only fronts an account that keeps its own session: the session
                // the server issued for it is ended there (#1366), under `key`, whose link
                // sends it with that token before it stops. A server that answers with the
                // session an account holds already (the devserver does) keeps it.
                self.revoke_login(key, session.instance.clone(), token, out);
            }
            self.bring_to_front(other, out);
            for action in run_now {
                self.route(other, CoreEvent::User(action), out);
            }
            return true;
        }
        if adding || self.login_fits(key, &origin, user) {
            return false;
        }
        // Another user, or another instance than the record's: an account of its own
        // (spec §6.4). The rejected account and its data stay as they were.
        tracing::info!(account = %key, "a login of another user or instance; it becomes a new account");
        if used_hand_off {
            self.forget_hand_off(key);
        }
        self.end_attempt(key, out);
        self.close_recovery_of(key);
        if let Some(adding) = self.adding.as_ref().map(|adding| adding.key) {
            self.withdraw_browser(adding, out);
        }
        if let Some(discarded) = self.adding.take() {
            tracing::debug!(account = %discarded.key, "the account being added is discarded");
        }
        let new_key = self.take_key();
        let source = self.account(key).map(|account| Arc::clone(&account.app));
        let mut app = self.fresh_app(new_key, session.instance.clone(), source.as_deref(), out);
        Arc::make_mut(&mut app).session = session;
        self.adding = Some(Account { key: new_key, app });
        self.deliver(new_key, event.clone(), out);
        true
    }

    /// Refuses the sign-in `event` would finish on account `key` when its user is listed on
    /// the same origin under another base URL ([`Client::other_installation`], #29). The
    /// attempt ends on its own login screen with the reason; no record, stored token or
    /// signed-in session changes, nor the front. Returns whether it was refused.
    fn refuse_ambiguous_login(
        &mut self,
        key: AccountKey,
        event: &CoreEvent,
        out: &mut Out,
    ) -> bool {
        let Some(session) = self.account(key).map(|account| &account.app.session) else {
            return false;
        };
        let Some((user, token)) = session.completes_sign_in(event) else {
            return false;
        };
        let instance = session.instance.clone();
        let Some(other) = self.other_installation(&instance, user) else {
            return false;
        };
        tracing::info!(account = %key, listed = %other, "that user is listed on another path of this origin; the sign-in is refused");
        // A token the keyring did not give at the start may be this very one: it is left alone.
        let maybe_held = self.token_held(&token)
            || self.accounts.iter().any(|account| {
                self.token_unreadable.contains(&account.key)
                    && account.app.session.token().is_none()
                    && self.identity(account.key) == Some((instance.origin(), user))
            });
        if let Some(account) = self
            .accounts
            .iter_mut()
            .chain(self.adding.as_mut())
            .find(|account| account.key == key)
        {
            Arc::make_mut(&mut account.app)
                .session
                .refuse_sign_in(event);
        }
        if !maybe_held {
            self.revoke_login(key, instance, token, out);
        }
        true
    }

    /// Ends on `instance`, which issued it, the session `token` of a login on account `key`
    /// that the client does not keep. The caller has checked that no account holds it.
    fn revoke_login(
        &mut self,
        key: AccountKey,
        instance: Url,
        token: secrecy::SecretString,
        out: &mut Out,
    ) {
        let mut effects = crate::effect::Effects::new(&mut self.next_id);
        effects.api(ApiRequest::RevokeLogin { instance, token });
        out.extend(
            effects
                .finish()
                .into_iter()
                .map(|effect| (Some(key), effect)),
        );
    }

    /// Whether a listed account's session is `token`'s.
    fn token_held(&self, token: &secrecy::SecretString) -> bool {
        use secrecy::ExposeSecret;
        self.accounts.iter().any(|account| {
            account
                .app
                .session
                .token()
                .is_some_and(|held| held.expose_secret() == token.expose_secret())
        })
    }

    /// Ends the login on account `key`, whose answer goes to another account.
    fn end_attempt(&mut self, key: AccountKey, out: &mut Out) {
        if let Some(account) = self.accounts.iter_mut().find(|account| account.key == key) {
            Arc::make_mut(&mut account.app).session.answered_elsewhere();
        }
        self.deliver(key, CoreEvent::User(UserAction::Logout), out);
    }

    /// Account `key`'s browser sign-in is over without it (its answer went to another
    /// account): its code and secret are forgotten, nothing is withdrawn.
    fn forget_hand_off(&mut self, key: AccountKey) {
        if let Some(account) = self.accounts.iter_mut().find(|account| account.key == key) {
            Arc::make_mut(&mut account.app).session.browser =
                crate::browser_signin::BrowserSignIn::default();
        }
    }

    /// The answer of a recovery or a reset left account `key` for another (#1350, review of
    /// #1468 S4): its recovery pages close, and the link it read (used now) goes with them.
    fn close_recovery_of(&mut self, key: AccountKey) {
        if let Some(account) = self.accounts.iter_mut().find(|account| account.key == key) {
            let app = Arc::make_mut(&mut account.app);
            app.session.recovery = crate::recovery::Recovery::default();
        }
    }

    /// Signs out every listed account but `except` that is signed in and is `user` on `origin`
    /// (by its record, as [`Client::divert_login`] tells accounts apart),
    /// as a rejected token would (`GatewayState::AuthFailed`: the gateway closed, the token
    /// cleared, the record kept): the server ended those sessions with a new password
    /// (#1350). No request is sent with the token, which the server no longer accepts.
    pub(super) fn end_sessions_of(
        &mut self,
        origin: &Origin,
        user: Snowflake,
        except: AccountKey,
        out: &mut Out,
    ) {
        let ended: Vec<AccountKey> = self
            .accounts
            .iter()
            .filter(|account| {
                account.key != except
                    && account.app.session.user().is_some()
                    && self.identity(account.key) == Some((origin.clone(), user))
            })
            .map(|account| account.key)
            .collect();
        for key in ended {
            tracing::info!(account = %key, "a new password ended this account's session");
            self.deliver(
                key,
                CoreEvent::GatewayState(crate::event::GatewayState::AuthFailed),
                out,
            );
        }
    }

    /// Keeps the record of listed account `key` on its login screen's instance while it names
    /// no user (review of #1408, F1): the instance picked there (`SetInstance`, or the
    /// command line's on a login screen) is the record's, as storage's
    /// `follow_login_instance` has it, and the list is saved, so the core and storage never
    /// disagree on it and a login there takes the record over ([`Client::login_fits`]).
    /// Nothing for a record that names a user: its instance is where its token is for.
    pub(super) fn follow_unnamed_record(&mut self, key: AccountKey, out: &mut Out) {
        let Some(instance) = self
            .accounts
            .iter()
            .find(|account| account.key == key)
            .map(|account| account.app.session.instance.clone())
        else {
            return;
        };
        let Some(record) = self.stored.as_mut().and_then(|stored| {
            stored
                .accounts
                .iter_mut()
                .find(|record| record.key == key && record.user_id.is_none())
        }) else {
            return;
        };
        if record.instance == instance {
            return;
        }
        tracing::info!(account = %key, "a record without a user follows its login screen's instance");
        record.instance = instance;
        self.save_accounts(out);
    }

    /// What every account is called and how it is, in rail order ([`Machine::accounts`]),
    /// as the client stands; the accounts get the new machine when it changed.
    ///
    /// [`Machine::accounts`]: crate::Machine::accounts
    pub(super) fn refresh_briefs(&mut self, out: &mut Out) {
        let briefs = self.briefs();
        if briefs == self.machine.accounts {
            return;
        }
        Arc::make_mut(&mut self.machine).accounts = briefs;
        self.share_machine(None, out);
    }

    /// The briefs of the listed accounts. Runs after every event: the stored records are
    /// read in place when they name every listed account in rail order (a client that keeps
    /// records), and copied or made up only otherwise.
    pub(super) fn briefs(&self) -> Vec<AccountBrief> {
        let in_place = self
            .stored
            .as_ref()
            .map(|stored| stored.accounts.as_slice())
            .filter(|records| {
                records.len() == self.accounts.len()
                    && records
                        .iter()
                        .zip(&self.accounts)
                        .all(|(record, account)| record.key == account.key)
            });
        let made: Vec<AccountRecord>;
        let records = if let Some(records) = in_place {
            records
        } else {
            made = self
                .accounts
                .iter()
                .map(|account| {
                    let recorded = self.stored.as_ref().and_then(|stored| {
                        stored
                            .accounts
                            .iter()
                            .find(|record| record.key == account.key)
                    });
                    recorded.cloned().unwrap_or_else(|| {
                        let user = account.app.session.user();
                        AccountRecord {
                            key: account.key,
                            instance: account.app.session.instance.clone(),
                            user_id: user.map(|user| user.id),
                            username: user.map(|user| user.username.clone()),
                            avatar: user.and_then(|user| user.avatar.clone()),
                            collapsed: false,
                        }
                    })
                })
                .collect();
            &made
        };
        self.accounts
            .iter()
            .map(|account| {
                let (label, tooltip) = group_label(records, account.key);
                let record = self.stored.as_ref().and_then(|stored| {
                    stored
                        .accounts
                        .iter()
                        .find(|record| record.key == account.key)
                });
                AccountBrief {
                    key: account.key,
                    label,
                    tooltip,
                    health: listed_health(&account.app, record),
                    collapsed: record.is_some_and(|record| record.collapsed),
                }
            })
            .collect()
    }
}

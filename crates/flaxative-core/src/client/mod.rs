//! The client: every account signed in, and the machine they share (multi-instance spec §5).
//!
//! [`Client`] owns the [`Machine`], the accounts in rail order (each an [`Account`]: a key
//! and its own [`App`]), the front key and the account being added. It always has an account
//! or one being added (multi-instance plan, Tasks 9 and 16).
//!
//! Only the client writes the machine (plan Task 10). [`Client::apply`] sorts every event by
//! its [`scope`]: an account's event runs [`App::apply_account`], whose
//! [`MachineRequest`]s the client applies ([`machine::apply_request`]); a machine event runs
//! [`machine::reduce`] once. After a change every other account gets the new machine through
//! [`App::machine_changed`].
//!
//! Effect and timer ids come from one counter of the client's, so no two accounts' ids
//! collide; [`App::apply`] on a store of its own counts with the store's own counter.
//!
//! Accounts are added, removed, ordered and brought to the front by [`ClientAction`]s
//! (plan Task 16, `accounts.rs`); [`machine.accounts`](Machine::accounts) says what each is
//! called and how it is ([`health::health`]) after every event.
//!
//! One call for the whole client (plan Task 25, `call.rs`): at most one account is in voice;
//! joining on another leaves the call first, and the voice engine's events run through the
//! account in voice ([`Client::voice_account`]).
//!
//! A client built from what storage holds ([`Client::from_load`], or
//! [`ClientEvent::Loaded`]) keeps the account records (plan Task 14): when an account's user
//! becomes known or changes name or avatar, the record follows and the client emits
//! [`PersistOp::SaveAccounts`]; the first time an account's user id is known it also asks
//! for its token to be filed under it ([`PersistOp::RekeyToken`]). A client from
//! [`Client::new`] keeps none and emits neither.
//!
//! Presence across accounts (spec §9, plan Task 26): idle and the detected game are machine
//! facts that every account's own presence answers ([`App::machine_changed`]), each by its
//! own status and its instance's capability. A row of the tray's "Status" submenu sets every
//! signed-in account's status; the user area's picker only the front one's. A row of the
//! tray's "Accounts ▸" brings its account to the front, and its "Add an account" starts
//! adding one (spec §7, plan Task 28), as a press in the rail does.
//!
//! Links to instances (spec §7, plan Task 27, `links.rs`): a link without a host goes to the
//! account shown, as today; a link to an instance goes to the account on its origin (the
//! front one if it is on it, else the first), or starts adding an account there, which keeps
//! the link until its login; an invite link in a message of another account's instance
//! opens on that account ([`MachineRequest::OpenOnInstance`]).

mod accounts;
mod call;
pub mod event;
pub mod health;
pub mod key;
mod links;
pub mod view;

#[cfg(test)]
pub(crate) mod test_support;

use std::fmt;
use std::sync::Arc;

use url::Url;

use crate::app::{App, CoreConfig, same_installation};
use crate::effect::Effect;
use crate::event::{CoreEvent, UserAction};
use crate::machine::settings::AccountRecord;
use crate::machine::settings::{AccountLocal, AccountsStored};
use crate::machine::{self, Machine, MachineRequest, Scope, scope};
use crate::notif_settings::Clock;
use crate::persist::{LocalSettings, PersistOp, PersistResult};
use crate::shell::{ShellAction, TrayAction};

pub use event::{ClientAction, ClientEvent, ClientLoad, LoadedAccount};
pub use health::health;
pub use key::AccountKey;
pub use view::{ClientSnapshot, ClientView};

/// One account of the client: its key and its store.
#[derive(Clone)]
pub struct Account {
    pub key: AccountKey,
    pub app: Arc<App>,
}

/// The key only: the store's `Debug` would show who is signed in.
impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Account")
            .field("key", &self.key.to_string())
            .finish_non_exhaustive()
    }
}

/// Every account and the machine. Only [`Client::apply`] changes it.
pub struct Client {
    machine: Arc<Machine>,
    /// In rail order.
    accounts: Vec<Account>,
    front: Option<AccountKey>,
    /// The account being added (plan decision 5); shown instead of the front one.
    adding: Option<Account>,
    /// The next key to hand out; keys are never reused.
    next_key: u32,
    /// The next effect or timer id, for every account.
    next_id: u64,
    /// The account records as stored (plan Task 14), kept in rail order with the front and
    /// the next key; `None` for a client not built from storage ([`Client::new`]), which
    /// keeps none.
    stored: Option<AccountsStored>,
    /// The instance an account being added starts on when nothing names another: the
    /// command line's, else [`crate::NO_INSTANCE`] (no default instance, #1556), and the
    /// login screen asks for one.
    default_instance: Url,
    /// The accounts whose token the startup load could not read (the keyring failed).
    token_unreadable: std::collections::BTreeSet<AccountKey>,
    /// While delivering one expected location synchronously, its recursive guild/channel
    /// follow-ups must not rewrite the tab that the explicit route has already chosen.
    expected_tab_route_owner: Option<AccountKey>,
    /// The accounts signed out while the deletion the user asked for was unanswered: its
    /// success may arrive after the gateway or another request said the session is gone.
    awaiting_deletion: std::collections::BTreeSet<AccountKey>,
}

/// Keys and counts only: the stores' `Debug` would show who is signed in.
impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field(
                "accounts",
                &view::keys(self.accounts.iter().map(|account| account.key)),
            )
            .field("front", &self.front.map(|key| key.to_string()))
            .field(
                "adding",
                &self.adding.as_ref().map(|account| account.key.to_string()),
            )
            .field("next_key", &self.next_key)
            .field("next_id", &self.next_id)
            .field("records", &self.stored.is_some())
            .finish_non_exhaustive()
    }
}

impl Client {
    /// A client with one logged-out account, [`AccountKey::FIRST`], in front. Creating it
    /// emits no effects.
    #[must_use]
    pub fn new(config: CoreConfig) -> Client {
        let default_instance = config.instance.clone();
        let mut app = App::new(config);
        app.set_key(AccountKey::FIRST);
        Arc::make_mut(&mut app.machine).front = Some(AccountKey::FIRST);
        let machine = Arc::clone(&app.machine);
        let mut client = Client {
            machine,
            accounts: vec![Account {
                key: AccountKey::FIRST,
                app: Arc::new(app),
            }],
            front: Some(AccountKey::FIRST),
            adding: None,
            next_key: AccountKey::FIRST.get() + 1,
            next_id: 1,
            stored: None,
            default_instance,
            token_unreadable: std::collections::BTreeSet::new(),
            expected_tab_route_owner: None,
            awaiting_deletion: std::collections::BTreeSet::new(),
        };
        // Its one account's brief, before anything reads the machine.
        let briefs = client.briefs();
        let appearance = client.appearance_source();
        let machine = Arc::make_mut(&mut client.machine);
        machine.accounts = briefs;
        machine.appearance = appearance;
        let machine = Arc::clone(&client.machine);
        for account in &mut client.accounts {
            Arc::make_mut(&mut account.app).machine = Arc::clone(&machine);
        }
        client
    }

    /// The client storage describes (spec §10.1): the accounts of `load.stored` in its
    /// order, the stored front in front (the first account when the front names none), the
    /// next key past every stored one. Each account's store receives what it kept as the
    /// startup load, `CoreEvent::Persisted(PersistResult::Loaded { token, settings, cached_ready })`
    /// with `settings` its half joined to the machine's ([`LocalSettings::join`]), so the
    /// store's load path is the one-account path. With no account stored, an account is
    /// being added on `config`'s instance and none is in front: the login screen.
    ///
    /// Returns the client and the loads' effects, in account order, each with its key.
    #[must_use]
    pub fn from_load(
        config: CoreConfig,
        load: ClientLoad,
    ) -> (Client, Vec<(Option<AccountKey>, Effect)>) {
        let mut client = Client::new(config);
        let mut effects = client.load(load);
        client.keep_shown_media(&mut effects);
        (client, effects)
    }

    /// Reduces one event and returns what the runtime has to do about it, in order, each
    /// effect with the account it is for (`None`: the machine). Never panics and never
    /// performs I/O, whatever the event carries.
    ///
    /// An event is sorted by its [`scope`]: an account's goes to that account (the shown one
    /// for [`ClientEvent::Front`]) and its effects carry the account's key; a machine event
    /// ([`ClientEvent::Machine`], or a front or account event of machine scope) runs the
    /// machine's reducers once, through the account it came through (phase A1), and its
    /// effects carry `None`, except those of an account's kind (API, gateway, uploads,
    /// timers, the account's persistence, sudo), which carry that account's key
    /// ([`machine::effect_scope`]). Follow-ups are sorted the same
    /// way, after the event, in order. An event for an account the client does not have is
    /// dropped.
    pub fn apply(&mut self, event: ClientEvent) -> Vec<(Option<AccountKey>, Effect)> {
        let mut out = Vec::new();
        let archive_owner = self.front;
        let several_before = self.several();
        // What the user does may take the front account into a community of a collapsed
        // rail group (#1576): the group opens so the selection shows.
        let navigation = matches!(
            &event,
            ClientEvent::Account(_, CoreEvent::User(_))
                | ClientEvent::Front(CoreEvent::User(_))
                | ClientEvent::Client(
                    ClientAction::BringToFront(_) | ClientAction::NotificationClicked { .. }
                        | ClientAction::DesktopTab(crate::desktop_tabs::DesktopTabAction::NavigateOrdinary { .. })
                )
        );
        let selection_before = navigation.then(|| self.front_selection());
        match event {
            ClientEvent::Account(key, event) => self.route(key, event, &mut out),
            ClientEvent::Front(event) => {
                let key = self.shown().key;
                self.route(key, event, &mut out);
            }
            ClientEvent::Machine(event) => {
                let key = self.shown().key;
                self.machine_event(key, event, &mut out);
            }
            ClientEvent::Client(action) => out = self.act(&action),
            ClientEvent::Loaded(load) => out = self.load(*load),
        }
        if let Some(before) = selection_before {
            self.open_to_selection(before, &mut out);
        }
        self.refresh_adding(&mut out);
        if let Some(key) = archive_owner
            && (self.front != Some(key) || self.adding.is_some())
            && let Some(account) = self.accounts.iter_mut().find(|a| a.key == key)
            && account.app.chat.inbox.favorites.has_archive()
        {
            Arc::make_mut(&mut account.app)
                .chat
                .inbox
                .favorites
                .leave_archive();
        }
        self.drop_orphan_link(&mut out);
        self.refresh_briefs(&mut out);
        self.refresh_appearance(&mut out);
        self.follow_shell(several_before, &mut out);
        self.keep_shown_media(&mut out);
        out
    }

    /// The image cache is the machine's, shared by every account (#1522): each
    /// `Effect::ForgetMedia` of `out` loses the URLs a store still shows (another account's
    /// on the same instance: its rows or its own card), and one left with none is dropped.
    /// The store that forgot has checked its own already.
    fn keep_shown_media(&self, out: &mut Vec<(Option<AccountKey>, Effect)>) {
        if !out
            .iter()
            .any(|(_, effect)| matches!(effect, Effect::ForgetMedia(_)))
        {
            return;
        }
        let shown: std::collections::BTreeSet<Url> = self
            .accounts
            .iter()
            .chain(self.adding.as_ref())
            .flat_map(|account| account.app.personal_urls_shown())
            .collect();
        if shown.is_empty() {
            return;
        }
        out.retain_mut(|(_, effect)| match effect {
            Effect::ForgetMedia(urls) => {
                let before = urls.0.len();
                urls.0.retain(|url| !shown.contains(url));
                if urls.0.len() != before {
                    tracing::debug!(
                        kept = before - urls.0.len(),
                        "another account still shows a picture to forget; kept"
                    );
                }
                !urls.0.is_empty()
            }
            _ => true,
        });
    }

    /// The machine every account reads.
    #[must_use]
    pub fn machine(&self) -> &Arc<Machine> {
        &self.machine
    }

    /// The accounts in rail order, without the one being added.
    #[must_use]
    pub fn accounts(&self) -> &[Account] {
        &self.accounts
    }

    /// The account records as stored, in rail order (plan Task 14); empty for a client that
    /// keeps none ([`Client::new`]). What the Accounts tab and the labels read (plan Task 17).
    #[must_use]
    pub fn records(&self) -> &[AccountRecord] {
        self.stored
            .as_ref()
            .map_or(&[], |stored| stored.accounts.as_slice())
    }

    /// The account on screen when none is being added.
    #[must_use]
    pub fn front(&self) -> Option<AccountKey> {
        self.front
    }

    /// The account with this key, the one being added included.
    #[must_use]
    pub fn account(&self, key: AccountKey) -> Option<&Account> {
        self.accounts
            .iter()
            .chain(self.adding.as_ref())
            .find(|account| account.key == key)
    }

    /// The account on screen: the one being added, else the front one, else the first.
    ///
    /// # Panics
    ///
    /// Never: a client always has an account or one being added.
    #[must_use]
    pub fn shown(&self) -> &Account {
        if let Some(adding) = &self.adding {
            return adding;
        }
        let front = self
            .front
            .and_then(|front| self.accounts.iter().find(|account| account.key == front));
        front
            .or_else(|| self.accounts.first())
            .expect("a client has an account or one being added")
    }

    /// The client borrowed: the machine, the accounts in rail order, the front key.
    #[must_use]
    pub fn view(&self) -> ClientView<'_> {
        ClientView {
            machine: &self.machine,
            accounts: self
                .accounts
                .iter()
                .map(|account| (account.key, &*account.app))
                .collect(),
            front: self.front,
        }
    }

    /// The client as the UI receives it: one `Arc` clone per account and of the machine.
    #[must_use]
    pub fn snapshot(&self) -> ClientSnapshot {
        ClientSnapshot {
            machine: Arc::clone(&self.machine),
            accounts: self
                .accounts
                .iter()
                .map(|account| (account.key, Arc::clone(&account.app)))
                .collect(),
            front: self.front,
            adding: self
                .adding
                .as_ref()
                .map(|account| (account.key, Arc::clone(&account.app))),
            records: self.records().to_vec(),
        }
    }

    /// Reads the time from `clock` from now on: the machine's clock and every account's
    /// notification settings (plan decision 8).
    pub fn set_clock(&mut self, clock: Clock) {
        Arc::make_mut(&mut self.machine).clock = clock;
        let machine = &self.machine;
        for account in self.accounts.iter_mut().chain(self.adding.as_mut()) {
            let app = Arc::make_mut(&mut account.app);
            app.notif_settings.set_clock(clock);
            app.machine = Arc::clone(machine);
        }
    }

    /// Changes the machine outside the reducers and hands it to every account, which answer it
    /// ([`App::machine_changed`]); returns their effects, each with its account's key. Only the
    /// runtime's dry-run install does this (multi-instance plan, Task 12): the updater has no
    /// event for "installed nothing".
    pub fn write_machine(
        &mut self,
        write: impl FnOnce(&mut Machine),
    ) -> Vec<(Option<AccountKey>, Effect)> {
        write(Arc::make_mut(&mut self.machine));
        let mut out = Vec::new();
        self.share_machine(None, &mut out);
        out
    }

    /// A click on a notification of the account `key` (spec §7): an account being added is
    /// given up (as [`ClientAction::CancelAdding`]), the account comes to the front, its
    /// settings close when they are open (they would cover the message), and the
    /// account goes to the message (`UserAction::NotificationClicked`, which raises the
    /// window). Nothing for an account the client does not list: its notification outlived it.
    fn notification_clicked(
        &mut self,
        key: AccountKey,
        channel_id: fluxer_proto::Snowflake,
        message_id: fluxer_proto::Snowflake,
        scope: Option<crate::NotificationScope>,
        out: &mut Vec<(Option<AccountKey>, Effect)>,
    ) {
        let Some(account) = self.accounts.iter().find(|account| account.key == key) else {
            tracing::debug!(account = %key, "a notification of an account the client does not list is ignored");
            return;
        };
        let settings_open =
            account.app.ui.settings.is_some() && account.app.session.user().is_some();
        // An account being added is shown before the front one (`Client::shown`): it is given
        // up first, as the tray's account rows do, or the clicked account would come forward
        // behind the add-account screen.
        self.cancel_adding(out);
        self.bring_to_front(key, out);
        if settings_open {
            self.route(key, CoreEvent::User(UserAction::CloseSettings), out);
        }
        self.route(
            key,
            CoreEvent::User(UserAction::NotificationClicked {
                channel_id,
                message_id,
                scope,
            }),
            out,
        );
    }

    /// Whether the client holds more than one store (the accounts and the one being added).
    /// Then the badge and the tray are the client's ([`Client::follow_shell`]), not one
    /// store's.
    fn several(&self) -> bool {
        self.accounts.len() + usize::from(self.adding.is_some()) > 1
    }

    /// The badge and the tray over every account (spec §7: the badge and the tray's unread
    /// state are the sum over the accounts), after an event that left the client with several
    /// stores, or with one after several, and after a load (`several_before` true). A store
    /// among several leaves them alone ([`App::aggregates_itself`]); with one, the store keeps
    /// them as before, so this sends nothing new. The effects are the machine's.
    fn follow_shell(&mut self, several_before: bool, out: &mut Vec<(Option<AccountKey>, Effect)>) {
        if !several_before && !self.several() {
            return;
        }
        let mut shell = self.machine.shell.clone();
        let mut effects = Vec::new();
        {
            let view = self.view();
            crate::shell::badge::follow_badge(&view, &mut shell, &mut effects);
            crate::shell::tray::sync(&view, &mut shell, &mut effects);
        }
        out.extend(effects.into_iter().map(|effect| (None, effect)));
        if shell != self.machine.shell {
            Arc::make_mut(&mut self.machine).shell = shell;
            self.share_machine(None, out);
        }
    }

    /// Sorts `event`, which came through the account `key`, by its scope.
    fn route(
        &mut self,
        key: AccountKey,
        event: CoreEvent,
        out: &mut Vec<(Option<AccountKey>, Effect)>,
    ) {
        if let CoreEvent::User(UserAction::Favorites(action)) = &event
            && matches!(
                action.as_ref(),
                crate::chat::favorites::Action::BeginArchive(..)
                    | crate::chat::favorites::Action::ArchivePicked(..)
                    | crate::chat::favorites::Action::ConfirmArchive(..)
            )
            && self.shown_key() != Some(key)
        {
            return;
        }
        let selected_before = (self.front == Some(key))
            .then(|| self.account(key).and_then(|account| account.app.ui.selected_channel))
            .flatten();
        let explicit_selection = matches!(&event, CoreEvent::User(UserAction::SelectChannel(_)));
        let cancels_new_tab = matches!(
            &event,
            CoreEvent::User(UserAction::Switcher(crate::SwitcherAction::Close))
        );
        match scope(&event) {
            Scope::Account => self.account_event(key, event, out),
            Scope::Machine => self.machine_event(key, event, out),
        }
        if self.front == Some(key)
            && let Some(channel) = self.account(key).and_then(|account| account.app.ui.selected_channel)
            && (selected_before != Some(channel)
                || (explicit_selection
                    && self
                        .machine
                        .settings
                        .as_ref()
                        .is_some_and(|settings| settings.desktop_tabs.pending_new_tab)))
        {
            self.follow_selected_tab(key, channel, out);
        }
        if cancels_new_tab {
            self.cancel_new_tab(key);
        }
    }

    /// An account's `event` for the account `key`. A timer of an account removed since
    /// goes to the account shown: it may be a machine timer set through that account (the
    /// updater's check, the rejoin's expiry), and ids are never shared, so no other account
    /// takes it for one of its own (review of plan Task 10). "Log out" is the account's own:
    /// it signs the account out and keeps its record and its data (Charles, 2026-11-25;
    /// only [`ClientAction::Remove`] and a deletion on the server forget an account,
    /// [`Client::confirms_deletion`]). An answer that would sign an account in as a user it
    /// does not belong to is diverted first ([`Client::divert_login`]).
    pub(super) fn account_event(
        &mut self,
        key: AccountKey,
        event: CoreEvent,
        out: &mut Vec<(Option<AccountKey>, Effect)>,
    ) {
        if self.account(key).is_none() {
            if matches!(event, CoreEvent::Timer(_))
                && (!self.accounts.is_empty() || self.adding.is_some())
            {
                let shown = self.shown().key;
                tracing::debug!(account = %key, to = %shown, "a timer of an account the client no longer has goes to the one shown");
                self.deliver(shown, event, out);
            } else {
                tracing::debug!(account = %key, "an event for an account the client does not have is dropped");
            }
            return;
        }
        let event = self.with_other_origins(key, event);
        if self.divert_login(key, &event, out) {
            return;
        }
        // An invite link of another account's instance opens there (spec §7, `links.rs`).
        if self.invite_elsewhere(key, &event, out) {
            return;
        }
        // Reject a mismatched deletion before even the session reducer can sign out.
        let deleted = match self.confirms_deletion(key, &event) {
            Some(false) => return,
            Some(true) => true,
            None => false,
        };
        let tray_status = tray_status(&event);
        let tray_accounts_row = tray_accounts(&event);
        // One call for the client (spec §8, `call.rs`).
        self.keep_call_over_rejoin(key, &event, out);
        let was_in_voice = self.is_in_voice(key);
        let from = out.len();
        // One browser sign-in at a time (#1534): once this account's start is accepted (its
        // answer taken, the browser sent), any other account's is withdrawn.
        let starts_browser = matches!(
            event,
            CoreEvent::Api(crate::event::ApiResult::BrowserSignInStarted { .. })
        ) && !self.browser_waiting(key);
        self.deliver(key, event, out);
        if starts_browser && self.browser_waiting(key) {
            self.one_browser_sign_in(key, out);
        }
        self.one_call(key, was_in_voice, from, out);
        if let Some(status) = tray_status {
            self.tray_status_to_the_others(key, status, out);
        }
        if let Some(action) = tray_accounts_row {
            self.tray_accounts(action, out);
        }
        if deleted {
            self.forget(key, out);
        }
    }

    /// A pasted reset link (#1350) is checked with the instance origins of every other
    /// account this client holds, which a link that only the account's discovered web app
    /// vouches for may never be (review of #1468, M2). The UI sends none.
    fn with_other_origins(&self, key: AccountKey, event: CoreEvent) -> CoreEvent {
        let CoreEvent::User(UserAction::Recovery(crate::recovery::RecoveryAction::CheckLink {
            link,
            ..
        })) = event
        else {
            return event;
        };
        let others = self
            .accounts
            .iter()
            .chain(self.adding.as_ref())
            .filter(|account| account.key != key)
            .map(|account| account.app.session.instance.origin())
            .collect();
        CoreEvent::User(UserAction::Recovery(
            crate::recovery::RecoveryAction::CheckLink { link, others },
        ))
    }

    /// A row of the tray's "Status" submenu sets the status of every account (spec §7, §16
    /// Q2): the account it came through has set its own ([`crate::shell::tray`] turns the row
    /// into `UserAction::SetStatus`); every other signed-in account, in rail order, gets the
    /// same `UserAction::SetStatus`, without a duration. The user area's picker is a plain
    /// `UserAction::SetStatus` and stays with its account (the front one).
    fn tray_status_to_the_others(
        &mut self,
        from: AccountKey,
        status: fluxer_proto::UserStatus,
        out: &mut Vec<(Option<AccountKey>, Effect)>,
    ) {
        let others: Vec<AccountKey> = self
            .accounts
            .iter()
            .filter(|account| account.key != from && account.app.session.user().is_some())
            .map(|account| account.key)
            .collect();
        for key in others {
            self.route(
                key,
                CoreEvent::User(UserAction::SetStatus {
                    status: status.clone(),
                    duration: None,
                }),
                out,
            );
        }
    }

    /// Hands an account's `event` to the account `key`, applies the machine requests it
    /// returns, tells the other accounts, keeps its record, then sorts its follow-ups.
    fn deliver(
        &mut self,
        key: AccountKey,
        event: CoreEvent,
        out: &mut Vec<(Option<AccountKey>, Effect)>,
    ) {
        // Read first: a sign-out forgets the requests on their way.
        let deleting = self.deletion_pending(key, &event);
        let Some(account) = self
            .accounts
            .iter_mut()
            .chain(self.adding.as_mut())
            .find(|account| account.key == key)
        else {
            tracing::debug!(account = %key, "an event for an account the client does not have is dropped");
            return;
        };
        let app = Arc::make_mut(&mut account.app);
        if !Arc::ptr_eq(&app.machine, &self.machine) {
            app.machine = Arc::clone(&self.machine);
        }
        let moving = matches!(&event, CoreEvent::User(UserAction::SetInstance(next))
            if next != &app.session.instance);
        let output = app.apply_account(event, &mut self.next_id);
        if moving || !matches!(app.session.auth, crate::session::Auth::LoggedOut { .. }) {
            self.awaiting_deletion.remove(&key);
        } else if deleting {
            self.awaiting_deletion.insert(key);
        }
        let from = out.len();
        out.extend(output.effects.into_iter().map(|effect| (Some(key), effect)));
        let follow_ups = self.apply_requests(key, output.requests, out);
        self.remember_call(key, from, out);
        self.share_machine(Some(key), out);
        self.follow_record(key, out);
        self.follow_unnamed_record(key, out);
        let own = output.follow_ups.into_iter().map(|event| (key, event));
        for (to, follow_up) in own.chain(follow_ups) {
            self.route(to, follow_up, out);
        }
    }

    /// Runs a machine `event` once ([`machine::reduce`]), answered by the account `host`
    /// (the one it came through), tells the other accounts, then sorts its follow-ups.
    fn machine_event(
        &mut self,
        host: AccountKey,
        event: CoreEvent,
        out: &mut Vec<(Option<AccountKey>, Effect)>,
    ) {
        // A link to an instance goes to the account on it (spec §7, `links.rs`).
        if self.instance_link(&event, out) {
            return;
        }
        // The voice engine's events run through the account in voice (spec §8).
        let host = self.voice_host(&event, host);
        let Some(account) = self
            .accounts
            .iter_mut()
            .chain(self.adding.as_mut())
            .find(|account| account.key == host)
        else {
            tracing::debug!(account = %host, "a machine event through an account the client does not have is dropped");
            return;
        };
        // The runtime sends the tray's rows as machine events (the shell runtime's sink):
        // a "Status" row reaches the other accounts from here too.
        let tray_status = tray_status(&event);
        let app = Arc::make_mut(&mut account.app);
        let call_before = crate::overlay::current_call(&app.voice.connection);
        let output = machine::reduce(&mut self.machine, &event, app, &mut self.next_id);
        let mut requests = app.call_requests(call_before);
        // An appearance pick goes to the appearance account (plan decision 11).
        requests.extend(app.user_settings.take_appearance_requests());
        // Read aloud's requests of a machine event (a channel switch by a tray or shortcut,
        // say) reach the speaker as an account event's do.
        requests.extend(app.take_read_aloud_requests());
        // The host's reducers answered the event too (phase A1): their effects carry its key.
        out.extend(output.effects.into_iter().map(|effect| {
            let owner = match machine::scope::effect_scope(&effect) {
                Scope::Account => Some(host),
                Scope::Machine => None,
            };
            (owner, effect)
        }));
        let follow_ups = self.apply_requests(host, requests, out);
        self.share_machine(Some(host), out);
        // The tray's voice rows and the global shortcuts act on the call, whichever account
        // is shown (spec §8; finding 3 of the branch review), as the companion app's do.
        let call = call::acts_on_the_call(&event)
            .then(|| self.voice_account())
            .flatten();
        let own = output.follow_ups.into_iter().map(|event| match call {
            Some(call) if call::call_action(&event) => (call, event),
            _ => (host, event),
        });
        for (to, follow_up) in own.chain(follow_ups) {
            self.route(to, follow_up, out);
        }
        if let Some(status) = tray_status {
            self.tray_status_to_the_others(host, status, out);
        }
        if let Some(action) = tray_accounts(&event) {
            self.tray_accounts(action, out);
        }
    }

    /// A row of the tray's "Accounts ▸" (spec §7, plan Task 28), after the tray has shown the
    /// window. As a press in the rail does (the UI's `Shell::leave_adding`): an account row
    /// gives up an account being added (`CancelAdding`), then brings the account to the
    /// front; "Add an account" starts adding one on the front account's instance, and is
    /// ignored while one is being added (its screen shows already). A row of an account the
    /// client no longer lists does nothing.
    fn tray_accounts(&mut self, action: TrayAction, out: &mut Vec<(Option<AccountKey>, Effect)>) {
        match action {
            TrayAction::Account(key) => {
                if !self.accounts.iter().any(|account| account.key == key) {
                    tracing::debug!(account = %key, "a tray row of an account the client does not list is ignored");
                    return;
                }
                if self.adding.is_some() {
                    out.extend(self.act(&ClientAction::CancelAdding));
                }
                out.extend(self.act(&ClientAction::BringToFront(key)));
            }
            TrayAction::AddAccount => {
                if self.adding.is_some() {
                    return;
                }
                out.extend(self.act(&ClientAction::StartAdding { instance: None }));
            }
            _ => {}
        }
    }

    /// Applies what the account `from` asked of the machine, in order; returns the follow-ups,
    /// each with the account it goes through (`from`, but for an appearance pick's synced
    /// writes, which are the appearance account's).
    fn apply_requests(
        &mut self,
        from: AccountKey,
        requests: Vec<MachineRequest>,
        out: &mut Vec<(Option<AccountKey>, Effect)>,
    ) -> Vec<(AccountKey, CoreEvent)> {
        let mut follow_ups = Vec::new();
        for request in requests {
            if let MachineRequest::AppearanceWrite(action) = request {
                // A pick on any account (plan decision 11): resolved against the appearance
                // account's settings, its synced writes to that account's queue, its
                // `[appearance]` writes the machine's (through `from`, as before).
                follow_ups.extend(self.appearance_pick(from, action));
                continue;
            }
            if let MachineRequest::Write(written) = request {
                // The machine as the account's reducers left it, built on this one.
                self.machine = written;
                continue;
            }
            if let MachineRequest::OpenOnInstance(url) = request {
                // A link to an instance (plan Task 27): the account on it takes it.
                self.open_on_instance(url.as_str(), &url, out);
                continue;
            }
            if let MachineRequest::BringToFront(target) = request {
                // A quick switcher "Switch to" row (plan Task 17): as a click in the rail,
                // every account answers the new front (the one leaving it closes its
                // players) and the front is saved.
                self.bring_to_front(target, out);
                continue;
            }
            let current = Arc::clone(&self.machine);
            let view = ClientView {
                machine: &current,
                accounts: self
                    .accounts
                    .iter()
                    .map(|account| (account.key, &*account.app))
                    .collect(),
                front: self.front,
            };
            let output = machine::apply_request(
                Arc::make_mut(&mut self.machine),
                from,
                request,
                &view,
                &mut self.next_id,
            );
            out.extend(output.effects.into_iter().map(|effect| (None, effect)));
            follow_ups.extend(output.follow_ups.into_iter().map(|event| (from, event)));
        }
        if self.machine.front != self.front
            && let Some(front) = self.machine.front
            && self.accounts.iter().any(|account| account.key == front)
        {
            // Kept in step with the stored front (review of plan Task 14).
            self.front = Some(front);
            self.save_accounts(out);
        }
        follow_ups
    }

    /// The writes of the appearance pick `action` made on the account `from`, each with the
    /// account it goes to: resolved against the appearance account's settings (the first
    /// listed; `from` while none is), the synced writes to that account, the machine's
    /// `[appearance]` writes through `from`.
    fn appearance_pick(
        &self,
        from: AccountKey,
        action: crate::settings::appearance::AppearanceAction,
    ) -> Vec<(AccountKey, CoreEvent)> {
        use crate::settings::SettingsAction;
        let target = self.accounts.first().map_or(from, |account| account.key);
        let Some(account) = self.account(target) else {
            return Vec::new();
        };
        if target != from {
            tracing::debug!(account = %from, to = %target, "an appearance pick goes to the appearance account");
        }
        machine::reduce::appearance_writes(action, &account.app.user_settings.queue, &self.machine)
            .into_iter()
            .map(|write| {
                let to = match write {
                    SettingsAction::Local(_) => from,
                    _ => target,
                };
                (to, CoreEvent::User(UserAction::Settings(write)))
            })
            .collect()
    }

    /// What the window draws, from the appearance account (the first in rail order, plan
    /// decision 11); none while no account is listed (the first one being added draws its
    /// own). After every event: another account coming to the front changes nothing here.
    fn appearance_source(&self) -> machine::AppearanceSource {
        let Some(first) = self.accounts.first() else {
            return machine::AppearanceSource::default();
        };
        let local = self
            .machine
            .settings
            .as_ref()
            .map(|settings| *settings.appearance)
            .unwrap_or_default();
        machine::AppearanceSource {
            account: Some(first.key),
            values: crate::settings::appearance::resolved(&first.app.user_settings.queue, &local),
        }
    }

    /// Keeps [`Machine::adding`] the account being added, after an event: the accounts
    /// answer it (the front one is not seen behind it, [`App::machine_changed`]).
    fn refresh_adding(&mut self, out: &mut Vec<(Option<AccountKey>, Effect)>) {
        let adding = self.adding.as_ref().map(|account| account.key);
        if adding == self.machine.adding {
            return;
        }
        Arc::make_mut(&mut self.machine).adding = adding;
        self.share_machine(None, out);
    }

    /// Keeps [`Machine::appearance`] the appearance account's, after an event.
    fn refresh_appearance(&mut self, out: &mut Vec<(Option<AccountKey>, Effect)>) {
        let source = self.appearance_source();
        if source == self.machine.appearance {
            return;
        }
        Arc::make_mut(&mut self.machine).appearance = source;
        self.share_machine(None, out);
    }

    /// Hands every account the client's machine: `source`, whose reducers made the change,
    /// takes it as it is; every other account answers it ([`App::machine_changed`], against
    /// the machine it held).
    ///
    /// An account out of sight (not shown, not the call's, no voice connection) keeps the
    /// machine it holds while the new one differs from it only in what such an account never
    /// reads and never answers ([`Machine::same_out_of_sight`]: the shell, the updater, the
    /// microphone's level): its store is not copied for a badge or a level (finding 2 of the
    /// branch review). It takes the client's machine with its next event, or with the next
    /// change it answers.
    fn share_machine(
        &mut self,
        source: Option<AccountKey>,
        out: &mut Vec<(Option<AccountKey>, Effect)>,
    ) {
        let machine = &self.machine;
        let shown = self.shown_key();
        for account in self.accounts.iter_mut().chain(self.adding.as_mut()) {
            if Arc::ptr_eq(&account.app.machine, machine) {
                continue;
            }
            if source == Some(account.key) {
                Arc::make_mut(&mut account.app).machine = Arc::clone(machine);
                continue;
            }
            let in_sight = Some(account.key) == shown
                || machine.voice.owner == Some(account.key)
                || !matches!(
                    account.app.voice.connection,
                    crate::voice::VoiceConnection::Idle
                );
            if !in_sight && account.app.machine.same_out_of_sight(machine) {
                continue;
            }
            let app = Arc::make_mut(&mut account.app);
            let old = Arc::clone(&app.machine);
            let effects = app.machine_changed(&old, Arc::clone(machine), &mut self.next_id);
            out.extend(
                effects
                    .into_iter()
                    .map(|effect| (Some(account.key), effect)),
            );
        }
    }

    /// The key of the account on screen ([`Client::shown`]); `None` only in the middle of a
    /// removal, before the account being added in place of the last one is made.
    fn shown_key(&self) -> Option<AccountKey> {
        self.adding
            .as_ref()
            .or_else(|| {
                self.front
                    .and_then(|front| self.accounts.iter().find(|account| account.key == front))
            })
            .or_else(|| self.accounts.first())
            .map(|account| account.key)
    }

    /// Rebuilds the client from what storage holds (see [`Client::from_load`]); the machine's
    /// clock and the id counter carry on. Returns the loads' effects.
    fn load(&mut self, load: ClientLoad) -> Vec<(Option<AccountKey>, Effect)> {
        let ClientLoad {
            machine: machine_settings,
            mut stored,
            accounts: mut loaded,
        } = load;
        // A key is listed once; `0` is never a key (`AccountKey::from_stored`).
        let mut seen = std::collections::BTreeSet::new();
        stored.accounts.retain(|record| seen.insert(record.key));
        let valid_accounts: std::collections::BTreeSet<_> =
            stored.accounts.iter().map(|record| record.key).collect();
        let mut machine_settings = machine_settings;
        machine_settings.desktop_tabs.normalize();
        machine_settings
            .desktop_tabs
            .tabs
            .retain(|tab| valid_accounts.contains(&tab.account));
        machine_settings.desktop_tabs.normalize();
        Arc::make_mut(&mut self.machine).settings = Some(machine_settings.clone());
        let past = stored
            .accounts
            .iter()
            .map(|record| record.key.get().saturating_add(1))
            .max()
            .unwrap_or(AccountKey::FIRST.get());
        self.next_key = stored.next_key.max(past).max(AccountKey::FIRST.get());
        stored.next_key = self.next_key;
        self.front = stored
            .front
            .filter(|front| stored.accounts.iter().any(|record| record.key == *front))
            .or_else(|| stored.accounts.first().map(|record| record.key));
        stored.front = self.front;
        Arc::make_mut(&mut self.machine).front = self.front;
        let clock = self.machine.clock;
        let new_app = |key: AccountKey, instance: Url, machine: &Arc<Machine>| {
            let mut app = App::new(CoreConfig::new(instance));
            app.set_key(key);
            app.notif_settings.set_clock(clock);
            app.machine = Arc::clone(machine);
            Arc::new(app)
        };
        let mut starts = Vec::new();
        self.token_unreadable = loaded
            .iter()
            .filter(|account| account.token_unreadable)
            .map(|account| account.key)
            .collect();
        self.accounts = stored
            .accounts
            .iter()
            .map(|record| {
                let kept = loaded
                    .iter()
                    .position(|account| account.key == record.key)
                    .map(|at| loaded.swap_remove(at));
                let (token, local, cached_ready) = match kept {
                    Some(LoadedAccount {
                        token,
                        local,
                        cached_ready,
                        ..
                    }) => (token, local, cached_ready),
                    None => (None, AccountLocal::new(record.instance.clone()), None),
                };
                let mut local = local;
                // The token is the record's instance's: the account starts there, whatever
                // instance its kept half names.
                if local.instance_url != record.instance {
                    tracing::debug!(
                        account = %record.key,
                        "the kept half names another instance than the record; the record's is used"
                    );
                    local.instance_url = record.instance.clone();
                }
                let app = new_app(record.key, record.instance.clone(), &self.machine);
                starts.push((record.key, token, local, cached_ready));
                Account {
                    key: record.key,
                    app,
                }
            })
            .collect();
        for account in &loaded {
            tracing::debug!(account = %account.key, "a loaded account no record names is ignored");
        }
        self.adding = None;
        if self.accounts.is_empty() {
            // Nothing stored: the login screen, as the logged-out start of one account, on
            // the instance last signed out of (review of plan Task 15, S1).
            let key = self.take_key();
            let instance = stored
                .last_instance
                .clone()
                .unwrap_or_else(|| self.default_instance.clone());
            self.adding = Some(Account {
                key,
                app: new_app(key, instance.clone(), &self.machine),
            });
            starts.push((key, None, AccountLocal::new(instance), None));
        }
        self.stored = Some(stored);
        let mut out = Vec::new();
        for (key, token, local, cached_ready) in starts {
            let settings = LocalSettings::join(machine_settings.clone(), local);
            let event = CoreEvent::Persisted(PersistResult::Loaded {
                token,
                settings,
                cached_ready,
            });
            self.deliver(key, event, &mut out);
        }
        if let Some(active) = self
            .machine
            .settings
            .as_ref()
            .filter(|settings| settings.desktop_tabs.enabled)
            .and_then(|settings| settings.desktop_tabs.active)
        {
            self.desktop_tab_action(&crate::desktop_tabs::DesktopTabAction::Select(active), &mut out);
        } else if let Some(front) = self.front {
            self.activate_account_tab(front, &mut out);
        }
        self.refresh_adding(&mut out);
        self.drop_orphan_link(&mut out);
        self.refresh_briefs(&mut out);
        self.refresh_appearance(&mut out);
        // The stores loaded before the briefs named them: none kept the badge and the tray
        // unless it is the first key's, so the client sets them, whatever the count.
        self.follow_shell(true, &mut out);
        out
    }

    /// A key never handed out before.
    fn take_key(&mut self) -> AccountKey {
        let key = AccountKey::from_stored(self.next_key.max(AccountKey::FIRST.get()))
            .unwrap_or(AccountKey::FIRST);
        self.next_key = key.get().saturating_add(1);
        if let Some(stored) = self.stored.as_mut() {
            stored.next_key = self.next_key;
        }
        key
    }

    /// Keeps the record of the account `key` in step with its signed-in user (plan Task
    /// 14): the first user it learns (its live `READY` or `Me`, or the login) fills a record
    /// without a user on the same instance, saves the list and asks for the token to be filed
    /// under the user id; a new username or avatar saves the list again. A user the record
    /// does not name, or one on another instance, leaves the record as it is (a login of one
    /// became an account of its own before it got here, [`Client::divert_login`]). The
    /// account being added, once its user is known, is recorded and comes to the front. A user
    /// listed on another path of the same origin is not recorded a second time: its token
    /// would be filed over the listed one's ([`Client::other_installation`], #29).
    /// Nothing for a client without records.
    fn follow_record(&mut self, key: AccountKey, out: &mut Vec<(Option<AccountKey>, Effect)>) {
        let Some(stored) = self.stored.as_ref() else {
            return;
        };
        let Some(account) = self.account(key) else {
            return;
        };
        let Some(user) = account.app.session.user() else {
            return;
        };
        let (user_id, username, avatar) = (user.id, user.username.clone(), user.avatar.clone());
        let instance = account.app.session.instance.clone();
        let unnamed = stored
            .accounts
            .iter()
            .find(|record| record.key == key)
            .is_none_or(|record| record.user_id.is_none());
        if unnamed && let Some(other) = self.other_installation(&instance, user_id) {
            tracing::debug!(
                account = %key,
                listed = %other,
                "that user is listed on another path of this origin; not recorded again"
            );
            return;
        }
        let rekey = match stored.accounts.iter().find(|record| record.key == key) {
            Some(record) => match record.user_id {
                // No user yet: the record takes its user, on the instance its token is for
                // (the record followed its login screen there, `follow_unnamed_record`).
                None => true,
                Some(known)
                    if known == user_id && same_installation(&record.instance, &instance) =>
                {
                    if record.username.as_ref() == Some(&username) && record.avatar == avatar {
                        return;
                    }
                    false
                }
                // Another user on this account's session, or a user on another instance than
                // the record's (ids are per instance): the record is kept.
                _ => {
                    tracing::debug!(
                        account = %key,
                        "a user the record does not name; the record is kept"
                    );
                    return;
                }
            },
            None => {
                let Some(adding) = self.adding.take_if(|adding| adding.key == key) else {
                    return;
                };
                // The account being added has signed in: it is recorded and comes to the
                // front.
                tracing::info!(account = %key, "the account being added is signed in");
                self.accounts.push(adding);
                self.front = Some(key);
                Arc::make_mut(&mut self.machine).front = Some(key);
                self.share_machine(None, out);
                true
            }
        };
        let next_key = self.next_key;
        let Some(stored) = self.stored.as_mut() else {
            return;
        };
        let record = AccountRecord {
            key,
            instance,
            user_id: Some(user_id),
            username: Some(username),
            avatar,
            collapsed: false,
        };
        match stored.accounts.iter_mut().find(|stored| stored.key == key) {
            Some(stored) => {
                stored.instance = record.instance;
                stored.user_id = record.user_id;
                stored.username = record.username;
                stored.avatar = record.avatar;
            }
            None => {
                stored.accounts.push(record);
                stored.front = Some(key);
            }
        }
        stored.next_key = next_key;
        stored.last_instance = None;
        out.push((
            None,
            Effect::Persist(PersistOp::SaveAccounts(stored.clone())),
        ));
        if rekey {
            out.push((
                Some(key),
                Effect::Persist(PersistOp::RekeyToken { user_id }),
            ));
        }
    }
}

/// The status a row of the tray's "Status" submenu picks, when `event` is one. The runtime
/// sends it as a machine event, a test may send it through the front: both fan it out
/// ([`Client::tray_status_to_the_others`]).
fn tray_status(event: &CoreEvent) -> Option<fluxer_proto::UserStatus> {
    match event {
        CoreEvent::User(UserAction::Shell(ShellAction::Tray(TrayAction::SetStatus(status)))) => {
            Some(status.clone())
        }
        _ => None,
    }
}

/// The row of the tray's "Accounts ▸" that `event` is, when it is one.
fn tray_accounts(event: &CoreEvent) -> Option<TrayAction> {
    match event {
        CoreEvent::User(UserAction::Shell(ShellAction::Tray(
            action @ (TrayAction::Account(_) | TrayAction::AddAccount),
        ))) => Some(action.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_machine_reaches_every_account() {
        let mut client = Client::new(CoreConfig::new(
            url::Url::parse("https://fluxer.example").expect("url"),
        ));
        let snapshot = client.snapshot();
        let effects = client.write_machine(|machine| machine.ui.sidebar_width = 300);
        assert!(effects.is_empty(), "{effects:?}");
        assert_eq!(client.machine().ui.sidebar_width, 300);
        assert!(Arc::ptr_eq(&client.shown().app.machine, client.machine()));
        // A snapshot taken before keeps the machine it had.
        assert_ne!(snapshot.machine.ui.sidebar_width, 300);
    }

    /// Finding 8 of the branch review: a snapshot with no account to show cannot be made, so
    /// `ClientSnapshot::shown` has one.
    #[test]
    fn a_snapshot_without_an_account_is_not_made() {
        let machine = Arc::new(Machine::default());
        assert!(ClientSnapshot::from_parts(Arc::clone(&machine), Vec::new(), None, None).is_none());
        let client = Client::new(CoreConfig::new(
            url::Url::parse("https://fluxer.example").expect("url"),
        ));
        let app = Arc::clone(&client.shown().app);
        let snapshot =
            ClientSnapshot::from_parts(machine, Vec::new(), None, Some((AccountKey::FIRST, app)))
                .expect("one being added");
        assert_eq!(snapshot.shown().0, AccountKey::FIRST);
    }
}

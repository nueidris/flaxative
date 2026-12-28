//! [`ClientEvent`] and [`ClientAction`]: what [`Client::apply`](crate::Client::apply) takes
//! (multi-instance spec §5.3).

use std::fmt;

use fluxer_proto::{ReadyPayload, Snowflake};
use secrecy::SecretString;
use url::Url;

use crate::client::AccountKey;
use crate::desktop_tabs::DesktopTabAction;
use crate::event::CoreEvent;
use crate::machine::settings::{AccountLocal, AccountsStored, MachineSettings};

/// One input to [`Client::apply`](crate::Client::apply): an event and who it is for.
#[derive(Clone, Debug)]
pub enum ClientEvent {
    /// For this account: its gateway, its REST answers, its timers, a view that names it.
    Account(AccountKey, CoreEvent),
    /// For the account shown (the one being added, else the front one), or for the machine
    /// (sorted by scope, multi-instance plan Task 10).
    Front(CoreEvent),
    /// For the machine: audio, capture, the updater, the shell, the overlay, games.
    Machine(CoreEvent),
    /// About the accounts themselves.
    Client(ClientAction),
    /// What storage held at startup (multi-instance plan, Task 14): the client is rebuilt
    /// from it, as [`Client::from_load`](crate::Client::from_load) builds one. Sent once,
    /// before any other event; it takes the place of
    /// [`PersistResult::Loaded`](crate::PersistResult::Loaded) at the runtime's boundary.
    Loaded(Box<ClientLoad>),
}

/// What is done to the accounts themselves (spec §6): bring one to the front, add one,
/// sign one out, remove one, move one in the rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientAction {
    /// Change the native window's machine-wide channel-tab strip.
    DesktopTab(DesktopTabAction),
    /// Show this account.
    BringToFront(AccountKey),
    /// Start adding an account; the instance field is prefilled with `instance`.
    StartAdding { instance: Option<Url> },
    /// The instance the command line names (`--instance`, `FLUXER_INSTANCE`, the
    /// devserver's), at the start (#1360): the account on that instance comes to the front;
    /// with none, an account is being added there, as `StartAdding` with that instance does.
    /// No other account is changed.
    StartOn { instance: Url },
    /// Back out of adding: the key handed out for it is burnt (plan decision 5).
    CancelAdding,
    /// Sign this account out and forget it: its record, its files, its cache and its
    /// keyring entries go (spec §10.2).
    Remove(AccountKey),
    /// Sign this account out and keep it ("Log out" of the Accounts tab's row): its own
    /// `UserAction::Logout`, as the user settings' "Log out" of the account in front. The
    /// account stays listed, signed out, with its local data (Charles, 2026-11-25).
    LogOut(AccountKey),
    /// Move this account one place up or down in the rail.
    Move { key: AccountKey, up: bool },
    /// Collapse (`true`) or expand this account's group of the rail (#1576). Kept with its
    /// record, on this machine; nothing is brought to the front.
    SetCollapsed { key: AccountKey, collapsed: bool },
    /// A click on a notification of this account (spec §7): the account comes to the front,
    /// its settings close when they are open, and it goes to the message.
    NotificationClicked {
        key: AccountKey,
        channel_id: Snowflake,
        message_id: Snowflake,
        scope: Option<crate::NotificationScope>,
    },
}

/// What storage holds for the client (spec §10.1): the machine's half of the settings, the
/// account list, and what each listed account keeps.
///
/// Its `Debug` shows keys and counts only: the records name users.
#[derive(Clone)]
pub struct ClientLoad {
    /// The machine's half of the settings (`settings.toml`).
    pub machine: MachineSettings,
    /// The accounts in rail order, the one in front, the next key.
    pub stored: AccountsStored,
    /// What each account keeps. An account of `stored` without an entry here starts with
    /// nothing ([`AccountLocal::new`] on its record's instance); an entry no record names
    /// is ignored.
    pub accounts: Vec<LoadedAccount>,
}

impl fmt::Debug for ClientLoad {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientLoad")
            .field(
                "stored",
                &self
                    .stored
                    .accounts
                    .iter()
                    .map(|record| record.key.to_string())
                    .collect::<Vec<_>>(),
            )
            .field("front", &self.stored.front.map(|key| key.to_string()))
            .field("next_key", &self.stored.next_key)
            .field("accounts", &self.accounts)
            .finish_non_exhaustive()
    }
}

/// What one account keeps: its token (from the keyring), its half of the settings
/// (`accounts/<key>/account.toml`) and the `READY` of its last session (its cache).
///
/// Its `Debug` shows the key and what is there, never the token, the drafts or the cached
/// state.
#[derive(Clone)]
pub struct LoadedAccount {
    pub key: AccountKey,
    pub token: Option<SecretString>,
    pub local: AccountLocal,
    pub cached_ready: Option<Box<ReadyPayload>>,
    /// The keyring could not be read (locked, refused, not up yet): `token` is `None` for
    /// that reason, not because none is stored. Nothing that assumes "no token" (the command
    /// line's instance picked on its login screen) is done to the account then (review of
    /// #1408, F4).
    pub token_unreadable: bool,
}

impl fmt::Debug for LoadedAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoadedAccount")
            .field("key", &self.key.to_string())
            .field("token", &self.token.is_some())
            .field("cached_ready", &self.cached_ready.is_some())
            .field("token_unreadable", &self.token_unreadable)
            .finish_non_exhaustive()
    }
}

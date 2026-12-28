//! An account that is not fine, while others are signed in (multi-instance spec §6.4, plan
//! Task 21): what the content area shows beside the guild rail instead of the account's
//! screens.
//!
//! | State | Content |
//! |---|---|
//! | connecting, or the instance unreachable | today's start-up screen; unreachable, its connection-issues row names the instance ("Connection issues with elsewhere.example?") |
//! | signed out: token refused (remotely), or "Log out" (which keeps the account, Charles 2026-11-25) | the login screen for that instance, the username prefilled, with "Remove this account", which asks first with the Accounts tab's confirm ("Remove {name}") |
//!
//! [`state`] says which, from the client; [`view`] draws it with the rail beside it, the
//! rail of every account ([`rail`]). With one
//! account (or while an account is being added, [`super::add_account`]) there is none: the
//! window shows today's start-up and login screens on their own, unchanged.
//!
//! Any listed account that is signed out counts as refused here: its token is gone, and
//! signing in again or removing it are the ways forward. A login on it as its own user is
//! accepted into it; as another user it adds that account and leaves this one as it was
//! (`flaxative-core`'s `client::accounts`).

use flaxative_core::machine::AccountHealth;
use flaxative_core::{AccountKey, App, Auth, ClientSnapshot};
use url::Url;

use super::{RailModel, guild_rail, rail_model};
use crate::Element;
use crate::app::Local;
use crate::message::UiMessage;
use crate::screens::{login, settings, startup};

/// What the content area shows for the account in front when it is not fine. See the
/// [module](self).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountState {
    /// The start-up screen: a stored token is checked, or the account connects. `host`
    /// names the instance when it cannot be reached ([`AccountHealth::Unreachable`]).
    Connecting { host: Option<String> },
    /// The login screen of the account `key`, whose token is gone, with "Remove this
    /// account"; `username` (who it was signed in as, from its record) prefills the login
    /// field.
    Rejected {
        key: AccountKey,
        username: Option<String>,
    },
}

/// The state of the account `snapshot` shows, when it is listed among several and not
/// fine; `None` with one account, while one is being added, or for an account signed in
/// and connected (its screens show).
#[must_use]
pub fn state(snapshot: &ClientSnapshot) -> Option<AccountState> {
    if snapshot.accounts.len() < 2 || snapshot.adding.is_some() {
        return None;
    }
    let (key, app) = snapshot.shown();
    if startup::shown(app) {
        let unreachable = health_of(snapshot, key, app) == AccountHealth::Unreachable;
        return Some(AccountState::Connecting {
            host: unreachable.then(|| host(&app.session.instance)),
        });
    }
    match app.session.auth {
        Auth::LoggedIn { .. } => None,
        Auth::LoggedOut { .. }
        | Auth::Discovering
        | Auth::LoggingIn
        | Auth::AwaitingTotp { .. }
        | Auth::Registering
        | Auth::Recovering
        | Auth::Browser
        | Auth::Identifying => Some(AccountState::Rejected {
            key,
            username: snapshot
                .record(key)
                .and_then(|record| record.username.clone()),
        }),
    }
}

/// How account `key` stands: as the machine lists it (which knows a listed account signed
/// out since a restart is refused), else from its store alone.
fn health_of(snapshot: &ClientSnapshot, key: AccountKey, app: &App) -> AccountHealth {
    snapshot
        .machine
        .accounts
        .iter()
        .find(|brief| brief.key == key)
        .map_or_else(|| flaxative_core::client::health(app), |brief| brief.health)
}

/// The instance as the connection-issues row names it: its host without `www.`, with the
/// port when the URL gives one (`localhost:4568`), as the rail's group labels name hosts.
#[must_use]
pub fn host(instance: &Url) -> String {
    let host = instance.host_str().unwrap_or_default();
    let host = host.strip_prefix("www.").unwrap_or(host);
    match instance.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

/// Puts the refused account's username into the login field ([`login::Form::prefill_login`]),
/// when `snapshot` shows one.
pub fn prefill(snapshot: &ClientSnapshot, form: &mut login::Form) {
    if let Some(AccountState::Rejected {
        username: Some(username),
        ..
    }) = state(snapshot)
    {
        form.prefill_login(&username);
    }
}

/// The guild rail beside `state` ([`rail_model`] of `snapshot`, plan Task 20). A refused
/// account's group has only its home button, with the warning mark (spec §6.4), also when
/// its store alone does not say it was refused (signed out, or signing in again): no
/// community items and no "+", which a signed-out account could not use.
#[must_use]
pub fn rail(snapshot: &ClientSnapshot, state: &AccountState) -> RailModel {
    let mut rail = rail_model(snapshot);
    if let AccountState::Rejected { key, .. } = state
        && let Some(group) = rail.groups.iter_mut().find(|group| group.key == *key)
    {
        group.health = AccountHealth::Rejected;
        group.collapsed = false;
        group.rail_dms.clear();
        group.guilds.clear();
    }
    rail
}

/// Draws `state` for the account `app` in the content area, the rail `rail` beside it.
pub fn view<'a>(
    state: &AccountState,
    app: &'a App,
    local: &'a Local,
    rail: &RailModel,
) -> Element<'a, UiMessage> {
    let mut removing = None;
    let content: Element<'a, UiMessage> = match state {
        AccountState::Connecting { host } => startup::view(
            &startup::model(app, local.startup_quote, local.startup_waited).with_host(host.clone()),
            local.media.elapsed,
            super::media::reduced_motion(app),
        )
        .map(UiMessage::Startup),
        AccountState::Rejected { key, username } => {
            let key = *key;
            removing = (local.removing_account == Some(key)).then(|| {
                settings::accounts::Removing::new(
                    key,
                    username.as_deref(),
                    &host(&app.session.instance),
                )
            });
            login::view_with(
                &login::model(app),
                &login::register::model(app, login::today(app)),
                &local.login,
                login::Options {
                    back: false,
                    remove: true,
                },
            )
            .map(move |message| match message {
                // It asks first, as the Accounts tab's "Remove account" does (review of
                // #1455, finding 1): the account's local data goes with it.
                login::Message::RemoveAccount => {
                    UiMessage::AccountRemoval(settings::accounts::Message::Remove(key))
                }
                message => UiMessage::Login(message),
            })
        }
    };
    // The confirm is over the whole window, the rail too, as the Accounts tab's.
    let keys = local.removing_account.is_none();
    let rail = guild_rail::view(rail, &local.media, false, None, keys, false).map(UiMessage::Main);
    settings::accounts::over(
        guild_rail::beside(rail, content),
        removing.as_ref(),
        UiMessage::AccountRemoval,
    )
}

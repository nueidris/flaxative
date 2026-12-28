//! [`health`]: how one account's connection stands (multi-instance spec §6.4, plan Task 16).

use crate::app::App;
use crate::error::AuthError;
use crate::event::GatewayState;
use crate::machine::AccountHealth;
use crate::machine::settings::AccountRecord;
use crate::session::Auth;

/// How the account's connection stands, from its session alone:
///
/// - [`AccountHealth::Rejected`] once the instance refused its token (the gateway's
///   `AuthFailed`, or a 401: the session ended with "session expired");
/// - [`AccountHealth::Unreachable`] after the existing network-failure state: the stored
///   token's check could not reach the instance and waits to try again
///   ([`Session::restore_retrying`](crate::Session::restore_retrying), the start-up
///   screen's "connection issues"), or a check that ended on a network failure;
/// - [`AccountHealth::Connecting`] while the stored token is checked, and while signed in
///   until the gateway's session is live (connecting, identifying, resuming, reconnecting);
/// - [`AccountHealth::Online`] otherwise (a live session, or a login screen nobody failed).
///
/// A gateway `AuthFailed` left over in a session signed in since counts as connecting.
/// What the session alone cannot tell, a listed account signed out since it was signed in
/// (its token rejected before a restart), is [`listed_health`]'s.
#[must_use]
pub fn health(app: &App) -> AccountHealth {
    let session = &app.session;
    match &session.auth {
        Auth::LoggedOut {
            error: Some(AuthError::SessionExpired),
        } => AccountHealth::Rejected,
        Auth::LoggedOut {
            error: Some(AuthError::Network(_)),
        } => AccountHealth::Unreachable,
        // Signed in, the gateway's `AuthFailed` is left from before: that report signs the
        // session out at once, so a session signed in since has its new connection on the way.
        Auth::LoggedIn { .. } if session.gateway == GatewayState::AuthFailed => {
            AccountHealth::Connecting
        }
        _ if session.gateway == GatewayState::AuthFailed => AccountHealth::Rejected,
        _ if session.restore_retrying() => AccountHealth::Unreachable,
        _ if session.is_restoring() => AccountHealth::Connecting,
        Auth::LoggedIn { .. } => match session.gateway {
            GatewayState::Ready { .. } => AccountHealth::Online,
            GatewayState::AuthFailed
            | GatewayState::Disconnected
            | GatewayState::Connecting
            | GatewayState::Identifying
            | GatewayState::Resuming
            | GatewayState::Reconnecting => AccountHealth::Connecting,
        },
        Auth::LoggedOut { .. }
        | Auth::Discovering
        | Auth::LoggingIn
        | Auth::AwaitingTotp { .. }
        | Auth::Identifying
        | Auth::Registering
        | Auth::Recovering
        | Auth::Browser => AccountHealth::Online,
    }
}

/// How listed account `app` stands, with its record (`None` for a client that keeps no
/// records): [`health`], except that an account whose record names a user but which is not
/// signed in, nor checking a stored token, is [`AccountHealth::Rejected`]: signed out, its
/// token refused or ended by "Log out" (which keeps the account since Charles's decision
/// of 2026-11-25). Both keep the warning mark and "Expired" until the account signs in again
/// or is removed (spec §6.4, §10.2), also after a restart, a failed login on its screen or
/// an attempt that moved to another account: storage keeps nothing that tells them apart
/// after a restart, so they are one state. A record without a user (signed out before the
/// upgrade) is a login screen nobody failed.
#[must_use]
pub(crate) fn listed_health(app: &App, record: Option<&AccountRecord>) -> AccountHealth {
    let health = health(app);
    let signed_in_once = record.is_some_and(|record| record.user_id.is_some());
    if health == AccountHealth::Online && signed_in_once && app.session.user().is_none() {
        AccountHealth::Rejected
    } else {
        health
    }
}

//! What the runtime carries out for server administration (Server administration 22, spec §9):
//!
//! | Asked for | Carried out with |
//! |---|---|
//! | the `ApiRequest`s of Server administration 9a (community, roles, channels, members, bans, invites, RTC regions) | [`perform`]: one `fluxer-api` call each, answered with its `ApiResult` |
//! | `UpdateGuild` with a picked icon or banner | the file read through the [`UploadReader`] and sent as `data:<type>;base64,…` ([`image_data_uri`]) |
//! | the identity check (`UpdateGuild`, `DeleteGuild`, `TransferOwnership`) | the user's answer merged into the body and dropped; the sudo token kept by [`SudoTokens`] |
//!
//! The sudo token (`X-Fluxer-Sudo-Mode-JWT`) lives only here, in memory, as the original's
//! `feat/auth/state/AuthSudo.ts`: kept for [`SUDO_TOKEN_LIFETIME`] after it was received,
//! replaced by the one each later answer carries, sent on the sudo-capable requests, dropped
//! when the server asks for the check again (`RestTransport.ts`, `sudo.invalidate()`) and when
//! the session ends. The store only hears until when a token is held
//! ([`CoreEvent::SudoToken`]). Neither the token, the password nor the code is logged.

use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use flaxative_core::admin::SudoAnswer;
use flaxative_core::{ApiRequest, ApiResult, CoreEvent};
use fluxer_api::{ApiClient, ApiError, SudoToken};
use fluxer_proto::Timestamp;
use fluxer_proto::models::{GuildDeleteRequest, SudoVerification, TransferOwnershipRequest};

pub use crate::dailyuse_rt::image_data_uri;
use crate::upload_rt::UploadReader;

/// How long a sudo token is used after it was received: 4.5 minutes, as the original
/// (`AuthSudo.ts` `setToken`), a little under the server's own lifetime.
pub const SUDO_TOKEN_LIFETIME: Duration = Duration::from_secs(270);

/// The clock [`SudoTokens`] measures a token's age with.
pub type Clock = Arc<dyn Fn() -> Instant + Send + Sync>;

/// Tells the store something (a [`CoreEvent::SudoToken`]) on behalf of a request.
pub type Report = Arc<dyn Fn(CoreEvent) + Send + Sync>;

/// The sudo token the runtime holds, shared by the requests in flight.
#[derive(Clone)]
pub struct SudoTokens {
    held: Arc<Mutex<Held>>,
    clock: Clock,
}

#[derive(Default)]
struct Held {
    /// The token and when it stops being used.
    token: Option<(SudoToken, Instant)>,
    /// Counts the sessions: a token answered to a request of an earlier session is not kept.
    session: u64,
}

impl Default for SudoTokens {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for SudoTokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SudoTokens")
            .field("holds", &self.holds())
            .finish_non_exhaustive()
    }
}

impl SudoTokens {
    /// No token yet; ages measured with the system's monotonic clock.
    #[must_use]
    pub fn new() -> Self {
        Self::with_clock(Arc::new(Instant::now))
    }

    /// No token yet; ages measured with `clock` (tests move it forward).
    #[must_use]
    pub fn with_clock(clock: Clock) -> Self {
        Self {
            held: Arc::default(),
            clock,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The token to send, if one is held and younger than [`SUDO_TOKEN_LIFETIME`]; an
    /// expired one is dropped.
    #[must_use]
    pub fn current(&self) -> Option<SudoToken> {
        let now = (self.clock)();
        let mut held = self.lock();
        match &held.token {
            Some((token, until)) if now < *until => Some(token.clone()),
            Some(_) => {
                held.token = None;
                None
            }
            None => None,
        }
    }

    /// Whether a token is held that may still be sent.
    #[must_use]
    pub fn holds(&self) -> bool {
        self.current().is_some()
    }

    /// The session ended (logout, another account): the token is dropped, and the answers
    /// of requests made before do not bring one back.
    pub fn end_session(&self) {
        let mut held = self.lock();
        held.token = None;
        held.session = held.session.wrapping_add(1);
    }

    /// The token for the requests made from now on, telling the store through `report`
    /// when one is received.
    #[must_use]
    pub fn scope(&self, report: Option<Report>) -> SudoScope {
        let session = self.lock().session;
        SudoScope {
            tokens: self.clone(),
            session,
            report,
        }
    }

    /// Keeps `token`, received now under `session`; when the store should hear of it, until
    /// when it is held.
    fn keep(&self, token: SudoToken, session: u64) -> Option<Timestamp> {
        let now = (self.clock)();
        let mut held = self.lock();
        if held.session != session {
            return None;
        }
        held.token = Some((token, now + SUDO_TOKEN_LIFETIME));
        drop(held);
        let until = SystemTime::now() + SUDO_TOKEN_LIFETIME;
        let millis = until.duration_since(UNIX_EPOCH).ok()?.as_millis();
        Timestamp::from_unix_millis(i64::try_from(millis).ok()?)
    }

    /// The server asked for the check again: the token it had (if any) is no longer good.
    fn invalidate(&self, session: u64) {
        let mut held = self.lock();
        if held.session == session {
            held.token = None;
        }
    }
}

/// The sudo token as one request sees it: the token to send, and where a new one goes.
#[derive(Clone)]
pub struct SudoScope {
    tokens: SudoTokens,
    session: u64,
    report: Option<Report>,
}

impl fmt::Debug for SudoScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SudoScope")
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

impl SudoScope {
    /// `client`, carrying the held token, if any.
    pub(crate) fn client(&self, client: &ApiClient) -> ApiClient {
        match self.tokens.current() {
            Some(token) => client.with_sudo_token(token),
            None => client.clone(),
        }
    }

    /// An answer carried `token`: it replaces the held one, and the store hears until when.
    pub(crate) fn received(&self, token: Option<SudoToken>) {
        let Some(token) = token else {
            return;
        };
        if let Some(valid_until) = self.tokens.keep(token, self.session) {
            tracing::debug!("holding a sudo token");
            if let Some(report) = &self.report {
                report(CoreEvent::SudoToken { valid_until });
            }
        }
    }

    /// A sudo-capable request failed with `error`.
    pub(crate) fn failed(&self, error: &ApiError) {
        if error.is_sudo_required() {
            self.tokens.invalidate(self.session);
        }
    }
}

/// Whether [`perform`] carries `req` out: the requests of Server administration 9a.
#[must_use]
pub fn handles(req: &ApiRequest) -> bool {
    matches!(
        req,
        ApiRequest::UpdateGuild { .. }
            | ApiRequest::DeleteGuild { .. }
            | ApiRequest::TransferOwnership { .. }
            | ApiRequest::CreateRole { .. }
            | ApiRequest::UpdateRole { .. }
            | ApiRequest::DeleteRole { .. }
            | ApiRequest::UpdateRolePositions { .. }
            | ApiRequest::UpdateChannel { .. }
            | ApiRequest::UpdateChannelPositions { .. }
            | ApiRequest::FetchFollowerStats { .. }
            | ApiRequest::UpdateMember { .. }
            | ApiRequest::UpdateOwnMember { .. }
            | ApiRequest::AddMemberRole { .. }
            | ApiRequest::RemoveMemberRole { .. }
            | ApiRequest::AddOwnMemberRole { .. }
            | ApiRequest::RemoveOwnMemberRole { .. }
            | ApiRequest::UpdateSelfAssignableRoleSections { .. }
            | ApiRequest::KickMember { .. }
            | ApiRequest::BanMember { .. }
            | ApiRequest::FetchBans { .. }
            | ApiRequest::UnbanMember { .. }
            | ApiRequest::SearchMembers { .. }
            | ApiRequest::FetchGuildInvites { .. }
            | ApiRequest::DeleteInvite { .. }
            | ApiRequest::FetchRtcRegions { .. }
    )
}

/// The identity check's fields for the body: the answer's, or none on a first try. The
/// answer is consumed.
fn verification(answer: Option<SudoAnswer>) -> SudoVerification {
    answer
        .map(SudoAnswer::into_verification)
        .unwrap_or_default()
}

/// Makes the REST call for one of the administration requests ([`handles`]). Nothing is
/// retried but the GETs (by `fluxer-api`) and the role order (`update_role_positions`); a
/// sudo-capable request carries the held token and the user's answer, and a token in its
/// answer is kept in `sudo`. Any other request fails with 501 `CLIENT_NOT_WIRED` without
/// calling the server.
///
/// # Errors
///
/// The server's refusal or the transport's failure, as `fluxer-api` reports it; a picked
/// image that cannot be read (see [`image_data_uri`]).
#[allow(clippy::too_many_lines, reason = "one short arm per request")]
pub async fn perform(
    client: &ApiClient,
    files: &dyn UploadReader,
    sudo: &SudoScope,
    req: ApiRequest,
) -> Result<ApiResult, ApiError> {
    Ok(match req {
        ApiRequest::UpdateGuild {
            guild_id,
            mut request,
            icon,
            banner,
            sudo: answer,
        } => {
            if let Some(file) = icon {
                request.icon = Some(Some(image_data_uri(files, &file).await?));
            }
            if let Some(file) = banner {
                request.banner = Some(Some(image_data_uri(files, &file).await?));
            }
            request.sudo = verification(answer);
            let answered = sudo.client(client).update_guild(guild_id, &request).await;
            drop(request);
            let answered = answered.inspect_err(|error| sudo.failed(error))?;
            sudo.received(answered.token);
            ApiResult::GuildUpdated(Box::new(answered.value))
        }
        ApiRequest::DeleteGuild {
            guild_id,
            sudo: answer,
        } => {
            let request = GuildDeleteRequest {
                sudo: verification(answer),
            };
            let answered = sudo.client(client).delete_guild(guild_id, &request).await;
            drop(request);
            let answered = answered.inspect_err(|error| sudo.failed(error))?;
            sudo.received(answered.token);
            ApiResult::GuildDeleted { guild_id }
        }
        ApiRequest::TransferOwnership {
            guild_id,
            new_owner_id,
            sudo: answer,
        } => {
            let request = TransferOwnershipRequest {
                new_owner_id,
                sudo: verification(answer),
            };
            let answered = sudo
                .client(client)
                .transfer_ownership(guild_id, &request)
                .await;
            drop(request);
            let answered = answered.inspect_err(|error| sudo.failed(error))?;
            sudo.received(answered.token);
            ApiResult::OwnershipTransferred(Box::new(answered.value))
        }
        ApiRequest::CreateRole { guild_id, request } => ApiResult::RoleCreated {
            guild_id,
            role: Box::new(client.create_role(guild_id, &request).await?),
        },
        ApiRequest::UpdateRole {
            guild_id,
            role_id,
            request,
        } => ApiResult::RoleUpdated {
            guild_id,
            role: Box::new(client.update_role(guild_id, role_id, &request).await?),
        },
        ApiRequest::DeleteRole { guild_id, role_id } => {
            client.delete_role(guild_id, role_id).await?;
            ApiResult::RoleDeleted { guild_id, role_id }
        }
        ApiRequest::UpdateRolePositions {
            guild_id,
            positions,
        } => {
            client.update_role_positions(guild_id, &positions).await?;
            ApiResult::RolePositionsUpdated { guild_id }
        }
        ApiRequest::UpdateChannel {
            channel_id,
            request,
        } => {
            ApiResult::ChannelUpdated(Box::new(client.update_channel(channel_id, &request).await?))
        }
        ApiRequest::UpdateChannelPositions {
            guild_id,
            positions,
        } => {
            client
                .update_channel_positions(guild_id, &positions)
                .await?;
            ApiResult::ChannelPositionsUpdated { guild_id }
        }
        ApiRequest::FetchFollowerStats { channel_id } => ApiResult::FollowerStats {
            channel_id,
            stats: client.follower_stats(channel_id).await?,
        },
        ApiRequest::UpdateMember {
            guild_id,
            user_id,
            request,
        } => ApiResult::MemberUpdated {
            guild_id,
            member: Box::new(client.update_member(guild_id, user_id, &request).await?),
        },
        ApiRequest::UpdateOwnMember { guild_id, request } => ApiResult::OwnMemberUpdated {
            guild_id,
            member: Box::new(client.update_own_member(guild_id, &request).await?),
        },
        ApiRequest::AddMemberRole {
            guild_id,
            user_id,
            role_id,
        } => {
            client.add_member_role(guild_id, user_id, role_id).await?;
            ApiResult::MemberRoleAdded {
                guild_id,
                user_id,
                role_id,
            }
        }
        ApiRequest::RemoveMemberRole {
            guild_id,
            user_id,
            role_id,
        } => {
            client
                .remove_member_role(guild_id, user_id, role_id)
                .await?;
            ApiResult::MemberRoleRemoved {
                guild_id,
                user_id,
                role_id,
            }
        }
        ApiRequest::AddOwnMemberRole { guild_id, user_id, role_id } => {
            client.add_own_member_role(guild_id, role_id).await?;
            ApiResult::MemberRoleAdded {
                guild_id,
                user_id,
                role_id,
            }
        }
        ApiRequest::RemoveOwnMemberRole { guild_id, user_id, role_id } => {
            client.remove_own_member_role(guild_id, role_id).await?;
            ApiResult::MemberRoleRemoved {
                guild_id,
                user_id,
                role_id,
            }
        }
        ApiRequest::UpdateSelfAssignableRoleSections { guild_id, request } => {
            ApiResult::SelfAssignableRoleSectionsUpdated {
                guild_id,
                sections: client
                    .update_self_assignable_role_sections(guild_id, &request)
                    .await?,
            }
        }
        ApiRequest::KickMember { guild_id, user_id } => {
            client.kick_member(guild_id, user_id).await?;
            ApiResult::MemberKicked { guild_id, user_id }
        }
        ApiRequest::BanMember {
            guild_id,
            user_id,
            request,
        } => {
            client.ban_member(guild_id, user_id, &request).await?;
            ApiResult::MemberBanned { guild_id, user_id }
        }
        ApiRequest::FetchBans { guild_id } => ApiResult::Bans {
            guild_id,
            bans: client.list_bans(guild_id).await?,
        },
        ApiRequest::UnbanMember { guild_id, user_id } => {
            client.unban_member(guild_id, user_id).await?;
            ApiResult::MemberUnbanned { guild_id, user_id }
        }
        ApiRequest::SearchMembers {
            guild_id,
            seq,
            request,
        } => ApiResult::MembersFound {
            guild_id,
            seq,
            response: Box::new(client.search_members(guild_id, &request).await?),
        },
        ApiRequest::FetchGuildInvites { guild_id } => ApiResult::GuildInvites {
            guild_id,
            invites: client.list_guild_invites(guild_id).await?,
        },
        ApiRequest::DeleteInvite { code } => {
            client.delete_invite(&code).await?;
            ApiResult::InviteDeleted { code }
        }
        ApiRequest::FetchRtcRegions { channel_id } => ApiResult::RtcRegions {
            channel_id,
            regions: client.rtc_regions(channel_id).await?,
        },
        _ => {
            return Err(ApiError::Http {
                status: 501,
                code: Some("CLIENT_NOT_WIRED".to_owned()),
                message: "not a server administration request".to_owned(),
            });
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_expires_after_four_and_a_half_minutes() {
        let now = Arc::new(Mutex::new(Instant::now()));
        let clock: Clock = {
            let now = Arc::clone(&now);
            Arc::new(move || *now.lock().unwrap())
        };
        let tokens = SudoTokens::with_clock(clock);
        let scope = tokens.scope(None);
        scope.received(Some(SudoToken::new("t")));
        assert!(tokens.holds());
        *now.lock().unwrap() += SUDO_TOKEN_LIFETIME - Duration::from_secs(1);
        assert!(tokens.holds());
        *now.lock().unwrap() += Duration::from_secs(1);
        assert!(!tokens.holds());
    }

    #[test]
    fn a_late_answer_of_an_ended_session_brings_no_token_back() {
        let tokens = SudoTokens::new();
        let scope = tokens.scope(None);
        tokens.end_session();
        scope.received(Some(SudoToken::new("t")));
        assert!(!tokens.holds());
        tokens.scope(None).received(Some(SudoToken::new("u")));
        assert!(tokens.holds());
    }

    #[test]
    fn sudo_required_drops_the_token() {
        let tokens = SudoTokens::new();
        let scope = tokens.scope(None);
        scope.received(Some(SudoToken::new("t")));
        scope.failed(&ApiError::Http {
            status: 400,
            code: Some("INVALID_FORM_BODY".to_owned()),
            message: String::new(),
        });
        assert!(tokens.holds());
        scope.failed(&ApiError::Http {
            status: 403,
            code: Some("SUDO_MODE_REQUIRED".to_owned()),
            message: String::new(),
        });
        assert!(!tokens.holds());
    }

    #[test]
    fn debug_shows_no_token() {
        let tokens = SudoTokens::new();
        tokens
            .scope(None)
            .received(Some(SudoToken::new("secret-jwt")));
        assert!(!format!("{tokens:?} {:?}", tokens.scope(None)).contains("secret-jwt"));
    }
}

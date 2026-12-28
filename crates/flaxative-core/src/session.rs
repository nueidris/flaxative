//! The session domain: which instance, who is logged in, and the login flow.
//!
//! ```text
//! LoggedOut --SubmitLogin--> Discovering --Discover ok--> LoggingIn --Login ok--> LoggedIn
//!     ^      (endpoints known: straight to LoggingIn)         |
//!     |                                                       +--Login mfa--> AwaitingTotp
//!     |                                                                           |
//!     +--- failure / Logout / 401 / gateway AuthFailed            LoginTotp ok--> LoggedIn
//! ```
//!
//! A token found in the keyring at startup skips the credentials (Task 12):
//!
//! ```text
//! LoggedOut --Persisted(Loaded{token})--> Discovering --Discover ok--> LoggingIn (`Me` sent
//!     ^                                                                 |   with the token)
//!     +--- 401: token cleared                                           +--Me ok--> LoggedIn
//! ```
//!
//! Any other failure of that check (no network, a server error) says nothing about the token:
//! it stays, and the check starts again after a wait that doubles from
//! [`RESTORE_RETRY_FIRST`] up to [`RESTORE_RETRY_MAX`], as the gateway's first connection does
//! (#1320). The UI keeps its start-up screen meanwhile; `Logout` ends the attempt and clears
//! the token.
//!
//! Registration (#1349) runs on the same states, with [`Auth::Registering`] while the form
//! is on its way; [`crate::registration`] draws its flow. So does "Forgot your password?"
//! (#1350), with [`Auth::Recovering`] while a recovery request is on its way;
//! [`crate::recovery`] draws its flow. An instance that advertises it asks for the login first
//! (official fluxer #4950), with [`Auth::Identifying`] while one of those requests is on its
//! way; [`crate::identify`] draws its flow.
//!
//! Most REST answers carry no request id, so they are matched by state: an answer that arrives
//! in a state that is not waiting for it (the user cancelled meanwhile) is dropped. A discovery
//! answer names its request and the instance asked ([`ApiResult::Discovered`]), as everything
//! after it goes where it says; so do a password login's and its second factor's
//! ([`ApiResult::LoginAnswered`], [`ApiResult::LoginTotpAnswered`]), as a second attempt waits in
//! the same state as the cancelled first. Failures carry the [`EffectId`] and are matched by it; an
//! unauthorized answer to a request of before the login says nothing about the login's token.

use fluxer_proto::limits::LimitConfig;
use fluxer_proto::models::GifConfig;
use fluxer_proto::{
    AuthToken, EmailCodePurpose, EmailCodeSendResponse, EmailCodeVerifyResponse, Endpoints,
    GatewayEvent, IdentifiedAccount, IdentifiedRegistration, IdentifiedRegistrationMode,
    IdentifyRequest, IdentifyResponse, LoginResponse, RegisterResponse,
    SelfAssignableRolesAssignment, SignInMethod, SoundboardSound, Timestamp, UserPartial,
    UserPrivate, UserSettings, WellKnown,
};
use secrecy::{ExposeSecret, SecretString};
use std::collections::HashMap;
use std::time::Duration;

use url::Url;

use crate::app::same_installation;
use crate::browser_signin::{self, BrowserAction, BrowserFailure, BrowserSignIn, Outcome};
use crate::effect::{ApiRequest, Effect, Effects, PersistOp};
use crate::error::{AuthError, CoreError};
use crate::event::{ApiResult, CoreEvent, GatewayState, PersistResult, UserAction};
use crate::identify::{
    self, Identify, IdentifyAction, IdentifyError, IdentifyStep, Refusal, Request,
};
use crate::ids::{EffectId, TimerId};
use crate::recovery::{self, LinkStep, Recovery, RecoveryAction};
use crate::registration::{
    Registration, RegistrationError, RegistrationForm, collect_field_errors,
};
use crate::status_page::StatusWatch;

/// A recovery kit answered with a second factor this client cannot answer (a passkey or a
/// security key, #1534): the recovery is finished in the web app.
pub const RECOVERY_SECOND_FACTOR: &str = "This account's second factor is a passkey or security \
     key, which this app cannot use here. Recover the account in the web app, in your browser; \
     then sign in here with “Sign in with your browser”.";

/// After a reset link answered a second factor this client cannot answer (a security key):
/// the password is changed, and the sign-in is finished elsewhere (new string, review of
/// #1468, N4).
pub const PASSWORD_CHANGED_SECOND_FACTOR: &str = "Your password was changed. This account \
     signs in with a security key, which this app cannot use yet: sign in with your new \
     password in the web app, or on a device where your security key works.";

/// The wait before the stored token is checked again after the instance could not be asked;
/// doubled per failed attempt (as the runtime's `CONNECT_BACKOFF`).
pub const RESTORE_RETRY_FIRST: Duration = Duration::from_secs(1);
/// The longest wait between two checks of the stored token (as `CONNECT_BACKOFF_MAX`).
pub const RESTORE_RETRY_MAX: Duration = Duration::from_secs(60);

/// Where the login flow stands.
#[expect(
    clippy::large_enum_variant,
    reason = "there is exactly one `Auth` per `App`, and the plan fixes the unboxed field types"
)]
#[derive(Clone, Debug)]
pub enum Auth {
    /// Not logged in; `error` says why the last attempt or session ended, if it did.
    LoggedOut { error: Option<AuthError> },
    /// Fetching the instance's discovery document.
    Discovering,
    /// Credentials sent, waiting for the answer.
    LoggingIn,
    /// The account has MFA; waiting for the user's TOTP code (see [`Session::totp_error`]).
    AwaitingTotp { ticket: String },
    /// "Sign in with your browser" (#1534): the hand-off is starting, or the browser has been
    /// sent to the web app and the client waits for its approval (see [`Session::browser`]).
    Browser,
    /// A request of the identifier-first sign-in is on its way: how the login signs in, the
    /// email with a code, or the check of the code (see [`Session::identify`]).
    Identifying,
    /// The registration form was sent (`POST /auth/register`), waiting for the answer
    /// (#1349; see [`Session::registration`]).
    Registering,
    /// A request of "Forgot your password?" is on its way: the recovery kit's, the reset
    /// link's check or the new password of a reset link (#1350; see [`Session::recovery`]).
    Recovering,
    /// Logged in. Right after a login `user` holds only the public fields the login answer
    /// carries (no e-mail); `READY` replaces it with the full account.
    LoggedIn {
        token: SecretString,
        user: UserPrivate,
        endpoints: Endpoints,
    },
}

/// The session domain.
#[derive(Clone, Debug)]
pub struct Session {
    /// Base URL of the instance.
    pub instance: Url,
    pub auth: Auth,
    /// The instance's service URLs, once discovered. Forgotten when the instance changes.
    pub endpoints: Option<Endpoints>,
    /// The instance gives every user a unique username (`tag_style` `none`), so a zero
    /// discriminator is not shown (`WellKnown::uses_unique_usernames`). Set by discovery.
    pub unique_usernames: bool,
    /// The instance's limits (screen-share quality entitlement and bitrate ceiling), from
    /// discovery; `None` when it sent none. Forgotten when the instance changes.
    pub limits: Option<Box<LimitConfig>>,
    /// The instance offers premium (the original's `shouldShowPremiumFeatures`: not
    /// self-hosted, or self-hosted with premium enabled), from discovery.
    pub premium_features: bool,
    /// The instance's GIF provider (the discovery document's `gif`), for the GIF picker's
    /// attribution. Forgotten when the instance changes.
    pub gif: Option<GifConfig>,
    /// The instance takes message files through presigned uploads
    /// (`features.presigned_attachment_uploads`), from discovery; `false` (multipart) when
    /// it does not say.
    pub presigned_uploads: bool,
    /// The server accepts and publishes `activities` in presence (Game activity spec §5.1,
    /// *spikes §1*): set from discovery (`features.presence_activities`), so that Identify's
    /// presence already carries the key on an upgraded instance, then replaced by every
    /// `READY` (`gateway_features`; a `READY` without the list says no). `false` after a
    /// logout and before discovery. Without it the own presence has no `activities` key.
    pub presence_activities: bool,
    /// The server has member cosmetics, banners behind member-list rows and name fonts
    /// (Member cosmetics spec, the capability rule of its plan's Global Constraints): set
    /// from discovery (`features.member_cosmetics`), then replaced by every `READY`
    /// (`gateway_features` lists `member_cosmetics`; a `READY` without the list says no), as
    /// [`presence_activities`](Self::presence_activities). `false` after a logout, before
    /// discovery and when the instance changes. There is no probe: while it is `false` the
    /// account sends no cosmetics request at all ([`App::cosmetics_supported`],
    /// [`ApiRequest::is_cosmetics`]).
    ///
    /// [`App::cosmetics_supported`]: crate::App::cosmetics_supported
    pub member_cosmetics: bool,
    /// The server has game icons (game icons spec §5.3, the capability rule of its client
    /// plan's Global Constraints): set from discovery (`features.game_icons`), then replaced
    /// by every `READY` (`gateway_features` lists `game_icons`; a `READY` without the list
    /// says no), exactly as [`member_cosmetics`](Self::member_cosmetics). `false` after a
    /// logout, before discovery and when the instance changes. There is no probe: while it is
    /// `false` the own presence carries no `steam_app_id`, the account makes no game icon
    /// request, and other users' icons are ignored ([`crate::presence::activity_of`]).
    pub game_icons: bool,
    /// The server has personal name banners (personal name banners client plan, the
    /// capability rule of its Global Constraints): the answer of the **last live READY**
    /// (`gateway_features` lists `personal_nameplates`). Never set by discovery alone or by
    /// a cached READY (that one never reaches the session), kept across a disconnect so the
    /// card does not flicker, `false` before the first READY, after a logout and when the
    /// instance changes. What sends is [`personal_nameplates_live`](Self::personal_nameplates_live).
    pub personal_nameplates: bool,
    /// `features.personal_nameplates` of the discovery document: only reported, never
    /// trusted for sending.
    pub personal_nameplates_advertised: bool,
    /// The gateway session whose READY granted [`personal_nameplates`](Self::personal_nameplates).
    personal_session: Option<String>,
    /// The server has flag banners (#1528): the answer of the **last live READY**
    /// (`gateway_features` lists `flag_banners`), under the same rule as
    /// [`personal_nameplates`](Self::personal_nameplates): never from discovery or a cached
    /// READY, kept across a disconnect (rows do not flicker), `false` before the first READY,
    /// after a logout and when the instance changes. Without it the client shows no flag UI
    /// and draws no flag, even one a payload carries. What sends is
    /// [`flag_banners_live`](Self::flag_banners_live).
    pub flag_banners: bool,
    /// `features.flag_banners` of the discovery document: only reported.
    pub flag_banners_advertised: bool,
    /// The gateway session whose READY granted [`flag_banners`](Self::flag_banners).
    flag_session: Option<String>,
    /// The server has community tags (#1530): the answer of the **last live READY**
    /// (`gateway_features` lists `guild_tags`), under the rule of
    /// [`flag_banners`](Self::flag_banners): never from discovery or a cached READY, kept across
    /// a disconnect (chips do not flicker), `false` before the first READY, after a logout and
    /// when the instance changes. Without it the client shows no tag UI, draws no chip (a
    /// payload's `tag` is ignored) and sends no tag request. What sends is
    /// [`guild_tags_live`](Self::guild_tags_live). Independent of member cosmetics.
    pub guild_tags: bool,
    /// `features.guild_tags` of the discovery document: only reported.
    pub guild_tags_advertised: bool,
    /// The gateway session whose READY granted [`guild_tags`](Self::guild_tags).
    tags_session: Option<String>,
    /// The server takes the community banner switches (#1541: `nameplate_flags` bits 1 and 4,
    /// "Show banners from other communities" and "Members may wear this community's banners in
    /// other communities"): the answer of the **last live READY** (`gateway_features` lists
    /// `nameplate_switches_external`), under the rule of [`guild_tags`](Self::guild_tags). Without
    /// it Moderation shows neither switch and no PATCH carries either bit. What sends is
    /// [`nameplate_switches_live`](Self::nameplate_switches_live).
    pub nameplate_switches: bool,
    /// `features.nameplate_switches_external` of the discovery document: only reported.
    pub nameplate_switches_advertised: bool,
    /// The gateway session whose READY granted [`nameplate_switches`](Self::nameplate_switches).
    switches_session: Option<String>,
    /// The server counts unread messages (unread counts spec §5.1): the answer of the **last
    /// live READY** (`gateway_features` lists `unread_counts`), under the rule of
    /// [`guild_tags`](Self::guild_tags): never from discovery or a cached READY, kept across a
    /// disconnect (the rail does not flicker), `false` before the first READY, after a logout
    /// and when the instance changes. Without it the account draws no number, ignores
    /// `unread_count` in any payload and sends no unread counts request. There is no probe.
    /// What sends is [`unread_counts_live`](Self::unread_counts_live).
    pub unread_counts: bool,
    /// `features.unread_counts` of the discovery document: only reported.
    pub unread_counts_advertised: bool,
    /// The gateway session whose READY granted [`unread_counts`](Self::unread_counts).
    unread_session: Option<String>,
    /// Whether the instance has the soundboard, the fork server's feature (#1407). At each
    /// `READY`: the discovery document's `features.soundboard` decides when it has the key.
    /// Otherwise the session starts from the last answer for the instance in this app run
    /// (unknown at first) and, unless that is "supported", sends one probe
    /// `GET /soundboard-default-sounds` ([`ApiRequest::ProbeSoundboard`]): a 200 means
    /// supported (its list becomes the picker's default sounds), a 404 with the API's
    /// `NOT_FOUND` code means unsupported, anything else changes nothing. While it is unknown,
    /// joining voice probes again (once per join, no timer). Unknown after a logout until the
    /// next `READY`. While it is not [`SoundboardSupport::Supported`] the client shows and
    /// sends nothing of the soundboard.
    pub soundboard: SoundboardSupport,
    /// Owner-scoped server assignment for admin self-assignable role setup.
    pub self_assignable_roles: SelfAssignableRolesEligibility,
    /// Every outstanding assignment request, including superseded owners, so late failures
    /// cannot be mistaken for a current account's unrelated unauthorized response.
    self_assignable_roles_requests: HashMap<EffectId, fluxer_proto::Snowflake>,
    /// `features.soundboard` of the instance's discovery document; `None` when it has no
    /// such key. Forgotten when the instance changes.
    soundboard_advertised: Option<bool>,
    /// The probe on its way: its effect id (a failure carries it) and its serial (its
    /// answer carries it).
    soundboard_probe: Option<(EffectId, u64)>,
    /// The serial of the last probe sent.
    probe_serial: u64,
    /// The last probe answer (supported or unsupported) of each instance origin, for the
    /// app run. Each account's own (its `App`'s session), not the machine's: an account only
    /// ever asks its own instance, so another origin's answer never reaches it, and a second
    /// account on the same origin asks once for itself (multi-instance spec §5).
    soundboard_known: HashMap<String, SoundboardSupport>,
    /// The default sounds the last matching probe answered with, until the store hands them
    /// to the soundboard ([`Self::take_probed_sounds`]).
    probed_sounds: Option<Vec<SoundboardSound>>,
    /// Last state reported for the gateway connection.
    pub gateway: GatewayState,
    /// The account's synced settings, from `READY` and `USER_SETTINGS_UPDATE`.
    pub user_settings: Option<UserSettings>,
    /// Why the last TOTP code was not accepted, while [`Auth::AwaitingTotp`].
    pub totp_error: Option<AuthError>,
    /// Held only between `SubmitLogin` and the `Login` request, while discovery runs.
    credentials: Option<Credentials>,
    /// The token found in the keyring at startup, until the instance has accepted it (`Me`
    /// answered) or the attempt ended.
    restoring: Option<SecretString>,
    /// The discovery or login request whose failure ends the current attempt.
    in_flight: Option<EffectId>,
    /// The timer after which the stored token is checked again, while the instance could
    /// not be asked (#1320).
    restore_retry: Option<TimerId>,
    /// Checks of the stored token that failed in a row without a rejection: the backoff's
    /// exponent.
    restore_failures: u32,
    /// People sign in with a username (`features.account_identity` is `username`; the
    /// original's `usesUsernameSignIn`, absent meaning email): the password is changed by one
    /// request and the recovery kit exists (Settings spec §8.2, §8.3). Set by discovery.
    pub username_sign_in: bool,
    /// The registration form: whether it is shown, the instance's registration settings and
    /// the outcome of the last attempt (#1349).
    pub registration: Registration,
    /// The instance sends email (`features.emails_enabled`, missing meaning no). Set by
    /// discovery. "Forgot your password?" then also points to the web app's email reset.
    pub emails_enabled: bool,
    /// The limits of accounts that have not finished setting up are the enforced ones
    /// (`features.interaction_tier` is `enforced`; missing means legacy). Set by discovery.
    pub interaction_tier_enforced: bool,
    /// The instance's community guidelines, for the note of "Create a community" (#604).
    /// Set by discovery.
    pub guidelines: Option<fluxer_proto::models::CommunityGuidelines>,
    /// The instance's status page and what it lists. The page is set by discovery, forgotten
    /// when the instance changes.
    pub status_page: StatusWatch,
    /// The instance's stock community on a single-community instance
    /// ([`WellKnown::stock_community`]), which nobody may delete. Set by discovery,
    /// forgotten when the instance changes.
    pub stock_community: Option<fluxer_proto::Snowflake>,
    /// The instance gives every user a Personal Notes channel
    /// ([`WellKnown::personal_notes_enabled`]); `true` until discovery says otherwise.
    pub personal_notes_enabled: bool,
    /// "Forgot your password?": the page shown, the reset link's step, the new recovery key
    /// and the outcome of the last attempt (#1350).
    pub recovery: Recovery,
    /// "Sign in with your browser" (#1534): the code and where to type it, while
    /// [`Auth::Browser`].
    pub browser: BrowserSignIn,
    /// The serial of the last browser sign-in start sent; never reset, so an answer is tied
    /// to its request.
    browser_serial: u64,
    /// The instance each recent start was sent to, by serial (at most
    /// [`RECENT_STARTS`]): a late answer is withdrawn only on its own instance.
    browser_starts: Vec<(u64, Url)>,
    /// The instance asks for the login first ([`WellKnown::identifier_first`], official fluxer
    /// #4950). Set by discovery, forgotten when the instance changes. While it is `false` the
    /// login screen shows the password form and no identify request is sent.
    pub identifier_first: bool,
    /// The instance can email sign-in codes ([`WellKnown::email_codes`]). Set by discovery.
    pub email_codes: bool,
    /// The identifier-first sign-in: its step, the login and the ticket.
    pub identify: Identify,
    /// A discovery was cancelled before its answer came: an answer that names no request may
    /// be that one's, perhaps of another instance, and is dropped from then on.
    discovery_abandoned: bool,
    /// The same of a password login or its second factor.
    login_abandoned: bool,
    /// The first request id of the current login: an unauthorized answer to an earlier
    /// request says nothing about its token.
    session_from: EffectId,
}

/// Read-only account rollout state from authenticated `GET /experiments`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelfAssignableRolesEligibility {
    #[default]
    Unknown,
    Loading { owner_id: fluxer_proto::Snowflake, request_id: EffectId },
    Failed { owner_id: fluxer_proto::Snowflake },
    Missing { owner_id: fluxer_proto::Snowflake },
    Disabled { owner_id: fluxer_proto::Snowflake },
    Enabled { owner_id: fluxer_proto::Snowflake, user_assigned: bool },
}

impl SelfAssignableRolesEligibility {
    fn owner_id(self) -> Option<fluxer_proto::Snowflake> {
        match self {
            Self::Unknown => None,
            Self::Loading { owner_id, .. }
            | Self::Failed { owner_id }
            | Self::Missing { owner_id }
            | Self::Disabled { owner_id }
            | Self::Enabled { owner_id, .. } => Some(owner_id),
        }
    }

    fn active_for(self, owner_id: fluxer_proto::Snowflake, guild_feature: bool) -> bool {
        match self {
            Self::Enabled { owner_id: assigned_owner, user_assigned }
                if owner_id == assigned_owner => user_assigned || guild_feature,
            _ => false,
        }
    }
}

/// How many recent browser sign-in starts a session remembers the instance of.
const RECENT_STARTS: usize = 8;

/// Whether the instance has the soundboard ([`Session::soundboard`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoundboardSupport {
    /// Not known yet (before the first `READY`, while the probe is on its way, or after a
    /// probe that neither found the route nor ruled it out). Treated as unsupported.
    #[default]
    Unknown,
    Supported,
    /// The instance said so, or answered 404 to the probe.
    Unsupported,
}

impl SoundboardSupport {
    /// Whether the soundboard may be shown and used.
    #[must_use]
    pub fn is_supported(self) -> bool {
        self == Self::Supported
    }
}

/// The API's own answer for a route it does not have: 404 with `code` `NOT_FOUND`.
fn is_api_not_found(error: &CoreError) -> bool {
    matches!(
        error,
        CoreError::Http { status: 404, code: Some(code), .. } if code == "NOT_FOUND"
    )
}

#[derive(Clone, Debug)]
struct Credentials {
    login: String,
    password: SecretString,
}

impl Session {
    pub(crate) fn new(instance: Url) -> Self {
        Self {
            instance,
            auth: Auth::LoggedOut { error: None },
            endpoints: None,
            unique_usernames: false,
            limits: None,
            premium_features: false,
            gif: None,
            presigned_uploads: false,
            presence_activities: false,
            member_cosmetics: false,
            game_icons: false,
            personal_nameplates: false,
            personal_nameplates_advertised: false,
            personal_session: None,
            flag_banners: false,
            flag_banners_advertised: false,
            flag_session: None,
            guild_tags: false,
            guild_tags_advertised: false,
            tags_session: None,
            nameplate_switches: false,
            nameplate_switches_advertised: false,
            switches_session: None,
            unread_counts: false,
            unread_counts_advertised: false,
            unread_session: None,
            soundboard: SoundboardSupport::Unknown,
            self_assignable_roles: SelfAssignableRolesEligibility::Unknown,
            self_assignable_roles_requests: HashMap::new(),
            soundboard_advertised: None,
            soundboard_probe: None,
            probe_serial: 0,
            soundboard_known: HashMap::new(),
            probed_sounds: None,
            gateway: GatewayState::default(),
            user_settings: None,
            totp_error: None,
            credentials: None,
            restoring: None,
            in_flight: None,
            restore_retry: None,
            restore_failures: 0,
            username_sign_in: false,
            registration: Registration::default(),
            emails_enabled: false,
            interaction_tier_enforced: false,
            guidelines: None,
            status_page: StatusWatch::default(),
            stock_community: None,
            personal_notes_enabled: true,
            recovery: Recovery::default(),
            browser: BrowserSignIn::default(),
            browser_serial: 0,
            browser_starts: Vec::new(),
            identifier_first: false,
            email_codes: false,
            identify: Identify::default(),
            discovery_abandoned: false,
            login_abandoned: false,
            session_from: EffectId(0),
        }
    }

    /// Whether an instance is named: false on a fresh install until the user types one in
    /// the login screen's instance field (#1556). Without one the session asks nothing of
    /// any instance: signing in, registering, "Forgot your password?" and the browser
    /// sign-in are ignored until a `SetInstance` names one.
    #[must_use]
    pub fn has_instance(&self) -> bool {
        !crate::app::is_no_instance(&self.instance)
    }

    /// The token REST calls are sent with: the session's, or the stored one while it is
    /// being checked at startup (the runtime needs it for that `Me` call, before there is a
    /// logged-in state).
    #[must_use]
    pub fn token(&self) -> Option<&SecretString> {
        match &self.auth {
            Auth::LoggedIn { token, .. } => Some(token),
            _ => self.restoring.as_ref(),
        }
    }

    /// Whether a stored token is being checked (between the startup load and `Me`): a login
    /// is saved, so the UI shows its start-up screen rather than the login form (#1320).
    #[must_use]
    pub fn is_restoring(&self) -> bool {
        self.restoring.is_some()
    }

    /// The user `result` signs in, when it is the answer this session waits for to finish a
    /// login (`Login` with a token, `LoginTotp`, or `Registered` with a token); `None` for any other event, or an
    /// answer the session would drop. The client reads it before the account takes the
    /// answer (multi-instance plan, Task 16: another user is another account).
    pub(crate) fn login_answer_user<'a>(&self, result: &'a ApiResult) -> Option<&'a UserPartial> {
        match result {
            ApiResult::Login(_) | ApiResult::LoginAnswered { .. } => {
                match self.awaited_login(result)? {
                    LoginResponse::Ok(token) => Some(&token.user),
                    LoginResponse::Mfa { .. } => None,
                }
            }
            ApiResult::LoginTotp(_) | ApiResult::LoginTotpAnswered { .. } => {
                self.awaited_code(result).map(|token| &token.user)
            }
            // A new user registered signs in with it.
            ApiResult::Registered(RegisterResponse::Ok(token))
                if matches!(self.auth, Auth::Registering) =>
            {
                Some(&token.user)
            }
            // A recovery or a reset link signs in (#1350): after the new key on "Done", which
            // the account the answer reaches shows.
            ApiResult::AccountRecovered(answer) if matches!(self.auth, Auth::Recovering) => {
                match &answer.login {
                    LoginResponse::Ok(token) => Some(&token.user),
                    LoginResponse::Mfa { .. } => None,
                }
            }
            ApiResult::PasswordReset(LoginResponse::Ok(token))
                if matches!(self.auth, Auth::Recovering) =>
            {
                Some(&token.user)
            }
            // A browser sign-in's session (#1534), when this session waits for that code and the
            // answer is sound.
            ApiResult::BrowserSignInStatus { code, answer }
                if matches!(self.auth, Auth::Browser)
                    && self.browser.awaits(code)
                    && browser_signin::completed_token(answer).is_some() =>
            {
                answer.user.as_ref()
            }
            // An emailed code's session, when it answers the check this session waits for.
            ApiResult::SignInCodeVerified { serial, answer }
                if self.awaits_identify(*serial, Request::Verify) =>
            {
                identify::session_of(answer).map(|token| &token.user)
            }
            _ => None,
        }
    }

    /// The session token `result` carries, when [`Session::login_answer_user`] names a user
    /// for it: what a login the client discards has to revoke on the server (#1366).
    pub(crate) fn login_answer_token(&self, result: &ApiResult) -> Option<SecretString> {
        self.login_answer_user(result)?;
        let token = match result {
            ApiResult::Login(LoginResponse::Ok(token))
            | ApiResult::LoginTotp(token)
            | ApiResult::PasswordReset(LoginResponse::Ok(token)) => token.token.clone(),
            ApiResult::LoginAnswered { answer, .. } => match &**answer {
                LoginResponse::Ok(token) => token.token.clone(),
                LoginResponse::Mfa { .. } => return None,
            },
            ApiResult::LoginTotpAnswered { answer, .. } => answer.token.clone(),
            ApiResult::Registered(RegisterResponse::Ok(token)) => token.token.clone(),
            ApiResult::AccountRecovered(answer) => match &answer.login {
                LoginResponse::Ok(token) => token.token.clone(),
                LoginResponse::Mfa { .. } => return None,
            },
            ApiResult::BrowserSignInStatus { answer, .. } => {
                browser_signin::completed_token(answer)?.token
            }
            ApiResult::SignInCodeVerified { answer, .. } => {
                identify::session_of(answer)?.token.clone()
            }
            _ => return None,
        };
        Some(SecretString::from(token))
    }

    /// Whether the answer `result`, which [`Session::login_answer_user`] names a user for,
    /// comes from a new password (a recovery kit or a reset link, #1350): the server ended
    /// every session of that account, so the client treats every account of that user on
    /// this instance as signed out (`client/accounts.rs`).
    pub(crate) fn answer_ends_sessions(&self, result: &ApiResult) -> bool {
        match result {
            ApiResult::AccountRecovered(_) | ApiResult::PasswordReset(_) => {
                matches!(self.auth, Auth::Recovering)
            }
            ApiResult::LoginTotp(_) | ApiResult::LoginTotpAnswered { .. } => {
                self.awaited_code(result).is_some() && self.recovery.code_ends_sessions
            }
            _ => false,
        }
    }

    /// The user and token `event` would finish signing in here: a login's answer this session
    /// waits for, or "Done" on the new recovery key's card.
    pub(crate) fn completes_sign_in(
        &self,
        event: &CoreEvent,
    ) -> Option<(fluxer_proto::Snowflake, SecretString)> {
        match event {
            CoreEvent::Api(result) => {
                let user = self.login_answer_user(result)?.id;
                Some((user, self.login_answer_token(result)?))
            }
            CoreEvent::User(UserAction::Recovery(RecoveryAction::Done))
                if matches!(self.auth, Auth::LoggedOut { .. })
                    && self.recovery.new_kit.as_ref().is_some_and(|kit| kit.saved) =>
            {
                let token = self.recovery.signs_in.as_ref()?;
                Some((token.user.id, SecretString::from(token.token.clone())))
            }
            _ => None,
        }
    }

    /// Ends the sign-in `event` would finish ([`Session::completes_sign_in`]) without taking
    /// its session: [`AuthError::OtherInstallation`]. A recovery's new key still shows, as the
    /// server has replaced the old one already; its "Done" then signs nothing in.
    pub(crate) fn refuse_sign_in(&mut self, event: &CoreEvent) {
        let kit = match event {
            CoreEvent::Api(ApiResult::AccountRecovered(answer)) => Some(Recovery::new_kit(
                &answer.recovery_key,
                answer.recovery_kit_created_at,
            )),
            _ => self.recovery.kit_after_code.take(),
        };
        // Answered: nothing of this attempt is still on its way.
        self.in_flight = None;
        self.log_out(Some(AuthError::OtherInstallation));
        self.close_sign_in_flows();
        if let Some(kit) = kit {
            self.recovery.open = true;
            self.recovery.new_kit = Some(kit);
        }
    }

    /// Whether the request `id`, sent to `instance`, is the one on its way.
    fn awaits_request(&self, id: EffectId, instance: &Url) -> bool {
        self.in_flight == Some(id) && same_installation(instance, &self.instance)
    }

    /// The answer `result` has for the password login on its way; `None` for a cancelled one's.
    fn awaited_login<'a>(&self, result: &'a ApiResult) -> Option<&'a LoginResponse> {
        if !matches!(self.auth, Auth::LoggingIn) || self.restoring.is_some() {
            return None;
        }
        match result {
            ApiResult::LoginAnswered {
                id,
                instance,
                answer,
            } if self.awaits_request(*id, instance) => Some(&**answer),
            ApiResult::Login(answer) if !self.login_abandoned => Some(answer),
            _ => None,
        }
    }

    /// The session `result` has for the second factor's code being checked; `None` for a
    /// cancelled one's.
    fn awaited_code<'a>(&self, result: &'a ApiResult) -> Option<&'a AuthToken> {
        if !matches!(self.auth, Auth::AwaitingTotp { .. }) || self.in_flight.is_none() {
            return None;
        }
        match result {
            ApiResult::LoginTotpAnswered {
                id,
                instance,
                answer,
            } if self.awaits_request(*id, instance) => Some(&**answer),
            ApiResult::LoginTotp(answer) if !self.login_abandoned => Some(answer),
            _ => None,
        }
    }

    /// The request on its way was answered, and another account took the answer: ending the
    /// attempt here leaves no late answer behind.
    pub(crate) fn answered_elsewhere(&mut self) {
        self.in_flight = None;
    }

    /// Whether the last check of the stored token could not reach the instance and the next
    /// one is waiting for its timer: the start-up screen's "connection issues" state.
    #[must_use]
    pub fn restore_retrying(&self) -> bool {
        self.restoring.is_some() && self.restore_failures > 0
    }

    /// Whether a discovery or login request is on its way (the UI disables the form).
    #[must_use]
    pub fn request_in_flight(&self) -> bool {
        self.in_flight.is_some()
    }

    /// The gateway URL and token of the logged-in session: what a new connection to the
    /// gateway is opened with. `None` while logged out.
    pub(crate) fn gateway_login(&self) -> Option<(Url, SecretString)> {
        let Auth::LoggedIn {
            token, endpoints, ..
        } = &self.auth
        else {
            return None;
        };
        let url = Url::parse(&endpoints.gateway).ok()?;
        Some((url, token.clone()))
    }

    /// Whether a personal name banner request or field may be sent now: the last live READY
    /// listed `personal_nameplates` **and** the gateway is live on that READY's connection
    /// (it, or a RESUMED of it). `false` between a disconnect and the next READY, and on a new
    /// connection until its own READY says so.
    #[must_use]
    pub fn personal_nameplates_live(&self) -> bool {
        self.personal_nameplates
            && matches!(
                (&self.gateway, &self.personal_session),
                (GatewayState::Ready { session_id }, Some(granted)) if session_id == granted
            )
    }

    fn forget_personal_nameplates(&mut self) {
        self.personal_nameplates = false;
        self.personal_session = None;
        self.flag_banners = false;
        self.flag_session = None;
        self.guild_tags = false;
        self.tags_session = None;
        self.nameplate_switches = false;
        self.switches_session = None;
        self.unread_counts = false;
        self.unread_session = None;
    }

    /// Whether the community banner switches may be sent now (#1541): as
    /// [`personal_nameplates_live`](Self::personal_nameplates_live), for
    /// `nameplate_switches_external`.
    #[must_use]
    pub fn nameplate_switches_live(&self) -> bool {
        self.nameplate_switches
            && matches!(
                (&self.gateway, &self.switches_session),
                (GatewayState::Ready { session_id }, Some(granted)) if session_id == granted
            )
    }

    /// Whether a community tag request may be sent now (#1530): as
    /// [`personal_nameplates_live`](Self::personal_nameplates_live), for `guild_tags`.
    #[must_use]
    pub fn guild_tags_live(&self) -> bool {
        self.guild_tags
            && matches!(
                (&self.gateway, &self.tags_session),
                (GatewayState::Ready { session_id }, Some(granted)) if session_id == granted
            )
    }

    /// Whether an unread counts request may be sent now (unread counts spec §5.1): as
    /// [`personal_nameplates_live`](Self::personal_nameplates_live), for `unread_counts`.
    #[must_use]
    pub fn unread_counts_live(&self) -> bool {
        self.unread_counts
            && matches!(
                (&self.gateway, &self.unread_session),
                (GatewayState::Ready { session_id }, Some(granted)) if session_id == granted
            )
    }

    /// Whether a flag field or request may be sent now (#1528): as
    /// [`personal_nameplates_live`](Self::personal_nameplates_live), for `flag_banners`.
    #[must_use]
    pub fn flag_banners_live(&self) -> bool {
        self.flag_banners
            && matches!(
                (&self.gateway, &self.flag_session),
                (GatewayState::Ready { session_id }, Some(granted)) if session_id == granted
            )
    }

    /// The logged-in user, if any.
    #[must_use]
    pub fn user(&self) -> Option<&UserPrivate> {
        match &self.auth {
            Auth::LoggedIn { user, .. } => Some(user),
            _ => None,
        }
    }

    /// The canonical admin setup gate: the instance experiment must be enabled, then the
    /// account assignment or the guild feature grants eligibility. Unknown and stale owners
    /// fail closed. Member-side role picking intentionally does not call this method.
    #[must_use]
    pub fn self_assignable_roles_admin_active(&self, guild_feature: bool) -> bool {
        self.user().is_some_and(|user| {
            self.self_assignable_roles.active_for(user.id, guild_feature)
        })
    }

    /// The signed-in account's traits (`premium`, ...), as the limit rules match them
    /// (`LimitContext.build`); none while signed out.
    #[must_use]
    pub fn traits(&self) -> fluxer_proto::limits::Traits {
        self.user()
            .map(|user| user.traits.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub(crate) fn reduce(&mut self, event: &CoreEvent, now: Timestamp, effects: &mut Effects<'_>) {
        match event {
            CoreEvent::User(action) => self.on_user(action, effects),
            CoreEvent::Api(result) => self.on_api(result, now, effects),
            CoreEvent::EffectFailed { id, error } => self.on_failed(*id, error, now, effects),
            CoreEvent::GatewayState(state) => {
                self.gateway = state.clone();
                if *state == GatewayState::AuthFailed {
                    self.expire(effects);
                }
            }
            CoreEvent::Gateway(event) => self.on_gateway(event, effects),
            CoreEvent::Persisted(PersistResult::Loaded {
                token, settings, ..
            }) => self.on_loaded(token.as_ref(), &settings.instance_url, effects),
            CoreEvent::Timer(id) if self.restore_retry == Some(*id) => {
                self.restore_retry = None;
                self.check_stored_token(effects);
            }
            CoreEvent::Timer(id) if self.registration.helpers.owns_timer(*id) => {
                if self.registration.open {
                    self.registration.helpers.timer(*id, effects);
                }
            }
            CoreEvent::Timer(id) if self.browser.owns_timer(*id) => {
                self.on_browser_timer(*id, effects);
            }
            CoreEvent::Timer(id) if self.identify.owns_timer(*id) => self.on_identify_timer(*id),
            CoreEvent::Timer(id) if self.status_page.owns_timer(*id) => {
                self.status_page.timer_fired();
            }
            CoreEvent::Timer(_)
            | CoreEvent::Persisted(PersistResult::Ok | PersistResult::StatusToken(_))
            | CoreEvent::GatewayError(_)
            | CoreEvent::Voice(_)
            | CoreEvent::Audio(_)
            | CoreEvent::Capture(_)
            | CoreEvent::Upload(_)
            | CoreEvent::Files(_)
            | CoreEvent::Media(_)
            | CoreEvent::Update(_)
            | CoreEvent::Idle(_)
            | CoreEvent::SudoToken { .. }
            | CoreEvent::Shell(_)
            | CoreEvent::Camera(_)
            | CoreEvent::SystemUtcOffset { .. }
            | CoreEvent::Overlay(_)
            | CoreEvent::Games(_)
            | CoreEvent::Streamer(_)
            | CoreEvent::Speech(_)
            | CoreEvent::MediaSave(_)
            | CoreEvent::RequestProgress { .. }
            | CoreEvent::VoiceNote(_) => {}
        }
        let signed_in = self.user().is_some();
        self.status_page.sync(signed_in, effects);
    }

    /// The startup load: adopt the saved instance and, with a stored token, check it.
    fn on_loaded(
        &mut self,
        token: Option<&SecretString>,
        instance: &Url,
        effects: &mut Effects<'_>,
    ) {
        if !matches!(self.auth, Auth::LoggedOut { .. }) {
            tracing::debug!("ignoring a startup load outside the logged-out state");
            return;
        }
        // Settings that name no instance (#1556) leave the store on the one it started on.
        if *instance != self.instance && !crate::app::is_no_instance(instance) {
            self.instance = instance.clone();
            self.forget_instance();
        }
        if let Some(token) = token.filter(|_| self.has_instance()) {
            self.totp_error = None;
            self.restoring = Some(token.clone());
            self.restore_failures = 0;
            self.check_stored_token(effects);
        }
    }

    /// Asks the instance about the stored token: its discovery document first unless it is
    /// known, then `Me`.
    fn check_stored_token(&mut self, effects: &mut Effects<'_>) {
        if self.endpoints.is_some() {
            self.auth = Auth::LoggingIn;
            self.in_flight = Some(effects.api(ApiRequest::Me));
        } else {
            self.discover(effects);
        }
    }

    /// The instance could not be asked about the stored token: ask again later.
    fn retry_restore(&mut self, effects: &mut Effects<'_>) {
        let exponent = self.restore_failures.min(6);
        let after = RESTORE_RETRY_FIRST
            .saturating_mul(1 << exponent)
            .min(RESTORE_RETRY_MAX);
        self.restore_failures = self.restore_failures.saturating_add(1);
        self.restore_retry = Some(effects.schedule(after));
    }

    /// Drops what discovery said about the previous instance.
    fn forget_instance(&mut self) {
        self.endpoints = None;
        self.limits = None;
        self.premium_features = false;
        self.gif = None;
        self.presigned_uploads = false;
        self.presence_activities = false;
        self.member_cosmetics = false;
        self.game_icons = false;
        self.forget_personal_nameplates();
        self.personal_nameplates_advertised = false;
        self.flag_banners_advertised = false;
        self.guild_tags_advertised = false;
        self.nameplate_switches_advertised = false;
        self.unread_counts_advertised = false;
        self.soundboard_advertised = None;
        self.username_sign_in = false;
        self.emails_enabled = false;
        self.interaction_tier_enforced = false;
        self.guidelines = None;
        self.status_page = StatusWatch::default();
        self.stock_community = None;
        self.personal_notes_enabled = true;
        self.identifier_first = false;
        self.email_codes = false;
        // A ticket is the instance's.
        self.identify.reset();
        self.registration.policy = None;
        // A registration link's code is the instance's (#1550).
        self.registration.link = None;
        // The username helpers' answers were the previous instance's.
        self.registration.helpers = crate::registration::UsernameHelpers::default();
        // A reset link is the instance's: one read for another instance is dropped.
        self.recovery.token = None;
        self.recovery.confirming = None;
        if self.recovery.link_step != LinkStep::Entry {
            self.recovery.link_step = LinkStep::Entry;
        }
    }

    fn on_user(&mut self, action: &UserAction, effects: &mut Effects<'_>) {
        if !self.has_instance() && contacts_the_instance(action) {
            // Nothing is sent before the user names an instance (#1556).
            tracing::debug!("ignoring a sign-in action: no instance is named yet");
            return;
        }
        match action {
            UserAction::SetInstance(instance) => {
                if !matches!(self.auth, Auth::LoggedOut { .. }) {
                    tracing::debug!("ignoring SetInstance outside the logged-out state");
                } else if self.recovery.new_kit.is_some() {
                    // The new recovery key shows: nothing may take its instance away before
                    // "Done" (review of #1468, S1).
                    tracing::debug!("ignoring SetInstance while a new recovery key shows");
                } else if *instance != self.instance {
                    self.instance = instance.clone();
                    self.forget_instance();
                }
            }
            UserAction::SubmitLogin { login, password } => {
                if !matches!(self.auth, Auth::LoggedOut { .. }) {
                    tracing::debug!("ignoring SubmitLogin outside the logged-out state");
                    return;
                }
                self.totp_error = None;
                let credentials = Credentials {
                    login: login.clone(),
                    password: password.clone(),
                };
                if self.endpoints.is_some() {
                    self.send_login(credentials, effects);
                } else {
                    self.credentials = Some(credentials);
                    self.discover(effects);
                }
            }
            UserAction::SubmitTotp { code } => {
                let Auth::AwaitingTotp { ticket } = &self.auth else {
                    tracing::debug!("ignoring SubmitTotp: no MFA ticket");
                    return;
                };
                if self.in_flight.is_some() {
                    tracing::debug!("ignoring SubmitTotp: a code is already being checked");
                    return;
                }
                self.totp_error = None;
                self.in_flight = Some(effects.api(ApiRequest::LoginTotp {
                    ticket: ticket.clone(),
                    code: code.clone(),
                }));
            }
            UserAction::OpenRegistration => self.open_registration(effects),
            UserAction::OpenRegistrationLink(code) => {
                self.open_registration_link(code.clone(), effects);
            }
            UserAction::CloseRegistration => {
                if matches!(self.auth, Auth::LoggedIn { .. }) {
                    return;
                }
                if self.registration.open
                    && matches!(self.auth, Auth::Discovering | Auth::Registering)
                    && self.restoring.is_none()
                {
                    // Cancels the request; its answer will be dropped.
                    self.log_out(None);
                }
                self.registration.open = false;
                self.registration.form = None;
                // The link's code was the form's (the original keeps it in `/register`'s
                // query, which signing in leaves).
                self.registration.link = None;
                self.registration.clear_outcome();
                self.registration.helpers = crate::registration::UsernameHelpers::default();
                // The address it was filled in with.
                self.identify.reset();
            }
            UserAction::SubmitRegistration(form) => self.submit_registration(form, effects),
            UserAction::RegistrationNames {
                global_name,
                username,
            } => {
                if self.registration.open && matches!(self.auth, Auth::LoggedOut { .. }) {
                    let unique = self.unique_usernames;
                    self.registration
                        .helpers
                        .edit(global_name, username, unique, effects);
                }
            }
            UserAction::Recovery(action) => self.on_recovery(action, effects),
            UserAction::BrowserSignIn(action) => self.on_browser(action, effects),
            UserAction::Identify(action) => self.on_identify(action, effects),
            UserAction::Logout => match self.auth {
                Auth::LoggedIn { .. } => {
                    // The API call goes first: it still needs the token the next two drop.
                    effects.api(ApiRequest::Logout);
                    effects.push(Effect::DisconnectGateway);
                    effects.push(Effect::Persist(PersistOp::ClearToken));
                    self.log_out(None);
                }
                // Logging out of a saved login that is still being checked forgets it (#1320).
                Auth::Discovering | Auth::LoggingIn if self.restoring.is_some() => {
                    effects.push(Effect::Persist(PersistOp::ClearToken));
                    self.log_out(None);
                }
                // Cancels an attempt in progress; its answer will be dropped.
                Auth::Discovering
                | Auth::LoggingIn
                | Auth::AwaitingTotp { .. }
                | Auth::Registering
                | Auth::Recovering => {
                    self.log_out(None);
                }
                Auth::Identifying => {
                    self.log_out(None);
                    self.identify.reset();
                }
                // The code is withdrawn on the server too.
                Auth::Browser => self.cancel_browser(None, effects),
                Auth::LoggedOut { .. } => {}
            },
            _ => {}
        }
    }

    /// Asks the instance for its discovery document; [`Self::discovered`] goes on from there.
    fn discover(&mut self, effects: &mut Effects<'_>) {
        self.auth = Auth::Discovering;
        self.in_flight = Some(effects.api(ApiRequest::Discover));
    }

    /// The discovery on its way was answered: learns what the instance is and does what the
    /// discovery was for.
    fn discovered(&mut self, well_known: &WellKnown, effects: &mut Effects<'_>) {
        self.in_flight = None;
        self.endpoints = Some(well_known.endpoints.clone());
        self.unique_usernames = well_known.uses_unique_usernames();
        self.username_sign_in = well_known
            .features
            .get("account_identity")
            .and_then(|value| value.as_str())
            == Some("username");
        self.limits.clone_from(&well_known.limits);
        self.premium_features = shows_premium_features(well_known);
        self.gif = well_known.gif.as_deref().cloned();
        self.presigned_uploads = well_known
            .features
            .get("presigned_attachment_uploads")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        self.presence_activities = well_known.presence_activities();
        self.member_cosmetics = well_known.member_cosmetics();
        self.game_icons = well_known.game_icons();
        self.personal_nameplates_advertised = well_known.personal_nameplates();
        self.flag_banners_advertised = well_known.flag_banners();
        self.guild_tags_advertised = well_known.guild_tags();
        self.nameplate_switches_advertised = well_known.nameplate_switches();
        self.unread_counts_advertised = well_known.unread_counts();
        self.soundboard_advertised = well_known.soundboard();
        self.registration.policy = Some(well_known.registration());
        self.guidelines = well_known.community_guidelines();
        self.status_page.set_page(well_known.status_page());
        self.emails_enabled = well_known
            .features
            .get("emails_enabled")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        self.interaction_tier_enforced = well_known
            .features
            .get("interaction_tier")
            .and_then(|value| value.as_str())
            == Some("enforced");
        self.stock_community = well_known.stock_community();
        self.personal_notes_enabled = well_known.personal_notes_enabled();
        self.identifier_first = well_known.identifier_first();
        self.email_codes = well_known.email_codes();
        if let Some(form) = self.registration.form.take() {
            self.log_out(None);
            self.send_registration(form, effects);
            return;
        }
        if self.browser.pending_start {
            self.browser.pending_start = false;
            self.send_browser_start(effects);
            return;
        }
        if self.identify.pending_start {
            self.identify.pending_start = false;
            self.send_identify(effects);
            return;
        }
        match self.credentials.take() {
            Some(credentials) => self.send_login(credentials, effects),
            // The stored-token path: ask the instance who the token belongs to.
            None if self.restoring.is_some() => {
                self.auth = Auth::LoggingIn;
                self.in_flight = Some(effects.api(ApiRequest::Me));
            }
            None => self.log_out(None),
        }
    }

    fn on_api(&mut self, result: &ApiResult, now: Timestamp, effects: &mut Effects<'_>) {
        match result {
            // The probe answered 200: the instance has the soundboard. Only the answer to
            // the probe on its way counts (not one of an earlier session or instance); its
            // list becomes the soundboard's default sounds.
            ApiResult::SoundboardProbe { probe, sounds } => {
                if self
                    .soundboard_probe
                    .is_some_and(|(_, serial)| serial == *probe)
                {
                    self.soundboard_probe = None;
                    self.learn_soundboard(SoundboardSupport::Supported);
                    self.probed_sounds = Some(sounds.clone());
                }
            }
            ApiResult::Discovered {
                id,
                instance,
                answer,
            } => {
                if !matches!(self.auth, Auth::Discovering) || !self.awaits_request(*id, instance) {
                    tracing::debug!("dropping a discovery answer nobody is waiting for");
                    return;
                }
                self.discovered(answer, effects);
            }
            ApiResult::Discover(well_known) => {
                if !matches!(self.auth, Auth::Discovering) || self.discovery_abandoned {
                    tracing::debug!("dropping a discovery answer that names no request");
                    return;
                }
                self.discovered(well_known, effects);
            }
            ApiResult::Login(_) | ApiResult::LoginAnswered { .. } => {
                let Some(response) = self.awaited_login(result) else {
                    tracing::debug!("dropping a login answer nobody is waiting for");
                    return;
                };
                self.login_answered(response, effects);
            }
            ApiResult::Identified { serial, answer } => {
                if !self.awaits_identify(*serial, Request::Identify) {
                    tracing::debug!("dropping an identify answer nobody is waiting for");
                    return;
                }
                self.identified(answer, effects);
            }
            ApiResult::SignInCodeSent { serial, answer } => {
                if !self.awaits_identify(*serial, Request::Send) {
                    tracing::debug!("dropping a code's times nobody is waiting for");
                    return;
                }
                self.code_sent(answer, now, effects);
            }
            ApiResult::SignInCodeVerified { serial, answer } => {
                if !self.awaits_identify(*serial, Request::Verify) {
                    tracing::debug!("dropping a code's answer nobody is waiting for");
                    return;
                }
                let signs_up = self.identify.signs_up();
                self.identify.reset();
                match &**answer {
                    EmailCodeVerifyResponse::Login(response) => {
                        self.login_answered(response, effects);
                    }
                    EmailCodeVerifyResponse::PendingApproval {
                        registration_pending_approval: true,
                        ..
                    } if signs_up => {
                        self.log_out(None);
                        self.registration.clear_outcome();
                        self.registration.open = true;
                        self.registration.pending_approval = true;
                    }
                    EmailCodeVerifyResponse::PendingApproval { .. } => {
                        self.end_identify(IdentifyError::BadAnswer);
                    }
                }
            }
            ApiResult::IdentifyRefused { serial, fields } => {
                if !matches!(self.auth, Auth::Identifying)
                    || self.in_flight.is_none()
                    || !self.identify.awaits_any(*serial)
                {
                    tracing::debug!("dropping a sign-in refusal nobody is waiting for");
                    return;
                }
                let refusal = identify::refusal_of_fields(fields);
                let shown = identify::shown_fields(fields, &self.identify);
                self.identify_failed(refusal, shown, None, effects);
            }
            ApiResult::Registered(response) => {
                if !matches!(self.auth, Auth::Registering) {
                    tracing::debug!("dropping a registration answer nobody is waiting for");
                    return;
                }
                self.in_flight = None;
                match response {
                    RegisterResponse::Ok(auth_token) => {
                        let kit = self.registration.kit_password.take();
                        self.finish_login(auth_token, effects);
                        if matches!(self.auth, Auth::LoggedIn { .. }) {
                            self.registration.offer_kit(kit);
                        }
                    }
                    RegisterResponse::PendingApproval { .. } => {
                        self.log_out(None);
                        self.registration.pending_approval = true;
                    }
                }
            }
            ApiResult::RegistrationRefused(errors) => {
                if !matches!(self.auth, Auth::Registering) {
                    tracing::debug!("dropping a registration refusal nobody is waiting for");
                    return;
                }
                self.log_out(None);
                self.registration.refused(errors);
            }
            ApiResult::LoginTotp(_) | ApiResult::LoginTotpAnswered { .. } => {
                let Some(auth_token) = self.awaited_code(result) else {
                    tracing::debug!("dropping an MFA answer nobody is waiting for");
                    return;
                };
                self.in_flight = None;
                // A recovery's code was accepted: its new key works from now on and shows
                // before the account signs in (#1350).
                if let Some(kit) = self.recovery.kit_after_code.take() {
                    self.show_new_kit(kit, auth_token);
                    return;
                }
                self.finish_login(auth_token, effects);
            }
            ApiResult::BrowserSignInStarted { serial, answer } => {
                if !matches!(self.auth, Auth::Browser)
                    || self.browser.start_serial != Some(*serial)
                    || self.browser.is_waiting()
                    || self.in_flight.is_none()
                {
                    self.withdraw_stale_start(*serial, answer, effects);
                    return;
                }
                self.browser_starts.retain(|(sent, _)| sent != serial);
                self.in_flight = None;
                self.browser_started(answer, effects);
            }
            ApiResult::BrowserSignInStatus { code, answer } => {
                if !matches!(self.auth, Auth::Browser) || !self.browser.awaits(code) {
                    tracing::debug!("dropping a browser sign-in status nobody is waiting for");
                    return;
                }
                self.browser.answered();
                match browser_signin::outcome(answer) {
                    Outcome::Pending => self.schedule_poll(browser_signin::POLL_EVERY, effects),
                    Outcome::Completed(token) => {
                        tracing::info!("the browser approved the sign-in");
                        self.finish_login(&token, effects);
                    }
                    Outcome::Failed(failure) => {
                        tracing::info!(?failure, "the browser sign-in ended");
                        self.log_out(Some(AuthError::Browser(failure)));
                    }
                }
            }
            ApiResult::AccountRecovered(answer) => {
                if !matches!(self.auth, Auth::Recovering) {
                    tracing::debug!("dropping a recovery answer nobody is waiting for");
                    return;
                }
                self.in_flight = None;
                let kit = Recovery::new_kit(&answer.recovery_key, answer.recovery_kit_created_at);
                match &answer.login {
                    LoginResponse::Ok(token) => self.show_new_kit(kit, token),
                    LoginResponse::Mfa { .. } => {
                        if self.second_factor(&answer.login, false) {
                            self.recovery.kit_after_code = Some(kit);
                        }
                    }
                }
            }
            ApiResult::WebAppConfirmed { origin, api } if matches!(self.auth, Auth::Browser) => {
                if self.browser.confirming.as_ref() != Some(origin) || self.in_flight.is_none() {
                    tracing::debug!("dropping a web app confirmation nobody is waiting for");
                    return;
                }
                self.in_flight = None;
                self.browser.confirming = None;
                let theirs = Url::parse(api).ok().map(|api| api.origin());
                if theirs.is_some_and(|theirs| {
                    browser_signin::same_instance(&self.instance.origin(), &theirs)
                }) {
                    self.send_initiate(effects);
                } else {
                    tracing::info!("the web app's own discovery names another instance");
                    let host = origin.host_str().unwrap_or_default().to_owned();
                    self.log_out(Some(AuthError::Browser(
                        BrowserFailure::UnconfirmedWebApp { host },
                    )));
                }
            }
            ApiResult::WebAppConfirmed { origin, api } => {
                if !matches!(self.auth, Auth::Recovering)
                    || self.recovery.confirming.as_ref() != Some(origin)
                {
                    tracing::debug!("dropping a web app confirmation nobody is waiting for");
                    return;
                }
                self.in_flight = None;
                self.recovery.confirming = None;
                let ours = self
                    .endpoints
                    .as_ref()
                    .and_then(|endpoints| Url::parse(&endpoints.api).ok())
                    .map(|api| api.origin());
                let theirs = Url::parse(api).ok().map(|api| api.origin());
                match (ours, theirs, self.recovery.token.clone()) {
                    (Some(ours), Some(theirs), Some(token)) if ours == theirs => {
                        self.in_flight = Some(effects.api(ApiRequest::CheckResetToken(token)));
                    }
                    _ => {
                        self.auth = Auth::LoggedOut { error: None };
                        self.refuse_link_origin(origin);
                    }
                }
            }
            ApiResult::StatusPageRead { id, events } => {
                if !self
                    .status_page
                    .answered(*id, events.as_deref(), now, effects)
                {
                    tracing::debug!("dropping a status page's answer nobody is waiting for");
                }
            }
            ApiResult::ResetTokenChecked { valid } => {
                if !matches!(self.auth, Auth::Recovering)
                    || self.recovery.link_step != LinkStep::Checking
                {
                    tracing::debug!("dropping a reset link check nobody is waiting for");
                    return;
                }
                self.in_flight = None;
                self.auth = Auth::LoggedOut { error: None };
                if *valid {
                    self.recovery.link_step = LinkStep::Valid;
                } else {
                    self.recovery.link_step = LinkStep::Invalid;
                    self.recovery.token = None;
                }
            }
            ApiResult::UsernameSuggestions {
                global_name,
                suggestions,
            } => self
                .registration
                .helpers
                .suggested(global_name, suggestions),
            ApiResult::UsernameAvailability {
                username,
                available,
            } => self.registration.helpers.checked(username, *available),
            ApiResult::ResetEmailSent => {
                if !matches!(self.auth, Auth::Recovering) || !self.recovery.open {
                    tracing::debug!("dropping a reset email answer nobody is waiting for");
                    return;
                }
                self.in_flight = None;
                self.auth = Auth::LoggedOut { error: None };
                self.recovery.email_sent = true;
            }
            ApiResult::PasswordReset(answer) => {
                if !matches!(self.auth, Auth::Recovering) {
                    tracing::debug!("dropping a password reset answer nobody is waiting for");
                    return;
                }
                self.in_flight = None;
                self.recovery.token = None;
                match answer {
                    LoginResponse::Ok(token) => self.finish_login(token, effects),
                    LoginResponse::Mfa { .. } => {
                        self.second_factor(answer, true);
                    }
                }
            }
            ApiResult::RecoveryRefused(errors) => {
                if !matches!(self.auth, Auth::Recovering) {
                    tracing::debug!("dropping a recovery refusal nobody is waiting for");
                    return;
                }
                self.in_flight = None;
                self.auth = Auth::LoggedOut { error: None };
                self.recovery.field_errors = collect_field_errors(errors);
                // An expired or used link (`INVALID_OR_EXPIRED_RESET_TOKEN` on `token`).
                if self.recovery.field_error("token").is_some() {
                    self.recovery
                        .field_errors
                        .retain(|field| field.path != "token");
                    self.recovery.link_step = LinkStep::Invalid;
                    self.recovery.token = None;
                }
            }
            // The answer of `PUT /users/@me/guild-tag` names the tag now worn (#1530).
            ApiResult::GuildTagWorn { tag: Some(tag), .. } => {
                if let Auth::LoggedIn { user, .. } = &mut self.auth {
                    user.tag = Some(tag.clone().map(Box::new));
                }
            }
            ApiResult::Me(me) => {
                if let Auth::LoggedIn { user, .. } = &mut self.auth {
                    replace_keeping_tag(user, me);
                } else if matches!(self.auth, Auth::LoggingIn)
                    && let Some(token) = self.restoring.take()
                {
                    self.in_flight = None;
                    self.restore_failures = 0;
                    self.finish_restore(token, me, effects);
                }
            }
            ApiResult::ExperimentAssignments { request_id, owner_id, response } => {
                let Some(sent_owner) = self.self_assignable_roles_requests.remove(request_id) else {
                    return;
                };
                let expected = matches!(
                    self.self_assignable_roles,
                    SelfAssignableRolesEligibility::Loading {
                        owner_id: expected_owner,
                        request_id: expected_request,
                    } if expected_owner == *owner_id && expected_request == *request_id
                );
                if sent_owner != *owner_id
                    || !expected
                    || self.user().map(|user| user.id) != Some(*owner_id)
                {
                    return;
                }
                self.self_assignable_roles = match response.assignments.self_assignable_roles {
                    None => SelfAssignableRolesEligibility::Missing { owner_id: *owner_id },
                    Some(SelfAssignableRolesAssignment { experiment_enabled: false, .. }) => {
                        SelfAssignableRolesEligibility::Disabled { owner_id: *owner_id }
                    }
                    Some(SelfAssignableRolesAssignment { enabled, experiment_enabled: true }) => {
                        SelfAssignableRolesEligibility::Enabled {
                            owner_id: *owner_id,
                            user_assigned: enabled,
                        }
                    }
                };
            }
            // The profile save's answer is the user as changed (Profile plan, Task 3).
            // Disabling or deleting the account revokes every session (Settings spec §8.6):
            // signed out by the server, as after "Log out" without its request. The client
            // then forgets a deleted one (`Client::confirms_deletion`).
            ApiResult::AccountDisabled | ApiResult::AccountDeleted(_) => {
                self.ended_by_server(None, effects);
            }
            ApiResult::ProfileSaved(me) => {
                if let Auth::LoggedIn { user, .. } = &mut self.auth {
                    // `PATCH /users/@me` leaves the worn tag out (#1530): the one held stays.
                    replace_keeping_tag(user, me);
                }
            }
            _ => {}
        }
    }

    fn on_failed(
        &mut self,
        id: EffectId,
        error: &CoreError,
        now: Timestamp,
        effects: &mut Effects<'_>,
    ) {
        if self.status_page.answered(id, None, now, effects) {
            return;
        }
        if let Some(owner_id) = self.self_assignable_roles_requests.remove(&id) {
            if let SelfAssignableRolesEligibility::Loading {
                owner_id: current_owner,
                request_id,
            } = self.self_assignable_roles
                && current_owner == owner_id
                && request_id == id
                && self.user().map(|user| user.id) == Some(owner_id)
            {
                self.self_assignable_roles = SelfAssignableRolesEligibility::Failed { owner_id };
                if *error == CoreError::Unauthorized {
                    self.expire(effects);
                }
            }
            return;
        }
        if self.soundboard_probe.is_some_and(|(probe, _)| probe == id) {
            self.soundboard_probe = None;
            // An instance without the route answers 404 with the API's own `NOT_FOUND`
            // (upstream's `AppNotFoundHandler`). Any other answer, a 404 of a proxy
            // included, says nothing about the soundboard: what was known stays.
            if is_api_not_found(error) {
                self.learn_soundboard(SoundboardSupport::Unsupported);
            } else {
                tracing::debug!(%error, "could not tell whether the instance has the soundboard");
            }
        }
        if self.browser.owns_poll(id) {
            self.browser_poll_failed(error, effects);
            return;
        }
        if self.registration.helpers.failed(id) {
            tracing::debug!(%error, "a username helper's request failed");
            return;
        }
        if self.in_flight == Some(id) {
            self.in_flight = None;
            match self.auth {
                // The stored token was refused: it is of no use any more. Any other failure
                // (no network, a server error) says nothing about the token: it stays, and
                // the check starts again after a wait (#1320).
                Auth::Discovering | Auth::LoggingIn if self.restoring.is_some() => {
                    if *error == CoreError::Unauthorized {
                        effects.push(Effect::Persist(PersistOp::ClearToken));
                        self.log_out(Some(AuthError::SessionExpired));
                    } else {
                        tracing::debug!(%error, "the stored token could not be checked; retrying");
                        self.retry_restore(effects);
                    }
                }
                // The registration form's own request: its error is the form's.
                Auth::Discovering | Auth::Registering if self.registration.open => {
                    self.log_out(None);
                    self.registration.error = Some(RegistrationError::from_failure(error));
                }
                // A recovery page's request: its error is the page's (#1350).
                Auth::Discovering | Auth::Recovering if self.recovery.open => {
                    self.log_out(None);
                    // A web app that could not be confirmed is not this instance's.
                    if let Some(origin) = self.recovery.confirming.take() {
                        self.refuse_link_origin(&origin);
                        return;
                    }
                    if self.recovery.link_step == LinkStep::Checking {
                        self.recovery.link_step = LinkStep::Entry;
                        self.recovery.token = None;
                    }
                    self.recovery.error = Some(RegistrationError::from_failure(error));
                }
                Auth::Discovering => self.log_out(Some(AuthError::from_request_failure(error))),
                Auth::LoggingIn => self.log_out(Some(AuthError::from_login_failure(error))),
                // The hand-off could not be started (#1534).
                Auth::Browser if self.browser.confirming.is_some() => {
                    let host = self
                        .browser
                        .confirming
                        .as_ref()
                        .and_then(|origin| origin.host_str())
                        .unwrap_or_default()
                        .to_owned();
                    tracing::info!(%error, "the web app could not be confirmed");
                    self.log_out(Some(AuthError::Browser(
                        BrowserFailure::UnconfirmedWebApp { host },
                    )));
                }
                Auth::Browser => {
                    let failure = browser_signin::start_failure(error);
                    tracing::info!(?failure, "the browser sign-in could not start");
                    self.log_out(Some(AuthError::Browser(failure)));
                }
                // A recovery's or a reset's code step refused for something else than a wrong
                // code (the kit changed meanwhile, `INVALID_RECOVERY_KEY`, the ticket gone,
                // `SESSION_TIMEOUT`): the ticket is dead, so back to the page with the
                // server's message, and the held key goes (review of #1468, S5).
                Auth::AwaitingTotp { .. }
                    if self.recovery.open && !is_wrong_code(error) && is_refusal(error) =>
                {
                    self.log_out(None);
                    if self.recovery.link_chosen {
                        self.recovery.link_step = LinkStep::Entry;
                        self.recovery.token = None;
                    }
                    self.recovery.error = Some(RegistrationError::from_failure(error));
                }
                // The ticket stays valid: the user can type another code.
                Auth::AwaitingTotp { .. } => {
                    self.totp_error = Some(AuthError::from_login_failure(error));
                }
                Auth::Identifying => {
                    let refusal = self
                        .identify
                        .request
                        .and_then(|request| identify::refusal(error, request));
                    let wait = match error {
                        CoreError::RateLimited { retry_after } => Some(*retry_after),
                        _ => None,
                    };
                    let shown = identify::shown_error(error, &self.identify);
                    self.identify_failed(refusal, shown, wait, effects);
                }
                Auth::LoggedOut { .. }
                | Auth::LoggedIn { .. }
                | Auth::Registering
                | Auth::Recovering => {}
            }
        } else if *error == CoreError::Unauthorized && id.0 >= self.session_from.0 {
            self.expire(effects);
        }
    }

    fn on_gateway(&mut self, event: &GatewayEvent, effects: &mut Effects<'_>) {
        match event {
            GatewayEvent::Ready(ready) => {
                let mut owner_id = None;
                if let Auth::LoggedIn { user, .. } = &mut self.auth {
                    replace_keeping_tag(user, &ready.user);
                    owner_id = Some(ready.user.id);
                    self.user_settings = Some(ready.user_settings.clone());
                    self.presence_activities = ready.presence_activities();
                    self.member_cosmetics = ready.member_cosmetics();
                    self.game_icons = ready.game_icons();
                    // Every READY reaching the session is a live one (the cached READY of a
                    // restore goes to the other domains only): its connection is the one
                    // whose answer this is.
                    self.personal_nameplates = ready.personal_nameplates();
                    self.personal_session =
                        self.personal_nameplates.then(|| ready.session_id.clone());
                    self.flag_banners = ready.flag_banners();
                    self.flag_session = self.flag_banners.then(|| ready.session_id.clone());
                    self.guild_tags = ready.guild_tags();
                    self.tags_session = self.guild_tags.then(|| ready.session_id.clone());
                    self.nameplate_switches = ready.nameplate_switches();
                    self.switches_session =
                        self.nameplate_switches.then(|| ready.session_id.clone());
                    self.unread_counts = ready.unread_counts();
                    self.unread_session = self.unread_counts.then(|| ready.session_id.clone());
                    self.decide_soundboard(effects);
                }
                if let Some(owner_id) = owner_id {
                    self.fetch_self_assignable_roles(owner_id, effects);
                }
            }
            // The own account's deletion was asked for, here or elsewhere (official fluxer
            // #4953): the server revokes its sessions.
            GatewayEvent::UserUpdate(updated) if updated.pending_deletion_at.is_some() => {
                if self.user().is_some_and(|user| user.id == updated.id) {
                    self.ended_by_server(None, effects);
                } else {
                    tracing::debug!("the deletion of another user is ignored");
                }
            }
            GatewayEvent::UserUpdate(updated) => {
                if let Auth::LoggedIn { user, .. } = &mut self.auth {
                    replace_keeping_tag(user, updated);
                }
            }
            // The own worn tag follows its community's (#1530), as every user's does.
            GatewayEvent::GuildTagUpdate(update) => {
                if let Auth::LoggedIn { user, .. } = &mut self.auth
                    && let Some(Some(worn)) = &mut user.tag
                    && worn.guild_id == update.guild_id
                {
                    match &update.tag {
                        Some(tag) => {
                            worn.text.clone_from(&tag.text);
                            worn.badge.clone_from(&tag.badge);
                        }
                        None => user.tag = Some(None),
                    }
                }
            }
            GatewayEvent::UserSettingsUpdate(settings) => {
                if matches!(self.auth, Auth::LoggedIn { .. }) {
                    self.user_settings = Some(settings.clone());
                }
            }
            _ => {}
        }
    }

    /// A new gateway session: what the discovery document says about the soundboard
    /// decides; without the key, the last answer for the instance is where it starts, and
    /// it is asked again unless known to be supported. No retry loop.
    fn decide_soundboard(&mut self, effects: &mut Effects<'_>) {
        match self.soundboard_advertised {
            Some(true) => self.soundboard = SoundboardSupport::Supported,
            Some(false) => self.soundboard = SoundboardSupport::Unsupported,
            None => {
                if let Some(known) = self.soundboard_known.get(&self.origin()) {
                    self.soundboard = *known;
                }
                if self.soundboard != SoundboardSupport::Supported {
                    self.probe_soundboard(effects);
                }
            }
        }
    }

    fn fetch_self_assignable_roles(
        &mut self,
        owner_id: fluxer_proto::Snowflake,
        effects: &mut Effects<'_>,
    ) {
        if self.self_assignable_roles.owner_id() == Some(owner_id) {
            return;
        }
        let request_id = effects.api(ApiRequest::FetchExperimentAssignments { owner_id });
        self.self_assignable_roles_requests.insert(request_id, owner_id);
        self.self_assignable_roles = SelfAssignableRolesEligibility::Loading {
            owner_id,
            request_id,
        };
    }

    /// The user joined voice (a channel or a call): while it is still unknown whether the
    /// instance has the soundboard and no probe is out, ask once more.
    pub(crate) fn joined_voice(&mut self, effects: &mut Effects<'_>) {
        if matches!(self.auth, Auth::LoggedIn { .. })
            && self.soundboard_advertised.is_none()
            && self.soundboard == SoundboardSupport::Unknown
        {
            self.probe_soundboard(effects);
        }
    }

    /// Sends the probe unless one is out.
    fn probe_soundboard(&mut self, effects: &mut Effects<'_>) {
        if self.soundboard_probe.is_some() {
            return;
        }
        self.probe_serial = self.probe_serial.wrapping_add(1);
        let probe = self.probe_serial;
        let id = effects.api(ApiRequest::ProbeSoundboard { probe });
        self.soundboard_probe = Some((id, probe));
    }

    /// A probe answered: the fact, kept for the instance for the rest of the app run.
    fn learn_soundboard(&mut self, support: SoundboardSupport) {
        self.soundboard = support;
        self.soundboard_known.insert(self.origin(), support);
    }

    /// The instance's origin, which the answers are kept under.
    fn origin(&self) -> String {
        self.instance.origin().ascii_serialization()
    }

    /// The default sounds the last probe answered with, once.
    pub(crate) fn take_probed_sounds(&mut self) -> Option<Vec<SoundboardSound>> {
        self.probed_sounds.take()
    }

    /// "Need an account? Register": show the form, and learn the instance's registration
    /// settings when they are not known.
    fn open_registration(&mut self, effects: &mut Effects<'_>) {
        if !matches!(self.auth, Auth::LoggedOut { .. }) {
            tracing::debug!("ignoring OpenRegistration outside the logged-out state");
            return;
        }
        self.registration.open = true;
        self.registration.clear_outcome();
        self.identify.reset();
        self.auth = Auth::LoggedOut { error: None };
        if self.registration.policy.is_none() {
            self.discover(effects);
        }
    }

    /// An admin's registration link (#1550): the form, with the link's code, which lets it
    /// through on a closed instance. A recovery page in the way closes (unless it shows a new
    /// recovery key, which is kept).
    fn open_registration_link(
        &mut self,
        code: crate::registration::RegistrationLinkCode,
        effects: &mut Effects<'_>,
    ) {
        if !matches!(self.auth, Auth::LoggedOut { .. }) || self.recovery.new_kit.is_some() {
            tracing::debug!("ignoring a registration link outside the sign-in screen");
            return;
        }
        self.close_recovery();
        self.registration.link = Some(code);
        self.open_registration(effects);
    }

    /// "Create account": send the form, after discovery when the instance is not known.
    fn submit_registration(&mut self, form: &RegistrationForm, effects: &mut Effects<'_>) {
        if !matches!(self.auth, Auth::LoggedOut { .. }) || !self.registration.open {
            tracing::debug!("ignoring SubmitRegistration outside the registration form");
            return;
        }
        self.registration.clear_outcome();
        if self.endpoints.is_some() && self.registration.policy.is_some() {
            self.send_registration(form.clone(), effects);
        } else {
            self.registration.form = Some(form.clone());
            self.discover(effects);
        }
    }

    /// Sends the form, unless the instance's settings say it cannot be: registration is
    /// closed (the form shows the notice), or the instance collects the date of birth and
    /// the form has none (the form shows the field). The form is dropped then; what was typed
    /// stays in the UI.
    fn send_registration(&mut self, mut form: RegistrationForm, effects: &mut Effects<'_>) {
        if self.registration.closed() {
            tracing::debug!("not sending a registration: the instance's registration is closed");
            return;
        }
        let wants_birth_date = self
            .registration
            .policy
            .as_ref()
            .is_some_and(|policy| policy.collect_date_of_birth);
        if wants_birth_date && form.date_of_birth.is_none() {
            tracing::debug!("not sending a registration: the instance wants a date of birth");
            return;
        }
        // On a username instance the new account is offered its recovery kit, made with this
        // password (#1352, `offerRecoveryKit={usernameSignIn}`).
        self.registration.kit_password = self
            .username_sign_in
            .then(|| form.password.clone())
            .filter(|password| !password.expose_secret().is_empty());
        form.registration_url_code = self
            .registration
            .link
            .as_ref()
            .map(|code| code.as_str().to_owned());
        self.auth = Auth::Registering;
        self.in_flight = Some(effects.api(ApiRequest::Register(form)));
    }

    /// An action of the recovery pages (#1350, [`crate::recovery`]).
    fn on_recovery(&mut self, action: &RecoveryAction, effects: &mut Effects<'_>) {
        if matches!(action, RecoveryAction::Close) {
            self.close_recovery();
            return;
        }
        if !matches!(self.auth, Auth::LoggedOut { .. }) {
            tracing::debug!("ignoring a recovery action outside the logged-out state");
            return;
        }
        // The new key's card takes nothing but its tick and "Done" (review of #1468, S1).
        if self.recovery.new_kit.is_some()
            && !matches!(
                action,
                RecoveryAction::SetKitSaved(_) | RecoveryAction::Done
            )
        {
            tracing::debug!("ignoring a recovery action while the new key shows");
            return;
        }
        match action {
            RecoveryAction::Open => self.open_recovery(false, effects),
            RecoveryAction::UseLink | RecoveryAction::UseKit => {
                if self.recovery.open && self.recovery.new_kit.is_none() {
                    self.recovery
                        .choose_link(matches!(action, RecoveryAction::UseLink));
                }
            }
            RecoveryAction::SubmitKit(form) => {
                if self.recovery.page(self.username_sign_in) != Some(recovery::Page::Kit)
                    || self.recovery.new_kit.is_some()
                {
                    tracing::debug!("ignoring a recovery kit form outside its page");
                    return;
                }
                self.recovery.clear_outcome();
                self.auth = Auth::Recovering;
                self.in_flight = Some(effects.api(ApiRequest::RecoverAccount(form.clone())));
            }
            RecoveryAction::CheckLink { link, others } => {
                if self
                    .recovery
                    .page_on(self.username_sign_in, self.emails_enabled)
                    != Some(recovery::Page::Link)
                    || !matches!(self.recovery.link_step, LinkStep::Entry | LinkStep::Invalid)
                {
                    tracing::debug!("ignoring a reset link outside the link's page");
                    return;
                }
                self.check_link(link.expose_secret(), others, effects);
            }
            RecoveryAction::RequestEmail(request) => {
                if self
                    .recovery
                    .page_on(self.username_sign_in, self.emails_enabled)
                    != Some(recovery::Page::Email)
                    || self.recovery.email_sent
                    || request.email.trim().is_empty()
                {
                    tracing::debug!("ignoring a reset email request outside its page");
                    return;
                }
                self.recovery.clear_outcome();
                self.auth = Auth::Recovering;
                self.in_flight = Some(effects.api(ApiRequest::ForgotPassword(
                    fluxer_proto::ForgotPasswordRequest {
                        email: request.email.trim().to_owned(),
                    },
                )));
            }
            RecoveryAction::SubmitReset { password } => {
                let Some(token) = self
                    .recovery
                    .token
                    .clone()
                    .filter(|_| self.recovery.link_step == LinkStep::Valid)
                else {
                    tracing::debug!("ignoring a new password without a valid reset link");
                    return;
                };
                self.recovery.clear_outcome();
                self.auth = Auth::Recovering;
                self.in_flight = Some(effects.api(ApiRequest::ResetPassword {
                    token,
                    password: password.clone(),
                }));
            }
            RecoveryAction::SetKitSaved(saved) => {
                if let Some(kit) = self.recovery.new_kit.as_mut() {
                    kit.saved = *saved;
                }
            }
            RecoveryAction::Done => {
                if !self.recovery.new_kit.as_ref().is_some_and(|kit| kit.saved) {
                    return;
                }
                if let Some(token) = self.recovery.signs_in.take() {
                    // The endpoints kept with the card: "Done" always signs in.
                    if let Some(endpoints) = self.recovery.signs_in_endpoints.take() {
                        self.endpoints = Some(endpoints);
                    }
                    self.finish_login(&token, effects);
                } else {
                    // Its sign-in was refused: the card closes on the login form.
                    self.recovery = Recovery::default();
                }
            }
            RecoveryAction::Close => {}
        }
    }

    /// "Forgot your password?": the recovery page, after discovery when the instance is not
    /// known (the page depends on how people sign in there). `link` opens the link's page.
    fn open_recovery(&mut self, link: bool, effects: &mut Effects<'_>) {
        self.registration.open = false;
        self.registration.clear_outcome();
        self.identify.reset();
        self.recovery = Recovery {
            open: true,
            ..Recovery::default()
        };
        self.recovery.choose_link(link);
        self.auth = Auth::LoggedOut { error: None };
        if self.endpoints.is_none() {
            self.discover(effects);
        }
    }

    /// "Back to sign-in": the sign-in form again; a request on its way is cancelled (its
    /// answer will be dropped) and every secret of the recovery goes. The new key's card has
    /// no way back: it closes with "Done".
    fn close_recovery(&mut self) {
        if !self.recovery.open || self.recovery.new_kit.is_some() {
            return;
        }
        if matches!(self.auth, Auth::Discovering | Auth::Recovering) && self.restoring.is_none() {
            self.log_out(None);
        }
        self.recovery = Recovery::default();
    }

    /// Reads `text` as a reset link of this instance and, when it is one, checks it with the
    /// instance; otherwise the page says why, and nothing is sent.
    fn check_link(&mut self, text: &str, others: &[url::Origin], effects: &mut Effects<'_>) {
        self.recovery.clear_outcome();
        let webapp = self
            .endpoints
            .as_ref()
            .map(|endpoints| endpoints.webapp.as_str());
        match recovery::parse_reset_link(text, &self.instance, webapp) {
            Ok(parsed) => {
                let token = parsed.token;
                if let Some(origin) = parsed.confirm {
                    // Only this instance's discovery says the link's origin is its web app.
                    // Never another account's instance; otherwise that origin's own
                    // discovery must name this instance's API before the token goes
                    // (review of #1468, M2).
                    if others.contains(&origin.origin()) {
                        self.refuse_link_origin(&origin);
                        return;
                    }
                    self.recovery.link_step = LinkStep::Checking;
                    self.recovery.token = Some(token);
                    self.recovery.confirming = Some(origin.clone());
                    self.auth = Auth::Recovering;
                    self.in_flight = Some(effects.api(ApiRequest::ConfirmWebApp { origin }));
                    return;
                }
                self.recovery.link_step = LinkStep::Checking;
                self.recovery.token = Some(token.clone());
                self.auth = Auth::Recovering;
                self.in_flight = Some(effects.api(ApiRequest::CheckResetToken(token)));
            }
            Err(error) => {
                tracing::debug!(?error, "not a reset link of this instance; nothing sent");
                self.recovery.link_step = LinkStep::Entry;
                self.recovery.token = None;
                self.recovery.link_error = Some(error);
            }
        }
    }

    /// The pasted link's origin is not this instance's: "another instance", and the token
    /// goes without having been sent.
    fn refuse_link_origin(&mut self, origin: &Url) {
        tracing::debug!("a reset link's web app is not confirmed; nothing sent");
        self.recovery.link_step = LinkStep::Entry;
        self.recovery.token = None;
        self.recovery.confirming = None;
        self.recovery.link_error = Some(recovery::LinkError::OtherInstance {
            host: origin.host_str().unwrap_or_default().to_owned(),
        });
    }

    /// A new password answered a second-factor challenge: the code's step when it can be
    /// answered with a TOTP code (as a login's), else the page's error. Returns whether the
    /// code's step shows.
    fn second_factor(&mut self, answer: &LoginResponse, password_changed: bool) -> bool {
        let LoginResponse::Mfa {
            ticket,
            totp,
            allowed_methods,
            ..
        } = answer
        else {
            return false;
        };
        if *totp || allowed_methods.iter().any(|method| method == "totp") {
            self.totp_error = None;
            self.auth = Auth::AwaitingTotp {
                ticket: ticket.clone(),
            };
            self.recovery.code_ends_sessions = true;
            true
        } else {
            self.auth = Auth::LoggedOut { error: None };
            // After a reset link the new password is set already: say so, and leave the
            // password form, whose link is used (review of #1468, N4).
            let message = if password_changed {
                self.recovery.link_step = LinkStep::Entry;
                self.recovery.token = None;
                PASSWORD_CHANGED_SECOND_FACTOR.to_owned()
            } else {
                // A passkey or a security key (#1534): the web app can finish the recovery.
                tracing::debug!(methods = ?allowed_methods, "a second factor this client cannot answer");
                RECOVERY_SECOND_FACTOR.to_owned()
            };
            self.recovery.error = Some(RegistrationError::Refused(message));
            false
        }
    }

    /// The new recovery key shows; `token` signs the account in on "Done".
    fn show_new_kit(&mut self, kit: recovery::NewKit, token: &AuthToken) {
        self.auth = Auth::LoggedOut { error: None };
        self.totp_error = None;
        self.recovery.open = true;
        self.recovery.code_ends_sessions = false;
        self.recovery.new_kit = Some(kit);
        self.recovery.signs_in = Some(token.clone());
        self.recovery.signs_in_endpoints = self.endpoints.clone();
    }

    /// An action of "Sign in with your browser" (#1534).
    fn on_browser(&mut self, action: &BrowserAction, effects: &mut Effects<'_>) {
        match action {
            BrowserAction::Start { login } => {
                if !matches!(self.auth, Auth::LoggedOut { .. }) {
                    tracing::debug!("ignoring a browser sign-in outside the logged-out state");
                    return;
                }
                if self.recovery.new_kit.is_some() {
                    tracing::debug!("ignoring a browser sign-in while a new recovery key shows");
                    return;
                }
                self.totp_error = None;
                self.credentials = None;
                self.registration.open = false;
                self.registration.clear_outcome();
                self.recovery = Recovery::default();
                self.identify.reset();
                self.browser = BrowserSignIn::starting(login.clone());
                if self.endpoints.is_some() {
                    self.send_browser_start(effects);
                } else {
                    self.browser.pending_start = true;
                    self.discover(effects);
                }
            }
            BrowserAction::OpenAgain => {
                if matches!(self.auth, Auth::Browser)
                    && let Some(url) = self.browser.url()
                {
                    effects.push(Effect::OpenUrl(url.clone()));
                }
            }
            BrowserAction::Retry => {
                if matches!(self.auth, Auth::Browser)
                    && self.browser.is_waiting()
                    && self.browser.stalled.is_some()
                {
                    self.browser.resume();
                    self.send_poll(effects);
                }
            }
            BrowserAction::Cancel | BrowserAction::Superseded => {
                let error = matches!(action, BrowserAction::Superseded)
                    .then_some(AuthError::Browser(BrowserFailure::Superseded));
                match self.auth {
                    Auth::Browser => self.cancel_browser(error, effects),
                    // Discovery for a browser sign-in: nothing was started on the server yet.
                    Auth::Discovering if self.browser.pending_start && self.restoring.is_none() => {
                        self.log_out(error);
                    }
                    _ => {}
                }
            }
        }
    }

    /// `POST /auth/handoff/initiate`, once the instance's web app is known to be one this
    /// client may open; else the form says why and nothing is sent.
    fn send_browser_start(&mut self, effects: &mut Effects<'_>) {
        let Some(endpoints) = self.endpoints.as_ref() else {
            self.log_out(Some(AuthError::Browser(BrowserFailure::NoWebApp)));
            return;
        };
        let page = match browser_signin::sign_in_page(&self.instance, endpoints).and_then(|page| {
            browser_signin::request_origin(&self.instance, endpoints).map(|_| page)
        }) {
            Ok(page) => page,
            Err(failure) => {
                tracing::info!(
                    ?failure,
                    "the instance's discovery cannot be used to sign in with a browser"
                );
                self.log_out(Some(AuthError::Browser(failure)));
                return;
            }
        };
        self.auth = Auth::Browser;
        // A web app on another origin is this instance's only if its own discovery names
        // this instance's API (the rule of a reset link's web app, review of #1468 M2).
        if let Some(origin) = browser_signin::needs_confirmation(&self.instance, &page) {
            self.browser.confirming = Some(origin.clone());
            self.in_flight = Some(effects.api(ApiRequest::ConfirmWebApp { origin }));
            return;
        }
        self.send_initiate(effects);
    }

    /// `POST /auth/handoff/initiate`, under a new serial.
    fn send_initiate(&mut self, effects: &mut Effects<'_>) {
        self.browser_serial = self.browser_serial.wrapping_add(1);
        let serial = self.browser_serial;
        self.browser.start_serial = Some(serial);
        self.browser_starts.push((serial, self.instance.clone()));
        if self.browser_starts.len() > RECENT_STARTS {
            self.browser_starts.remove(0);
        }
        self.in_flight = Some(effects.api(ApiRequest::StartBrowserSignIn { serial }));
    }

    /// A start answer nobody waits for (an earlier attempt's, cancelled): its code is
    /// withdrawn when its request went to this same instance, so no browser can approve it;
    /// an answer of another instance is dropped untouched (its secret is that instance's).
    fn withdraw_stale_start(
        &mut self,
        serial: u64,
        answer: &fluxer_proto::HandoffInitiateResponse,
        effects: &mut Effects<'_>,
    ) {
        let here = self
            .browser_starts
            .iter()
            .any(|(sent, instance)| *sent == serial && *instance == self.instance);
        let withdrawable = browser_signin::withdrawable(answer).filter(|(code, _)| {
            self.browser
                .credentials()
                .is_none_or(|(ours, _)| ours != *code)
        });
        if here && let Some((code, poll_secret)) = withdrawable {
            tracing::debug!("withdrawing the code of an earlier browser sign-in");
            effects.api(ApiRequest::CancelBrowserSignIn { code, poll_secret });
        } else {
            tracing::debug!("dropping a browser sign-in start nobody is waiting for");
        }
        self.browser_starts.retain(|(sent, _)| *sent != serial);
    }

    /// The hand-off exists: the browser is sent to the web app, the first poll and the
    /// deadline are set.
    fn browser_started(
        &mut self,
        answer: &fluxer_proto::HandoffInitiateResponse,
        effects: &mut Effects<'_>,
    ) {
        let Some(endpoints) = self.endpoints.clone() else {
            self.log_out(Some(AuthError::Browser(BrowserFailure::NoWebApp)));
            return;
        };
        let begun = self
            .browser
            .begin(answer, &self.instance, &endpoints, self.username_sign_in);
        if let Err(failure) = begun {
            tracing::info!(?failure, "the browser sign-in's answer cannot be used");
            // A code with a usable secret is withdrawn, so no browser can approve it; one
            // without cannot be.
            if let Some((code, poll_secret)) = browser_signin::withdrawable(answer) {
                effects.api(ApiRequest::CancelBrowserSignIn { code, poll_secret });
            }
            self.log_out(Some(AuthError::Browser(failure)));
            return;
        }
        if let Some(url) = self.browser.url() {
            effects.push(Effect::OpenUrl(url.clone()));
        }
        let deadline = effects.schedule(browser_signin::LIFETIME);
        self.browser.set_deadline(deadline);
        self.schedule_poll(browser_signin::POLL_EVERY, effects);
    }

    fn schedule_poll(&mut self, after: Duration, effects: &mut Effects<'_>) {
        let timer = effects.schedule(after);
        self.browser.set_poll_timer(timer);
    }

    fn send_poll(&mut self, effects: &mut Effects<'_>) {
        let Some((code, poll_secret)) = self.browser.credentials() else {
            return;
        };
        let id = effects.api(ApiRequest::PollBrowserSignIn { code, poll_secret });
        self.browser.sent_poll(id);
    }

    /// A timer of the browser sign-in: the next poll, or the end of the code's life.
    fn on_browser_timer(&mut self, id: TimerId, effects: &mut Effects<'_>) {
        if !matches!(self.auth, Auth::Browser) {
            return;
        }
        if self.browser.is_deadline(id) {
            tracing::info!("the browser sign-in expired");
            self.cancel_browser(Some(AuthError::Browser(BrowserFailure::Expired)), effects);
        } else if self.browser.take_poll_timer(id) && self.browser.stalled.is_none() {
            self.send_poll(effects);
        }
    }

    /// A poll did not complete: polled again shortly, ended (a refusal), or, after
    /// [`browser_signin::MAX_POLL_FAILURES`] in a row, stopped until "Try again".
    fn browser_poll_failed(&mut self, error: &CoreError, effects: &mut Effects<'_>) {
        if let Some(failure) = browser_signin::poll_failure(error) {
            tracing::info!(?failure, "the browser sign-in was refused");
            self.log_out(Some(AuthError::Browser(failure)));
            return;
        }
        tracing::debug!(%error, "a browser sign-in poll failed");
        if self.browser.poll_failed(error) {
            self.schedule_poll(browser_signin::wait_after(error), effects);
        }
    }

    /// Ends the browser sign-in with `error` (none: the user cancelled), withdrawing its code
    /// on the server when there is one.
    fn cancel_browser(&mut self, error: Option<AuthError>, effects: &mut Effects<'_>) {
        if let Some((code, poll_secret)) = self.browser.credentials() {
            effects.api(ApiRequest::CancelBrowserSignIn { code, poll_secret });
        }
        self.log_out(error);
    }

    /// An action of the identifier-first sign-in ([`crate::identify`]). While a request is on
    /// its way only the way back counts, so a code submitted twice is checked once.
    fn on_identify(&mut self, action: &IdentifyAction, effects: &mut Effects<'_>) {
        if matches!(action, IdentifyAction::Back) {
            self.leave_identify();
            return;
        }
        if !matches!(self.auth, Auth::LoggedOut { .. })
            || self.registration.open
            || self.recovery.open
            || self.recovery.new_kit.is_some()
        {
            tracing::debug!(?action, "ignoring a sign-in action outside the sign-in form");
            return;
        }
        match action {
            IdentifyAction::Start {
                login,
                expected_instance,
            } => {
                // SetInstance and Start are separate queued actions. Even an ordered batch
                // can interleave with another instance change: never send to that instance.
                if !identify::matches_target(expected_instance, &self.instance) {
                    tracing::debug!("ignoring identify for a different or invalid instance");
                    return;
                }
                let login = login.trim();
                if login.is_empty() {
                    return;
                }
                self.totp_error = None;
                self.identify.go_to(IdentifyStep::Entry, login.to_owned());
                self.identify.expected_instance = Some(expected_instance.clone());
                if self.endpoints.is_some() {
                    self.send_identify(effects);
                } else {
                    self.identify.pending_start = true;
                    self.discover(effects);
                }
            }
            IdentifyAction::SendCode => {
                if matches!(self.identify.step, IdentifyStep::NewAccount { .. })
                    || self.identify.can_resend()
                {
                    self.send_code(effects);
                }
            }
            IdentifyAction::SubmitCode {
                code,
                global_name,
                consent,
            } => {
                let code = identify::normalize_code(code.expose_secret());
                self.submit_code(code, global_name.as_deref(), *consent, effects);
            }
            IdentifyAction::UsePassword { login } => {
                self.auth = Auth::LoggedOut { error: None };
                self.identify
                    .go_to(IdentifyStep::Password, login.trim().to_owned());
            }
            IdentifyAction::Back => {}
        }
    }

    /// Back to the login field; the answer of a request on its way will be dropped.
    fn leave_identify(&mut self) {
        match self.auth {
            Auth::Identifying => self.log_out(None),
            Auth::Discovering if self.identify.pending_start && self.restoring.is_none() => {
                self.log_out(None);
            }
            Auth::LoggedOut { .. } => self.auth = Auth::LoggedOut { error: None },
            _ => return,
        }
        self.identify.reset();
    }

    /// `POST /auth/identify` for [`Identify::login`], only when the instance advertises it.
    fn send_identify(&mut self, effects: &mut Effects<'_>) {
        // Discovery can defer this request; verify the same selected target again.
        let Some(expected_instance) = self
            .identify
            .expected_instance
            .take()
            .filter(|expected| identify::matches_target(expected, &self.instance))
        else {
            self.end_identify(IdentifyError::Refused);
            return;
        };
        if !self.identifier_first {
            self.end_identify(IdentifyError::NotOffered);
            return;
        }
        let login = Some(self.identify.login.clone());
        let request = if self.username_sign_in {
            IdentifyRequest { email: None, login }
        } else {
            IdentifyRequest {
                email: login,
                login: None,
            }
        };
        let serial = self.identify.sending(Request::Identify);
        self.auth = Auth::Identifying;
        self.in_flight = Some(effects.api(ApiRequest::Identify {
            serial,
            expected_instance,
            request,
        }));
    }

    /// `POST /auth/email-code/send` with the ticket held.
    fn send_code(&mut self, effects: &mut Effects<'_>) {
        let Some(ticket) = self.identify.ticket.clone() else {
            tracing::debug!("not asking for a code: no ticket");
            return;
        };
        let serial = self.identify.sending(Request::Send);
        self.auth = Auth::Identifying;
        self.in_flight = Some(effects.api(ApiRequest::SendSignInCode { serial, ticket }));
    }

    /// `POST /auth/email-code/verify`, once `code` is whole. An account is not created without
    /// the consent the instance asks for.
    fn submit_code(
        &mut self,
        code: String,
        global_name: Option<&str>,
        consent: bool,
        effects: &mut Effects<'_>,
    ) {
        if !matches!(self.identify.step, IdentifyStep::Code { .. }) {
            tracing::debug!("ignoring a code: none was emailed");
            return;
        }
        let Some(ticket) = self.identify.ticket.clone() else {
            tracing::debug!("not checking a code: no ticket");
            return;
        };
        if !identify::is_complete_code(&code) {
            return;
        }
        let sign_up = self.identify.signs_up();
        if sign_up && self.identify.consent_required && !consent {
            tracing::debug!("not creating an account: the terms were not accepted");
            return;
        }
        let global_name = global_name
            .map(str::trim)
            .filter(|name| sign_up && !name.is_empty())
            .map(str::to_owned);
        let serial = self.identify.sending(Request::Verify);
        self.auth = Auth::Identifying;
        self.in_flight = Some(effects.api(ApiRequest::VerifySignInCode {
            serial,
            ticket,
            code: SecretString::from(code),
            consent: (sign_up && consent).then_some(true),
            global_name,
        }));
    }

    /// Whether the answer `serial` of `request` is the one this session waits for.
    fn awaits_identify(&self, serial: u64, request: Request) -> bool {
        matches!(self.auth, Auth::Identifying)
            && self.in_flight.is_some()
            && self.identify.awaits(serial, request)
    }

    /// The request ended and the step waits for the user. Not [`Self::log_out`]: what
    /// discovery said of the instance stays for the login that follows.
    fn identify_waits(&mut self, error: Option<AuthError>) {
        self.auth = Auth::LoggedOut { error };
        self.in_flight = None;
        self.identify.request = None;
    }

    /// Back at the login field, with why.
    fn end_identify(&mut self, error: IdentifyError) {
        self.identify_waits(Some(AuthError::Identify(error)));
        self.identify.reset();
    }

    /// The registration form with the login filled in: the sign-up needs what only it asks.
    fn register_instead(&mut self, effects: &mut Effects<'_>) {
        let login = self.identify.login.clone();
        self.identify_waits(None);
        self.open_registration(effects);
        self.identify.go_to(IdentifyStep::Entry, login);
    }

    fn hold_ticket(&mut self, answer: &IdentifyResponse, effects: &mut Effects<'_>) {
        self.identify.ticket = Some(SecretString::from(answer.ticket.clone()));
        self.identify.ticket_timer = Some(effects.schedule(identify::TICKET_LIFETIME));
    }

    /// The instance said how the login signs in.
    fn identified(&mut self, answer: &IdentifyResponse, effects: &mut Effects<'_>) {
        match (
            answer.account,
            answer.sign_in_method,
            answer.registration.as_ref(),
        ) {
            (IdentifiedAccount::Existing, Some(SignInMethod::Password), _) => {
                self.identify_waits(None);
                let login = self.identify.login.clone();
                self.identify.go_to(IdentifyStep::Password, login);
            }
            (IdentifiedAccount::Existing, Some(SignInMethod::Code), _) if self.email_codes => {
                self.hold_ticket(answer, effects);
                self.send_code(effects);
            }
            (IdentifiedAccount::Existing, Some(SignInMethod::Code), _) => {
                self.end_identify(IdentifyError::CodesUnavailable);
            }
            (IdentifiedAccount::New, _, Some(registration)) => {
                self.identified_new(answer, *registration, effects);
            }
            _ => self.end_identify(IdentifyError::BadAnswer),
        }
    }

    /// No account uses the login: a code creates one only where that is all the instance
    /// asks for.
    fn identified_new(
        &mut self,
        answer: &IdentifyResponse,
        registration: IdentifiedRegistration,
        effects: &mut Effects<'_>,
    ) {
        let approval = match registration.mode {
            IdentifiedRegistrationMode::Open => false,
            IdentifiedRegistrationMode::Approval => true,
            IdentifiedRegistrationMode::Closed => {
                self.end_identify(IdentifyError::NoAccount);
                return;
            }
            IdentifiedRegistrationMode::Unknown => {
                self.end_identify(IdentifyError::BadAnswer);
                return;
            }
        };
        let wants_birth_date = self
            .registration
            .policy
            .as_ref()
            .is_some_and(|policy| policy.collect_date_of_birth);
        if registration.requires_password
            || !self.email_codes
            || self.username_sign_in
            || self.unique_usernames
            || wants_birth_date
        {
            self.register_instead(effects);
            return;
        }
        self.hold_ticket(answer, effects);
        self.identify_waits(None);
        self.identify.step = IdentifyStep::NewAccount { approval };
        self.identify.consent_required = registration.consent_required;
    }

    /// A code was emailed; another may be asked for once the server allows it. A code for
    /// something else than identify said (an account where there was none, or the reverse) is
    /// not used: the person would confirm what the screen does not say.
    fn code_sent(
        &mut self,
        answer: &EmailCodeSendResponse,
        now: Timestamp,
        effects: &mut Effects<'_>,
    ) {
        let expected = if self.identify.signs_up() {
            EmailCodePurpose::SignUp
        } else {
            EmailCodePurpose::SignIn
        };
        if answer.purpose != expected {
            self.end_identify(IdentifyError::BadAnswer);
            return;
        }
        self.identify_waits(None);
        self.identify.step = IdentifyStep::Code {
            purpose: answer.purpose,
        };
        self.identify.resend_timer = identify::resend_wait(answer.resend_available_at, now)
            .map(|wait| effects.schedule(wait));
    }

    /// The request on its way failed: `refusal` when that means something to the flow, else
    /// `shown`. `wait` is the server's, if it named one.
    fn identify_failed(
        &mut self,
        refusal: Option<Refusal>,
        shown: AuthError,
        wait: Option<Duration>,
        effects: &mut Effects<'_>,
    ) {
        tracing::info!(request = ?self.identify.request, ?refusal, "a sign-in request failed");
        let error = match refusal {
            Some(Refusal::TicketGone) => {
                self.end_identify(IdentifyError::Expired);
                return;
            }
            Some(Refusal::NotOffered) => {
                // Discovery promised it: the password form takes over.
                self.identifier_first = false;
                self.end_identify(IdentifyError::NotOffered);
                return;
            }
            Some(Refusal::PasswordRequired) => {
                self.identify_waits(None);
                let login = self.identify.login.clone();
                self.identify.go_to(IdentifyStep::Password, login);
                return;
            }
            Some(Refusal::CodesUnavailable) => {
                if matches!(self.identify.step, IdentifyStep::NewAccount { .. }) {
                    self.register_instead(effects);
                } else {
                    self.end_identify(IdentifyError::CodesUnavailable);
                }
                return;
            }
            Some(Refusal::WrongCode) => AuthError::Identify(IdentifyError::WrongCode),
            Some(Refusal::CodeExpired) => AuthError::Identify(IdentifyError::CodeExpired),
            Some(Refusal::Cooldown) => {
                if self.identify.request == Some(Request::Send)
                    && matches!(self.identify.step, IdentifyStep::Code { .. })
                {
                    let wait = wait
                        .unwrap_or(identify::RESEND_WAIT)
                        .min(identify::RESEND_WAIT_MAX);
                    self.identify.resend_timer = Some(effects.schedule(wait));
                }
                AuthError::Identify(IdentifyError::Cooldown)
            }
            None => shown,
        };
        self.identify_waits(Some(error));
        if self.identify.step == IdentifyStep::Entry {
            self.identify.reset();
        }
    }

    /// "Send a new code" is allowed again, or the ticket ran out. With a request on its way
    /// the server says whether the ticket still held.
    fn on_identify_timer(&mut self, id: TimerId) {
        if self.identify.resend_timer == Some(id) {
            self.identify.resend_timer = None;
            return;
        }
        self.identify.ticket_timer = None;
        if matches!(self.auth, Auth::LoggedOut { .. }) && self.identify.ticket.is_some() {
            self.end_identify(IdentifyError::Expired);
        }
    }

    /// A password or an emailed code was right: a session, or the second factor the server
    /// asks for.
    fn login_answered(&mut self, response: &LoginResponse, effects: &mut Effects<'_>) {
        self.in_flight = None;
        match response {
            LoginResponse::Ok(auth_token) => self.finish_login(auth_token, effects),
            LoginResponse::Mfa {
                ticket,
                totp,
                allowed_methods,
                ..
            } => {
                if *totp || allowed_methods.iter().any(|method| method == "totp") {
                    self.auth = Auth::AwaitingTotp {
                        ticket: ticket.clone(),
                    };
                } else {
                    // A passkey or a security key: the browser can use it (#1534).
                    self.log_out(Some(AuthError::SecondFactorUnsupported {
                        methods: allowed_methods.clone(),
                    }));
                }
            }
        }
    }

    fn send_login(&mut self, credentials: Credentials, effects: &mut Effects<'_>) {
        if self.identifier_first {
            // A refused password is typed again where it was.
            self.identify
                .go_to(IdentifyStep::Password, credentials.login.clone());
        }
        self.auth = Auth::LoggingIn;
        self.in_flight = Some(effects.api(ApiRequest::Login {
            login: credentials.login,
            password: credentials.password,
        }));
    }

    /// The instance issued a token: save it and connect, or refuse if the instance's gateway
    /// URL is unusable (server data must not panic the client, and a token that cannot be
    /// used is not kept).
    fn finish_login(&mut self, auth_token: &AuthToken, effects: &mut Effects<'_>) {
        self.self_assignable_roles = SelfAssignableRolesEligibility::Unknown;
        let Some((endpoints, url)) = self.gateway_endpoint() else {
            return;
        };
        let token = SecretString::from(auth_token.token.clone());
        effects.push(Effect::Persist(PersistOp::SaveToken(token.clone())));
        effects.push(Effect::ConnectGateway {
            url,
            token: token.clone(),
            // The store sets it from the voice settings (`App::apply`).
            e2ee_capable: false,
        });
        self.totp_error = None;
        self.close_sign_in_flows();
        self.session_from = effects.next_id();
        self.auth = Auth::LoggedIn {
            token,
            user: private_from_partial(&auth_token.user),
            endpoints,
        };
    }

    /// A registration ends with its sign-in; after a logout the sign-in form shows. So does a
    /// recovery, and its secrets go.
    fn close_sign_in_flows(&mut self) {
        let policy = self.registration.policy.take();
        self.registration = Registration {
            policy,
            ..Registration::default()
        };
        self.recovery = Recovery::default();
        self.browser = BrowserSignIn::default();
        self.identify.reset();
    }

    /// The instance accepted the stored token: connect. Nothing is saved, the token is
    /// already in the keyring (and stays there if the gateway URL is unusable: that is the
    /// instance's fault, not the token's).
    fn finish_restore(&mut self, token: SecretString, me: &UserPrivate, effects: &mut Effects<'_>) {
        self.self_assignable_roles = SelfAssignableRolesEligibility::Unknown;
        let Some((endpoints, url)) = self.gateway_endpoint() else {
            return;
        };
        effects.push(Effect::ConnectGateway {
            url,
            token: token.clone(),
            // The store sets it from the voice settings (`App::apply`).
            e2ee_capable: false,
        });
        self.session_from = effects.next_id();
        self.auth = Auth::LoggedIn {
            token,
            user: me.clone(),
            endpoints,
        };
    }

    /// The discovered endpoints and the gateway URL among them; logs out with a message if
    /// there are none or the URL is not a WebSocket URL.
    fn gateway_endpoint(&mut self) -> Option<(Endpoints, Url)> {
        let Some(endpoints) = self.endpoints.clone() else {
            self.log_out(Some(AuthError::Other(
                "the instance's endpoints are not known".to_owned(),
            )));
            return None;
        };
        match Url::parse(&endpoints.gateway) {
            Ok(url) if matches!(url.scheme(), "ws" | "wss") => Some((endpoints, url)),
            _ => {
                self.log_out(Some(AuthError::Other(format!(
                    "the instance advertises an unusable gateway URL: {}",
                    endpoints.gateway
                ))));
                None
            }
        }
    }

    /// The instance no longer accepts the token (a 401 on any call, or gateway close 4004).
    fn expire(&mut self, effects: &mut Effects<'_>) {
        self.ended_by_server(Some(AuthError::SessionExpired), effects);
    }

    /// Token revocation needs local cleanup only, never a second logout request.
    fn ended_by_server(&mut self, error: Option<AuthError>, effects: &mut Effects<'_>) {
        if !matches!(self.auth, Auth::LoggedIn { .. }) {
            return;
        }
        effects.push(Effect::DisconnectGateway);
        effects.push(Effect::Persist(PersistOp::ClearToken));
        self.log_out(error);
    }

    fn log_out(&mut self, error: Option<AuthError>) {
        self.discovery_abandoned |=
            matches!(self.auth, Auth::Discovering) && self.in_flight.is_some();
        self.login_abandoned |= matches!(self.auth, Auth::LoggingIn | Auth::AwaitingTotp { .. })
            && self.in_flight.is_some()
            && self.restoring.is_none();
        self.auth = Auth::LoggedOut { error };
        self.self_assignable_roles = SelfAssignableRolesEligibility::Unknown;
        self.user_settings = None;
        self.presence_activities = false;
        self.member_cosmetics = false;
        self.game_icons = false;
        self.forget_personal_nameplates();
        self.personal_nameplates_advertised = false;
        self.flag_banners_advertised = false;
        self.guild_tags_advertised = false;
        self.nameplate_switches_advertised = false;
        self.unread_counts_advertised = false;
        self.soundboard = SoundboardSupport::Unknown;
        self.soundboard_probe = None;
        self.probed_sounds = None;
        self.totp_error = None;
        self.credentials = None;
        self.registration.form = None;
        self.registration.kit_password = None;
        // A recovery's key waiting for its code goes with the code's step.
        self.recovery.kit_after_code = None;
        self.recovery.code_ends_sessions = false;
        self.restoring = None;
        self.in_flight = None;
        self.restore_retry = None;
        self.restore_failures = 0;
        // The hand-off's secret and timers go; a late answer finds nothing to wait for.
        self.browser = BrowserSignIn::default();
        self.identify.pending_start = false;
        self.identify.expected_instance = None;
        self.identify.request = None;
    }
}

/// The login answer only has the public part of the user; the account fields stay at their
/// defaults until `READY` (or `Me`) brings the real ones.
fn private_from_partial(user: &UserPartial) -> UserPrivate {
    UserPrivate {
        id: user.id,
        username: user.username.clone(),
        discriminator: user.discriminator.clone(),
        global_name: user.global_name.clone(),
        avatar: user.avatar.clone(),
        avatar_color: user.avatar_color,
        bot: user.bot,
        system: user.system,
        flags: user.flags,
        email: None,
        verified: false,
        mfa_enabled: false,
        mention_flags: user.mention_flags,
        mention_reply_flags: user.mention_reply_flags,
        banner: None,
        banner_color: None,
        bio: None,
        pronouns: None,
        accent_color: None,
        traits: Vec::new(),
        password_last_changed_at: None,
        last_voice_activity_sharing_change_at: None,
        has_password: None,
        authenticator_types: Vec::new(),
        pending_bulk_message_deletion: None,
        pending_deletion_at: None,
        tag: None,
        timezone: None,
        timezone_privacy_flags: None,
        account_tier: None,
        verification_need: None,
        account_limited: None,
        hidden_profile_badges: Vec::new(),
        premium_badge_masked: false,
        premium_badge_timestamp_hidden: false,
        operator_pass_badge_timestamp_hidden: false,
        operator_pass_badge_count_hidden: false,
    }
}

/// `shouldShowPremiumFeatures` of the original (`PremiumUtils.ts`): premium exists unless
/// the instance is self-hosted without it (`features.self_hosted`, `features.premium_enabled`;
/// a missing flag is `false`).
fn shows_premium_features(well_known: &WellKnown) -> bool {
    let flag = |name: &str| {
        well_known
            .features
            .get(name)
            .and_then(|value| value.as_bool())
            .unwrap_or(false)
    };
    !flag("self_hosted") || flag("premium_enabled")
}

/// A second-factor answer that only says the code was wrong (`INVALID_CODE`): the ticket
/// still holds and another code may be typed.
fn is_wrong_code(error: &CoreError) -> bool {
    matches!(error, CoreError::Http { code: Some(code), .. } if code == "INVALID_CODE")
}

/// A refusal of the server (a 4xx answer but a rate limit), as opposed to a failure on the
/// way.
fn is_refusal(error: &CoreError) -> bool {
    matches!(error, CoreError::Unauthorized)
        || matches!(error, CoreError::Http { status, .. } if (400..500).contains(status) && *status != 429)
}

/// The own user replaced by a newer copy of it (#1530): READY's `user`, `USER_UPDATE`, `GET
/// /users/@me`, the answer of `PATCH /users/@me`. Without the `tag` key (the server could not
/// read tags, or the route never carries it) the tag held stays; `null` is none (or a hidden
/// profile, as others see it).
fn replace_keeping_tag(user: &mut UserPrivate, newer: &UserPrivate) {
    let held = user.tag.take();
    *user = newer.clone();
    if user.tag.is_none() {
        user.tag = held;
    }
}

/// Whether `action` would ask the instance something (discovery first, when it is not
/// known): what a session without an instance ignores (#1556).
fn contacts_the_instance(action: &UserAction) -> bool {
    matches!(
        action,
        UserAction::SubmitLogin { .. }
            | UserAction::SubmitTotp { .. }
            | UserAction::OpenRegistration
            | UserAction::OpenRegistrationLink(_)
            | UserAction::SubmitRegistration(_)
            | UserAction::RegistrationNames { .. }
            | UserAction::Recovery(_)
            | UserAction::BrowserSignIn(BrowserAction::Start { .. })
            | UserAction::Identify(IdentifyAction::Start { .. })
    )
}

#[cfg(test)]
mod self_assignable_roles_eligibility_tests {
    use super::SelfAssignableRolesEligibility as Gate;
    use crate::ids::EffectId;
    use fluxer_proto::Snowflake;

    const OWNER: Snowflake = Snowflake(10);
    const OTHER: Snowflake = Snowflake(11);

    #[test]
    fn unknown_pending_failed_missing_and_disabled_all_fail_closed() {
        assert!(!Gate::Unknown.active_for(OWNER, true));
        assert!(!Gate::Loading { owner_id: OWNER, request_id: EffectId(1) }.active_for(OWNER, true));
        assert!(!Gate::Failed { owner_id: OWNER }.active_for(OWNER, true));
        assert!(!Gate::Missing { owner_id: OWNER }.active_for(OWNER, true));
        assert!(!Gate::Disabled { owner_id: OWNER }.active_for(OWNER, true));
    }

    #[test]
    fn enabled_gate_matches_owner_and_allows_assignment_or_guild_feature() {
        let assigned = Gate::Enabled { owner_id: OWNER, user_assigned: true };
        assert!(assigned.active_for(OWNER, false));
        assert!(!assigned.active_for(OTHER, true));

        let feature_eligible = Gate::Enabled { owner_id: OWNER, user_assigned: false };
        assert!(feature_eligible.active_for(OWNER, true));
        assert!(!feature_eligible.active_for(OWNER, false));
    }
}

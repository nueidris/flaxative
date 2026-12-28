//! Login and registration (`fork:packages/schema/src/domains/auth/AuthSchemas.ts`).
//!
//! [`AuthToken`], [`LoginRequest`] and [`RegisterRequest`] hold secrets; their `Debug` output redacts them so a
//! stray `{:?}` in a log line cannot leak a token or a password.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::{UserPartial, null_to_default};
use crate::Snowflake;

const REDACTED: &str = "<redacted>";

/// Body of `POST /auth/login`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct LoginRequest {
    /// An email address on email instances, a username on username instances.
    pub login: String,
    pub password: String,
}

impl fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginRequest")
            .field("login", &self.login)
            .field("password", &REDACTED)
            .finish()
    }
}

/// Answer of `POST /auth/login` (`AuthLoginResponse`): either a session, or a request for a
/// second factor. Any other body (an error, a captcha challenge) is a deserialization error.
/// `Debug` redacts the ticket.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LoginResponse {
    /// Signed in.
    Ok(AuthToken),
    /// The account has MFA; finish with [`MfaTotpRequest`].
    Mfa {
        /// Always `true`.
        mfa: bool,
        /// Passed back when completing MFA.
        ticket: String,
        #[serde(default, deserialize_with = "null_to_default")]
        allowed_methods: Vec<String>,
        #[serde(default, deserialize_with = "null_to_default")]
        totp: bool,
        #[serde(default, deserialize_with = "null_to_default")]
        webauthn: bool,
        #[serde(default, deserialize_with = "null_to_default")]
        backup_codes: bool,
    },
}

impl fmt::Debug for LoginResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoginResponse::Ok(session) => f.debug_tuple("Ok").field(session).finish(),
            LoginResponse::Mfa {
                mfa,
                ticket: _,
                allowed_methods,
                totp,
                webauthn,
                backup_codes,
            } => f
                .debug_struct("Mfa")
                .field("mfa", mfa)
                .field("ticket", &REDACTED)
                .field("allowed_methods", allowed_methods)
                .field("totp", totp)
                .field("webauthn", webauthn)
                .field("backup_codes", backup_codes)
                .finish(),
        }
    }
}

/// A session (`AuthTokenWithUserIdResponse`).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct AuthToken {
    /// Sent as the raw `Authorization` header value.
    pub token: String,
    pub user_id: Snowflake,
    pub user: UserPartial,
}

impl fmt::Debug for AuthToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthToken")
            .field("token", &REDACTED)
            .field("user_id", &self.user_id)
            .field("user", &self.user)
            .finish()
    }
}

/// Body of `POST /auth/login/mfa/totp`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MfaTotpRequest {
    /// The code from the authenticator app.
    pub code: String,
    /// The ticket from [`LoginResponse::Mfa`].
    pub ticket: String,
}

/// Body of `POST /auth/register` (`RegisterRequest`, `AuthSchemas.ts:37-60`), with the fields
/// the original's registration form sends (`AuthRegisterFormCore.tsx` `handleRegisterSubmit`).
/// A field left `None` is not sent. The invite, theme and setup-token fields of the schema are
/// not sent by this client.
///
/// `Debug` redacts the password, the e-mail address, the date of birth and the registration
/// link's code.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RegisterRequest {
    /// The account's e-mail address; only on instances where people sign in with one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// The username; `None` on an e-mail instance lets the server pick one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// The display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// `YYYY-MM-DD`, only where the instance collects it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_of_birth: Option<String>,
    /// The person submitted the form that says creating the account accepts the terms; the
    /// original always sends `true`.
    #[serde(default)]
    pub consent: bool,
    /// The code of an admin's registration link (`registration_url_code`, 1 to 128
    /// characters; the link's `registration_url` query, `readRegistrationUrlCode`), which lets
    /// the form through on a closed instance (#1550).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registration_url_code: Option<String>,
}

impl fmt::Debug for RegisterRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted = |value: &Option<String>| value.as_ref().map(|_| REDACTED);
        f.debug_struct("RegisterRequest")
            .field("email", &redacted(&self.email))
            .field("username", &self.username)
            .field("global_name", &self.global_name)
            .field("password", &redacted(&self.password))
            .field("date_of_birth", &redacted(&self.date_of_birth))
            .field("consent", &self.consent)
            .field(
                "registration_url_code",
                &redacted(&self.registration_url_code),
            )
            .finish()
    }
}

/// Answer of `POST /auth/register` (`AuthRegisterResponse`): a session, as after a login
/// (`AuthRegisterSuccessResponse`; its `entry`, the community of an invite used during
/// sign-up, is not read since this client sends no invite), or an account waiting for an
/// admin's approval (`AuthRegistrationPendingApprovalResponse`, on an instance whose
/// registration mode is `approval`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RegisterResponse {
    /// Registered and signed in (boxed: a user is far larger than the other answer).
    Ok(Box<AuthToken>),
    /// Registered; an admin has to approve the account before it can sign in.
    PendingApproval {
        /// Always `true`.
        registration_pending_approval: bool,
        user_id: Snowflake,
    },
}

/// Body of `POST /auth/recover` (`RecoverAccountRequest`, `AuthSchemas.ts:258-262`): a new
/// password set with the recovery key of a recovery kit, on an instance where people sign in
/// with a username. `Debug` redacts the key and the password.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct RecoverAccountRequest {
    /// The account's username (`username` or `username#tag`, as at sign-in).
    pub login: String,
    /// The recovery key; the server ignores spaces and dashes.
    pub recovery_key: String,
    /// The new password.
    pub password: String,
}

impl fmt::Debug for RecoverAccountRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoverAccountRequest")
            .field("login", &self.login)
            .field("recovery_key", &REDACTED)
            .field("password", &REDACTED)
            .finish()
    }
}

/// Body of `POST /auth/forgot` (`ForgotPasswordRequest`, #1461): the address the reset link is
/// sent to, on an instance where people sign in with an email address. `Debug` shows only
/// whether it is empty.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgotPasswordRequest {
    pub email: String,
}

impl fmt::Debug for ForgotPasswordRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForgotPasswordRequest")
            .field("email", &if self.email.is_empty() { "" } else { REDACTED })
            .finish()
    }
}

/// Body of `POST /auth/identify` (`IdentifyRequest`, official fluxer #4950): what the person
/// signs in with, before any password: `email` on email instances, `login` on username
/// instances. The schema's `device_proof` is not sent (this client keeps none), nor its
/// `registration_url_code` (a registration link opens the registration form,
/// [`RegisterRequest`]). `Debug` redacts both: an address may be typed as the `login` too.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentifyRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
}

impl fmt::Debug for IdentifyRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdentifyRequest")
            .field("email", &self.email.as_ref().map(|_| REDACTED))
            .field("login", &self.login.as_ref().map(|_| REDACTED))
            .finish()
    }
}

/// Whether [`IdentifyResponse`] found an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IdentifiedAccount {
    Existing,
    New,
    /// A value this client does not know.
    #[serde(other)]
    Unknown,
}

/// How an existing account signs in ([`IdentifyResponse::sign_in_method`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SignInMethod {
    Password,
    /// A code sent by email.
    Code,
    /// A value this client does not know.
    #[serde(other)]
    Unknown,
}

/// [`IdentifiedRegistration::mode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IdentifiedRegistrationMode {
    Open,
    Approval,
    Closed,
    /// A value this client does not know.
    #[serde(other)]
    Unknown,
}

/// What [`IdentifyResponse`] says about registering an identifier no account uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentifiedRegistration {
    pub mode: IdentifiedRegistrationMode,
    /// The person has to accept the terms ([`EmailCodeVerifyRequest::consent`]).
    pub consent_required: bool,
    /// The account needs a password, so an emailed code alone does not create it.
    pub requires_password: bool,
}

/// Answer of `POST /auth/identify` (`IdentifyResponse`). `Debug` redacts the ticket, which
/// stands for the identifier in the email-code routes for 15 minutes.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentifyResponse {
    pub ticket: String,
    pub account: IdentifiedAccount,
    /// `None` for a new account.
    pub sign_in_method: Option<SignInMethod>,
    /// `None` for an existing account.
    pub registration: Option<IdentifiedRegistration>,
}

impl fmt::Debug for IdentifyResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdentifyResponse")
            .field("ticket", &REDACTED)
            .field("account", &self.account)
            .field("sign_in_method", &self.sign_in_method)
            .field("registration", &self.registration)
            .finish()
    }
}

/// Body of `POST /auth/email-code/send` (`EmailCodeSendRequest`). `Debug` redacts the ticket.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailCodeSendRequest {
    /// [`IdentifyResponse::ticket`].
    pub ticket: String,
}

impl fmt::Debug for EmailCodeSendRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmailCodeSendRequest")
            .field("ticket", &REDACTED)
            .finish()
    }
}

/// What an emailed code is for ([`EmailCodeSendResponse::purpose`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailCodePurpose {
    SignIn,
    SignUp,
    /// A value this client does not know.
    #[serde(other)]
    Unknown,
}

/// Answer of `POST /auth/email-code/send` (`EmailCodeSendResponse`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailCodeSendResponse {
    pub purpose: EmailCodePurpose,
    pub code_expires_at: crate::Timestamp,
    /// The server refuses another send before this.
    pub resend_available_at: crate::Timestamp,
}

/// Body of `POST /auth/email-code/verify` (`EmailCodeVerifyRequest`). The schema's
/// `registration_url_code`, `invite_code` and `username` are not sent: a sign-up that needs
/// one of them goes through [`RegisterRequest`]. `Debug` redacts the ticket and the code.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmailCodeVerifyRequest {
    pub ticket: String,
    /// Six digits.
    pub code: String,
    /// Sent (`true`) only when the person accepted the terms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consent: Option<bool>,
    /// The new account's display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub global_name: Option<String>,
}

impl fmt::Debug for EmailCodeVerifyRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EmailCodeVerifyRequest")
            .field("ticket", &REDACTED)
            .field("code", &REDACTED)
            .field("consent", &self.consent)
            .field("global_name", &self.global_name)
            .finish()
    }
}

/// Answer of `POST /auth/email-code/verify` (`EmailCodeVerifyResponse`): what a login or a
/// registration answers. The schema's `device_proof` and `entry` are not read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum EmailCodeVerifyResponse {
    /// A session or a second-factor challenge (boxed: far larger than the other answer).
    Login(Box<LoginResponse>),
    /// Registered; an admin has to approve the account before it can sign in.
    PendingApproval {
        /// Always `true`.
        registration_pending_approval: bool,
        user_id: Snowflake,
    },
}

/// Body of `POST /auth/username-suggestions` (`UsernameSuggestionsRequest`, #1351): the
/// display name typed on the registration form.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsernameSuggestionsRequest {
    pub global_name: String,
}

/// Answer of `POST /auth/username-suggestions` (`UsernameSuggestionsResponse`): at most 20
/// usernames. A value that is not a string is dropped.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsernameSuggestionsResponse {
    #[serde(default, deserialize_with = "crate::lenient::lenient_vec")]
    pub suggestions: Vec<String>,
}

/// Answer of `GET /auth/username-availability?username=` (`UsernameAvailabilityResponse`,
/// #1351): whether no other account holds the username (compared without regard to case).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsernameAvailabilityResponse {
    pub available: bool,
}

/// Answer of `POST /auth/recover` (`RecoverAccountResponse`, `AuthSchemas.ts:264-278`): a
/// session or a second-factor challenge, as a login answers, and the new recovery key, which
/// replaces the one just used and is shown only once (`AuthRecoveryKit.ts` `recoverAccount`).
/// With a second factor the new password and key take effect once the challenge is answered
/// (`applyPendingRecovery`). `Debug` redacts the key.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct RecoverAccountResponse {
    #[serde(flatten)]
    pub login: LoginResponse,
    /// `XXXX-XXXX-…`: 8 groups of 4.
    pub recovery_key: String,
    pub recovery_kit_created_at: crate::Timestamp,
}

impl fmt::Debug for RecoverAccountResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoverAccountResponse")
            .field("login", &self.login)
            .field("recovery_key", &REDACTED)
            .field("recovery_kit_created_at", &self.recovery_kit_created_at)
            .finish()
    }
}

/// Body of `POST /auth/reset` (`ResetPasswordRequest`, `AuthSchemas.ts:127-130`): the token
/// of a password reset link and the new password. The answer is a [`LoginResponse`]. `Debug`
/// redacts both.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ResetPasswordRequest {
    /// 64 letters and digits (`createStringType(64, 64)`).
    pub token: String,
    pub password: String,
}

impl fmt::Debug for ResetPasswordRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResetPasswordRequest")
            .field("token", &REDACTED)
            .field("password", &REDACTED)
            .finish()
    }
}

/// Answer of `GET /auth/reset/{token}` (`ValidateResetPasswordTokenResponse`,
/// `AuthSchemas.ts:140-142`): whether the token is valid and unexpired. It does not consume
/// the token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidateResetTokenResponse {
    pub valid: bool,
}

/// Answer of `POST /auth/handoff/initiate` (`HandoffInitiateResponse`, `AuthSchemas.ts:358-366`):
/// a browser sign-in waiting for the browser (#1534). `code` is shown to the user and goes into
/// the browser's address; `poll_secret` is what collects the session afterwards and never
/// leaves the client but to the instance: `Debug` redacts it. Servers before 2026-09-02 send no
/// `poll_secret`; `return_method` is `code` unless the request named a `return_uri`.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct HandoffInitiateResponse {
    /// 12 characters of `ABCDEFGHJKMNPQRSTUVWXYZ23456789`, written `XXXXXX-XXXXXX`.
    pub code: String,
    /// When the hand-off ends (5 minutes after it started).
    pub expires_at: crate::Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_secret: Option<String>,
    /// `code` or `deep_link`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_method: Option<String>,
}

impl fmt::Debug for HandoffInitiateResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandoffInitiateResponse")
            .field("code", &self.code)
            .field("expires_at", &self.expires_at)
            .field("poll_secret", &self.poll_secret.as_ref().map(|_| REDACTED))
            .field("return_method", &self.return_method)
            .finish()
    }
}

/// Body of `POST /auth/handoff/{code}/status` (`HandoffStatusRequest`, `AuthSchemas.ts:490-493`)
/// and, without `grant`, of `DELETE /auth/handoff/{code}` (`HandoffCancelRequest`). This client
/// never has a grant (it uses no deep link). `Debug` redacts both secrets.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct HandoffStatusRequest {
    pub poll_secret: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grant: Option<String>,
}

impl fmt::Debug for HandoffStatusRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandoffStatusRequest")
            .field("poll_secret", &REDACTED)
            .field("grant", &self.grant.as_ref().map(|_| REDACTED))
            .finish()
    }
}

/// Answer of `POST /auth/handoff/{code}/status` (`HandoffStatusResponse`,
/// `AuthSchemas.ts:384-391`): `pending`, `denied`, `expired`, or `completed` with the new
/// session's token and user (handed out once). `Debug` redacts the token.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct HandoffStatusResponse {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<Snowflake>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<UserPartial>,
}

impl fmt::Debug for HandoffStatusResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandoffStatusResponse")
            .field("status", &self.status)
            .field("token", &self.token.as_ref().map(|_| REDACTED))
            .field("user_id", &self.user_id)
            .field("user", &self.user)
            .finish()
    }
}

/// The characters of a browser sign-in code (`DESKTOP_HANDOFF_CODE_ALPHABET`,
/// `packages/schema/src/domains/auth/DesktopHandoffCode.ts`).
pub const HANDOFF_CODE_ALPHABET: &str = "ABCDEFGHJKMNPQRSTUVWXYZ23456789";
/// The length of a browser sign-in code, without its separator.
pub const HANDOFF_CODE_LENGTH: usize = 12;

/// A browser sign-in code as the server reads it (`parseDesktopHandoffCode`): everything but
/// letters and digits dropped, upper case, then exactly [`HANDOFF_CODE_LENGTH`] characters of
/// [`HANDOFF_CODE_ALPHABET`]; `None` for anything else. Only such a code is ever put into a
/// URL.
#[must_use]
pub fn parse_handoff_code(text: &str) -> Option<String> {
    if text.len() > 64 {
        return None;
    }
    let normalized: String = text
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (normalized.len() == HANDOFF_CODE_LENGTH
        && normalized
            .chars()
            .all(|c| HANDOFF_CODE_ALPHABET.contains(c)))
    .then_some(normalized)
}

/// A parsed code as people read it: two groups of six, `ABCDEF-GHJKMN`
/// (`formatDesktopHandoffCode`).
#[must_use]
pub fn format_handoff_code(code: &str) -> String {
    let (first, second) = code.split_at(code.len().min(6));
    if second.is_empty() {
        first.to_owned()
    } else {
        format!("{first}-{second}")
    }
}

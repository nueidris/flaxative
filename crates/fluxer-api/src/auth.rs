//! Login, identifier-first sign-in, registration, account recovery (#1350) and logout.

use fluxer_proto::errors::ApiFieldError;
use fluxer_proto::models::parse_handoff_code;
use fluxer_proto::{
    AuthToken, EmailCodeSendRequest, EmailCodeSendResponse, EmailCodeVerifyRequest,
    EmailCodeVerifyResponse, ForgotPasswordRequest, HandoffInitiateResponse, HandoffStatusRequest,
    HandoffStatusResponse, IdentifyRequest, IdentifyResponse, LoginRequest, LoginResponse,
    MfaTotpRequest, RecoverAccountRequest, RecoverAccountResponse, RegisterRequest,
    RegisterResponse, ResetPasswordRequest, UsernameAvailabilityResponse,
    UsernameSuggestionsRequest, UsernameSuggestionsResponse, ValidateResetTokenResponse,
};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::{ApiError, Result};

/// The length of a password reset token (`ResetPasswordTokenParam`: `createStringType(64,
/// 64)`; `RandomUtils.randomString(64)` draws it from letters and digits).
pub const RESET_TOKEN_LENGTH: usize = 64;

/// Whether `token` has the shape of the server's reset tokens: [`RESET_TOKEN_LENGTH`] ASCII
/// letters and digits. Anything else is never put into a URL or a request.
#[must_use]
pub fn is_reset_token(token: &str) -> bool {
    token.len() == RESET_TOKEN_LENGTH && token.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// What a form's request came to, short of a failure: the server's answer, or its refusal
/// field by field (400 `INVALID_FORM_BODY`, the original's `useAuthForm`
/// `collectFieldErrors`).
#[derive(Clone, Debug, PartialEq)]
pub enum FormOutcome<T> {
    Answered(T),
    Refused(Vec<ApiFieldError>),
}

/// What `POST /auth/register` came to, short of a failure.
#[derive(Clone, Debug, PartialEq)]
pub enum RegisterOutcome {
    /// The server registered the account: a session, or an account waiting for approval.
    Answered(RegisterResponse),
    /// The server refused the form (400 `INVALID_FORM_BODY`): the error of each field it
    /// names, in its order, which the form shows under those fields (the original's
    /// `useAuthForm` `collectFieldErrors`).
    Refused(Vec<ApiFieldError>),
}

impl ApiClient {
    /// `POST /auth/register` (#1349). A captcha is solved as for [`ApiClient::login`]; a
    /// closed registration, a rate limit or any refusal that names no field is an
    /// [`ApiError`](crate::ApiError).
    pub async fn register(&self, req: &RegisterRequest) -> Result<RegisterOutcome> {
        let request = self
            .request(Method::POST, self.api_url("/auth/register"))
            .json(req);
        Ok(match self.execute_form_json(request, Retry::Never).await? {
            Ok(answer) => RegisterOutcome::Answered(answer),
            Err(fields) => RegisterOutcome::Refused(fields),
        })
    }

    /// `POST /auth/recover` (#1350, `AuthController.ts` `recover_account`): a new password
    /// from the recovery key of a recovery kit. A captcha is solved as for
    /// [`ApiClient::login`]. A wrong or used key (`recovery_key`: "Invalid username or
    /// recovery key.", the same answer for an unknown username) and a refused password are
    /// [`FormOutcome::Refused`]; an instance without recovery kits
    /// (`USERNAME_SIGN_IN_ONLY`) and a rate limit are an [`ApiError`].
    pub async fn recover_account(
        &self,
        req: &RecoverAccountRequest,
    ) -> Result<FormOutcome<RecoverAccountResponse>> {
        let request = self
            .request(Method::POST, self.api_url("/auth/recover"))
            .json(req);
        Ok(match self.execute_form_json(request, Retry::Never).await? {
            Ok(answer) => FormOutcome::Answered(answer),
            Err(fields) => FormOutcome::Refused(fields),
        })
    }

    /// `POST /auth/forgot` (#1461, `AuthPassword.ts` `forgotPassword`): asks the instance to
    /// email a reset link to `email`, on an instance where people sign in with an email
    /// address. Answered alike whether an account uses the address or not. A captcha is
    /// solved as for [`ApiClient::login`]. A refused address (`email`) is
    /// [`FormOutcome::Refused`]; a username instance and a rate limit are an [`ApiError`].
    pub async fn forgot_password(&self, req: &ForgotPasswordRequest) -> Result<FormOutcome<()>> {
        let request = self
            .request(Method::POST, self.api_url("/auth/forgot"))
            .json(req);
        Ok(
            match self.execute_form_empty(request, Retry::Never).await? {
                Ok(()) => FormOutcome::Answered(()),
                Err(fields) => FormOutcome::Refused(fields),
            },
        )
    }

    /// `POST /auth/username-suggestions` (#1351, `get_username_suggestions`): usernames for
    /// a new account made from the display name typed on the registration form.
    pub async fn username_suggestions(&self, global_name: &str) -> Result<Vec<String>> {
        let request = self
            .request(Method::POST, self.api_url("/auth/username-suggestions"))
            .json(&UsernameSuggestionsRequest {
                global_name: global_name.to_owned(),
            });
        let answer: UsernameSuggestionsResponse = self.execute_json(request, Retry::Never).await?;
        Ok(answer.suggestions)
    }

    /// `GET /auth/username-availability?username=` (#1351, `get_username_availability`):
    /// whether no account holds `username`. Only on instances with unique usernames.
    pub async fn username_availability(&self, username: &str) -> Result<bool> {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("username", username)
            .finish();
        let url = format!("{}?{query}", self.api_url("/auth/username-availability"));
        let request = self.request(Method::GET, url);
        let answer: UsernameAvailabilityResponse = self.execute_json(request, Retry::Never).await?;
        Ok(answer.available)
    }

    /// `GET /auth/reset/{token}` (`validate_reset_password_token`): whether a reset link's
    /// token is valid and unexpired; it is not consumed. A token that does not have the
    /// server's shape ([`is_reset_token`]) is not valid and is not sent. The token is in the
    /// URL, so a transport error loses its URL before it is returned (it would name the
    /// token).
    pub async fn validate_reset_token(&self, token: &str) -> Result<bool> {
        if !is_reset_token(token) {
            return Ok(false);
        }
        let request = self.request(Method::GET, self.api_url(&format!("/auth/reset/{token}")));
        let answer: ValidateResetTokenResponse = self
            .execute_json(request, Retry::Never)
            .await
            .map_err(without_url)?;
        Ok(answer.valid)
    }

    /// `POST /auth/reset` (`reset_password`): the reset link's token and the new password;
    /// a session or a second-factor challenge, as a login answers. An expired or used token
    /// (`token`: `INVALID_OR_EXPIRED_RESET_TOKEN`) and a refused password are
    /// [`FormOutcome::Refused`]. A token of another shape is refused here as the server would
    /// and not sent.
    pub async fn reset_password(
        &self,
        req: &ResetPasswordRequest,
    ) -> Result<FormOutcome<LoginResponse>> {
        if !is_reset_token(&req.token) {
            return Ok(FormOutcome::Refused(vec![ApiFieldError {
                path: "token".to_owned(),
                code: Some("INVALID_OR_EXPIRED_RESET_TOKEN".to_owned()),
                message: "Invalid or expired password reset token.".to_owned(),
            }]));
        }
        let request = self
            .request(Method::POST, self.api_url("/auth/reset"))
            .json(req);
        Ok(match self.execute_form_json(request, Retry::Never).await? {
            Ok(answer) => FormOutcome::Answered(answer),
            Err(fields) => FormOutcome::Refused(fields),
        })
    }

    /// `POST /auth/login`: a session, or an MFA challenge to finish with
    /// [`ApiClient::login_totp`]. On an instance with captcha enabled the client solves the
    /// ALTCHA challenge and sends the login again ([`crate::captcha`]); only a captcha it
    /// cannot solve answers [`ApiError::CaptchaRequired`](crate::ApiError::CaptchaRequired).
    /// A login from a new address answers
    /// [`ApiError::IpAuthorizationRequired`](crate::ApiError::IpAuthorizationRequired).
    pub async fn login(&self, req: &LoginRequest) -> Result<LoginResponse> {
        let request = self
            .request(Method::POST, self.api_url("/auth/login"))
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `POST /auth/login/mfa/totp`: completes a login with an authenticator code and the
    /// ticket from [`LoginResponse::Mfa`].
    pub async fn login_totp(&self, req: &MfaTotpRequest) -> Result<AuthToken> {
        let request = self
            .request(Method::POST, self.api_url("/auth/login/mfa/totp"))
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `POST /auth/identify` (official fluxer #4950): how the account of an identifier signs
    /// in, or how it would register, with a ticket for the email-code routes. Only for an
    /// instance that advertises it
    /// ([`WellKnown::identifier_first`](fluxer_proto::WellKnown::identifier_first)). A captcha
    /// is solved as for [`ApiClient::login`]. A refused identifier is
    /// [`FormOutcome::Refused`]; a rate limit is an [`ApiError`].
    pub async fn identify(&self, req: &IdentifyRequest) -> Result<FormOutcome<IdentifyResponse>> {
        let request = self
            .request(Method::POST, self.api_url("/auth/identify"))
            .json(req);
        Ok(match self.execute_form_json(request, Retry::Never).await? {
            Ok(answer) => FormOutcome::Answered(answer),
            Err(fields) => FormOutcome::Refused(fields),
        })
    }

    /// `POST /auth/email-code/send`: emails a code to the identifier of an
    /// [`ApiClient::identify`] ticket. Never repeated here: every send emails a code. An
    /// expired ticket (`UNKNOWN_SIGN_IN_TICKET`) and a send too soon after the last one
    /// (`EMAIL_CODE_RESEND_COOLDOWN`) are an [`ApiError`].
    pub async fn send_email_code(
        &self,
        req: &EmailCodeSendRequest,
    ) -> Result<FormOutcome<EmailCodeSendResponse>> {
        let request = self
            .request(Method::POST, self.api_url("/auth/email-code/send"))
            .json(req);
        Ok(match self.execute_form_json(request, Retry::Never).await? {
            Ok(answer) => FormOutcome::Answered(answer),
            Err(fields) => FormOutcome::Refused(fields),
        })
    }

    /// `POST /auth/email-code/verify`: the emailed code; a session, a second-factor challenge
    /// or a registration waiting for approval. A wrong or expired code
    /// (`INVALID_SIGN_IN_CODE`, `SIGN_IN_CODE_EXPIRED`) is an [`ApiError`] or
    /// [`FormOutcome::Refused`], as the server words it.
    pub async fn verify_email_code(
        &self,
        req: &EmailCodeVerifyRequest,
    ) -> Result<FormOutcome<EmailCodeVerifyResponse>> {
        let request = self
            .request(Method::POST, self.api_url("/auth/email-code/verify"))
            .json(req);
        Ok(match self.execute_form_json(request, Retry::Never).await? {
            Ok(answer) => FormOutcome::Answered(answer),
            Err(fields) => FormOutcome::Refused(fields),
        })
    }

    /// `POST /auth/handoff/initiate` (`initiate_handoff`, #1534): starts a browser sign-in. No
    /// body: without a `return_uri` the server answers the `code` return method, which this
    /// client polls for; nothing comes back through a URL scheme.
    pub async fn initiate_handoff(&self) -> Result<HandoffInitiateResponse> {
        let request = self.request(Method::POST, self.api_url("/auth/handoff/initiate"));
        self.execute_json(request, Retry::Never).await
    }

    /// `POST /auth/handoff/{code}/status` (`get_handoff_status_with_secret`): whether the
    /// browser approved the sign-in; once it has, the session's token (handed out once). A
    /// code of another shape than the server's ([`parse_handoff_code`]) is not sent. The code is
    /// in the URL, so a transport error loses its URL.
    pub async fn handoff_status(
        &self,
        code: &str,
        request: &HandoffStatusRequest,
    ) -> Result<HandoffStatusResponse> {
        let code = handoff_path_code(code)?;
        let builder = self
            .request(
                Method::POST,
                self.api_url(&format!("/auth/handoff/{code}/status")),
            )
            .json(request);
        self.execute_json(builder, Retry::Never)
            .await
            .map_err(without_url)
    }

    /// `DELETE /auth/handoff/{code}` (`cancel_handoff`, 204) with the poll secret: the browser
    /// can no longer approve the code.
    pub async fn cancel_handoff(&self, code: &str, poll_secret: &str) -> Result<()> {
        let code = handoff_path_code(code)?;
        let builder = self
            .request(
                Method::DELETE,
                self.api_url(&format!("/auth/handoff/{code}")),
            )
            .json(&serde_json::json!({ "poll_secret": poll_secret }));
        self.execute_empty(builder, Retry::Never)
            .await
            .map_err(without_url)
    }

    /// `POST /auth/logout` (204): ends the session of this client's token.
    pub async fn logout(&self) -> Result<()> {
        let request = self.request(Method::POST, self.api_url("/auth/logout"));
        self.execute_empty(request, Retry::Never).await
    }
}

/// `code` as it goes into a hand-off route's path: the server's shape only, else an error
/// and nothing is sent.
fn handoff_path_code(code: &str) -> Result<String> {
    parse_handoff_code(code).ok_or_else(|| ApiError::Http {
        status: 400,
        code: Some("INVALID_HANDOFF_CODE".to_owned()),
        message: "not a browser sign-in code".to_owned(),
    })
}

/// A transport error without the URL it was sent to (reqwest's `Display` names it).
pub(crate) fn without_url(error: ApiError) -> ApiError {
    match error {
        ApiError::Transport(error) => ApiError::Transport(error.without_url()),
        other => other,
    }
}

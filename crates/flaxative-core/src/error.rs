//! Errors as the store sees them: [`CoreError`] is what the runtime reports for a failed
//! effect, [`AuthError`] is what the login screen shows.

use std::time::Duration;

/// Why an effect failed. The runtime builds it from the transport's error (`ApiError` in
/// `fluxer-api`, which this crate cannot depend on); the variants mirror that enum, with the
/// non-clonable sources flattened to their text.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CoreError {
    /// 401: there is no token, or the server no longer accepts it.
    #[error("the instance did not accept the session (401)")]
    Unauthorized,
    /// The instance wants a solved captcha with this request and the transport could not
    /// solve it.
    #[error("the instance requires a captcha for this request, and it could not be solved")]
    CaptchaRequired {
        /// The captcha provider's site key, when the error body has one.
        site_key: Option<String>,
    },
    /// Login from an address the account has not used before; the server e-mailed a
    /// confirmation link.
    #[error("this IP address has to be authorized first; the instance sent a confirmation e-mail")]
    IpAuthorizationRequired,
    /// 429 that the runtime did not (or could no longer) retry.
    #[error("rate limited; retry after {retry_after:?}")]
    RateLimited {
        /// How long the server asked the client to wait.
        retry_after: Duration,
    },
    /// Any other non-success status, with the API's error `code` and `message` when the body
    /// had them.
    #[error("HTTP {status}: {message}")]
    Http {
        status: u16,
        code: Option<String>,
        message: String,
    },
    /// A 400 validation refusal naming the request's fields, which a form shows under them
    /// (`handleError`, `lib/forms`). Only a community settings save (#749) and a profile save
    /// (#1560) report it; every
    /// other request sees such a refusal as [`CoreError::Http`]. `message` is the fields'
    /// messages joined, as [`CoreError::Http`] would carry.
    #[error("HTTP 400: {message}")]
    Invalid {
        message: String,
        fields: Vec<fluxer_proto::errors::ApiFieldError>,
    },
    /// A busy 503 that named its wait (`Retry-After`): a personal name banner slot still
    /// being deleted. Only the personal name banner requests report it; every other request
    /// sees such a 503 as [`CoreError::Http`], as before.
    #[error("HTTP 503: {message}; retry after {retry_after:?}")]
    Unavailable {
        retry_after: Duration,
        code: Option<String>,
        message: String,
    },
    /// The request did not complete: DNS, connect, TLS, timeout.
    #[error("network error: {0}")]
    Network(String),
    /// A success response whose body was not the expected JSON.
    #[error("could not decode the response: {0}")]
    Decode(String),
    /// Anything else (a failed persist operation, an effect the runtime could not run).
    #[error("{0}")]
    Other(String),
}

/// Why the user is not (or no longer) logged in. The UI owns the wording; `Network` and
/// `Other` carry detail text to show next to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthError {
    /// Wrong login, password or MFA code.
    InvalidCredentials,
    /// The instance asked for a captcha and the transport could not solve it (an unknown
    /// kind, a solve that timed out, or the server kept refusing the solutions).
    CaptchaRequired,
    /// The instance e-mailed a link to authorize this IP address; log in again afterwards.
    IpAuthorizationRequired,
    /// The instance could not be reached.
    Network(String),
    /// The stored or current session was rejected by the instance.
    SessionExpired,
    /// The account's second factor is one this client cannot answer here (a passkey or a
    /// security key: `webauthn`), named by the instance's `allowed_methods`. The login screen
    /// offers "Sign in with your browser" (#1534).
    SecondFactorUnsupported { methods: Vec<String> },
    /// "Sign in with your browser" ended without a session (#1534).
    Browser(crate::browser_signin::BrowserFailure),
    /// The identifier-first sign-in did not go on (official fluxer #4950).
    Identify(crate::identify::IdentifyError),
    /// That user id is listed already on the same origin under another base URL. The client
    /// tells accounts apart by origin and user id only, so the sign-in was not kept (#29).
    OtherInstallation,
    /// Anything else, with a description.
    Other(String),
}

impl AuthError {
    /// Maps a failed `Login` or `LoginTotp` request.
    pub(crate) fn from_login_failure(error: &CoreError) -> Self {
        match error {
            // The fork rejects wrong credentials and wrong MFA codes as validation errors
            // (400 `INVALID_FORM_BODY`); a 401 means the same on this unauthenticated call.
            CoreError::Unauthorized | CoreError::Http { status: 400, .. } => {
                Self::InvalidCredentials
            }
            other => Self::from_request_failure(other),
        }
    }

    /// Maps a failed request that carried no credentials (discovery).
    pub(crate) fn from_request_failure(error: &CoreError) -> Self {
        match error {
            CoreError::CaptchaRequired { .. } => Self::CaptchaRequired,
            CoreError::IpAuthorizationRequired => Self::IpAuthorizationRequired,
            CoreError::Network(detail) => Self::Network(detail.clone()),
            other => Self::Other(other.to_string()),
        }
    }
}

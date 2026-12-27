//! [`ApiClient`]: the shared request path every endpoint goes through.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use reqwest::{Method, RequestBuilder};
use secrecy::{ExposeSecret, SecretString};
use serde::de::DeserializeOwned;
use url::Url;
use uuid::Uuid;

use fluxer_proto::errors::{ApiErrorBody, ApiFieldError, INVALID_FORM_BODY};

use crate::captcha::{self, AltchaChallenge};
use crate::downloads::download_client;
use crate::error::{ApiError, Result};
use crate::ratelimit::MAX_RETRY_WAIT;

/// Path of the versioned API under the instance URL.
const API_PREFIX: &str = "/api/v1";

const HEADER_FEATURES: &str = "X-Fluxer-Features";
const HEADER_CAPABILITIES: &str = "X-Fluxer-Capabilities";
const HEADER_INSTALLATION_ID: &str = "X-Fluxer-Client-Installation-ID";
/// Feature flags the Electron client announces; the server shapes payloads by them.
const FEATURES: &str = "view_channel_members_permission,channel_threads,polls";
const CAPABILITIES: &str = "guild_visits";

/// The identity check's token: sent on the sudo-capable requests, and set by the server on the
/// answer of a request it verified (`api/middleware/SudoModeMiddleware.ts`, `SUDO_MODE_HEADER`).
pub const SUDO_MODE_HEADER: &str = "X-Fluxer-Sudo-Mode-JWT";

/// How many redirects one request follows at most (reqwest's default).
const MAX_REDIRECTS: usize = 10;

/// The message of the [`ApiError::Http`] a request ends with when the instance redirected it to
/// another origin (#1400); the error's status is the redirect's.
pub const REDIRECT_NOT_FOLLOWED: &str =
    "the instance redirected this request to another address, which the client does not follow";

/// The `User-Agent` of every request: the client's name and version.
pub const USER_AGENT: &str = concat!("Flaxative/", env!("CARGO_PKG_VERSION"));
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Whether a request may be sent a second time after a 429.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Retry {
    /// Idempotent: wait for `retry-after` once, then send again.
    Once,
    /// Not safe to repeat: surface the 429.
    Never,
}

/// A failed send: the error, the captcha challenge the answer carried, if any, and the field
/// errors of a 400 `INVALID_FORM_BODY` (empty for any other answer).
struct Failure {
    error: ApiError,
    challenge: Option<Box<AltchaChallenge>>,
    fields: Vec<ApiFieldError>,
}

/// The body of `response`, at most `max` bytes: a larger one is [`ApiError::Decode`], and
/// nothing past the cap is read (a `Content-Length` over it is refused before reading).
pub(crate) async fn read_capped(response: reqwest::Response, max: usize) -> Result<Vec<u8>> {
    read_within(response, max).await?.ok_or_else(|| {
        ApiError::Decode(<serde_json::Error as serde::de::Error>::custom(format!(
            "the answer is larger than {max} bytes"
        )))
    })
}

/// The body of `response`, or `None` when it is larger than `max` bytes, announced or counted
/// (the announced length is only a hint, and absent for a chunked body).
pub(crate) async fn read_within(
    mut response: reqwest::Response,
    max: usize,
) -> Result<Option<Vec<u8>>> {
    if response
        .content_length()
        .is_some_and(|length| length > max as u64)
    {
        return Ok(None);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| ApiError::Transport(error.without_url()))?
    {
        if body.len() + chunk.len() > max {
            return Ok(None);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Some(body))
}

impl From<reqwest::Error> for Failure {
    fn from(error: reqwest::Error) -> Self {
        Self {
            error: error.into(),
            challenge: None,
            fields: Vec::new(),
        }
    }
}

/// One request and the response it got, as shown to an [`Observer`]. Headers are left out, so
/// the `Authorization` value never reaches an observer; the bodies are whatever was sent and
/// received and may hold credentials.
#[derive(Clone, Copy, Debug)]
pub struct Exchange<'a> {
    /// HTTP method, e.g. `POST`.
    pub method: &'a str,
    /// The full request URL.
    pub url: &'a Url,
    /// The request body, when there is one.
    pub request_body: Option<&'a [u8]>,
    /// The response status.
    pub status: u16,
    /// The response body; empty when there is none.
    pub response_body: &'a [u8],
}

/// The identity check's token (`X-Fluxer-Sudo-Mode-JWT`): proof, for a few minutes, that the
/// user answered the check, so the next dangerous request is not asked again. Opaque: it can
/// be kept, compared and handed back to [`ApiClient::with_sudo_token`], never read. `Debug`
/// prints `SudoToken(…)`.
#[derive(Clone)]
pub struct SudoToken(SecretString);

impl SudoToken {
    /// Wraps a token received from the server.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(SecretString::from(value.into()))
    }

    /// The header value, marked sensitive; `None` when the value is not a legal header (the
    /// request then goes without it, and the server asks for the check again).
    fn header_value(&self) -> Option<HeaderValue> {
        let mut value = HeaderValue::from_str(self.0.expose_secret()).ok()?;
        value.set_sensitive(true);
        Some(value)
    }

    /// The token an answer carries, if any.
    fn from_headers(headers: &HeaderMap) -> Option<Self> {
        let value = headers.get(SUDO_MODE_HEADER)?.to_str().ok()?.trim();
        (!value.is_empty()).then(|| Self::new(value))
    }
}

impl PartialEq for SudoToken {
    fn eq(&self, other: &Self) -> bool {
        self.0.expose_secret() == other.0.expose_secret()
    }
}

impl Eq for SudoToken {}

impl fmt::Debug for SudoToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SudoToken(…)")
    }
}

/// The answer of a sudo-capable request: its value, and the identity check's token when the
/// answer carried one (the server sets it after verifying the check, and renews it when the
/// request sent one). The caller keeps the token and gives it back with
/// [`ApiClient::with_sudo_token`].
#[derive(Clone, Debug, PartialEq)]
pub struct Sudo<T> {
    pub value: T,
    pub token: Option<SudoToken>,
}

/// A hook that sees every completed exchange ([`ApiClient::with_observer`]). Called on the
/// task making the request: it must not block for long.
pub type Observer = Arc<dyn Fn(&Exchange<'_>) + Send + Sync>;

/// REST client for one Fluxer instance.
///
/// Cloning is cheap and clones share its connection pools (one for the instance, one for
/// [`ApiClient::fetch_media`] and the presigned uploads, one for
/// [`ApiClient::download_media`]). A client starts anonymous
/// (discovery and login need no token); [`ApiClient::with_token`] returns the signed-in
/// client for everything else.
#[derive(Clone)]
pub struct ApiClient {
    /// Every request to the instance: follows a redirect only to the request's own origin.
    api: reqwest::Client,
    /// [`ApiClient::http`]: reqwest's default redirect policy.
    plain: reqwest::Client,
    /// [`ApiClient::download_media`]: like `plain`, without a limit on the total time.
    pub(crate) downloads: reqwest::Client,
    instance: Url,
    installation_id: Uuid,
    token: Option<SecretString>,
    /// Sent as [`SUDO_MODE_HEADER`] on the sudo-capable requests only.
    sudo: Option<SudoToken>,
    observer: Option<Observer>,
}

impl ApiClient {
    /// A client for `instance` (for example `https://fluxer.example`) without a token.
    /// `installation_id` is the UUID v4 persisted in settings; it is sent with every request
    /// as `X-Fluxer-Client-Installation-ID`.
    #[must_use]
    pub fn new(instance: Url, installation_id: Uuid) -> Self {
        // Building only fails when the TLS backend cannot initialise; `Client::default()`
        // then reports that the way reqwest always does.
        let builder = || {
            reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .connect_timeout(CONNECT_TIMEOUT)
                .timeout(REQUEST_TIMEOUT)
        };
        // The fallback must not be `Client::default()`: it would follow redirects anywhere.
        let api = builder()
            .redirect(same_origin_redirects())
            .build()
            .unwrap_or_else(|_| {
                reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .expect("the TLS backend initialises")
            });
        // Requests to other origins with none of the instance's headers (media, presigned
        // uploads): they carry nothing of the account, and storage may redirect them anywhere.
        let plain = builder().build().unwrap_or_default();
        Self {
            api,
            plain,
            downloads: download_client(),
            instance,
            installation_id,
            token: None,
            sudo: None,
            observer: None,
        }
    }

    /// The same client, showing every exchange that gets a response to `observer` (the
    /// application's `--record` mode). Requests that fail before a response are not shown.
    #[must_use]
    pub fn with_observer(&self, observer: Observer) -> Self {
        Self {
            observer: Some(observer),
            ..self.clone()
        }
    }

    /// The same client, signed in: `token` is sent as the raw `Authorization` header value
    /// (no `Bearer` prefix).
    #[must_use]
    pub fn with_token(&self, token: SecretString) -> Self {
        Self {
            token: Some(token),
            ..self.clone()
        }
    }

    /// The same client, holding the identity check's token: it is sent as
    /// `X-Fluxer-Sudo-Mode-JWT` on the sudo-capable requests (`update_guild`, `delete_guild`,
    /// `transfer_ownership`, `update_profile`, and the account and security calls that return
    /// [`Sudo`]) and on nothing else. The caller decides when the token is too
    /// old (the original keeps it 4.5 minutes) and goes back to a client without it.
    #[must_use]
    pub fn with_sudo_token(&self, token: SudoToken) -> Self {
        Self {
            sudo: Some(token),
            ..self.clone()
        }
    }

    /// The same client without the observer, for exchanges whose bodies must not be
    /// recorded (stream previews: frame content and presigned upload URLs; group DM icons).
    pub(crate) fn unobserved(&self) -> Self {
        Self {
            observer: None,
            ..self.clone()
        }
    }

    /// The same client without the token, for routes that need no authentication and are
    /// not sent one (`GET /invites/{code}`).
    pub(crate) fn anonymous(&self) -> Self {
        Self {
            token: None,
            ..self.clone()
        }
    }

    /// The instance this client talks to.
    #[must_use]
    pub fn instance(&self) -> &Url {
        &self.instance
    }

    /// The client for requests that must not carry the instance's headers and go to other
    /// origins ([`ApiClient::fetch_media`], presigned uploads, stream previews). Unlike the
    /// instance's client it follows redirects anywhere, as reqwest does by default: these
    /// requests hold nothing of the account.
    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.plain
    }

    /// `{instance}{path}`; `path` starts with `/`.
    pub(crate) fn instance_url(&self, path: &str) -> String {
        format!("{}{path}", self.instance.as_str().trim_end_matches('/'))
    }

    /// `{instance}/api/v1{path}`; `path` starts with `/`.
    pub(crate) fn api_url(&self, path: &str) -> String {
        self.instance_url(&format!("{API_PREFIX}{path}"))
    }

    /// A request carrying the `X-Fluxer-*` headers and, when signed in, the token.
    pub(crate) fn request(&self, method: Method, url: String) -> RequestBuilder {
        let request = self
            .api
            .request(method, url)
            .header(HEADER_FEATURES, FEATURES)
            .header(HEADER_CAPABILITIES, CAPABILITIES)
            .header(HEADER_INSTALLATION_ID, self.installation_id.to_string());
        let Some(token) = &self.token else {
            return request;
        };
        match HeaderValue::from_str(token.expose_secret()) {
            Ok(mut value) => {
                // Keeps the token out of reqwest's and hyper's own debug output.
                value.set_sensitive(true);
                request.header(AUTHORIZATION, value)
            }
            // Not a legal header value: let the builder record the error, which surfaces as
            // `ApiError::Transport` on send. The error does not contain the value.
            Err(_) => request.header(AUTHORIZATION, token.expose_secret()),
        }
    }

    /// [`ApiClient::request`] for a sudo-capable route: it also carries the identity check's
    /// token when the client holds one.
    pub(crate) fn sudo_request(&self, method: Method, url: String) -> RequestBuilder {
        let request = self.request(method, url);
        match self.sudo.as_ref().and_then(SudoToken::header_value) {
            Some(value) => request.header(SUDO_MODE_HEADER, value),
            None => request,
        }
    }

    /// Sends `request` and returns the body of a success response; any other status becomes
    /// an [`ApiError`].
    ///
    /// - With [`Retry::Once`], a 429 whose wait is at most [`MAX_RETRY_WAIT`] is slept on and
    ///   the request is sent one more time.
    /// - A 400 captcha error with an ALTCHA challenge is solved off the runtime's threads and
    ///   the request is sent again with the token, at most [`captcha::MAX_SOLVES`] times, as
    ///   the web app's `CaptchaInterceptor` does for every request. When a solve fails, or
    ///   the last answer is still a captcha error, that answer surfaces as
    ///   [`ApiError::CaptchaRequired`].
    pub(crate) async fn execute(&self, request: RequestBuilder, retry: Retry) -> Result<Vec<u8>> {
        self.execute_answer(request, retry)
            .await
            .map(|(body, _)| body)
    }

    /// [`ApiClient::execute`], keeping the success answer's headers.
    async fn execute_answer(
        &self,
        request: RequestBuilder,
        retry: Retry,
    ) -> Result<(Vec<u8>, HeaderMap)> {
        self.execute_failure(request, retry, None)
            .await
            .map(|(body, headers, _)| (body, headers))
            .map_err(|failure| failure.error)
    }

    /// [`ApiClient::execute_answer`] for a sudo-capable route: a refusal naming one of the
    /// identity check's fields is a refused answer ([`ApiError::with_sudo_fields`]).
    async fn execute_sudo_answer(
        &self,
        request: RequestBuilder,
        retry: Retry,
    ) -> Result<(Vec<u8>, HeaderMap)> {
        self.execute_failure(request, retry, None)
            .await
            .map(|(body, headers, _)| (body, headers))
            .map_err(|failure| failure.error.with_sudo_fields(&failure.fields))
    }

    /// [`ApiClient::execute_json`] reading at most `max` bytes of the answer: a larger one is
    /// [`ApiError::Decode`], read no further (#1534 re-review: discovery).
    pub(crate) async fn execute_json_limited<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        retry: Retry,
        max: usize,
    ) -> Result<T> {
        self.execute_json_limited_with_status(request, retry, max)
            .await
            .map(|(value, _)| value)
    }

    /// [`ApiClient::execute_json_limited`], also returning the successful HTTP status.
    pub(crate) async fn execute_json_limited_with_status<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        retry: Retry,
        max: usize,
    ) -> Result<(T, u16)> {
        let (body, _, status) = self
            .execute_failure(request, retry, Some(max))
            .await
            .map_err(|failure| failure.error)?;
        Ok((serde_json::from_slice(&body)?, status))
    }

    /// [`ApiClient::execute_json`] for a form whose refusals are shown field by field: a 400
    /// `INVALID_FORM_BODY` with field errors is `Ok(Err(fields))`, in the server's order; every
    /// other failure is the usual [`ApiError`].
    pub(crate) async fn execute_form_json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        retry: Retry,
    ) -> Result<Result<T, Vec<ApiFieldError>>> {
        match self.execute_failure(request, retry, None).await {
            Ok((body, _, _)) => Ok(Ok(serde_json::from_slice(&body)?)),
            Err(Failure { fields, .. }) if !fields.is_empty() => Ok(Err(fields)),
            Err(failure) => Err(failure.error),
        }
    }

    /// [`ApiClient::execute_json`] for a form that is not sudo-capable but whose refusals are
    /// shown field by field: a 400 `INVALID_FORM_BODY` naming fields is
    /// [`ApiError::Invalid`] ([`ApiError::with_fields`]); every other failure is the usual
    /// [`ApiError`].
    pub(crate) async fn execute_invalid_form_json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        retry: Retry,
    ) -> Result<T> {
        let (body, _, _) = self
            .execute_failure(request, retry, None)
            .await
            .map_err(|failure| failure.error.with_fields(failure.fields))?;
        Ok(serde_json::from_slice(&body)?)
    }

    /// [`ApiClient::execute_form_json`] for an answer without a body (204).
    pub(crate) async fn execute_form_empty(
        &self,
        request: RequestBuilder,
        retry: Retry,
    ) -> Result<Result<(), Vec<ApiFieldError>>> {
        match self.execute_failure(request, retry, None).await {
            Ok(_) => Ok(Ok(())),
            Err(Failure { fields, .. }) if !fields.is_empty() => Ok(Err(fields)),
            Err(failure) => Err(failure.error),
        }
    }

    /// The captcha-solving send loop behind [`ApiClient::execute_answer`], keeping the whole
    /// [`Failure`].
    async fn execute_failure(
        &self,
        request: RequestBuilder,
        retry: Retry,
        limit: Option<usize>,
    ) -> Result<(Vec<u8>, HeaderMap, u16), Failure> {
        // A copy for each captcha retry; `None` for a body that cannot be cloned (a stream),
        // which no endpoint here sends.
        let template = request.try_clone();
        let mut outcome = self.execute_rate_limited(request, retry, limit).await;
        for _ in 0..captcha::MAX_SOLVES {
            let (
                Err(Failure {
                    challenge: Some(challenge),
                    ..
                }),
                Some(template),
            ) = (&outcome, &template)
            else {
                break;
            };
            let Some(request) = template.try_clone() else {
                break;
            };
            let Some(token) = captcha::solve_in_background((**challenge).clone()).await else {
                break;
            };
            let request = request.header(captcha::CAPTCHA_TOKEN_HEADER, token);
            outcome = self.execute_rate_limited(request, retry, limit).await;
        }
        outcome
    }

    /// One send, plus the one retry after a 429 that `retry` allows.
    async fn execute_rate_limited(
        &self,
        request: RequestBuilder,
        retry: Retry,
        limit: Option<usize>,
    ) -> Result<(Vec<u8>, HeaderMap, u16), Failure> {
        let second = match retry {
            Retry::Once => request.try_clone(),
            Retry::Never => None,
        };
        let first = self.send(request, limit).await;
        let (
            Err(Failure {
                error: ApiError::RateLimited { retry_after },
                ..
            }),
            Some(second),
        ) = (&first, second)
        else {
            return first;
        };
        if *retry_after > MAX_RETRY_WAIT {
            return first;
        }
        tracing::debug!(?retry_after, "rate limited; retrying once");
        tokio::time::sleep(*retry_after).await;
        self.send(second, limit).await
    }

    async fn send(
        &self,
        request: RequestBuilder,
        limit: Option<usize>,
    ) -> Result<(Vec<u8>, HeaderMap, u16), Failure> {
        // A copy of the request for the observer; only made when there is one.
        let observed = match &self.observer {
            Some(_) => request.try_clone().and_then(|copy| copy.build().ok()),
            None => None,
        };
        let response = request.send().await.map_err(Failure::from)?;
        let status = response.status();
        let headers = response.headers().clone();
        let body = match limit {
            None => response.bytes().await.map_err(Failure::from)?,
            Some(max) => read_capped(response, max)
                .await
                .map_err(|error| Failure {
                    error,
                    challenge: None,
                    fields: Vec::new(),
                })?
                .into(),
        };
        if let (Some(observer), Some(sent)) = (&self.observer, &observed) {
            observer(&Exchange {
                method: sent.method().as_str(),
                url: sent.url(),
                request_body: sent.body().and_then(reqwest::Body::as_bytes),
                status: status.as_u16(),
                response_body: &body,
            });
        }
        if status.is_success() {
            Ok((body.to_vec(), headers, status.as_u16()))
        } else if status.is_redirection() {
            // Only a redirect the policy refused gets here (the client sends no conditional
            // requests). Not a 401: the session is not expired and the token is kept.
            tracing::warn!(%status, "request redirected to another origin; not followed");
            Err(Failure {
                error: ApiError::Http {
                    status: status.as_u16(),
                    code: None,
                    message: REDIRECT_NOT_FOLLOWED.to_owned(),
                },
                challenge: None,
                fields: Vec::new(),
            })
        } else {
            tracing::debug!(%status, "request failed");
            let (error, challenge) = ApiError::classify(status, &headers, &body);
            Err(Failure {
                error,
                challenge: challenge.map(Box::new),
                fields: form_field_errors(status, &body),
            })
        }
    }

    /// [`ApiClient::execute`], then the body as JSON.
    pub(crate) async fn execute_json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        retry: Retry,
    ) -> Result<T> {
        let body = self.execute(request, retry).await?;
        Ok(serde_json::from_slice(&body)?)
    }

    /// [`ApiClient::execute`] for endpoints whose answer carries nothing the client uses
    /// (204, or a body that is ignored).
    pub(crate) async fn execute_empty(&self, request: RequestBuilder, retry: Retry) -> Result<()> {
        self.execute(request, retry).await.map(drop)
    }

    /// [`ApiClient::execute_json`] for a sudo-capable route: the value, and the token the
    /// answer carried.
    pub(crate) async fn execute_sudo_json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        retry: Retry,
    ) -> Result<Sudo<T>> {
        let (body, headers) = self.execute_sudo_answer(request, retry).await?;
        Ok(Sudo {
            value: serde_json::from_slice(&body)?,
            token: SudoToken::from_headers(&headers),
        })
    }

    /// [`ApiClient::execute_sudo_json`] for a form whose refusals are shown field by field: a
    /// 400 `INVALID_FORM_BODY` naming fields is [`ApiError::Invalid`].
    pub(crate) async fn execute_sudo_form_json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        retry: Retry,
    ) -> Result<Sudo<T>> {
        let (body, headers, _) =
            self.execute_failure(request, retry, None)
                .await
                .map_err(|failure| {
                    failure
                        .error
                        .with_sudo_fields(&failure.fields)
                        .with_fields(failure.fields)
                })?;
        Ok(Sudo {
            value: serde_json::from_slice(&body)?,
            token: SudoToken::from_headers(&headers),
        })
    }

    /// [`ApiClient::execute`] for a sudo-capable route: the raw body (possibly empty), and the
    /// token the answer carried. For callers that decode the body themselves.
    pub(crate) async fn execute_sudo_body(
        &self,
        request: RequestBuilder,
        retry: Retry,
    ) -> Result<Sudo<Vec<u8>>> {
        let (body, headers) = self.execute_sudo_answer(request, retry).await?;
        Ok(Sudo {
            value: body,
            token: SudoToken::from_headers(&headers),
        })
    }

    /// [`ApiClient::execute_empty`] for a sudo-capable route: the token the answer carried.
    pub(crate) async fn execute_sudo_empty(
        &self,
        request: RequestBuilder,
        retry: Retry,
    ) -> Result<Sudo<()>> {
        let (_, headers) = self.execute_sudo_answer(request, retry).await?;
        Ok(Sudo {
            value: (),
            token: SudoToken::from_headers(&headers),
        })
    }
}

/// Never prints the token.
impl fmt::Debug for ApiClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiClient")
            .field("instance", &self.instance.as_str())
            .field("installation_id", &self.installation_id)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("sudo", &self.sudo.as_ref().map(|_| "<redacted>"))
            .finish_non_exhaustive()
    }
}

/// The field errors of a 400 `INVALID_FORM_BODY` answer whose body is the API's error JSON;
/// empty for any other answer, and without the entries that name no field.
fn form_field_errors(status: reqwest::StatusCode, body: &[u8]) -> Vec<ApiFieldError> {
    if status != reqwest::StatusCode::BAD_REQUEST {
        return Vec::new();
    }
    match serde_json::from_slice::<ApiErrorBody>(body) {
        Ok(error) if error.code == INVALID_FORM_BODY => error
            .errors
            .into_iter()
            .filter(|field| !field.path.trim().is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

/// The redirect policy of the instance's requests: a redirect is followed only when its target
/// has the origin (scheme, host, port) of the request, at most [`MAX_REDIRECTS`] times. Anywhere
/// else, reqwest would drop only `Authorization` and `Cookie`: a 307 or 308 would send the body
/// (a password, a TOTP code), `X-Fluxer-Sudo-Mode-JWT`, `X-Captcha-Token` and the installation
/// id to the other origin, and a change of scheme alone would keep the token (#1400). A refused
/// redirect ends the request with its 3xx answer ([`REDIRECT_NOT_FOLLOWED`]).
pub(crate) fn same_origin_redirects() -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(|attempt| {
        let same_origin = attempt
            .previous()
            .first()
            .is_some_and(|first| first.origin() == attempt.url().origin());
        if !same_origin {
            attempt.stop()
        } else if attempt.previous().len() > MAX_REDIRECTS {
            attempt.error("too many redirects")
        } else {
            attempt.follow()
        }
    })
}

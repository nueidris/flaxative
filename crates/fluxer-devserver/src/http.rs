//! The REST side: discovery, login, the current user, channel messages, the text chat
//! endpoints (`chat.rs`), the voice endpoints (soundboard, entrance sounds, DM calls, regions,
//! stream previews and their upload URLs), and the media under `/media/` and `/emoji/`,
//! answered from the [`World`]. Error bodies have the API's `{code, message}` shape (and
//! `errors` for form errors).

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, ETAG, RETRY_AFTER};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use fluxer_proto::stream::{StreamPreviewUploadRequest, StreamPreviewUploadUrlRequest};
use fluxer_proto::{
    CallEligibility, CallRingRequest, CreateSoundboardSoundRequest, EntranceSoundPlayRequest,
    EntranceSoundRenameRequest, EntranceSoundSelectionRequest, EntranceSoundUploadRequest,
    LoginRequest, MfaTotpRequest, SendSoundboardSoundRequest, Snowflake, SoundboardSoundList,
    UpdateSoundboardSoundRequest,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::chat::{Refused, snowflake};
use crate::personas::PersonaId;
use crate::scenario::{Cursor, DEFAULT_PAGE, World};
use crate::updates::UpdateFeed;
use crate::voice::{EntranceRefusal, JPEG, Refusal};
use crate::{DEMO_PASSWORD, MFA_CODE, MFA_LOGIN, gateway};

/// Every route of the server, the fake update feed's (`updates.rs`) included. Every request
/// goes to the world's request log first.
pub(crate) fn router(world: Arc<World>, updates: UpdateFeed) -> Router {
    let logged = Arc::clone(&world);
    let serves_soundboard = world.soundboard.serves_routes();
    let serves_cosmetics = world.cosmetics.advertised();
    let serves_game_icons = world.game_icons.enabled();
    let routes = Router::new()
        .route("/api/.well-known/fluxer", get(well_known))
        .route("/api/v1/auth/login", post(login))
        .route("/api/v1/auth/login/mfa/totp", post(login_totp))
        .route("/api/v1/auth/register", post(crate::registration::register))
        .route(
            "/api/v1/auth/username-suggestions",
            post(crate::username_helpers::suggestions),
        )
        .route(
            "/api/v1/auth/username-availability",
            get(crate::username_helpers::availability),
        )
        .route(
            "/api/v1/users/check-tag",
            get(crate::username_helpers::check_tag),
        )
        .route("/api/v1/auth/recover", post(crate::recovery::recover))
        .route("/api/v1/auth/forgot", post(crate::forgot::forgot))
        .route("/api/v1/auth/reset", post(crate::recovery::reset))
        .route("/api/v1/auth/reset/{token}", get(crate::recovery::validate))
        .route("/api/v1/auth/logout", post(logout))
        .merge(crate::handoff::routes())
        .route("/api/v1/users/@me", get(me).patch(patch_me))
        .route(
            "/api/v1/users/@me/profile-badges/preview",
            post(preview_badges),
        )
        .route("/api/v1/users/@me/channels", post(open_dm))
        .merge(chat_routes::routes())
        .merge(forum_routes::routes())
        .merge(daily_routes::routes())
        .merge(admin_routes::routes())
        .merge(settings_routes::routes())
        .route("/api/v1/users/{user}/profile", get(profile))
        .route(
            "/api/v1/channels/{channel}/messages",
            get(messages).post(send_message),
        )
        .route("/api/v1/channels/{channel}/typing", post(typing))
        .route(
            "/api/v1/channels/{channel}/messages/{message}/ack",
            post(ack),
        )
        .route(
            "/api/v1/users/@me/entrance-sounds",
            get(entrance_sounds).post(upload_entrance_sound),
        )
        .route(
            "/api/v1/users/@me/entrance-sounds/{sound}",
            patch(rename_entrance_sound).delete(delete_entrance_sound),
        )
        .route(
            "/api/v1/users/@me/entrance-sound-selections",
            put(set_entrance_selection),
        )
        .route(
            "/api/v1/voice/channels/{channel}/entrance-sound",
            post(play_entrance_sound),
        )
        .route("/api/v1/channels/{channel}/call", get(call_eligibility))
        .route("/api/v1/channels/{channel}/call/ring", post(ring))
        .route(
            "/api/v1/channels/{channel}/call/stop-ringing",
            post(stop_ringing),
        )
        .route("/api/v1/channels/{channel}/call/end", post(end_call))
        .route("/api/v1/channels/{channel}/rtc-regions", get(rtc_regions))
        .route(
            "/api/v1/streams/{key}/preview",
            get(stream_preview).post(post_stream_preview),
        )
        .route(
            "/api/v1/streams/{key}/preview/upload-url",
            post(stream_preview_upload_url),
        )
        .route("/stream-previews/{token}", put(put_stream_preview))
        .route("/media/{*path}", get(media))
        .route("/emoji/{file}", get(twemoji))
        .route("/gateway", get(gateway::upgrade));
    // A server without the soundboard (`[voice] soundboard = "missing"` or
    // `"advertised_off"`) answers its routes as any unknown route (#1407).
    let routes = if serves_soundboard {
        routes.merge(soundboard_routes())
    } else {
        routes
    };
    // A server without member cosmetics (upstream's) answers their routes as any unknown
    // route.
    let routes = if serves_cosmetics {
        routes.merge(crate::cosmetics::routes())
    } else {
        routes
    };
    // Nor one without members' own banners (the fork before them).
    let routes = if world.cosmetics.personal_advertised() {
        routes.merge(crate::personal_nameplates::routes())
    } else {
        routes
    };
    // Nor one without community tags (#1530).
    let routes = if world.guild_tags.is_some() {
        routes.merge(crate::guild_tags::routes())
    } else {
        routes
    };
    // Nor one without unread counts (upstream's): the route is an unknown route (404).
    let routes = if world
        .unread_counts
        .as_ref()
        .is_some_and(|counts| counts.advertised())
    {
        routes.merge(crate::unread_counts::routes())
    } else {
        routes
    };
    // Nor one without game icons: its lookup is an unknown route (404).
    let routes = if serves_game_icons {
        routes.merge(crate::game_icons::routes())
    } else {
        routes
    };
    routes
        .fallback(unknown_route)
        // Community tags (#1530): every JSON answer carries the contract's `tag` keys.
        .layer(axum::middleware::from_fn_with_state(
            world.clone(),
            crate::guild_tags::decorate_answers,
        ))
        // Ten files of up to 25 MiB in one multipart send.
        .layer(DefaultBodyLimit::max(300 * 1024 * 1024))
        .with_state(world)
        .merge(crate::updates::router(updates))
        // "Import Discord template" (#1533): the devserver's copy of the template address.
        .merge(crate::templates::router())
        .layer(axum::middleware::from_fn_with_state(logged, log_request))
}

/// Notes the request in the world's [`RequestLog`](crate::RequestLog): its path and whose
/// token it carried. The gateway's upgrade is not noted: its `IDENTIFY` or `RESUME` is. While
/// [`Elsewhere::redirect`] is set, an API request is answered with a 307 to another world.
async fn log_request(
    State(world): State<Arc<World>>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let path = request.uri().path().to_owned();
    let mut request = request;
    if path != "/gateway" {
        let token = request
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok());
        let content_type = request
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let multipart = content_type.starts_with("multipart/");
        let auth = world.auth_seen(token);
        let body;
        let kept = content_type.starts_with("application/json")
            && body_kept(request.method().as_str(), &path);
        (request, body) = small_json_body(request, kept).await;
        world
            .request_log
            .push_with_body(request.method().as_str(), &path, multipart, auth, body);
    }
    if let Some(location) = world.elsewhere.redirect(request.uri()) {
        return (
            StatusCode::TEMPORARY_REDIRECT,
            [(axum::http::header::LOCATION, location.as_str())],
        )
            .into_response();
    }
    next.run(request).await
}

/// Whether the log keeps the body of a request to `path`: the member cosmetics routes and a
/// guild's `PATCH`, never one that can carry a password, a code or a token.
fn body_kept(method: &str, path: &str) -> bool {
    let guild_patch = method == "PATCH"
        && path
            .strip_prefix("/api/v1/guilds/")
            .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()));
    guild_patch
        || path.contains("cosmetics")
        || path.contains("nameplate")
        || path == "/api/v1/read-states/unread-counts"
}

/// The JSON body of `request` when it is `json` (and kept) and says it holds at most
/// [`BODY_KEPT`](crate::request_log::BODY_KEPT) bytes, and the request to pass on (its body
/// put back). Any other request passes on untouched.
async fn small_json_body(
    request: axum::extract::Request,
    json: bool,
) -> (axum::extract::Request, Option<Value>) {
    let length = request
        .headers()
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<usize>().ok());
    let Some(length) = length.filter(|length| json && *length > 0) else {
        return (request, None);
    };
    if length > crate::request_log::BODY_KEPT {
        return (request, None);
    }
    let (parts, body) = request.into_parts();
    match axum::body::to_bytes(body, crate::request_log::BODY_KEPT).await {
        Ok(bytes) => {
            let value = serde_json::from_slice(&bytes).ok();
            (
                axum::extract::Request::from_parts(parts, axum::body::Body::from(bytes)),
                value,
            )
        }
        Err(_) => (
            axum::extract::Request::from_parts(parts, axum::body::Body::empty()),
            None,
        ),
    }
}

/// Where a world sends a client to another world: the steps of the security tests
/// (multi-instance plan, Task 31; spec §11), set with [`DevServer::redirect_api_to`] and
/// [`DevServer::upload_urls_on`](crate::DevServer::upload_urls_on). Neither is set by a
/// scenario: a world sends nobody elsewhere unless a test says so.
///
/// [`DevServer::redirect_api_to`]: crate::DevServer::redirect_api_to
#[derive(Debug, Default)]
pub(crate) struct Elsewhere {
    /// The origin every API request is redirected to (`307`, same path and query).
    redirect: std::sync::Mutex<Option<url::Url>>,
    /// The origin the presigned upload URLs name instead of this world's.
    uploads: std::sync::Mutex<Option<url::Url>>,
}

impl Elsewhere {
    pub(crate) fn set_redirect(&self, to: Option<url::Url>) {
        *self
            .redirect
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = to;
    }

    pub(crate) fn set_uploads(&self, at: Option<url::Url>) {
        *self
            .uploads
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = at;
    }

    /// The origin the presigned upload URLs name, when it is not this world's.
    pub(crate) fn uploads(&self) -> Option<url::Url> {
        self.uploads
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Where a request for `uri` is redirected: an API request (`/api/v1/…`, not the
    /// discovery document) while a redirect is set.
    fn redirect(&self, uri: &axum::http::Uri) -> Option<url::Url> {
        if !uri.path().starts_with("/api/v1/") {
            return None;
        }
        let to = self
            .redirect
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()?;
        let target = uri.path_and_query().map_or(uri.path(), |all| all.as_str());
        to.join(target.trim_start_matches('/')).ok()
    }
}

/// An API error body.
pub(crate) fn error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({"code": code, "message": message}))).into_response()
}

/// The answer to a refused chat request.
pub(crate) fn refused(refused: Refused) -> Response {
    let status = StatusCode::from_u16(refused.status).unwrap_or(StatusCode::BAD_REQUEST);
    let mut body = json!({"code": refused.code, "message": refused.message});
    if let (Some(data), Some(fields)) = (refused.data, body.as_object_mut()) {
        for (key, value) in *data {
            fields.entry(key).or_insert(value);
        }
    }
    if let Some((path, code)) = refused.field {
        let message = refused.field_message.as_deref().unwrap_or(code);
        body["errors"] = json!([{"path": path, "code": code, "message": message}]);
    }
    (status, Json(body)).into_response()
}

fn unauthorized() -> Response {
    error(StatusCode::UNAUTHORIZED, "UNAUTHORIZED", "Unauthorized")
}

pub(crate) fn unknown_channel() -> Response {
    error(StatusCode::NOT_FOUND, "UNKNOWN_CHANNEL", "Unknown channel")
}

pub(crate) fn invalid_form_body(message: &str) -> Response {
    error(StatusCode::BAD_REQUEST, "INVALID_FORM_BODY", message)
}

/// Records an administration request the server accepted (a 2xx answer) for
/// [`AdminScript::recorded`](crate::AdminScript::recorded), and passes the answer on.
pub(crate) fn record(
    world: &World,
    method: &str,
    uri: &axum::http::Uri,
    headers: &HeaderMap,
    bytes: &Bytes,
    response: Response,
) -> Response {
    if response.status().is_success() {
        let body = if bytes.iter().all(u8::is_ascii_whitespace) {
            Value::Null
        } else {
            serde_json::from_slice(bytes).unwrap_or(Value::Null)
        };
        world.record_admin(crate::RecordedRequest {
            method: method.to_owned(),
            path: uri.path().to_owned(),
            body,
            sudo_token: headers
                .get(crate::sudo::SUDO_HEADER)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
        });
    }
    response
}

/// The raw `Authorization` value must be the session's token (the demo token until a
/// password change or the end of every session, `account.rs`).
#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
pub(crate) fn authorize(world: &World, headers: &HeaderMap) -> Result<(), Response> {
    authorize_persona(world, headers).map(|_| ())
}

/// [`authorize`], answering which persona the token signs in (multi-instance plan, Task 2):
/// for the handlers that answer as each persona.
#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
pub(crate) fn authorize_persona(world: &World, headers: &HeaderMap) -> Result<PersonaId, Response> {
    world.session_of(bearer(headers)).ok_or_else(unauthorized)
}

/// The raw `Authorization` value.
fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
}

/// A channel of the scenario that `persona` sees ([`World::persona_sees`]): for the first
/// persona any but the DMs of other personas (as [`known_channel`] in a world of one
/// persona), for another those of its own `READY` and the DMs it opened.
#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
fn persona_channel(world: &World, persona: PersonaId, raw: &str) -> Result<Snowflake, Response> {
    let channel = known_channel(world, raw)?;
    if world.persona_sees(persona, channel) {
        Ok(channel)
    } else {
        Err(unknown_channel())
    }
}

/// A channel id from the path that exists in the scenario.
#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
pub(crate) fn known_channel(world: &World, raw: &str) -> Result<Snowflake, Response> {
    raw.parse::<Snowflake>()
        .ok()
        .filter(|channel| world.has_channel(*channel))
        .ok_or_else(unknown_channel)
}

/// The soundboard's routes, which only the fork server has.
fn soundboard_routes() -> Router<Arc<World>> {
    Router::new()
        .route("/api/v1/soundboard-default-sounds", get(default_sounds))
        .route(
            "/api/v1/guilds/{guild}/soundboard-sounds",
            get(guild_sounds).post(create_sound),
        )
        .route(
            "/api/v1/guilds/{guild}/soundboard-sounds/{sound}",
            patch(update_sound).delete(delete_sound),
        )
        .route(
            "/api/v1/channels/{channel}/send-soundboard-sound",
            post(send_sound),
        )
}

/// What the API answers for a route it does not have (`AppNotFoundHandler`: 404,
/// `{"code": "NOT_FOUND", "message": ...}`).
pub(crate) async fn unknown_route() -> Response {
    error(
        StatusCode::NOT_FOUND,
        "NOT_FOUND",
        "The devserver does not serve this route",
    )
}

async fn well_known(State(world): State<Arc<World>>) -> Json<Value> {
    Json(world.well_known.clone())
}

async fn login(State(world): State<Arc<World>>, Json(request): Json<LoginRequest>) -> Response {
    if request.password != DEMO_PASSWORD {
        return invalid_form_body("Invalid login or password");
    }
    // The world's own login (`demo`) first, as before personas.
    if let Some(persona) = world.persona_by_login(&request.login) {
        return Json(world.password_login_answer(persona)).into_response();
    }
    match request.login.as_str() {
        MFA_LOGIN => Json(world.login_mfa.clone()).into_response(),
        // A passkey as the only second factor (#1534).
        crate::handoff::PASSKEY_LOGIN => Json(crate::handoff::passkey_challenge()).into_response(),
        _ => invalid_form_body("Invalid login or password"),
    }
}

async fn login_totp(
    State(world): State<Arc<World>>,
    Json(request): Json<MfaTotpRequest>,
) -> Response {
    if request.ticket != world.mfa_ticket {
        return invalid_form_body("Invalid two-factor code");
    }
    match world.mfa_code_step(request.code == MFA_CODE) {
        crate::recovery::CodeStep::SignIn => {
            Json(world.password_login_answer(PersonaId::FIRST)).into_response()
        }
        crate::recovery::CodeStep::Refused(refused) => crate::http::refused(refused),
    }
}

/// `POST /auth/logout`: the token's session ends; every other session goes on.
async fn logout(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    if let Some(token) = bearer(&headers) {
        world.logout(token);
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn me(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
    match authorize_persona(&world, &headers) {
        Ok(persona) => match &world.persona(persona).own {
            Some(own) => Json(own.me.clone()).into_response(),
            None => Json(world.current_user()).into_response(),
        },
        Err(response) => response,
    }
}

/// `PATCH /users/@me` (`shell.rs`, `profile_edit.rs`): the user, with the identity check's
/// token when the username changed.
async fn patch_me(State(world): State<Arc<World>>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let token = headers
        .get(crate::sudo::SUDO_HEADER)
        .and_then(|value| value.to_str().ok());
    match world.patch_me(&body, token) {
        Ok((user, token)) => {
            let mut response = Json(user).into_response();
            if let Some(value) = token.and_then(|token| HeaderValue::from_str(&token).ok()) {
                response
                    .headers_mut()
                    .insert(crate::sudo::SUDO_HEADER, value);
            }
            response
        }
        Err(refusal) => refused(refusal),
    }
}

/// `POST /users/@me/profile-badges/preview` (#1569, `profile_edit.rs`): the badges held and
/// shown with the request's settings.
async fn preview_badges(
    State(world): State<Arc<World>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    match world.preview_badges(&body) {
        Ok(preview) => Json(preview).into_response(),
        Err(refusal) => refused(refusal),
    }
}

/// Query of `GET /users/{id}/profile`: `guild_id`, and `with_mutual_friends` /
/// `with_mutual_guilds` as the strings `true`/`false`.
#[derive(Debug, Deserialize)]
struct ProfileParams {
    guild_id: Option<String>,
    with_mutual_friends: Option<String>,
    with_mutual_guilds: Option<String>,
}

async fn profile(
    State(world): State<Arc<World>>,
    Path(user): Path<String>,
    Query(params): Query<ProfileParams>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let unknown_user = || error(StatusCode::NOT_FOUND, "UNKNOWN_USER", "Unknown User");
    let Ok(user) = user.parse::<Snowflake>() else {
        return unknown_user();
    };
    let guild_id = match params.guild_id.as_deref().map(str::parse::<Snowflake>) {
        None => None,
        Some(Ok(guild)) => Some(guild),
        Some(Err(_)) => return invalid_form_body("guild_id is not a snowflake"),
    };
    let flag = |raw: Option<&str>| raw.is_some_and(|raw| raw == "true");
    let query = crate::profiles::ProfileQuery {
        guild_id,
        with_mutual_friends: flag(params.with_mutual_friends.as_deref()),
        with_mutual_guilds: flag(params.with_mutual_guilds.as_deref()),
    };
    match world.profile(user, query) {
        Some(profile) => Json(profile).into_response(),
        None => unknown_user(),
    }
}

/// `POST /users/@me/channels`: `{recipient_id}` opens a DM, `{recipients}` creates a group DM.
async fn open_dm(
    State(world): State<Arc<World>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let persona = match authorize_persona(&world, &headers) {
        Ok(persona) => persona,
        Err(response) => return response,
    };
    if body.get("recipients").is_some() {
        return match world.create_group_dm(&body) {
            Ok(channel) => Json(channel).into_response(),
            Err(refusal) => refused(refusal),
        };
    }
    let Some(recipient) = snowflake(&body["recipient_id"]) else {
        return invalid_form_body("recipient_id is not a snowflake");
    };
    match world.open_dm_as(persona, recipient) {
        Some(channel) => Json(channel).into_response(),
        None => error(StatusCode::NOT_FOUND, "UNKNOWN_USER", "Unknown User"),
    }
}

/// Query of `GET /channels/{id}/messages`. Everything is read leniently: a cursor that is not
/// an id is a 400, like on the real server.
#[derive(Debug, Deserialize)]
struct PageQuery {
    limit: Option<String>,
    before: Option<String>,
    after: Option<String>,
    around: Option<String>,
}

impl PageQuery {
    fn parse(&self) -> Option<(usize, Cursor)> {
        let limit = match &self.limit {
            Some(limit) => limit.parse().ok()?,
            None => DEFAULT_PAGE,
        };
        let id = |raw: &String| raw.parse::<Snowflake>().ok();
        let cursor = match (&self.before, &self.after, &self.around) {
            (None, None, None) => Cursor::Latest,
            (Some(before), None, None) => Cursor::Before(id(before)?),
            (None, Some(after), None) => Cursor::After(id(after)?),
            (None, None, Some(around)) => Cursor::Around(id(around)?),
            _ => return None,
        };
        Some((limit, cursor))
    }
}

async fn messages(
    State(world): State<Arc<World>>,
    Path(channel): Path<String>,
    Query(query): Query<PageQuery>,
    headers: HeaderMap,
) -> Response {
    let persona = match authorize_persona(&world, &headers) {
        Ok(persona) => persona,
        Err(response) => return response,
    };
    let channel = match persona_channel(&world, persona, &channel) {
        Ok(channel) => channel,
        Err(response) => return response,
    };
    if let Err(refusal) = world.refuse_messages(channel) {
        return refused(refusal);
    }
    let Some((limit, cursor)) = query.parse() else {
        return invalid_form_body("Invalid limit or cursor");
    };
    Json(world.page(channel, limit, cursor)).into_response()
}

/// `POST /channels/{id}/messages`: a JSON body, or `multipart/form-data` with `payload_json`
/// and `files[n]` (`MessageRequestParser.ts`). A message with a link is unfurled a moment later.
async fn send_message(
    State(world): State<Arc<World>>,
    Path(channel): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let persona = match authorize_persona(&world, &headers) {
        Ok(persona) => persona,
        Err(response) => return response,
    };
    let channel = match persona_channel(&world, persona, &channel) {
        Ok(channel) => channel,
        Err(response) => return response,
    };
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let parsed = if let Some(boundary) = crate::uploads::boundary(content_type) {
        if world.take_upload_failure(false) {
            return refused(Refused::new(
                503,
                "SERVICE_UNAVAILABLE",
                "Service Unavailable",
            ));
        }
        match crate::uploads::parse_form(&body, &boundary) {
            Some(parts) => crate::chat::multipart_message(parts, world.max_attachments()),
            None => Err(Refused::form(
                "multipart_form",
                "FAILED_TO_PARSE_MULTIPART_FORM_DATA",
            )),
        }
    } else {
        let text = std::str::from_utf8(&body).unwrap_or_default();
        if text.trim().is_empty() {
            Ok((json!({}), Vec::new()))
        } else {
            serde_json::from_str::<Value>(text)
                .ok()
                .filter(Value::is_object)
                .map(|payload| (payload, Vec::new()))
                .ok_or(Refused::form("message_data", "INVALID_MESSAGE_DATA"))
        }
    };
    let (payload, files) = match parsed {
        Ok(parsed) => parsed,
        Err(refusal) => return refused(refusal),
    };
    let author = world
        .persona(persona)
        .own
        .as_ref()
        .map(|own| own.author.clone());
    match world.post_message_by(channel, &payload, files, author) {
        Ok(sent) => {
            if let Some((link, delay)) = sent.unfurl
                && let Some(id) = snowflake(&sent.message["id"])
            {
                let world = Arc::clone(&world);
                let mut shutdown = world.shutdown.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        () = tokio::time::sleep(delay) => world.unfurl(channel, id, &link),
                        _ = shutdown.changed() => {}
                    }
                });
            }
            Json(sent.message).into_response()
        }
        Err(refusal) => refused(refusal),
    }
}

async fn typing(
    State(world): State<Arc<World>>,
    Path(channel): Path<String>,
    headers: HeaderMap,
) -> Response {
    let persona = match authorize_persona(&world, &headers) {
        Ok(persona) => persona,
        Err(response) => return response,
    };
    match persona_channel(&world, persona, &channel) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(response) => response,
    }
}

async fn ack(
    State(world): State<Arc<World>>,
    Path((channel, message)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let persona = match authorize_persona(&world, &headers) {
        Ok(persona) => persona,
        Err(response) => return response,
    };
    if message.parse::<Snowflake>().is_err() {
        return invalid_form_body("Invalid message id");
    }
    match persona_channel(&world, persona, &channel) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(response) => response,
    }
}

// ---- voice ---------------------------------------------------------------------------------

/// The answer to a refused voice request.
fn refusal(refusal: Refusal) -> Response {
    match refusal {
        Refusal::Status(status, code, message) => error(
            StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_REQUEST),
            code,
            message,
        ),
        Refusal::RateLimited(wait) => {
            let seconds = wait.as_secs_f64();
            (
                StatusCode::TOO_MANY_REQUESTS,
                [(RETRY_AFTER, format!("{seconds:.3}"))],
                Json(json!({
                    "code": "RATE_LIMITED",
                    "message": "You are being rate limited.",
                    "retry_after": seconds,
                    "global": false,
                })),
            )
                .into_response()
        }
    }
}

fn unknown_guild() -> Response {
    error(StatusCode::NOT_FOUND, "UNKNOWN_GUILD", "Unknown guild")
}

/// A snowflake from the path; anything else is a 404 like an unknown object.
#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
fn id(raw: &str, unknown: fn() -> Response) -> Result<Snowflake, Response> {
    raw.parse::<Snowflake>().map_err(|_| unknown())
}

/// The guild and sound ids of a sound's path.
#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
fn sound_ids(guild: &str, sound: &str) -> Result<(Snowflake, Snowflake), Response> {
    Ok((id(guild, unknown_guild)?, id(sound, unknown_sound)?))
}

fn unknown_sound() -> Response {
    error(
        StatusCode::NOT_FOUND,
        "UNKNOWN_SOUNDBOARD_SOUND",
        "Unknown soundboard sound",
    )
}

/// The voice channel or DM of a call request: a DM of the scenario.
#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
fn dm(world: &World, raw: &str) -> Result<Snowflake, Response> {
    known_channel(world, raw).and_then(|channel| {
        if world.voice.is_dm(channel) {
            Ok(channel)
        } else {
            Err(unknown_channel())
        }
    })
}

async fn default_sounds(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
    let failing = world
        .default_sounds_failures
        .fetch_update(
            std::sync::atomic::Ordering::SeqCst,
            std::sync::atomic::Ordering::SeqCst,
            |left| left.checked_sub(1),
        )
        .is_ok();
    if failing {
        // The edge proxy while the API restarts: 502, no body.
        return StatusCode::BAD_GATEWAY.into_response();
    }
    match authorize(&world, &headers) {
        Ok(()) => Json(world.voice.default_sounds()).into_response(),
        Err(response) => response,
    }
}

async fn guild_sounds(
    State(world): State<Arc<World>>,
    Path(guild): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let guild = match id(&guild, unknown_guild) {
        Ok(guild) => guild,
        Err(response) => return response,
    };
    match world.voice.guild_sounds(guild) {
        Some(items) => Json(SoundboardSoundList { items }).into_response(),
        None => unknown_guild(),
    }
}

async fn create_sound(
    State(world): State<Arc<World>>,
    Path(guild): Path<String>,
    headers: HeaderMap,
    Json(body): Json<CreateSoundboardSoundRequest>,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let guild = match id(&guild, unknown_guild) {
        Ok(guild) => guild,
        Err(response) => return response,
    };
    match world.voice.create_sound(guild, body) {
        Ok(sound) => Json(sound).into_response(),
        Err(refused) => refusal(refused),
    }
}

async fn update_sound(
    State(world): State<Arc<World>>,
    Path((guild, sound)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<UpdateSoundboardSoundRequest>,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let ids = sound_ids(&guild, &sound);
    let (guild, sound) = match ids {
        Ok(ids) => ids,
        Err(response) => return response,
    };
    match world.voice.update_sound(guild, sound, body) {
        Ok(sound) => Json(sound).into_response(),
        Err(refused) => refusal(refused),
    }
}

async fn delete_sound(
    State(world): State<Arc<World>>,
    Path((guild, sound)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let ids = sound_ids(&guild, &sound);
    let (guild, sound) = match ids {
        Ok(ids) => ids,
        Err(response) => return response,
    };
    match world.voice.delete_sound(guild, sound) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refusal(refused),
    }
}

async fn send_sound(
    State(world): State<Arc<World>>,
    Path(channel): Path<String>,
    headers: HeaderMap,
    Json(body): Json<SendSoundboardSoundRequest>,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let channel = match known_channel(&world, &channel) {
        Ok(channel) => channel,
        Err(response) => return response,
    };
    match world.voice.send_sound(channel, body.sound_id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refusal(refused),
    }
}

async fn entrance_sounds(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
    match authorize(&world, &headers) {
        Ok(()) => Json(world.voice.entrance_library()).into_response(),
        Err(response) => response,
    }
}

/// The answer to a refused entrance-sound request: the API's `InputValidationError`.
fn entrance_refusal(refusal: EntranceRefusal) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({
            "code": "INVALID_FORM_BODY",
            "message": "Input Validation Error",
            "errors": [{
                "path": refusal.path,
                "message": refusal.message,
                "code": refusal.code,
            }],
        })),
    )
        .into_response()
}

/// A JSON body of type `T`, or the form error the API answers for one it cannot read.
#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
fn json_body<T: serde::de::DeserializeOwned>(body: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(body).map_err(|_| invalid_form_body("Invalid Form Body"))
}

/// `POST /users/@me/entrance-sounds` (201).
async fn upload_entrance_sound(
    State(world): State<Arc<World>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let request: EntranceSoundUploadRequest = match json_body(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    match world.voice.upload_entrance_sound(&request) {
        Ok(sound) => (StatusCode::CREATED, Json(sound)).into_response(),
        Err(refused) => entrance_refusal(refused),
    }
}

/// `PATCH /users/@me/entrance-sounds/{id}`.
async fn rename_entrance_sound(
    State(world): State<Arc<World>>,
    Path(sound): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let Ok(sound) = sound.parse::<Snowflake>() else {
        return invalid_form_body("Invalid sound id");
    };
    let request: EntranceSoundRenameRequest = match json_body(&body) {
        Ok(request) => request,
        Err(response) => return response,
    };
    match world.voice.rename_entrance_sound(sound, &request) {
        Ok(sound) => Json(sound).into_response(),
        Err(refused) => entrance_refusal(refused),
    }
}

/// `DELETE /users/@me/entrance-sounds/{id}` (204, also for a sound that is not there).
async fn delete_entrance_sound(
    State(world): State<Arc<World>>,
    Path(sound): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let Ok(sound) = sound.parse::<Snowflake>() else {
        return invalid_form_body("Invalid sound id");
    };
    world.voice.delete_entrance_sound(sound);
    StatusCode::NO_CONTENT.into_response()
}

/// `PUT /users/@me/entrance-sound-selections` (204). Both keys are required; `sound_id:
/// null` clears the scope.
async fn set_entrance_selection(
    State(world): State<Arc<World>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let value: Value = match json_body(&body) {
        Ok(value) => value,
        Err(response) => return response,
    };
    if value.get("sound_id").is_none() {
        return invalid_form_body("sound_id is required");
    }
    let request: EntranceSoundSelectionRequest = match serde_json::from_value(value) {
        Ok(request) => request,
        Err(_) => return invalid_form_body("Invalid Form Body"),
    };
    match world
        .voice
        .set_entrance_selection(&request.scope_id, request.sound_id)
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => entrance_refusal(refused),
    }
}

async fn play_entrance_sound(
    State(world): State<Arc<World>>,
    Path(channel): Path<String>,
    headers: HeaderMap,
    Json(body): Json<EntranceSoundPlayRequest>,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let channel = match known_channel(&world, &channel) {
        Ok(channel) => channel,
        Err(response) => return response,
    };
    match world.voice.play_entrance(channel, body.sound_id) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refusal(refused),
    }
}

async fn call_eligibility(
    State(world): State<Arc<World>>,
    Path(channel): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    match dm(&world, &channel) {
        Ok(_) => Json(CallEligibility {
            ringable: true,
            silent: false,
        })
        .into_response(),
        Err(response) => response,
    }
}

/// Body of ring and stop-ringing; it may be absent.
fn recipients(body: Option<Json<CallRingRequest>>) -> Option<Vec<Snowflake>> {
    body.and_then(|Json(body)| body.recipients)
}

async fn ring(
    State(world): State<Arc<World>>,
    Path(channel): Path<String>,
    headers: HeaderMap,
    body: Option<Json<CallRingRequest>>,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    match dm(&world, &channel) {
        Ok(channel) => {
            world.voice.ring(channel, recipients(body));
            StatusCode::NO_CONTENT.into_response()
        }
        Err(response) => response,
    }
}

async fn stop_ringing(
    State(world): State<Arc<World>>,
    Path(channel): Path<String>,
    headers: HeaderMap,
    body: Option<Json<CallRingRequest>>,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let channel = match dm(&world, &channel) {
        Ok(channel) => channel,
        Err(response) => return response,
    };
    match world.voice.stop_ringing(channel, recipients(body)) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refusal(refused),
    }
}

async fn end_call(
    State(world): State<Arc<World>>,
    Path(channel): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    let channel = match dm(&world, &channel) {
        Ok(channel) => channel,
        Err(response) => return response,
    };
    match world.voice.end_call(channel) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refusal(refused),
    }
}

async fn rtc_regions(
    State(world): State<Arc<World>>,
    Path(channel): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    match known_channel(&world, &channel) {
        Ok(_) => Json(world.rtc_regions.clone()).into_response(),
        Err(response) => response,
    }
}

// ---- stream previews -----------------------------------------------------------------------

/// `GET /streams/{key}/preview`: the latest preview JPEG, never cached, or a 404.
async fn stream_preview(
    State(world): State<Arc<World>>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    match world.voice.preview(&key) {
        Some(jpeg) => (
            [(CONTENT_TYPE, JPEG), (CACHE_CONTROL, "no-store")],
            jpeg.to_vec(),
        )
            .into_response(),
        None => error(
            StatusCode::NOT_FOUND,
            "STREAM_PREVIEW_NOT_FOUND",
            "This stream has no preview",
        ),
    }
}

/// `POST /streams/{key}/preview/upload-url`.
async fn stream_preview_upload_url(
    State(world): State<Arc<World>>,
    Path(key): Path<String>,
    headers: HeaderMap,
    Json(body): Json<StreamPreviewUploadUrlRequest>,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    match world
        .voice
        .preview_upload_url(&key, body.channel_id, body.content_type.as_deref())
    {
        Ok(answer) => Json(answer).into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `POST /streams/{key}/preview` (204).
async fn post_stream_preview(
    State(world): State<Arc<World>>,
    Path(key): Path<String>,
    headers: HeaderMap,
    Json(body): Json<StreamPreviewUploadRequest>,
) -> Response {
    if let Err(response) = authorize(&world, &headers) {
        return response;
    }
    match world.voice.post_preview(
        &key,
        body.channel_id,
        &body.thumbnail,
        body.content_type.as_deref(),
    ) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(refused) => refusal(refused),
    }
}

/// `PUT /stream-previews/{token}`: the presigned upload. No `Authorization`: the URL is the
/// credential, as with the storage behind the real one.
async fn put_stream_preview(
    State(world): State<Arc<World>>,
    Path(token): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok());
    match world.voice.put_preview(&token, content_type, &body) {
        Ok(()) => StatusCode::OK.into_response(),
        Err(refused) => refusal(refused),
    }
}

/// Query of a media request: the media proxy's `animated` switch (`size` is accepted and
/// ignored; the client draws what it gets at the size of the view) and the expiry of a signed
/// attachment URL (`ex`, hex Unix seconds; `is` and `hm` are not checked).
#[derive(Deserialize)]
struct MediaQuery {
    animated: Option<String>,
    ex: Option<String>,
}

/// `GET /media/{path}`, without authentication like a CDN: a clip of the scenario
/// (`/media/{file}`), the text chat media (`chat_routes::chat_media`: attachments, proxied
/// embed media, custom emoji, stickers, Twemoji), or an image at the media proxy's paths
/// (`crate::images::asset`).
///
/// Every answer honours `Range` as the media proxy does (`media_range`): video playback seeks
/// with it. An attachment URL whose signature has expired (`ex` in the past) gets the proxy's
/// 404 until `POST /attachments/refresh-urls` re-signs it.
async fn media(
    State(world): State<Arc<World>>,
    Path(path): Path<String>,
    Query(query): Query<MediaQuery>,
    headers: HeaderMap,
) -> Response {
    let range = headers
        .get(axum::http::header::RANGE)
        .and_then(|value| value.to_str().ok());
    if !path.contains('/')
        && let Some(clip) = world.voice.clip(&path)
    {
        return media_range::respond(&clip.content_type, clip.bytes.to_vec(), range);
    }
    if path.starts_with("attachments/")
        && query
            .ex
            .as_deref()
            .is_some_and(crate::chat::signature_expired)
    {
        // `denied_response` of `fluxer_media_proxy/src/server/attachment_signature.rs`.
        return (
            StatusCode::NOT_FOUND,
            [(CONTENT_TYPE, "text/plain; charset=utf-8")],
            "This content is no longer available.",
        )
            .into_response();
    }
    // `animated_param` of the proxy: "true" or "1" (any case) is on, anything else off.
    let animated = query
        .animated
        .map(|raw| raw.eq_ignore_ascii_case("true") || raw == "1");
    // Game icons, on a server with them.
    if let Some(response) = crate::game_icons::media(&world, &path, &headers) {
        return response;
    }
    // Name banners and fonts, on a server with member cosmetics.
    if let Some(response) = crate::cosmetics::media(&world, &path, animated) {
        return response;
    }
    if let Some((content_type, body)) = chat_routes::chat_media(&world, &path, animated) {
        return media_range::respond(&content_type, body, range);
    }
    if let Some((content_type, body)) = world.uploaded_picture(&path) {
        return media_range::respond(&content_type, body, range);
    }
    // A member's own avatar or banner in a community, as uploaded (`member_profile.rs`).
    if let Some((content_type, body)) = world.member_picture(&path) {
        return media_range::respond(&content_type, body, range);
    }
    match crate::images::asset(&path, animated) {
        Some((content_type, body)) => media_range::respond(content_type, body, range),
        None => error(StatusCode::NOT_FOUND, "NOT_FOUND", "No such media file"),
    }
}

/// Byte ranges of the media route, as the media proxy answers them: `media_response` of
/// `fluxer_media_proxy/src/server/response/mod.rs` (used by `server/stored/response.rs`),
/// the headers of `src/http_headers.rs` and the parsing of `fluxer_common/src/http_range.rs`
/// (re-exported by the proxy's `src/range.rs`).
mod media_range {
    use axum::http::StatusCode;
    use axum::http::header::{ACCEPT_RANGES, CONTENT_RANGE, CONTENT_TYPE};
    use axum::response::{IntoResponse, Response};

    /// What a `Range` header asks of a file of some size (`RangeSelection`).
    #[derive(Debug, PartialEq, Eq)]
    pub(super) enum Selection {
        /// No range, or one that does not parse (RFC 9110 §14.2: ignored).
        Full,
        /// Bytes `start..=end`.
        Partial(usize, usize),
        Unsatisfiable,
    }

    fn decimal(raw: &str) -> Option<usize> {
        if raw.is_empty() || !raw.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        raw.parse().ok()
    }

    /// `parse_range`.
    pub(super) fn parse(header: Option<&str>, size: usize) -> Selection {
        let Some(raw) = header else {
            return Selection::Full;
        };
        let Some(spec) = raw.trim_matches([' ', '\t']).strip_prefix("bytes=") else {
            return Selection::Full;
        };
        if spec.contains(',') {
            return Selection::Full;
        }
        let Some((start, end)) = spec.split_once('-') else {
            return Selection::Full;
        };
        if start.is_empty() && end.is_empty() {
            return Selection::Full;
        }
        if !start.is_empty() {
            let Some(start) = decimal(start) else {
                return Selection::Full;
            };
            let end = if end.is_empty() {
                None
            } else if let Some(end) = decimal(end) {
                Some(end)
            } else {
                return Selection::Full;
            };
            if size == 0 {
                return Selection::Unsatisfiable;
            }
            let last = size - 1;
            let end = end.unwrap_or(last);
            if start >= size || end < start {
                return Selection::Unsatisfiable;
            }
            return Selection::Partial(start, end.min(last));
        }
        let Some(suffix) = decimal(end) else {
            return Selection::Full;
        };
        if size == 0 || suffix == 0 {
            return Selection::Unsatisfiable;
        }
        Selection::Partial(size - suffix.min(size), size - 1)
    }

    /// `body` as `content_type`, whole (`200`) or the asked range (`206` with
    /// `Content-Range: bytes a-b/size`), or `416` with `bytes */size`; `Accept-Ranges: bytes`
    /// on every answer.
    pub(super) fn respond(content_type: &str, body: Vec<u8>, range: Option<&str>) -> Response {
        let size = body.len();
        match parse(range, size) {
            Selection::Full => (
                [(CONTENT_TYPE, content_type), (ACCEPT_RANGES, "bytes")],
                body,
            )
                .into_response(),
            Selection::Partial(start, end) => (
                StatusCode::PARTIAL_CONTENT,
                [
                    (CONTENT_TYPE, content_type.to_owned()),
                    (ACCEPT_RANGES, "bytes".to_owned()),
                    (CONTENT_RANGE, format!("bytes {start}-{end}/{size}")),
                ],
                body[start..=end].to_vec(),
            )
                .into_response(),
            Selection::Unsatisfiable => (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [
                    (ACCEPT_RANGES, "bytes".to_owned()),
                    (CONTENT_RANGE, format!("bytes */{size}")),
                ],
            )
                .into_response(),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn ranges_parse_like_the_media_proxy() {
            let cases = [
                (None, Selection::Full),
                (Some("bytes=0-9"), Selection::Partial(0, 9)),
                (Some("bytes=90-"), Selection::Partial(90, 99)),
                (Some("bytes=-5"), Selection::Partial(95, 99)),
                (Some("bytes=-500"), Selection::Partial(0, 99)),
                (Some("bytes=10-5000"), Selection::Partial(10, 99)),
                (Some("bytes=100-"), Selection::Unsatisfiable),
                (Some("bytes=9-3"), Selection::Unsatisfiable),
                (Some("bytes=-0"), Selection::Unsatisfiable),
                (Some("bytes=x-3"), Selection::Full),
                (Some("bytes=1-2,4-5"), Selection::Full),
                (Some("items=0-1"), Selection::Full),
                (Some("bytes=-"), Selection::Full),
            ];
            for (header, expected) in cases {
                assert_eq!(parse(header, 100), expected, "{header:?}");
            }
            assert_eq!(parse(Some("bytes=0-"), 0), Selection::Unsatisfiable);
        }
    }
}

/// `GET /emoji/{codepoints}.svg` on the static CDN (`{static_cdn}/emoji/...`, the Twemoji
/// images the client asks for): a drawn SVG.
async fn twemoji(Path(file): Path<String>) -> Response {
    match chat_routes::twemoji_body(&file) {
        Some(body) => ([(CONTENT_TYPE, "image/svg+xml")], body).into_response(),
        None => error(StatusCode::NOT_FOUND, "NOT_FOUND", "No such emoji"),
    }
}

/// `PUT /uploads/{token}`: a presigned upload. Storage refuses a request that also carries
/// an `Authorization` header (the URL is the credential), and so does this.
pub(crate) async fn put_upload(
    State(world): State<Arc<World>>,
    Path(token): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if headers.contains_key(AUTHORIZATION) {
        return error(
            StatusCode::BAD_REQUEST,
            "InvalidArgument",
            "Only one auth mechanism allowed",
        );
    }
    let delay = world.upload_delay();
    if !delay.is_zero() {
        tokio::time::sleep(delay).await;
    }
    if world.take_upload_failure(true) {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "ServiceUnavailable",
            "Please reduce your request rate.",
        );
    }
    match world.put_upload(&token, &body) {
        Ok(etag) => (StatusCode::OK, [(ETAG, etag)]).into_response(),
        Err(crate::uploads::BucketError::WrongSize) => error(
            StatusCode::BAD_REQUEST,
            "BadDigest",
            "The body is not the size the URL was signed for",
        ),
        Err(_) => error(StatusCode::FORBIDDEN, "AccessDenied", "Unknown upload URL"),
    }
}

/// The text chat routes (`chat.rs` decides; these read the request and write the answer), and
/// the chat media.
#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
mod chat_routes {
    use std::sync::Arc;

    use axum::Json;
    use axum::Router;
    use axum::body::Bytes;
    use axum::extract::{Path, Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{delete, get, post, put};
    use fluxer_proto::Snowflake;
    use serde::Deserialize;
    use serde_json::Value;

    use super::forum_routes::{forum_post, not_found, thread_route, threads_capable};
    use super::{authorize, error, known_channel, refused};
    use crate::chat::Refused;
    use crate::forums::is_thread_only;
    use crate::images;
    use crate::personas::PersonaId;
    use crate::scenario::World;

    type Answer = Result<Response, Response>;

    /// Every chat route.
    pub(super) fn routes() -> Router<Arc<World>> {
        Router::new()
            .route(
                "/api/v1/channels/{channel}",
                get(get_channel).patch(edit_channel).delete(close_channel),
            )
            .route(
                "/api/v1/channels/{channel}/messages/{message}",
                get(get_message).patch(edit_message).delete(delete_message),
            )
            .route(
                "/api/v1/channels/{channel}/messages/{message}/attachments/{attachment}",
                delete(delete_attachment),
            )
            .route("/api/v1/channels/{channel}/attachments", post(presign))
            .route(
                "/api/v1/channels/{channel}/attachments/complete",
                post(complete_uploads),
            )
            .route("/api/v1/attachments/refresh-urls", post(refresh_urls))
            .route("/uploads/{token}", put(super::put_upload))
            .route(
                "/api/v1/channels/{channel}/messages/{message}/reactions",
                delete(clear_all_reactions),
            )
            .route(
                "/api/v1/channels/{channel}/messages/{message}/reactions/{emoji}",
                delete(clear_emoji_reactions),
            )
            .route(
                "/api/v1/channels/{channel}/messages/{message}/reactions/{emoji}/@me",
                put(react).delete(unreact),
            )
            .route(
                "/api/v1/channels/{channel}/messages/{message}/reactions/{emoji}/users",
                get(reaction_users),
            )
            .route(
                "/api/v1/channels/{channel}/messages/{message}/reactions/{emoji}/{user}",
                delete(remove_user_reaction),
            )
            .route("/api/v1/channels/{channel}/messages/pins", get(pins))
            .route(
                "/api/v1/channels/{channel}/pins/{message}",
                put(pin).delete(unpin),
            )
            .route("/api/v1/channels/{channel}/pins/ack", post(ack_pins))
            .route("/api/v1/search/messages", post(search))
            .route(
                "/api/v1/users/@me/saved-messages",
                get(saved_messages).post(save_message),
            )
            .route(
                "/api/v1/users/@me/saved-messages/{message}",
                delete(unsave_message),
            )
            .route("/api/v1/users/@me/mentions", get(mentions))
            .route(
                "/api/v1/users/@me/mentions/{message}",
                delete(dismiss_mention),
            )
            .route(
                "/api/v1/channels/{channel}/recipients/{user}",
                put(add_recipient).delete(remove_recipient),
            )
            .route(
                "/api/v1/users/@me/relationships",
                get(relationships).post(super::daily_routes::add_by_tag),
            )
            .route(
                "/api/v1/users/@me/settings",
                get(settings).patch(patch_settings),
            )
            .route("/api/v1/users/@me/memes", get(memes))
            .route("/api/v1/users/@me/memes/{meme}", delete(delete_meme))
            .route(
                "/api/v1/channels/{channel}/messages/{message}/memes",
                post(save_meme),
            )
            .route("/api/v1/guilds/{guild}/emojis", get(guild_emojis))
            .route("/api/v1/guilds/{guild}/stickers", get(guild_stickers))
            .route("/api/v1/gifs/featured", get(gifs_featured))
            .route("/api/v1/gifs/trending", get(gifs_trending))
            .route("/api/v1/gifs/search", get(gifs_search))
            .route("/api/v1/gifs/suggest", get(gifs_suggest))
            .route("/api/v1/gifs/register-share", post(gif_share))
            .route(
                "/api/v1/channels/{channel}/messages/{message}/threads",
                post(thread_from_message),
            )
            .route("/api/v1/channels/{channel}/threads", post(create_thread))
            .route("/api/v1/guilds/{guild}/threads/active", get(active_threads))
            .route(
                "/api/v1/channels/{channel}/thread-members/@me",
                put(join_thread).delete(leave_thread),
            )
            .route("/api/v1/users/@me/preload-messages", post(preload_messages))
    }

    /// `POST /users/@me/preload-messages` (#1259): `{channels}`, at most 100 snowflakes
    /// (`PreloadMessagesRequest`, `UserRequestSchemas.ts:622-624`); `World::preload_messages`
    /// answers.
    async fn preload_messages(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            let persona = super::authorize_persona(&world, &headers)?;
            let request: Option<fluxer_proto::models::PreloadMessagesRequest> =
                serde_json::from_slice(&body).ok();
            let Some(request) = request.filter(|request| {
                request.channels.len() <= fluxer_proto::models::PreloadMessagesRequest::MAX_CHANNELS
            }) else {
                return Err(super::invalid_form_body(
                    "channels: Array of channel IDs to preload messages from (max 100)",
                ));
            };
            Ok(Json(world.preload_messages(persona, &request.channels)).into_response())
        })())
    }

    fn done(answer: Answer) -> Response {
        answer.unwrap_or_else(|response| response)
    }

    fn json_body(body: &Bytes) -> Value {
        serde_json::from_slice(body).unwrap_or(Value::Null)
    }

    fn id_of(raw: &str, unknown: fn() -> Response) -> Result<Snowflake, Response> {
        raw.parse().map_err(|_| unknown())
    }

    fn unknown_message() -> Response {
        error(StatusCode::NOT_FOUND, "UNKNOWN_MESSAGE", "Unknown Message")
    }

    fn unknown_guild() -> Response {
        error(StatusCode::NOT_FOUND, "UNKNOWN_GUILD", "Unknown Guild")
    }

    fn unknown_user() -> Response {
        error(StatusCode::NOT_FOUND, "UNKNOWN_USER", "Unknown User")
    }

    fn no_content(result: Result<(), Refused>) -> Response {
        match result {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(refusal) => refused(refusal),
        }
    }

    fn ok(result: Result<Value, Refused>) -> Response {
        match result {
            Ok(value) => Json(value).into_response(),
            Err(refusal) => refused(refusal),
        }
    }

    fn created(result: Result<Value, Refused>) -> Response {
        match result {
            Ok(value) => (StatusCode::CREATED, Json(value)).into_response(),
            Err(refusal) => refused(refusal),
        }
    }

    /// The channel and message of a path, behind the token.
    fn message_path(
        world: &World,
        headers: &HeaderMap,
        channel: &str,
        message: &str,
    ) -> Result<(Snowflake, Snowflake), Response> {
        authorize(world, headers)?;
        let channel = known_channel(world, channel)?;
        Ok((channel, id_of(message, unknown_message)?))
    }

    fn channel_path(
        world: &World,
        headers: &HeaderMap,
        channel: &str,
    ) -> Result<Snowflake, Response> {
        authorize(world, headers)?;
        known_channel(world, channel)
    }

    async fn get_channel(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        super::forum_routes::get_channel(&world, &headers, &channel)
    }

    /// The channel of a `/channels/{id}` path; a thread, forum or media channel only for a
    /// client that sent the thread feature.
    fn any_channel_path(
        world: &World,
        headers: &HeaderMap,
        channel: &str,
    ) -> Result<Snowflake, Response> {
        let channel = channel_path(world, headers, channel)?;
        if !threads_capable(headers) && world.needs_thread_feature(channel) {
            return Err(super::unknown_channel());
        }
        Ok(channel)
    }

    /// The guild of a channel whose administration is simulated (`admin.rs`).
    fn administered_guild(world: &World, channel: Snowflake) -> Option<Snowflake> {
        world
            .guild_of(channel)
            .flatten()
            .filter(|guild| world.administers(*guild))
    }

    /// `PATCH /channels/{id}`: a thread (`ThreadModifyService.ts`), a guild channel or
    /// category (`admin.rs`), or a group DM.
    async fn edit_channel(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        uri: axum::http::Uri,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            let channel = any_channel_path(&world, &headers, &channel)?;
            if world.lock().chat.threads.contains_key(&channel) {
                return Ok(ok(world.edit_thread(channel, &json_body(&body))));
            }
            if administered_guild(&world, channel).is_some() {
                let answer = ok(world.update_guild_channel(channel, &super::admin_body(&body)));
                return Ok(super::record(
                    &world, "PATCH", &uri, &headers, &body, answer,
                ));
            }
            Ok(ok(world.edit_channel(channel, &json_body(&body))))
        })())
    }

    /// `DELETE /channels/{id}`: deletes a thread or a guild channel or category, closes a DM
    /// or leaves a group DM.
    async fn close_channel(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        uri: axum::http::Uri,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let channel = any_channel_path(&world, &headers, &channel)?;
            if world.lock().chat.threads.contains_key(&channel) {
                return Ok(no_content(world.delete_thread(channel)));
            }
            if administered_guild(&world, channel).is_some() {
                let answer = no_content(world.delete_guild_channel(channel));
                return Ok(super::record(
                    &world,
                    "DELETE",
                    &uri,
                    &headers,
                    &Bytes::new(),
                    answer,
                ));
            }
            Ok(no_content(world.close_channel(channel)))
        })())
    }

    #[derive(Debug, Default, Deserialize)]
    struct MessageParams {
        with_saved: Option<String>,
    }

    async fn get_message(
        State(world): State<Arc<World>>,
        Path((channel, message)): Path<(String, String)>,
        Query(params): Query<MessageParams>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            let with_saved = params.with_saved.as_deref() == Some("true");
            Ok(ok(world.message(channel, message, with_saved)))
        })())
    }

    async fn edit_message(
        State(world): State<Arc<World>>,
        Path((channel, message)): Path<(String, String)>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            Ok(ok(world.edit_message(channel, message, &json_body(&body))))
        })())
    }

    async fn delete_message(
        State(world): State<Arc<World>>,
        Path((channel, message)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            Ok(no_content(world.delete_message(channel, message)))
        })())
    }

    async fn delete_attachment(
        State(world): State<Arc<World>>,
        Path((channel, message, attachment)): Path<(String, String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            let attachment = id_of(&attachment, || {
                error(
                    StatusCode::NOT_FOUND,
                    "UNKNOWN_ATTACHMENT",
                    "Unknown Attachment",
                )
            })?;
            Ok(no_content(
                world.delete_attachment(channel, message, attachment),
            ))
        })())
    }

    async fn presign(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            let channel = channel_path(&world, &headers, &channel)?;
            Ok(ok(world.presign(channel, &json_body(&body))))
        })())
    }

    async fn complete_uploads(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            let channel = channel_path(&world, &headers, &channel)?;
            Ok(ok(world.complete_uploads(channel, &json_body(&body))))
        })())
    }

    async fn refresh_urls(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(ok(world.refresh_urls(&json_body(&body))))
        })())
    }

    async fn react(
        State(world): State<Arc<World>>,
        Path((channel, message, emoji)): Path<(String, String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            Ok(no_content(world.react(channel, message, &emoji)))
        })())
    }

    async fn unreact(
        State(world): State<Arc<World>>,
        Path((channel, message, emoji)): Path<(String, String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            Ok(no_content(world.unreact(
                channel,
                message,
                &emoji,
                world.me_id,
            )))
        })())
    }

    async fn remove_user_reaction(
        State(world): State<Arc<World>>,
        Path((channel, message, emoji, user)): Path<(String, String, String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            let user = id_of(&user, unknown_user)?;
            Ok(no_content(world.unreact(channel, message, &emoji, user)))
        })())
    }

    async fn clear_emoji_reactions(
        State(world): State<Arc<World>>,
        Path((channel, message, emoji)): Path<(String, String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            Ok(no_content(world.clear_reactions(
                channel,
                message,
                Some(&emoji),
            )))
        })())
    }

    async fn clear_all_reactions(
        State(world): State<Arc<World>>,
        Path((channel, message)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            Ok(no_content(world.clear_reactions(channel, message, None)))
        })())
    }

    /// `limit` and a snowflake or timestamp cursor, read leniently.
    #[derive(Debug, Default, Deserialize)]
    struct PageParams {
        limit: Option<String>,
        before: Option<String>,
        after: Option<String>,
        everyone: Option<String>,
        q: Option<String>,
    }

    impl PageParams {
        fn limit(&self, default: usize) -> usize {
            self.limit
                .as_deref()
                .and_then(|limit| limit.parse().ok())
                .unwrap_or(default)
        }
    }

    async fn reaction_users(
        State(world): State<Arc<World>>,
        Path((channel, message, emoji)): Path<(String, String, String)>,
        Query(params): Query<PageParams>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            let after = params.after.as_deref().and_then(|after| after.parse().ok());
            Ok(ok(world.reaction_users(
                channel,
                message,
                &emoji,
                params.limit(25),
                after,
            )))
        })())
    }

    async fn pins(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        Query(params): Query<PageParams>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let channel = channel_path(&world, &headers, &channel)?;
            Ok(ok(world.pins(
                channel,
                params.limit(50),
                params.before.as_deref(),
            )))
        })())
    }

    async fn pin(
        State(world): State<Arc<World>>,
        Path((channel, message)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            Ok(no_content(world.pin(channel, message, true)))
        })())
    }

    async fn unpin(
        State(world): State<Arc<World>>,
        Path((channel, message)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            Ok(no_content(world.pin(channel, message, false)))
        })())
    }

    async fn ack_pins(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let channel = channel_path(&world, &headers, &channel)?;
            Ok(no_content(world.ack_pins(channel)))
        })())
    }

    async fn search(State(world): State<Arc<World>>, headers: HeaderMap, body: Bytes) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(ok(world.search(&json_body(&body))))
        })())
    }

    async fn saved_messages(
        State(world): State<Arc<World>>,
        Query(params): Query<PageParams>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(Json(world.saved_messages(params.limit(50))).into_response())
        })())
    }

    async fn save_message(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(no_content(world.save_message(&json_body(&body))))
        })())
    }

    async fn unsave_message(
        State(world): State<Arc<World>>,
        Path(message): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            let message = id_of(&message, unknown_message)?;
            Ok(no_content(world.unsave_message(message)))
        })())
    }

    async fn mentions(
        State(world): State<Arc<World>>,
        Query(params): Query<PageParams>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            let before = params
                .before
                .as_deref()
                .and_then(|before| before.parse().ok());
            let everyone = params.everyone.as_deref() != Some("false");
            Ok(Json(world.mentions(params.limit(25), before, everyone)).into_response())
        })())
    }

    async fn dismiss_mention(
        State(world): State<Arc<World>>,
        Path(message): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            let message = id_of(&message, unknown_message)?;
            world.dismiss_mention(message);
            Ok(StatusCode::NO_CONTENT.into_response())
        })())
    }

    async fn add_recipient(
        State(world): State<Arc<World>>,
        Path((channel, user)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let channel = channel_path(&world, &headers, &channel)?;
            let user = id_of(&user, unknown_user)?;
            Ok(no_content(world.add_recipient(channel, user)))
        })())
    }

    async fn remove_recipient(
        State(world): State<Arc<World>>,
        Path((channel, user)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let channel = channel_path(&world, &headers, &channel)?;
            let user = id_of(&user, unknown_user)?;
            Ok(no_content(world.remove_recipient(channel, user)))
        })())
    }

    async fn relationships(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(Json(world.relationships()).into_response())
        })())
    }

    async fn settings(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
        done((|| {
            let persona = super::authorize_persona(&world, &headers)?;
            Ok(Json(world.persona_settings(persona)).into_response())
        })())
    }

    async fn patch_settings(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            let persona = super::authorize_persona(&world, &headers)?;
            if persona != PersonaId::FIRST {
                // Another persona's settings: its own, announced to its own sessions.
                let settings = world.write_persona_settings(persona, &json_body(&body));
                world.dispatch_to(persona, "USER_SETTINGS_UPDATE", settings.clone());
                return Ok(Json(settings).into_response());
            }
            Ok(ok(world.write_settings(&json_body(&body))))
        })())
    }

    async fn memes(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(Json(world.memes()).into_response())
        })())
    }

    async fn delete_meme(
        State(world): State<Arc<World>>,
        Path(meme): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            let meme = id_of(&meme, || {
                error(
                    StatusCode::NOT_FOUND,
                    "UNKNOWN_FAVORITE_MEME",
                    "Unknown saved media",
                )
            })?;
            Ok(no_content(world.delete_meme(meme)))
        })())
    }

    async fn save_meme(
        State(world): State<Arc<World>>,
        Path((channel, message)): Path<(String, String)>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            Ok(created(world.save_meme(
                channel,
                message,
                &json_body(&body),
            )))
        })())
    }

    fn expressions(world: &World, headers: &HeaderMap, guild: &str, stickers: bool) -> Answer {
        authorize(world, headers)?;
        let guild = id_of(guild, unknown_guild)?;
        world
            .expressions(guild, stickers)
            .map(|list| Json(list).into_response())
            .ok_or_else(unknown_guild)
    }

    async fn guild_emojis(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        done(expressions(&world, &headers, &guild, false))
    }

    async fn guild_stickers(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        done(expressions(&world, &headers, &guild, true))
    }

    async fn gifs_featured(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(Json(world.gifs_featured()).into_response())
        })())
    }

    async fn gifs_trending(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(Json(world.gifs_trending()).into_response())
        })())
    }

    async fn gifs_search(
        State(world): State<Arc<World>>,
        Query(params): Query<PageParams>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(Json(world.gifs_search(params.q.as_deref().unwrap_or_default())).into_response())
        })())
    }

    async fn gifs_suggest(
        State(world): State<Arc<World>>,
        Query(params): Query<PageParams>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(Json(world.gifs_suggest(params.q.as_deref().unwrap_or_default())).into_response())
        })())
    }

    async fn gif_share(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            if json_body(&body)["id"].as_str().is_none() {
                return Ok(refused(Refused::form("id", "BASE_TYPE_REQUIRED")));
            }
            Ok(StatusCode::NO_CONTENT.into_response())
        })())
    }

    async fn thread_from_message(
        State(world): State<Arc<World>>,
        Path((channel, message)): Path<(String, String)>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            thread_route(&world, &headers, &channel)?;
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            Ok(created(world.thread_from_message(
                channel,
                message,
                &json_body(&body),
            )))
        })())
    }

    async fn create_thread(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            let channel = thread_route(&world, &headers, &channel)?;
            let kind = {
                let mutable = world.lock();
                world.channel_kind(&mutable, channel)
            };
            if kind.is_some_and(is_thread_only) {
                return Ok(forum_post(&world, channel, &headers, &body));
            }
            Ok(created(world.create_thread(channel, &json_body(&body))))
        })())
    }

    async fn active_threads(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            if !threads_capable(&headers) {
                return Err(not_found());
            }
            let guild = id_of(&guild, unknown_guild)?;
            Ok(Json(world.active_threads(guild)).into_response())
        })())
    }

    async fn join_thread(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let channel = thread_route(&world, &headers, &channel)?;
            Ok(no_content(world.thread_membership(channel, true)))
        })())
    }

    async fn leave_thread(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let channel = thread_route(&world, &headers, &channel)?;
            Ok(no_content(world.thread_membership(channel, false)))
        })())
    }

    // ---- media -----------------------------------------------------------------------------

    /// `{codepoints}.svg` (with or without `?v=2`) as a drawn SVG.
    pub(super) fn twemoji_body(file: &str) -> Option<String> {
        let codepoints = file.strip_suffix(".svg")?;
        images::twemoji_svg(codepoints)
    }

    /// The text chat media under `/media/`: `emoji/{cp}.svg` (Twemoji), `emojis/{id}.webp`
    /// and `stickers/{id}.webp` (animated when the expression is and `animated=true`: an
    /// animated sticker as a GIF, [`expression`]),
    /// `attachments/{channel}/{attachment}/{name}` (the uploaded file, else the video fixture
    /// for a video name, the audio fixture of that name, a picture of the attachment's size, a
    /// tone for other audio, filler bytes for the rest) and `external/...` (proxied embed media: the GIFV fixture for a video name,
    /// else drawn).
    pub(super) fn chat_media(
        world: &World,
        path: &str,
        animated: Option<bool>,
    ) -> Option<(String, Vec<u8>)> {
        let segments: Vec<&str> = path.split('/').collect();
        match segments.as_slice() {
            ["emoji", file] => {
                twemoji_body(file).map(|svg| ("image/svg+xml".to_owned(), svg.into_bytes()))
            }
            ["emojis", file] => {
                let id: Snowflake = file.strip_suffix(".webp")?.parse().ok()?;
                let moving =
                    world.chat.emoji_animated(id).unwrap_or(false) && animated == Some(true);
                expression(images::Kind::Emoji, id, moving)
            }
            ["stickers", file] => {
                let id: Snowflake = file.strip_suffix(".webp")?.parse().ok()?;
                let moving =
                    world.chat.sticker_animated(id).unwrap_or(false) && animated == Some(true);
                expression(images::Kind::Sticker, id, moving)
            }
            ["attachments", _channel, attachment, name] => {
                let id: Snowflake = attachment.parse().ok()?;
                if let Some((content_type, bytes)) = world.attachment_file(id) {
                    return Some((content_type, bytes.to_vec()));
                }
                if let Some(video) = world.chat.video(name, false) {
                    return Some(video);
                }
                if let Some(audio) = world.chat.audio(name) {
                    return Some(audio);
                }
                // A text or code file: some text, for its inline preview (#377).
                if let Some(text) = sample_text(name) {
                    return Some(("text/plain".to_owned(), text.into_bytes()));
                }
                let size = world.attachment_size(id).unwrap_or((640, 360));
                Some(drawn(path, name, size))
            }
            ["external", .., name] => world
                .chat
                .video(name, true)
                .or_else(|| Some(drawn(path, name, (640, 360)))),
            _ => None,
        }
    }

    /// The text served for a text file attachment `name` (`.log`, `.txt`, `.md`, `.rs`,
    /// `.json`, …): a made-up build log of 24 lines, so the client's preview has more than its
    /// six lines to show and to expand. `None` for other files.
    fn sample_text(name: &str) -> Option<String> {
        const TEXT: &[&str] = &[
            "log", "txt", "md", "json", "js", "ts", "py", "rs", "toml", "yaml", "yml", "sh", "csv",
            "xml", "html", "css",
        ];
        let extension = name.rsplit_once('.')?.1.to_ascii_lowercase();
        if !TEXT.contains(&extension.as_str()) {
            return None;
        }
        let mut text = String::new();
        for step in 1..=24 {
            text.push_str(&format!(
                "[{:02}:{:02}] step {step}/24: compiling crate {step} ... ok\n",
                13 + step / 60,
                step % 60
            ));
        }
        Some(text)
    }

    /// An animated sticker comes as the proxy sends one whose original is a GIF: a GIF whose
    /// later frames are the rectangles that changed (#1513); an animated emoji as an animated
    /// WebP.
    fn expression(kind: images::Kind, id: Snowflake, animated: bool) -> Option<(String, Vec<u8>)> {
        let frames = images::frames(kind, &id.to_string(), animated);
        if kind == images::Kind::Sticker && frames.len() > 1 {
            let body = images::optimised_gif(&frames, images::FRAME_DELAY_MS)?;
            return Some(("image/gif".to_owned(), body));
        }
        let body = if frames.len() > 1 {
            images::animated_webp(&frames, images::FRAME_DELAY_MS)?
        } else {
            images::still_webp(frames.first()?)
        };
        Some(("image/webp".to_owned(), body))
    }

    /// A file for a media path the server has no bytes for: a picture for images, a tone for
    /// audio, short filler for anything else, each with the type its name says.
    fn drawn(seed: &str, name: &str, (width, height): (u32, u32)) -> (String, Vec<u8>) {
        let content_type = crate::uploads::content_type_of(name);
        if content_type.starts_with("image/") || content_type == "application/octet-stream" {
            let (written, bytes) =
                images::encode(&images::picture(seed, width, height), content_type);
            return (written.to_owned(), bytes);
        }
        if content_type.starts_with("audio/") {
            return ("audio/wav".to_owned(), images::tone_wav(1));
        }
        let filler = format!("devserver placeholder for {name}\n").into_bytes();
        (content_type.to_owned(), filler)
    }
}

/// The thread and forum routes (`ThreadController.ts`, `ForumController.ts`,
/// `ThreadMemberSettingsController.ts`) and the announcement and personal-notes routes
/// (`MessageController.ts:414-560`, `ChannelFollowController.ts`). The thread and forum routes
/// sit behind `ChannelThreadsRouteGuard`: without `X-Fluxer-Features: channel_threads`, or on a
/// channel that is not a guild channel, they answer the API's plain 404.
#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
mod forum_routes {
    use std::sync::Arc;

    use axum::Json;
    use axum::Router;
    use axum::body::Bytes;
    use axum::extract::{Path, RawQuery, State};
    use axum::http::header::CONTENT_TYPE;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, patch, post};
    use fluxer_proto::Snowflake;
    use serde_json::Value;

    use super::{authorize, error, known_channel, refused};
    use crate::chat::Refused;
    use crate::scenario::World;
    use crate::search::ThreadSearch;

    /// Every route of this module.
    pub(super) fn routes() -> Router<Arc<World>> {
        Router::new()
            .route("/api/v1/channels/{channel}/threads/search", get(search))
            .route("/api/v1/channels/{channel}/post-data", post(post_data))
            .route(
                "/api/v1/channels/{channel}/threads/archived/public",
                get(archived_public),
            )
            .route(
                "/api/v1/channels/{channel}/threads/archived/private",
                get(archived_private),
            )
            .route(
                "/api/v1/channels/{channel}/users/@me/threads/archived/private",
                get(archived_mine),
            )
            .route(
                "/api/v1/channels/{channel}/thread-members",
                get(thread_members),
            )
            .route(
                "/api/v1/channels/{channel}/thread-members/{user}",
                get(thread_member).put(add_member).delete(remove_member),
            )
            .route(
                "/api/v1/channels/{channel}/thread-members/@me/settings",
                patch(member_settings),
            )
            .route(
                "/api/v1/channels/{channel}/messages/{message}/crosspost",
                post(crosspost),
            )
            .route(
                "/api/v1/channels/{channel}/messages/{message}/crosspost-source",
                get(crosspost_source),
            )
            .route("/api/v1/channels/{channel}/followers", post(follow))
            .route("/api/v1/channels/{channel}/messages/purge", post(purge))
    }

    fn done(answer: Result<Response, Response>) -> Response {
        answer.unwrap_or_else(|response| response)
    }

    fn ok(result: Result<Value, Refused>) -> Response {
        match result {
            Ok(value) => Json(value).into_response(),
            Err(refusal) => refused(refusal),
        }
    }

    fn no_content(result: Result<(), Refused>) -> Response {
        match result {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(refusal) => refused(refusal),
        }
    }

    fn json_body(body: &Bytes) -> Value {
        serde_json::from_slice(body).unwrap_or(Value::Null)
    }

    fn pairs(query: Option<String>) -> Vec<(String, String)> {
        url::form_urlencoded::parse(query.unwrap_or_default().as_bytes())
            .into_owned()
            .collect()
    }

    /// The API's plain 404 (`AppNotFoundHandler`).
    pub(crate) fn not_found() -> Response {
        error(StatusCode::NOT_FOUND, "NOT_FOUND", "Not Found")
    }

    /// Whether the client sent `X-Fluxer-Features: channel_threads` (`featureUtils.ts:80-95`:
    /// comma-separated, case-insensitive).
    pub(crate) fn threads_capable(headers: &HeaderMap) -> bool {
        headers
            .get("x-fluxer-features")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(',')
                    .any(|feature| feature.trim().eq_ignore_ascii_case("channel_threads"))
            })
    }

    /// `ChannelThreadsRouteGuard` (`channel/threads/ChannelThreadsRouteGuard.ts`): the token,
    /// the feature header, and a guild channel in the path; anything else is a plain 404.
    pub(crate) fn thread_route(
        world: &World,
        headers: &HeaderMap,
        channel: &str,
    ) -> Result<Snowflake, Response> {
        authorize(world, headers)?;
        if !threads_capable(headers) {
            return Err(not_found());
        }
        let channel: Snowflake = channel.parse().map_err(|_| not_found())?;
        match world.guild_of(channel) {
            Some(Some(_)) => Ok(channel),
            _ => Err(not_found()),
        }
    }

    async fn search(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        RawQuery(query): RawQuery,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let channel = thread_route(&world, &headers, &channel)?;
            Ok(match world.thread_search(channel, &pairs(query)) {
                Ok(ThreadSearch::NotReady(body)) => {
                    (StatusCode::ACCEPTED, Json(body)).into_response()
                }
                Ok(ThreadSearch::Results(body)) => Json(body).into_response(),
                Err(refusal) => refused(refusal),
            })
        })())
    }

    async fn post_data(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            let channel = thread_route(&world, &headers, &channel)?;
            Ok(ok(world.post_data(channel, &json_body(&body))))
        })())
    }

    fn archived(
        world: &World,
        headers: &HeaderMap,
        channel: &str,
        query: Option<String>,
        private: bool,
        mine: bool,
    ) -> Response {
        done((|| {
            let channel = thread_route(world, headers, channel)?;
            Ok(ok(world.archived_threads(
                channel,
                &pairs(query),
                private,
                mine,
            )))
        })())
    }

    async fn archived_public(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        RawQuery(query): RawQuery,
        headers: HeaderMap,
    ) -> Response {
        archived(&world, &headers, &channel, query, false, false)
    }

    async fn archived_private(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        RawQuery(query): RawQuery,
        headers: HeaderMap,
    ) -> Response {
        archived(&world, &headers, &channel, query, true, false)
    }

    async fn archived_mine(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        RawQuery(query): RawQuery,
        headers: HeaderMap,
    ) -> Response {
        archived(&world, &headers, &channel, query, false, true)
    }

    async fn thread_members(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let channel = thread_route(&world, &headers, &channel)?;
            Ok(ok(world.thread_members(channel)))
        })())
    }

    fn member_path(
        world: &World,
        headers: &HeaderMap,
        channel: &str,
        user: &str,
    ) -> Result<(Snowflake, Snowflake), Response> {
        let channel = thread_route(world, headers, channel)?;
        let user = if user == "@me" {
            world.me_id
        } else {
            user.parse()
                .map_err(|_| error(StatusCode::NOT_FOUND, "UNKNOWN_USER", "Unknown User"))?
        };
        Ok((channel, user))
    }

    async fn thread_member(
        State(world): State<Arc<World>>,
        Path((channel, user)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, user) = member_path(&world, &headers, &channel, &user)?;
            Ok(ok(world.thread_member_of(channel, user)))
        })())
    }

    async fn add_member(
        State(world): State<Arc<World>>,
        Path((channel, user)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, user) = member_path(&world, &headers, &channel, &user)?;
            Ok(no_content(world.thread_member_change(channel, user, true)))
        })())
    }

    async fn remove_member(
        State(world): State<Arc<World>>,
        Path((channel, user)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, user) = member_path(&world, &headers, &channel, &user)?;
            Ok(no_content(world.thread_member_change(channel, user, false)))
        })())
    }

    async fn member_settings(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            let channel = thread_route(&world, &headers, &channel)?;
            Ok(
                match world.thread_member_settings(channel, &json_body(&body)) {
                    Ok(Some(member)) => Json(member).into_response(),
                    Ok(None) => StatusCode::NO_CONTENT.into_response(),
                    Err(refusal) => refused(refusal),
                },
            )
        })())
    }

    fn message_path(
        world: &World,
        headers: &HeaderMap,
        channel: &str,
        message: &str,
    ) -> Result<(Snowflake, Snowflake), Response> {
        authorize(world, headers)?;
        let channel = known_channel(world, channel)?;
        let message = message
            .parse()
            .map_err(|_| error(StatusCode::NOT_FOUND, "UNKNOWN_MESSAGE", "Unknown Message"))?;
        Ok((channel, message))
    }

    async fn crosspost(
        State(world): State<Arc<World>>,
        Path((channel, message)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            Ok(ok(world.crosspost(channel, message)))
        })())
    }

    async fn crosspost_source(
        State(world): State<Arc<World>>,
        Path((channel, message)): Path<(String, String)>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            let (channel, message) = message_path(&world, &headers, &channel, &message)?;
            Ok(ok(world.crosspost_source(channel, message)))
        })())
    }

    async fn follow(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            let channel = known_channel(&world, &channel)?;
            Ok(ok(world.follow_channel(channel, &json_body(&body))))
        })())
    }

    async fn purge(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            let channel = known_channel(&world, &channel)?;
            Ok(ok(world.purge_notes(channel)))
        })())
    }

    /// `POST /channels/{forum}/threads` with a body for a forum or media post: JSON, or
    /// multipart with `payload_json` and `files[n]` for the starter (`parseForumPostBody`).
    pub(super) fn forum_post(
        world: &World,
        channel: Snowflake,
        headers: &HeaderMap,
        body: &Bytes,
    ) -> Response {
        let content_type = headers
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        let parsed = if let Some(boundary) = crate::uploads::boundary(content_type) {
            match crate::uploads::parse_form(body, &boundary) {
                Some(parts) => crate::chat::multipart_message(parts, world.max_attachments()),
                None => Err(Refused::form(
                    "multipart_form",
                    "FAILED_TO_PARSE_MULTIPART_FORM_DATA",
                )),
            }
        } else {
            Ok((json_body(body), Vec::new()))
        };
        let (payload, files) = match parsed {
            Ok(parsed) => parsed,
            Err(refusal) => return refused(refusal),
        };
        if !payload.is_object() {
            return refused(Refused::form("body", "INVALID_FORMAT"));
        }
        match world.create_forum_post(channel, &payload, files) {
            Ok(created) => (StatusCode::CREATED, Json(created)).into_response(),
            Err(refusal) => refused(refusal),
        }
    }

    /// `GET /channels/{id}`; a thread, forum or media channel is invisible without the
    /// feature header.
    pub(super) fn get_channel(world: &World, headers: &HeaderMap, channel: &str) -> Response {
        done((|| {
            authorize(world, headers)?;
            let channel = known_channel(world, channel)?;
            if !threads_capable(headers) && world.needs_thread_feature(channel) {
                return Err(super::unknown_channel());
            }
            Ok(ok(world.get_channel(channel)))
        })())
    }
}

/// The daily-use routes (`social.rs`, `guild_settings.rs`, `invites.rs`, `reports.rs`,
/// `profiles.rs`, `voice.rs`): relationship verbs, user guild settings, read-state acks, DM
/// pins, invites, guild creation and leaving, member voice moderation, reports and notes.
/// `GET|POST /users/@me/relationships` is a chat route.
mod daily_routes {
    use std::sync::Arc;

    use axum::body::Bytes;
    use axum::extract::Query;
    use axum::extract::{Path, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{delete, get, patch, post, put};
    use axum::{Json, Router};
    use fluxer_proto::Snowflake;
    use serde::Deserialize;
    use serde_json::Value;

    use super::{authorize, error, refused};
    use crate::chat::Refused;
    use crate::personas::PersonaId;
    use crate::scenario::World;
    use crate::voice::MemberVoice;

    pub(super) fn routes() -> Router<Arc<World>> {
        Router::new()
            .route(
                "/api/v1/users/@me/relationships/{user}",
                post(send_request)
                    .put(put_relationship)
                    .delete(remove_relationship)
                    .patch(set_nickname),
            )
            .route(
                "/api/v1/users/@me/guilds/{guild}/settings",
                patch(patch_guild_settings),
            )
            .route("/api/v1/read-states/ack", post(ack_read_states))
            .route("/api/v1/read-states/ack-bulk", post(ack_bulk))
            .route(
                "/api/v1/users/@me/channels/{channel}/pin",
                put(pin_dm).delete(unpin_dm),
            )
            .route(
                "/api/v1/invites/{code}",
                get(get_invite)
                    .post(accept_invite)
                    .delete(super::admin_routes::delete_invite),
            )
            .route(
                "/api/v1/channels/{channel}/invites",
                get(channel_invites).post(create_invite),
            )
            .route("/api/v1/guilds", post(create_guild))
            .route(
                "/api/v1/guilds/{guild}/channels",
                post(create_guild_channel).patch(super::admin_routes::channel_positions),
            )
            .route("/api/v1/users/@me/guilds/{guild}", delete(leave_guild))
            .route(
                "/api/v1/guilds/{guild}/members/{user}",
                patch(patch_member).delete(super::admin_routes::kick_member),
            )
            .route("/api/v1/reports/flows/{target}", get(report_flow))
            .route(
                "/api/v1/reports/flows/message/submissions",
                post(submit_report),
            )
            .route("/api/v1/reports/message", post(report_message))
            .route("/api/v1/users/@me/notes", get(notes))
            .route("/api/v1/users/@me/notes/{user}", get(note).put(put_note))
    }

    /// A JSON body; an empty one reads as `{}` (the schemas default a missing body), anything
    /// that is not JSON as `null`, which the handlers refuse.
    fn body(bytes: &Bytes) -> Value {
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Value::Object(serde_json::Map::new());
        }
        serde_json::from_slice(bytes).unwrap_or(Value::Null)
    }

    fn answer(result: Result<Value, Refused>) -> Response {
        match result {
            Ok(value) => Json(value).into_response(),
            Err(refusal) => refused(refusal),
        }
    }

    fn no_content(result: Result<(), Refused>) -> Response {
        match result {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(refusal) => refused(refusal),
        }
    }

    /// A user id of the path; anything else is a 404 like an unknown user.
    #[expect(
        clippy::result_large_err,
        reason = "the error is the HTTP response to send"
    )]
    fn user_id(raw: &str) -> Result<Snowflake, Response> {
        raw.parse()
            .map_err(|_| error(StatusCode::NOT_FOUND, "UNKNOWN_USER", "Unknown User"))
    }

    fn with_user(
        world: &World,
        headers: &HeaderMap,
        raw: &str,
        act: impl FnOnce(Snowflake) -> Response,
    ) -> Response {
        if let Err(response) = authorize(world, headers) {
            return response;
        }
        match user_id(raw) {
            Ok(user) => act(user),
            Err(response) => response,
        }
    }

    pub(super) async fn add_by_tag(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        answer(world.send_friend_request_by_tag(&body(&bytes)))
    }

    async fn send_request(
        State(world): State<Arc<World>>,
        Path(user): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        with_user(&world, &headers, &user, |user| {
            answer(world.send_friend_request(user))
        })
    }

    async fn put_relationship(
        State(world): State<Arc<World>>,
        Path(user): Path<String>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        with_user(&world, &headers, &user, |user| {
            answer(world.put_relationship(user, &body(&bytes)))
        })
    }

    async fn remove_relationship(
        State(world): State<Arc<World>>,
        Path(user): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        with_user(&world, &headers, &user, |user| {
            no_content(world.remove_relationship(user))
        })
    }

    async fn set_nickname(
        State(world): State<Arc<World>>,
        Path(user): Path<String>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        with_user(&world, &headers, &user, |user| {
            answer(world.set_friend_nickname(user, &body(&bytes)))
        })
    }

    async fn patch_guild_settings(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        let scope = if guild == "@me" {
            None
        } else {
            match guild.parse::<Snowflake>() {
                Ok(guild) => Some(guild),
                Err(_) => {
                    return error(StatusCode::NOT_FOUND, "UNKNOWN_GUILD", "Unknown Guild");
                }
            }
        };
        answer(world.patch_guild_settings(scope, &body(&bytes)))
    }

    async fn ack_read_states(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        if world.legacy_ack {
            return super::unknown_route().await;
        }
        match super::authorize_persona(&world, &headers) {
            Ok(PersonaId::FIRST) => {}
            // Another persona's acks leave the first persona's read states alone and reach
            // only its own sessions.
            Ok(persona) => {
                return Json(world.persona_read_states_ack(persona, &body(&bytes))).into_response();
            }
            Err(response) => return response,
        }
        answer(world.ack_read_states(&body(&bytes)))
    }

    /// The older bulk route; also on a `legacy_ack` instance, as on the servers without
    /// `/read-states/ack`. The first persona's only.
    async fn ack_bulk(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        match super::authorize_persona(&world, &headers) {
            Ok(PersonaId::FIRST) => {}
            Ok(_) => return StatusCode::NO_CONTENT.into_response(),
            Err(response) => return response,
        }
        no_content(world.ack_bulk(&body(&bytes)))
    }

    async fn pin_dm(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        pin(&world, &headers, &channel, true)
    }

    async fn unpin_dm(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        pin(&world, &headers, &channel, false)
    }

    fn pin(world: &World, headers: &HeaderMap, channel: &str, pinned: bool) -> Response {
        if let Err(response) = authorize(world, headers) {
            return response;
        }
        match channel.parse::<Snowflake>() {
            Ok(channel) => no_content(world.pin_dm(channel, pinned)),
            Err(_) => super::unknown_channel(),
        }
    }

    // ---- invites and guild membership (`invites.rs`) ---------------------------------------

    /// `GET /invites/{code}`: no token needed.
    async fn get_invite(State(world): State<Arc<World>>, Path(code): Path<String>) -> Response {
        answer(world.get_invite(&code))
    }

    async fn accept_invite(
        State(world): State<Arc<World>>,
        Path(code): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        answer(world.accept_invite(&code))
    }

    /// A channel id of the path; anything else is an unknown channel.
    #[expect(
        clippy::result_large_err,
        reason = "the error is the HTTP response to send"
    )]
    fn channel_id(raw: &str) -> Result<Snowflake, Response> {
        raw.parse().map_err(|_| super::unknown_channel())
    }

    async fn create_invite(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        match channel_id(&channel) {
            Ok(channel) => answer(world.create_invite(channel, &body(&bytes))),
            Err(response) => response,
        }
    }

    async fn channel_invites(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        match channel_id(&channel) {
            Ok(channel) => answer(world.channel_invites(channel)),
            Err(response) => response,
        }
    }

    async fn create_guild(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        answer(world.create_guild(&body(&bytes)))
    }

    /// `POST /guilds/{guild}/channels` (#663, `guild_channels.rs`).
    async fn create_guild_channel(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        match guild_id(&guild) {
            Ok(guild) => answer(world.create_guild_channel(guild, &body(&bytes))),
            Err(response) => response,
        }
    }

    /// A guild id of the path; anything else is an unknown guild.
    #[expect(
        clippy::result_large_err,
        reason = "the error is the HTTP response to send"
    )]
    fn guild_id(raw: &str) -> Result<Snowflake, Response> {
        raw.parse().map_err(|_| {
            error(
                StatusCode::NOT_FOUND,
                "UNKNOWN_GUILD",
                "Community wasn't found.",
            )
        })
    }

    /// `DELETE /users/@me/guilds/{id}`. `delete_messages=true` needs sudo verification on the
    /// server; here it is ignored and the user just leaves.
    async fn leave_guild(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        match guild_id(&guild) {
            Ok(guild) => no_content(world.leave_guild(guild)),
            Err(response) => response,
        }
    }

    /// `PATCH /guilds/{guild}/members/{user}` (and `@me`): the profile members of `@me`
    /// (`member_profile.rs`) when the body has any and no moderation-only member, else the
    /// moderation fields (`moderation.rs`) when the body has any, else the voice fields
    /// (`MemberVoicePatch`).
    async fn patch_member(
        State(world): State<Arc<World>>,
        Path((guild, user)): Path<(String, String)>,
        uri: axum::http::Uri,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        let guild = match guild_id(&guild) {
            Ok(guild) => guild,
            Err(response) => return response,
        };
        let body = body(&bytes);
        if user == "@me" && crate::member_profile::is_profile_patch(&body) {
            let answer = answer(world.update_own_member_profile(guild, &body));
            // The member menu's nickname alone is recorded, as it was as moderation; a profile
            // body (texts, pictures) is not kept.
            return if crate::member_profile::is_nick_only(&body) {
                super::record(&world, "PATCH", &uri, &headers, &bytes, answer)
            } else {
                answer
            };
        }
        if crate::moderation::is_moderation_patch(&body) && world.administers(guild) {
            let target = if user == "@me" {
                None
            } else {
                match user_id(&user) {
                    Ok(user) => Some(user),
                    Err(_) => {
                        return error(
                            StatusCode::NOT_FOUND,
                            "UNKNOWN_MEMBER",
                            "Member wasn't found in this community.",
                        );
                    }
                }
            };
            let answer = answer(world.update_member(guild, target, &body));
            return super::record(&world, "PATCH", &uri, &headers, &bytes, answer);
        }
        let user = if user == "@me" {
            Ok(world.me_id)
        } else {
            user_id(&user)
        };
        let user = match user {
            Ok(user) => user,
            Err(response) => return response,
        };
        match member_voice(&body) {
            Ok(patch) => answer(world.voice.moderate(guild, user, &patch)),
            Err(refusal) => refused(refusal),
        }
    }

    /// The voice fields of a member `PATCH` body: booleans, a channel id or `null`, a
    /// connection id.
    fn member_voice(body: &Value) -> Result<MemberVoice, Refused> {
        let Some(fields) = body.as_object() else {
            return Err(Refused::form("body", "BASE_TYPE_INVALID"));
        };
        let boolean = |key: &'static str| match fields.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(value)) => Ok(Some(*value)),
            Some(_) => Err(Refused::form(key, "BASE_TYPE_INVALID")),
        };
        let channel = match fields.get("channel_id") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(Value::String(raw)) => {
                Some(Some(raw.parse().map_err(|_| {
                    Refused::form("channel_id", "INVALID_SNOWFLAKE")
                })?))
            }
            Some(_) => return Err(Refused::form("channel_id", "INVALID_SNOWFLAKE")),
        };
        let connection_id = match fields.get("connection_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(id)) => Some(id.clone()),
            Some(_) => return Err(Refused::form("connection_id", "BASE_TYPE_INVALID")),
        };
        Ok(MemberVoice {
            mute: boolean("mute")?,
            deaf: boolean("deaf")?,
            channel,
            connection_id,
        })
    }

    // ---- reports (`reports.rs`) -------------------------------------------------------------

    #[derive(Debug, Deserialize)]
    struct FlowQuery {
        surface: Option<String>,
    }

    /// `GET /reports/flows/{target}`: no token needed.
    async fn report_flow(
        State(world): State<Arc<World>>,
        Path(target): Path<String>,
        Query(query): Query<FlowQuery>,
    ) -> Response {
        answer(world.report_flow(&target, query.surface.as_deref()))
    }

    async fn submit_report(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        answer(world.submit_message_report(&body(&bytes)))
    }

    async fn report_message(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        answer(world.report_message(&body(&bytes)))
    }

    // ---- notes (`profiles.rs`) --------------------------------------------------------------

    async fn notes(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        Json(world.notes()).into_response()
    }

    async fn note(
        State(world): State<Arc<World>>,
        Path(user): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        with_user(&world, &headers, &user, |user| answer(world.note(user)))
    }

    async fn put_note(
        State(world): State<Arc<World>>,
        Path(user): Path<String>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        with_user(&world, &headers, &user, |user| {
            no_content(world.put_note(user, &body(&bytes)))
        })
    }
}

/// A JSON body for the administration routes; an empty one reads as `{}`, anything that is not
/// JSON as `null`, which the handlers refuse.
pub(crate) fn admin_body(bytes: &Bytes) -> Value {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Value::Object(serde_json::Map::new());
    }
    serde_json::from_slice(bytes).unwrap_or(Value::Null)
}

/// The server administration routes (`admin.rs`, `moderation.rs`, `sudo.rs`, the guild
/// invites of `invites.rs`): community settings, roles, channels, members, bans, invites and
/// the routes behind the identity check. Every accepted request is recorded.
#[expect(
    clippy::result_large_err,
    reason = "the handlers' errors are the HTTP responses to send"
)]
mod admin_routes {
    use std::sync::Arc;

    use axum::body::Bytes;
    use axum::extract::{Path, State};
    use axum::http::header::RETRY_AFTER;
    use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, patch, post, put};
    use axum::{Json, Router};
    use fluxer_proto::Snowflake;
    use serde_json::Value;

    use super::{admin_body as body, authorize, error, record, refused};
    use crate::chat::Refused;
    use crate::scenario::World;
    use crate::sudo::SUDO_HEADER;

    pub(super) fn routes() -> Router<Arc<World>> {
        Router::new()
            .route("/api/v1/guilds/{guild}", patch(update_guild))
            .route(
                "/api/v1/guilds/{guild}/roles",
                post(create_role).patch(role_positions),
            )
            .route(
                "/api/v1/guilds/{guild}/roles/{role}",
                patch(update_role).delete(delete_role),
            )
            .route(
                "/api/v1/channels/{channel}/follower-stats",
                get(follower_stats),
            )
            .route(
                "/api/v1/guilds/{guild}/members/{user}/roles/{role}",
                put(add_member_role).delete(remove_member_role),
            )
            .route("/api/v1/guilds/{guild}/bans", get(list_bans))
            .route(
                "/api/v1/guilds/{guild}/bans/{user}",
                put(ban_member).delete(unban_member),
            )
            .route(
                "/api/v1/guilds/{guild}/members-search",
                post(search_members),
            )
            .route("/api/v1/guilds/{guild}/invites", get(guild_invites))
            .route("/api/v1/guilds/{guild}/delete", post(delete_guild))
            .route(
                "/api/v1/guilds/{guild}/transfer-ownership",
                post(transfer_ownership),
            )
    }

    fn answer(result: Result<Value, Refused>) -> Response {
        match result {
            Ok(value) => Json(value).into_response(),
            Err(refusal) => refused(refusal),
        }
    }

    fn no_content(result: Result<(), Refused>) -> Response {
        match result {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            // `ResourceLockedError` carries `Retry-After: 2`.
            Err(refusal) if refusal.status == 423 => {
                let mut response = refused(refusal);
                response
                    .headers_mut()
                    .insert(RETRY_AFTER, HeaderValue::from_static("2"));
                response
            }
            Err(refusal) => refused(refusal),
        }
    }

    /// A successful answer carries the identity check's token.
    fn with_token(mut response: Response, token: Option<String>) -> Response {
        if let Some(value) = token.and_then(|token| HeaderValue::from_str(&token).ok()) {
            response.headers_mut().insert(SUDO_HEADER, value);
        }
        response
    }

    /// The `X-Fluxer-Sudo-Mode-JWT` of a request.
    fn sudo_token(headers: &HeaderMap) -> Option<&str> {
        headers
            .get(SUDO_HEADER)
            .and_then(|value| value.to_str().ok())
    }

    /// An id of the path; anything else answers 404 with `code`.
    #[expect(
        clippy::result_large_err,
        reason = "the error is the HTTP response to send"
    )]
    fn id(raw: &str, code: &str, message: &str) -> Result<Snowflake, Response> {
        raw.parse()
            .map_err(|_| error(StatusCode::NOT_FOUND, code, message))
    }

    #[expect(
        clippy::result_large_err,
        reason = "the error is the HTTP response to send"
    )]
    fn guild_id(raw: &str) -> Result<Snowflake, Response> {
        id(raw, "UNKNOWN_GUILD", "Community wasn't found.")
    }

    #[expect(
        clippy::result_large_err,
        reason = "the error is the HTTP response to send"
    )]
    fn role_id(raw: &str) -> Result<Snowflake, Response> {
        id(raw, "UNKNOWN_ROLE", "Role wasn't found.")
    }

    #[expect(
        clippy::result_large_err,
        reason = "the error is the HTTP response to send"
    )]
    fn user_id(raw: &str) -> Result<Snowflake, Response> {
        id(
            raw,
            "UNKNOWN_MEMBER",
            "Member wasn't found in this community.",
        )
    }

    /// Behind the token, then `act`; the answer is recorded when accepted.
    fn handle(
        world: &World,
        method: &str,
        uri: &Uri,
        headers: &HeaderMap,
        bytes: &Bytes,
        act: impl FnOnce() -> Result<Response, Response>,
    ) -> Response {
        if let Err(response) = authorize(world, headers) {
            return response;
        }
        let response = act().unwrap_or_else(|response| response);
        record(world, method, uri, headers, bytes, response)
    }

    /// `PATCH /guilds/{guild}`: the guild, with the identity check's token when `mfa_level`
    /// changed.
    async fn update_guild(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        uri: Uri,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        handle(&world, "PATCH", &uri, &headers, &bytes, || {
            let guild = guild_id(&guild)?;
            Ok(
                match world.update_guild(guild, &body(&bytes), sudo_token(&headers)) {
                    Ok((value, token)) => with_token(Json(value).into_response(), token),
                    Err(refusal) => refused(refusal),
                },
            )
        })
    }

    /// `POST /guilds/{guild}/roles`.
    async fn create_role(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        uri: Uri,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        handle(&world, "POST", &uri, &headers, &bytes, || {
            Ok(answer(world.create_role(guild_id(&guild)?, &body(&bytes))))
        })
    }

    /// `PATCH /guilds/{guild}/roles`: the reorder.
    async fn role_positions(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        uri: Uri,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        handle(&world, "PATCH", &uri, &headers, &bytes, || {
            Ok(no_content(
                world.update_role_positions(guild_id(&guild)?, &body(&bytes)),
            ))
        })
    }

    /// `PATCH /guilds/{guild}/roles/{role}`.
    async fn update_role(
        State(world): State<Arc<World>>,
        Path((guild, role)): Path<(String, String)>,
        uri: Uri,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        handle(&world, "PATCH", &uri, &headers, &bytes, || {
            let guild = guild_id(&guild)?;
            Ok(answer(world.update_role(
                guild,
                role_id(&role)?,
                &body(&bytes),
            )))
        })
    }

    /// `DELETE /guilds/{guild}/roles/{role}`: 204.
    async fn delete_role(
        State(world): State<Arc<World>>,
        Path((guild, role)): Path<(String, String)>,
        uri: Uri,
        headers: HeaderMap,
    ) -> Response {
        handle(&world, "DELETE", &uri, &headers, &Bytes::new(), || {
            let guild = guild_id(&guild)?;
            Ok(no_content(world.delete_role(guild, role_id(&role)?)))
        })
    }

    /// `PATCH /guilds/{guild}/channels`: the channel reorder, 204.
    pub(super) async fn channel_positions(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        uri: Uri,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        handle(&world, "PATCH", &uri, &headers, &bytes, || {
            Ok(no_content(world.update_channel_positions(
                guild_id(&guild)?,
                &body(&bytes),
            )))
        })
    }

    /// `GET /channels/{channel}/follower-stats`.
    async fn follower_stats(
        State(world): State<Arc<World>>,
        Path(channel): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        match channel.parse::<Snowflake>() {
            Ok(channel) => answer(world.follower_stats(channel)),
            Err(_) => super::unknown_channel(),
        }
    }

    /// `DELETE /guilds/{guild}/members/{user}`: the kick, 204.
    pub(super) async fn kick_member(
        State(world): State<Arc<World>>,
        Path((guild, user)): Path<(String, String)>,
        uri: Uri,
        headers: HeaderMap,
    ) -> Response {
        handle(&world, "DELETE", &uri, &headers, &Bytes::new(), || {
            let guild = guild_id(&guild)?;
            Ok(no_content(world.kick_member(guild, user_id(&user)?)))
        })
    }

    /// `PUT /guilds/{guild}/members/{user}/roles/{role}`: 204.
    async fn add_member_role(
        State(world): State<Arc<World>>,
        Path((guild, user, role)): Path<(String, String, String)>,
        uri: Uri,
        headers: HeaderMap,
    ) -> Response {
        handle(&world, "PUT", &uri, &headers, &Bytes::new(), || {
            let guild = guild_id(&guild)?;
            let user = user_id(&user)?;
            Ok(no_content(world.set_member_role(
                guild,
                user,
                role_id(&role)?,
                true,
            )))
        })
    }

    /// `DELETE /guilds/{guild}/members/{user}/roles/{role}`: 204.
    async fn remove_member_role(
        State(world): State<Arc<World>>,
        Path((guild, user, role)): Path<(String, String, String)>,
        uri: Uri,
        headers: HeaderMap,
    ) -> Response {
        handle(&world, "DELETE", &uri, &headers, &Bytes::new(), || {
            let guild = guild_id(&guild)?;
            let user = user_id(&user)?;
            Ok(no_content(world.set_member_role(
                guild,
                user,
                role_id(&role)?,
                false,
            )))
        })
    }

    /// `GET /guilds/{guild}/bans`.
    async fn list_bans(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        match guild_id(&guild) {
            Ok(guild) => answer(world.list_bans(guild)),
            Err(response) => response,
        }
    }

    /// `PUT /guilds/{guild}/bans/{user}`: 204.
    async fn ban_member(
        State(world): State<Arc<World>>,
        Path((guild, user)): Path<(String, String)>,
        uri: Uri,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        handle(&world, "PUT", &uri, &headers, &bytes, || {
            let guild = guild_id(&guild)?;
            let user = id(&user, "UNKNOWN_USER", "User wasn't found.")?;
            Ok(no_content(world.ban_member(guild, user, &body(&bytes))))
        })
    }

    /// `DELETE /guilds/{guild}/bans/{user}`: 204.
    async fn unban_member(
        State(world): State<Arc<World>>,
        Path((guild, user)): Path<(String, String)>,
        uri: Uri,
        headers: HeaderMap,
    ) -> Response {
        handle(&world, "DELETE", &uri, &headers, &Bytes::new(), || {
            let guild = guild_id(&guild)?;
            let user = id(&user, "UNKNOWN_USER", "User wasn't found.")?;
            Ok(no_content(world.unban_member(guild, user)))
        })
    }

    /// `POST /guilds/{guild}/members-search`.
    async fn search_members(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        uri: Uri,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        handle(&world, "POST", &uri, &headers, &bytes, || {
            Ok(answer(
                world.search_members(guild_id(&guild)?, &body(&bytes)),
            ))
        })
    }

    /// `GET /guilds/{guild}/invites`.
    async fn guild_invites(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        if let Err(response) = authorize(&world, &headers) {
            return response;
        }
        match guild_id(&guild) {
            Ok(guild) => answer(world.guild_invites(guild)),
            Err(response) => response,
        }
    }

    /// `DELETE /invites/{code}`: 204.
    pub(super) async fn delete_invite(
        State(world): State<Arc<World>>,
        Path(code): Path<String>,
        uri: Uri,
        headers: HeaderMap,
    ) -> Response {
        handle(&world, "DELETE", &uri, &headers, &Bytes::new(), || {
            Ok(no_content(world.delete_invite(&code)))
        })
    }

    /// `POST /guilds/{guild}/delete`: 204 with the identity check's token.
    async fn delete_guild(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        uri: Uri,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        handle(&world, "POST", &uri, &headers, &bytes, || {
            let guild = guild_id(&guild)?;
            Ok(
                match world.delete_guild(guild, &body(&bytes), sudo_token(&headers)) {
                    Ok(token) => with_token(StatusCode::NO_CONTENT.into_response(), Some(token)),
                    Err(refusal) => refused(refusal),
                },
            )
        })
    }

    /// `POST /guilds/{guild}/transfer-ownership`: the guild, with the identity check's token.
    async fn transfer_ownership(
        State(world): State<Arc<World>>,
        Path(guild): Path<String>,
        uri: Uri,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        handle(&world, "POST", &uri, &headers, &bytes, || {
            let guild = guild_id(&guild)?;
            Ok(
                match world.transfer_ownership(guild, &body(&bytes), sudo_token(&headers)) {
                    Ok((value, token)) => with_token(Json(value).into_response(), Some(token)),
                    Err(refusal) => refused(refusal),
                },
            )
        })
    }
}

/// The settings, account and data-request routes (Settings plan, Task 6: `settings.rs`,
/// `account.rs`, `data_requests.rs`). Every one is behind the session's token; those that ask
/// for the identity check answer with its token in `X-Fluxer-Sudo-Mode-JWT` where the server
/// hands one out.
#[expect(
    clippy::result_large_err,
    reason = "the error is the HTTP response to send"
)]
mod settings_routes {
    use std::sync::Arc;

    use axum::body::Bytes;
    use axum::extract::{Path, State};
    use axum::http::{HeaderMap, HeaderValue, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::{get, patch, post, put};
    use axum::{Json, Router};
    use fluxer_proto::Snowflake;
    use serde_json::Value;

    use super::{authorize, refused};
    use crate::chat::Refused;
    use crate::scenario::World;
    use crate::sudo::SUDO_HEADER;

    pub(super) fn routes() -> Router<Arc<World>> {
        Router::new()
            .route(
                "/api/v1/users/@me/settings/voice-activity-sharing",
                put(voice_activity_sharing),
            )
            .route("/api/v1/users/@me/password", post(change_password))
            .route(
                "/api/v1/users/@me/recovery-kit",
                get(recovery_kit_status).post(create_recovery_kit),
            )
            .route("/api/v1/auth/sessions", get(sessions))
            .route("/api/v1/auth/sessions/logout", post(logout_sessions))
            .route("/api/v1/users/@me/mfa/totp/enable", post(enable_totp))
            .route("/api/v1/users/@me/mfa/totp/disable", post(disable_totp))
            .route("/api/v1/users/@me/mfa/backup-codes", post(backup_codes))
            .route("/api/v1/users/@me/mfa/webauthn/credentials", get(passkeys))
            .route(
                "/api/v1/users/@me/mfa/webauthn/credentials/{id}",
                patch(rename_passkey).delete(delete_passkey),
            )
            .route("/api/v1/oauth2/@me/authorizations", get(authorizations))
            .route(
                "/api/v1/oauth2/@me/authorizations/revoke",
                post(revoke_authorizations),
            )
            .route("/api/v1/users/@me/disable", post(disable_account))
            .route("/api/v1/users/@me/delete", post(delete_account))
            .route("/api/v1/users/@me/harvest", post(request_harvest))
            .route(
                "/api/v1/users/@me/harvest/filtered",
                post(request_filtered_harvest),
            )
            .route("/api/v1/users/@me/harvest/latest", get(latest_harvest))
            .route("/api/v1/users/@me/harvest/{harvest}", get(harvest))
            .route(
                "/api/v1/users/@me/harvest/{harvest}/download",
                get(harvest_download),
            )
            .route(
                "/api/v1/users/@me/messages/bulk-delete-mine",
                post(bulk_delete_my_messages),
            )
    }

    type Answer = Result<Response, Response>;

    fn done(answer: Answer) -> Response {
        answer.unwrap_or_else(|response| response)
    }

    fn body(bytes: &Bytes) -> Value {
        if bytes.iter().all(u8::is_ascii_whitespace) {
            Value::Object(serde_json::Map::new())
        } else {
            serde_json::from_slice(bytes).unwrap_or(Value::Null)
        }
    }

    fn sudo_token(headers: &HeaderMap) -> Option<&str> {
        headers
            .get(SUDO_HEADER)
            .and_then(|value| value.to_str().ok())
    }

    /// The answer, with the identity check's token when there is one.
    fn with_token(mut response: Response, token: Option<String>) -> Response {
        if let Some(value) = token.and_then(|token| HeaderValue::from_str(&token).ok()) {
            response.headers_mut().insert(SUDO_HEADER, value);
        }
        response
    }

    fn json(result: Result<Value, Refused>) -> Response {
        match result {
            Ok(value) => Json(value).into_response(),
            Err(refusal) => refused(refusal),
        }
    }

    fn json_with_token(result: Result<(Value, String), Refused>) -> Response {
        match result {
            Ok((value, token)) => with_token(Json(value).into_response(), Some(token)),
            Err(refusal) => refused(refusal),
        }
    }

    fn status_with_token(status: StatusCode, result: Result<String, Refused>) -> Response {
        match result {
            Ok(token) => with_token(status.into_response(), Some(token)),
            Err(refusal) => refused(refusal),
        }
    }

    fn harvest_id(raw: &str) -> Result<Snowflake, Response> {
        raw.parse()
            .map_err(|_| refused(Refused::new(404, "UNKNOWN_HARVEST", "Unknown data export.")))
    }

    async fn voice_activity_sharing(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(json(world.set_voice_activity_sharing(&body(&bytes))))
        })())
    }

    async fn change_password(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(json(
                world.change_password(&body(&bytes), sudo_token(&headers)),
            ))
        })())
    }

    async fn recovery_kit_status(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(Json(world.recovery_kit_status()).into_response())
        })())
    }

    async fn create_recovery_kit(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(json_with_token(
                world.create_recovery_kit(&body(&bytes), sudo_token(&headers)),
            ))
        })())
    }

    async fn sessions(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(Json(world.auth_sessions()).into_response())
        })())
    }

    async fn logout_sessions(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(status_with_token(
                StatusCode::NO_CONTENT,
                world.logout_sessions(&body(&bytes), sudo_token(&headers)),
            ))
        })())
    }

    async fn enable_totp(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(json_with_token(
                world.enable_totp(&body(&bytes), sudo_token(&headers)),
            ))
        })())
    }

    async fn disable_totp(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(status_with_token(
                StatusCode::NO_CONTENT,
                world.disable_totp(&body(&bytes), sudo_token(&headers)),
            ))
        })())
    }

    async fn backup_codes(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(json_with_token(
                world.backup_codes(&body(&bytes), sudo_token(&headers)),
            ))
        })())
    }

    async fn passkeys(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(Json(world.passkeys()).into_response())
        })())
    }

    async fn rename_passkey(
        State(world): State<Arc<World>>,
        Path(id): Path<String>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(status_with_token(
                StatusCode::NO_CONTENT,
                world.rename_passkey(&id, &body(&bytes), sudo_token(&headers)),
            ))
        })())
    }

    async fn delete_passkey(
        State(world): State<Arc<World>>,
        Path(id): Path<String>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(status_with_token(
                StatusCode::NO_CONTENT,
                world.delete_passkey(&id, &body(&bytes), sudo_token(&headers)),
            ))
        })())
    }

    async fn authorizations(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(Json(world.authorizations()).into_response())
        })())
    }

    async fn revoke_authorizations(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(match world.revoke_authorizations(&body(&bytes)) {
                Ok(()) => StatusCode::NO_CONTENT.into_response(),
                Err(refusal) => refused(refusal),
            })
        })())
    }

    async fn disable_account(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(
                match world.disable_account(&body(&bytes), sudo_token(&headers)) {
                    Ok(()) => StatusCode::NO_CONTENT.into_response(),
                    Err(refusal) => refused(refusal),
                },
            )
        })())
    }

    async fn delete_account(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            // The fork answers an empty 204.
            Ok(status_with_token(
                StatusCode::NO_CONTENT,
                world.delete_account(&body(&bytes), sudo_token(&headers)),
            ))
        })())
    }

    async fn request_harvest(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(json(world.request_harvest(None)))
        })())
    }

    async fn request_filtered_harvest(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(json(world.request_harvest(Some(&body(&bytes)))))
        })())
    }

    async fn latest_harvest(State(world): State<Arc<World>>, headers: HeaderMap) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(Json(world.latest_harvest()).into_response())
        })())
    }

    async fn harvest(
        State(world): State<Arc<World>>,
        Path(id): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(json(world.harvest(harvest_id(&id)?)))
        })())
    }

    async fn harvest_download(
        State(world): State<Arc<World>>,
        Path(id): Path<String>,
        headers: HeaderMap,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(json(world.harvest_download(harvest_id(&id)?)))
        })())
    }

    async fn bulk_delete_my_messages(
        State(world): State<Arc<World>>,
        headers: HeaderMap,
        bytes: Bytes,
    ) -> Response {
        done((|| {
            authorize(&world, &headers)?;
            Ok(status_with_token(
                StatusCode::ACCEPTED,
                world.bulk_delete_my_messages(&body(&bytes), sudo_token(&headers)),
            ))
        })())
    }
}

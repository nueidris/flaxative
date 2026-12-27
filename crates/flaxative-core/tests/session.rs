//! The session reducer (Foundation plan, Task 8): login, MFA, captcha, session expiry and
//! effect ids, driven only through `App::apply`. Nothing here performs I/O; REST answers are
//! the scrubbed fixtures in `fixtures/rest`.

use std::collections::HashSet;

use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, AuthError, CoreConfig, CoreError, CoreEvent, Effect,
    EffectId, GatewayState, PersistOp, UserAction,
};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, WellKnown};
use fluxer_proto::Snowflake;
use secrecy::{ExposeSecret, SecretString};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const LOGIN_MFA: &str = include_str!("../../../fixtures/rest/login_mfa.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const EXPERIMENT_ASSIGNMENTS: &str =
    include_str!("../../../fixtures/rest/experiment_assignments.json");

const FIXTURE_TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const FIXTURE_TICKET: &str = "fixture-mfa-ticket-0001";
const LOGIN: &str = "charles@example.com";
const PASSWORD: &str = "correct horse";

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn well_known() -> WellKnown {
    serde_json::from_str(WELL_KNOWN).expect("well_known fixture")
}

fn login_ok() -> LoginResponse {
    serde_json::from_str(LOGIN_OK).expect("login_ok fixture")
}

fn login_mfa() -> LoginResponse {
    serde_json::from_str(LOGIN_MFA).expect("login_mfa fixture")
}

fn submit_login() -> CoreEvent {
    CoreEvent::User(UserAction::SubmitLogin {
        login: LOGIN.to_owned(),
        password: SecretString::from(PASSWORD),
    })
}

/// The id and request of the only effect in `effects`, which must be an `Effect::Api`.
fn single_api(effects: &[Effect]) -> (EffectId, &ApiRequest) {
    match effects {
        [Effect::Api { id, req }] => (*id, req),
        other => panic!("expected exactly one Api effect, got {other:?}"),
    }
}

/// Asserts `effects` is `[Persist(SaveToken(fixture token)), ConnectGateway{fixture gateway}]`.
fn assert_saves_token_and_connects(effects: &[Effect]) {
    match effects {
        [
            Effect::Persist(PersistOp::SaveToken(saved)),
            Effect::ConnectGateway { url, token, .. },
        ] => {
            assert_eq!(saved.expose_secret(), FIXTURE_TOKEN);
            assert_eq!(token.expose_secret(), FIXTURE_TOKEN);
            assert_eq!(url.as_str(), "wss://fluxer.forked.io/gateway");
        }
        other => panic!("expected SaveToken then ConnectGateway, got {other:?}"),
    }
}

/// Drives a fresh app through discovery up to the pending `Login` request and returns its id.
fn app_logging_in() -> (App, EffectId) {
    let mut app = new_app();
    app.apply(submit_login());
    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    let (id, _) = single_api(&effects);
    (app, id)
}

fn logged_in_app() -> App {
    let (mut app, _) = app_logging_in();
    app.apply(CoreEvent::Api(ApiResult::Login(login_ok())));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app
}

fn ready_fixture() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready frame");
    serde_json::from_value(frame["d"].clone()).expect("READY fixture payload")
}

fn request_experiment_assignments(app: &mut App, ready: ReadyPayload) -> (EffectId, Snowflake) {
    let owner_id = ready.user.id;
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    let Some((id, req_owner)) = effects.iter().find_map(|effect| match effect {
        Effect::Api {
            id,
            req: ApiRequest::FetchExperimentAssignments { owner_id },
        } => Some((*id, *owner_id)),
        _ => None,
    }) else {
        panic!("READY should ask for experiment assignments: {effects:?}");
    };
    assert_eq!(req_owner, owner_id);
    (id, owner_id)
}

fn assignment_response(enabled: bool) -> fluxer_proto::models::ExperimentAssignmentsResponse {
    let mut value: serde_json::Value = serde_json::from_str(EXPERIMENT_ASSIGNMENTS).expect("fixture");
    value["assignments"]["self_assignable_roles"]["enabled"] = enabled.into();
    serde_json::from_value(value).expect("experiment assignment response")
}

#[test]
fn login_happy_path_emits_discover_login_persist_connect() {
    let mut app = new_app();
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));

    let effects = app.apply(submit_login());
    assert!(matches!(single_api(&effects).1, ApiRequest::Discover));
    assert!(matches!(app.session.auth, Auth::Discovering));

    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    match single_api(&effects).1 {
        ApiRequest::Login { login, password } => {
            assert_eq!(login, LOGIN);
            assert_eq!(password.expose_secret(), PASSWORD);
        }
        other => panic!("expected Login, got {other:?}"),
    }
    assert!(matches!(app.session.auth, Auth::LoggingIn));

    let effects = app.apply(CoreEvent::Api(ApiResult::Login(login_ok())));
    assert_saves_token_and_connects(&effects);
    match &app.session.auth {
        Auth::LoggedIn {
            token,
            user,
            endpoints,
        } => {
            assert_eq!(token.expose_secret(), FIXTURE_TOKEN);
            assert_eq!(user.username, "charles");
            assert_eq!(endpoints.gateway, "wss://fluxer.forked.io/gateway");
        }
        other => panic!("expected LoggedIn, got {other:?}"),
    }
}

#[test]
fn second_login_skips_discovery_once_endpoints_are_known() {
    let mut app = logged_in_app();
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));

    let effects = app.apply(submit_login());
    assert!(matches!(single_api(&effects).1, ApiRequest::Login { .. }));
    assert!(matches!(app.session.auth, Auth::LoggingIn));
}

#[test]
fn set_instance_forgets_endpoints_of_the_previous_instance() {
    let mut app = logged_in_app();
    app.apply(CoreEvent::User(UserAction::Logout));
    let other = Url::parse("https://chat.example.org").expect("instance URL");
    let effects = app.apply(CoreEvent::User(UserAction::SetInstance(other.clone())));
    assert!(effects.is_empty());
    assert_eq!(app.session.instance, other);

    let effects = app.apply(submit_login());
    assert!(matches!(single_api(&effects).1, ApiRequest::Discover));
}

#[test]
fn login_mfa_moves_to_awaiting_totp_then_connects() {
    let (mut app, _) = app_logging_in();

    let effects = app.apply(CoreEvent::Api(ApiResult::Login(login_mfa())));
    assert!(
        effects.is_empty(),
        "nothing to do until the user enters a code: {effects:?}"
    );
    match &app.session.auth {
        Auth::AwaitingTotp { ticket } => assert_eq!(ticket, FIXTURE_TICKET),
        other => panic!("expected AwaitingTotp, got {other:?}"),
    }

    let effects = app.apply(CoreEvent::User(UserAction::SubmitTotp {
        code: "123456".to_owned(),
    }));
    match single_api(&effects).1 {
        ApiRequest::LoginTotp { ticket, code } => {
            assert_eq!(ticket, FIXTURE_TICKET);
            assert_eq!(code, "123456");
        }
        other => panic!("expected LoginTotp, got {other:?}"),
    }

    let LoginResponse::Ok(auth_token) = login_ok() else {
        panic!("login_ok fixture is a session");
    };
    let effects = app.apply(CoreEvent::Api(ApiResult::LoginTotp(auth_token)));
    assert_saves_token_and_connects(&effects);
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
}

#[test]
fn wrong_totp_code_keeps_the_ticket_and_reports_the_error() {
    let (mut app, _) = app_logging_in();
    app.apply(CoreEvent::Api(ApiResult::Login(login_mfa())));
    let effects = app.apply(CoreEvent::User(UserAction::SubmitTotp {
        code: "000000".to_owned(),
    }));
    let (id, _) = single_api(&effects);

    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("INVALID_FORM_BODY".to_owned()),
            message: "Invalid form body".to_owned(),
        },
    });
    assert!(effects.is_empty());
    assert!(matches!(app.session.auth, Auth::AwaitingTotp { .. }));
    assert_eq!(app.session.totp_error, Some(AuthError::InvalidCredentials));
}

#[test]
fn captcha_error_shows_message_and_stays_logged_out() {
    let (mut app, login_id) = app_logging_in();

    let effects = app.apply(CoreEvent::EffectFailed {
        id: login_id,
        error: CoreError::CaptchaRequired { site_key: None },
    });
    assert!(effects.is_empty(), "no retry, no connect: {effects:?}");
    match &app.session.auth {
        Auth::LoggedOut { error } => assert_eq!(error, &Some(AuthError::CaptchaRequired)),
        other => panic!("expected LoggedOut, got {other:?}"),
    }

    // The user can try again; discovery is not repeated.
    let effects = app.apply(submit_login());
    assert!(matches!(single_api(&effects).1, ApiRequest::Login { .. }));
}

#[test]
fn login_failures_map_to_auth_errors() {
    let cases = [
        (CoreError::Unauthorized, AuthError::InvalidCredentials),
        (
            CoreError::Http {
                status: 400,
                code: Some("INVALID_FORM_BODY".to_owned()),
                message: "Invalid form body".to_owned(),
            },
            AuthError::InvalidCredentials,
        ),
        (
            CoreError::IpAuthorizationRequired,
            AuthError::IpAuthorizationRequired,
        ),
        (
            CoreError::Network("connection refused".to_owned()),
            AuthError::Network("connection refused".to_owned()),
        ),
        (
            CoreError::Http {
                status: 503,
                code: None,
                message: "Service Unavailable".to_owned(),
            },
            AuthError::Other("HTTP 503: Service Unavailable".to_owned()),
        ),
    ];
    for (error, expected) in cases {
        let (mut app, id) = app_logging_in();
        let effects = app.apply(CoreEvent::EffectFailed { id, error });
        assert!(effects.is_empty());
        match &app.session.auth {
            Auth::LoggedOut { error } => assert_eq!(error, &Some(expected)),
            other => panic!("expected LoggedOut, got {other:?}"),
        }
    }
}

#[test]
fn discovery_failure_returns_to_logged_out_with_network_error() {
    let mut app = new_app();
    let effects = app.apply(submit_login());
    let (id, _) = single_api(&effects);

    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("dns error".to_owned()),
    });
    match &app.session.auth {
        Auth::LoggedOut { error } => {
            assert_eq!(error, &Some(AuthError::Network("dns error".to_owned())));
        }
        other => panic!("expected LoggedOut, got {other:?}"),
    }
}

#[test]
fn invalid_gateway_url_from_the_instance_is_an_error_not_a_panic() {
    let mut app = new_app();
    app.apply(submit_login());
    let mut discovery = well_known();
    discovery.endpoints.gateway = "not a url".to_owned();
    app.apply(CoreEvent::Api(ApiResult::Discover(discovery)));

    let effects = app.apply(CoreEvent::Api(ApiResult::Login(login_ok())));
    assert!(
        effects.is_empty(),
        "no token saved, no connect: {effects:?}"
    );
    assert!(matches!(
        app.session.auth,
        Auth::LoggedOut {
            error: Some(AuthError::Other(_))
        }
    ));
}

#[test]
fn unauthorized_while_logged_in_logs_out_and_disconnects() {
    let mut app = logged_in_app();

    // Any call can come back 401; the id is not one the session is waiting for.
    let effects = app.apply(CoreEvent::EffectFailed {
        id: EffectId(9_999),
        error: CoreError::Unauthorized,
    });
    assert!(
        matches!(
            effects.as_slice(),
            [
                Effect::DisconnectGateway,
                Effect::Persist(PersistOp::ClearToken)
            ]
        ),
        "got {effects:?}"
    );
    match &app.session.auth {
        Auth::LoggedOut { error } => assert_eq!(error, &Some(AuthError::SessionExpired)),
        other => panic!("expected LoggedOut, got {other:?}"),
    }

    // A second 401 from a request that was already in flight changes nothing.
    let effects = app.apply(CoreEvent::EffectFailed {
        id: EffectId(10_000),
        error: CoreError::Unauthorized,
    });
    assert!(effects.is_empty());
}

#[test]
fn gateway_auth_failed_logs_out_and_disconnects() {
    let mut app = logged_in_app();

    let effects = app.apply(CoreEvent::GatewayState(GatewayState::AuthFailed));
    assert!(
        matches!(
            effects.as_slice(),
            [
                Effect::DisconnectGateway,
                Effect::Persist(PersistOp::ClearToken)
            ]
        ),
        "got {effects:?}"
    );
    assert!(matches!(
        app.session.auth,
        Auth::LoggedOut {
            error: Some(AuthError::SessionExpired)
        }
    ));
    assert_eq!(app.session.gateway, GatewayState::AuthFailed);
}

#[test]
fn other_failures_while_logged_in_do_not_log_out() {
    let mut app = logged_in_app();
    let effects = app.apply(CoreEvent::EffectFailed {
        id: EffectId(9_999),
        error: CoreError::Network("timeout".to_owned()),
    });
    assert!(effects.is_empty());
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
}

#[test]
fn logout_calls_the_api_disconnects_and_clears_the_token() {
    let mut app = logged_in_app();
    let effects = app.apply(CoreEvent::User(UserAction::Logout));
    assert!(
        matches!(
            effects.as_slice(),
            [
                Effect::Api {
                    req: ApiRequest::Logout,
                    ..
                },
                Effect::DisconnectGateway,
                Effect::Persist(PersistOp::ClearToken)
            ]
        ),
        "got {effects:?}"
    );
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
}

#[test]
fn ready_replaces_the_login_user_with_the_private_user() {
    let mut app = logged_in_app();
    // The fixture is the whole gateway frame; `READY`'s payload is its `d`.
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let ready: ReadyPayload =
        serde_json::from_value(frame["d"].clone()).expect("ready fixture payload");
    let expected = ready.user.clone();

    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: ready.session_id.clone(),
    }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));

    match &app.session.auth {
        Auth::LoggedIn { user, .. } => assert_eq!(user, &expected),
        other => panic!("expected LoggedIn, got {other:?}"),
    }
    assert!(app.session.user_settings.is_some());
    assert!(matches!(app.session.gateway, GatewayState::Ready { .. }));
}

#[test]
fn stale_login_answer_after_cancel_is_ignored() {
    let (mut app, _) = app_logging_in();
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));

    let effects = app.apply(CoreEvent::Api(ApiResult::Login(login_ok())));
    assert!(effects.is_empty(), "got {effects:?}");
    assert!(matches!(app.session.auth, Auth::LoggedOut { .. }));
}

#[test]
fn effects_get_unique_ids() {
    let mut app = new_app();
    let mut ids = HashSet::new();
    let mut count = 0;
    let mut record = |effects: Vec<Effect>| {
        for effect in effects {
            if let Effect::Api { id, .. } = effect {
                ids.insert(id);
                count += 1;
            }
        }
    };

    record(app.apply(submit_login()));
    record(app.apply(CoreEvent::Api(ApiResult::Discover(well_known()))));
    record(app.apply(CoreEvent::Api(ApiResult::Login(login_mfa()))));
    record(app.apply(CoreEvent::User(UserAction::SubmitTotp {
        code: "123456".to_owned(),
    })));
    let LoginResponse::Ok(auth_token) = login_ok() else {
        panic!("login_ok fixture is a session");
    };
    record(app.apply(CoreEvent::Api(ApiResult::LoginTotp(auth_token))));
    record(app.apply(CoreEvent::User(UserAction::Logout)));
    record(app.apply(submit_login()));

    assert_eq!(count, 5, "Discover, Login, LoginTotp, Logout, Login");
    assert_eq!(ids.len(), count, "every Api effect has its own id");
}

#[test]
fn self_assignable_admin_gate_uses_assignment_or_guild_feature() {
    let mut app = logged_in_app();
    let ready = ready_fixture();
    let (request_id, owner_id) = request_experiment_assignments(&mut app, ready);
    assert!(!app.session.self_assignable_roles_admin_active(true));

    app.apply(CoreEvent::Api(ApiResult::ExperimentAssignments {
        request_id,
        owner_id,
        response: Box::new(assignment_response(true)),
    }));
    assert!(app.session.self_assignable_roles_admin_active(false));

    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(!app.session.self_assignable_roles_admin_active(true));
}

#[test]
fn self_assignable_gate_ignores_old_account_response_and_fails_closed() {
    let mut app = logged_in_app();
    let ready = ready_fixture();
    let (old_request, old_owner) = request_experiment_assignments(&mut app, ready.clone());

    let mut next_account_ready = ready.clone();
    next_account_ready.user.id = Snowflake(old_owner.0 + 100);
    let (new_request, new_owner) = request_experiment_assignments(&mut app, next_account_ready);
    assert_ne!(old_request, new_request);
    assert_ne!(old_owner, new_owner);

    app.apply(CoreEvent::EffectFailed {
        id: old_request,
        error: CoreError::Unauthorized,
    });
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    assert_eq!(app.session.user().map(|user| user.id), Some(new_owner));

    app.apply(CoreEvent::Api(ApiResult::ExperimentAssignments {
        request_id: old_request,
        owner_id: old_owner,
        response: Box::new(assignment_response(true)),
    }));
    assert!(!app.session.self_assignable_roles_admin_active(true));

    app.apply(CoreEvent::Api(ApiResult::ExperimentAssignments {
        request_id: new_request,
        owner_id: new_owner,
        response: Box::new(assignment_response(false)),
    }));
    assert!(!app.session.self_assignable_roles_admin_active(false));
    assert!(app.session.self_assignable_roles_admin_active(true));

    let mut disabled_ready = ready;
    disabled_ready.user.id = Snowflake(new_owner.0 + 100);
    let (disabled_request, disabled_owner) = request_experiment_assignments(&mut app, disabled_ready);
    let mut disabled = assignment_response(false);
    disabled.assignments.self_assignable_roles.as_mut().expect("assignment").experiment_enabled = false;
    app.apply(CoreEvent::Api(ApiResult::ExperimentAssignments {
        request_id: disabled_request,
        owner_id: disabled_owner,
        response: Box::new(disabled),
    }));
    assert!(!app.session.self_assignable_roles_admin_active(true));
}

#[test]
fn failed_experiment_fetch_does_not_enable_feature_guilds() {
    let mut app = logged_in_app();
    let ready = ready_fixture();
    let (request_id, _) = request_experiment_assignments(&mut app, ready);
    app.apply(CoreEvent::EffectFailed {
        id: request_id,
        error: CoreError::Http {
            status: 503,
            code: None,
            message: "offline fixture".to_owned(),
        },
    });
    assert!(!app.session.self_assignable_roles_admin_active(true));
}

#[test]
fn missing_experiment_assignment_stays_closed_even_for_feature_guilds() {
    let mut app = logged_in_app();
    let ready = ready_fixture();
    let (request_id, owner_id) = request_experiment_assignments(&mut app, ready);
    let mut missing = assignment_response(false);
    missing.assignments.self_assignable_roles = None;
    app.apply(CoreEvent::Api(ApiResult::ExperimentAssignments {
        request_id,
        owner_id,
        response: Box::new(missing),
    }));
    assert!(!app.session.self_assignable_roles_admin_active(true));
}

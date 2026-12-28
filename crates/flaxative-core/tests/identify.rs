//! Identifier-first sign-in (official fluxer #4950), driven only through `App::apply` and
//! `Client::apply`: the capability gate, the password and the code path, a new account, every
//! refusal, the ticket's and the resend's clocks, answers that are late or for another attempt,
//! and the second factor.

use std::time::Duration;

use flaxative_core::browser_signin::BrowserAction;
use flaxative_core::identify::{RESEND_WAIT_MAX, TICKET_LIFETIME};
use flaxative_core::{
    AccountKey, AccountsStored, ApiRequest, ApiResult, App, Auth, AuthError, Client, ClientAction,
    ClientEvent, ClientLoad, CoreConfig, CoreError, CoreEvent, Effect, EffectId, IdentifyAction,
    IdentifyError, IdentifyStep, LocalSettings, PersistOp, TimerId, UserAction,
};
use fluxer_proto::errors::ApiFieldError;
use fluxer_proto::{
    EmailCodePurpose, EmailCodeSendResponse, IdentifiedRegistrationMode, IdentifyResponse,
    Timestamp, WellKnown,
};
use secrecy::{ExposeSecret, SecretString};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const PASSWORD_ACCOUNT: &str =
    include_str!("../../../fixtures/rest/identify_existing_password.json");
const CODE_ACCOUNT: &str = include_str!("../../../fixtures/rest/identify_existing_code.json");
const NEW_ACCOUNT: &str = include_str!("../../../fixtures/rest/identify_new.json");
const CODE_SENT: &str = include_str!("../../../fixtures/rest/email_code_sent.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const LOGIN_TOTP: &str = include_str!("../../../fixtures/rest/login_mfa.json");
const LOGIN_PASSKEY: &str = include_str!("../../../fixtures/rest/login_mfa_passkey.json");
const PENDING: &str = include_str!("../../../fixtures/rest/register_pending.json");
const SESSION: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const EMAIL: &str = "ada@example.com";
const CODE: &str = "123456";
/// 2026-12-27T12:00:00Z, a minute before `email_code_sent.json` allows a new code.
const NOW: i64 = 1_798_372_800_000;

fn instance() -> Url {
    Url::parse("https://chat.example/").expect("instance URL")
}

/// The discovery document of an instance without the capability.
fn legacy() -> WellKnown {
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", "wss://chat.example")
        .replace("https://fluxer.forked.io", "https://chat.example");
    serde_json::from_str(&text).expect("well_known")
}

/// One that asks for the login first and emails codes.
fn capable() -> WellKnown {
    let mut doc = legacy();
    doc.features["identifier_first"] = true.into();
    doc.features["email_codes"] = true.into();
    doc
}

fn act(action: IdentifyAction) -> CoreEvent {
    CoreEvent::User(UserAction::Identify(action))
}

fn start(login: &str) -> CoreEvent {
    start_on(login, &instance())
}

fn start_on(login: &str, expected_instance: &Url) -> CoreEvent {
    act(IdentifyAction::Start {
        login: login.to_owned(),
        expected_instance: expected_instance.clone(),
    })
}

/// The code typed for an account called `name`, the terms accepted.
fn submit(code: &str, name: Option<&str>) -> CoreEvent {
    submit_consenting(code, name, true)
}

fn submit_consenting(code: &str, name: Option<&str>, consent: bool) -> CoreEvent {
    act(IdentifyAction::SubmitCode {
        code: SecretString::from(code),
        global_name: name.map(str::to_owned),
        consent,
    })
}

fn password() -> CoreEvent {
    CoreEvent::User(UserAction::SubmitLogin {
        login: EMAIL.to_owned(),
        password: SecretString::from("correct horse"),
    })
}

fn identified(serial: u64, fixture: &str) -> CoreEvent {
    identified_as(serial, serde_json::from_str(fixture).expect("identify"))
}

fn identified_as(serial: u64, answer: IdentifyResponse) -> CoreEvent {
    CoreEvent::Api(ApiResult::Identified { serial, answer })
}

fn sent(serial: u64, purpose: EmailCodePurpose) -> CoreEvent {
    let mut answer: EmailCodeSendResponse = serde_json::from_str(CODE_SENT).expect("code sent");
    answer.purpose = purpose;
    CoreEvent::Api(ApiResult::SignInCodeSent { serial, answer })
}

fn verified(serial: u64, fixture: &str) -> CoreEvent {
    CoreEvent::Api(ApiResult::SignInCodeVerified {
        serial,
        answer: Box::new(serde_json::from_str(fixture).expect("verify")),
    })
}

fn http(status: u16, code: Option<&str>) -> CoreError {
    CoreError::Http {
        status,
        code: code.map(str::to_owned),
        message: "The server's words.".to_owned(),
    }
}

fn apis(effects: &[Effect]) -> Vec<(EffectId, &ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req)),
            _ => None,
        })
        .collect()
}

fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn timer_of(effects: &[Effect], wait: Duration) -> TimerId {
    timers(effects)
        .into_iter()
        .find(|(_, after)| *after == wait)
        .unwrap_or_else(|| panic!("no timer of {wait:?}: {effects:?}"))
        .0
}

fn saves_token(effects: &[Effect]) -> bool {
    effects.iter().any(|effect| {
        matches!(effect, Effect::Persist(PersistOp::SaveToken(token)) if token.expose_secret() == SESSION)
    })
}

fn error_of(app: &App) -> Option<&AuthError> {
    match &app.session.auth {
        Auth::LoggedOut { error } => error.as_ref(),
        _ => None,
    }
}

fn failed_with(app: &App, error: IdentifyError) -> bool {
    error_of(app) == Some(&AuthError::Identify(error))
}

fn at(app: &mut App, millis: i64) {
    std::sync::Arc::make_mut(&mut app.machine).clock = flaxative_core::notif_settings::Clock::Fixed(
        Timestamp::from_unix_millis(millis).expect("an instant"),
    );
}

/// The id and serial of the only request, an identify one.
fn identify_request(effects: &[Effect]) -> (EffectId, u64) {
    let [(id, ApiRequest::Identify { serial, .. })] = apis(effects)[..] else {
        panic!("expected one identify request, got {effects:?}");
    };
    (id, *serial)
}

fn send_request(effects: &[Effect], wanted: &str) -> (EffectId, u64) {
    let [(id, ApiRequest::SendSignInCode { serial, ticket })] = apis(effects)[..] else {
        panic!("expected one code request, got {effects:?}");
    };
    assert_eq!(ticket.expose_secret(), wanted);
    (id, *serial)
}

fn verify_request(effects: &[Effect]) -> (EffectId, u64) {
    let [(id, ApiRequest::VerifySignInCode { serial, code, .. })] = apis(effects)[..] else {
        panic!("expected one check, got {effects:?}");
    };
    assert_eq!(code.expose_secret(), CODE);
    (id, *serial)
}

/// A store on an instance described by `doc`, "Continue" pressed: the identify request's id and
/// serial.
fn identifying(doc: WellKnown) -> (App, EffectId, u64) {
    let mut app = App::new(CoreConfig::new(instance()));
    at(&mut app, NOW);
    let effects = app.apply(start(EMAIL));
    assert!(matches!(apis(&effects)[..], [(_, ApiRequest::Discover)]));
    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(doc)));
    let (id, serial) = identify_request(&effects);
    assert!(matches!(app.session.auth, Auth::Identifying));
    (app, id, serial)
}

/// A store whose sign-in code was emailed.
struct CodeStep {
    app: App,
    ticket_timer: TimerId,
    resend_timer: TimerId,
}

fn code_step() -> CodeStep {
    let (mut app, _, serial) = identifying(capable());
    let effects = app.apply(identified(serial, CODE_ACCOUNT));
    let ticket_timer = timer_of(&effects, TICKET_LIFETIME);
    let (_, serial) = send_request(&effects, "fixture-identify-ticket-0002");
    let effects = app.apply(sent(serial, EmailCodePurpose::SignIn));
    let resend_timer = timer_of(&effects, Duration::from_secs(60));
    assert_eq!(
        app.session.identify.step,
        IdentifyStep::Code {
            purpose: EmailCodePurpose::SignIn
        }
    );
    CodeStep {
        app,
        ticket_timer,
        resend_timer,
    }
}

/// A store asked to confirm a new account.
fn new_account_step() -> App {
    let (mut app, _, serial) = identifying(capable());
    let effects = app.apply(identified(serial, NEW_ACCOUNT));
    assert!(apis(&effects).is_empty(), "nothing is emailed unasked");
    assert_eq!(
        app.session.identify.step,
        IdentifyStep::NewAccount { approval: false }
    );
    app
}

fn sign_up_code_step() -> App {
    let mut app = new_account_step();
    let effects = app.apply(act(IdentifyAction::SendCode));
    let (_, serial) = send_request(&effects, "fixture-identify-ticket-0003");
    app.apply(sent(serial, EmailCodePurpose::SignUp));
    app
}

// --- The capability ---------------------------------------------------------------------------

#[test]
fn an_instance_without_the_capability_is_never_asked() {
    for doc in [legacy(), {
        let mut doc = legacy();
        doc.features["identifier_first"] = "yes".into();
        doc
    }] {
        let mut app = App::new(CoreConfig::new(instance()));
        app.apply(start(EMAIL));
        let effects = app.apply(CoreEvent::Api(ApiResult::Discover(doc)));
        assert!(apis(&effects).is_empty(), "{effects:?}");
        assert!(!app.session.identifier_first);
        assert!(failed_with(&app, IdentifyError::NotOffered));
        // Nor when it is known already; the password login goes as it always did.
        assert!(apis(&app.apply(start(EMAIL))).is_empty());
        let effects = app.apply(password());
        assert!(matches!(
            apis(&effects)[..],
            [(_, ApiRequest::Login { .. })]
        ));
        assert_eq!(app.session.identify.step, IdentifyStep::Entry);
    }
}

#[test]
fn a_capable_instance_that_lacks_the_route_falls_back_to_the_password() {
    let (mut app, id, _) = identifying(capable());
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http(404, Some("NOT_FOUND")),
    });
    assert!(failed_with(&app, IdentifyError::NotOffered));
    assert!(!app.session.identifier_first);
    let effects = app.apply(password());
    assert!(matches!(
        apis(&effects)[..],
        [(_, ApiRequest::Login { .. })]
    ));
}

#[test]
fn the_login_goes_as_an_address_or_as_a_username() {
    for (identity, email, login) in [
        ("email", Some(EMAIL), None),
        ("username", None, Some(EMAIL)),
    ] {
        let mut doc = capable();
        doc.features["account_identity"] = identity.into();
        let mut app = App::new(CoreConfig::new(instance()));
        app.apply(start(&format!("  {EMAIL} ")));
        let effects = app.apply(CoreEvent::Api(ApiResult::Discover(doc)));
        let [(_, ApiRequest::Identify { request, .. })] = apis(&effects)[..] else {
            panic!("expected an identify request, got {effects:?}");
        };
        assert_eq!(request.email.as_deref(), email);
        assert_eq!(request.login.as_deref(), login);
    }
    // An empty login asks nothing.
    let mut app = App::new(CoreConfig::new(instance()));
    assert!(app.apply(start("  ")).is_empty());
}

// --- An existing account ----------------------------------------------------------------------

#[test]
fn a_password_account_signs_in_as_before() {
    let (mut app, _, serial) = identifying(capable());
    let effects = app.apply(identified(serial, PASSWORD_ACCOUNT));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(app.session.identify.step, IdentifyStep::Password);
    assert_eq!(app.session.identify.login, EMAIL);
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));

    let effects = app.apply(password());
    let [(id, ApiRequest::Login { login, .. })] = apis(&effects)[..] else {
        panic!("expected a login, got {effects:?}");
    };
    assert_eq!(login, EMAIL);
    // A refused password is typed again on the same step.
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Unauthorized,
    });
    assert!(error_of(&app).is_some());
    assert_eq!(app.session.identify.step, IdentifyStep::Password);
    app.apply(password());
    let effects = app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok"),
    )));
    assert!(saves_token(&effects));
    assert_eq!(app.session.identify.step, IdentifyStep::Entry);
}

#[test]
fn the_password_can_be_chosen_without_asking_the_instance() {
    let CodeStep { mut app, .. } = code_step();
    let effects = app.apply(act(IdentifyAction::UsePassword {
        login: EMAIL.to_owned(),
    }));
    assert!(effects.is_empty());
    assert_eq!(app.session.identify.step, IdentifyStep::Password);
    assert_eq!(app.session.identify.login, EMAIL);
    // The ticket is gone: no code can be checked any more.
    assert!(app.apply(submit(CODE, None)).is_empty());
}

#[test]
fn a_code_account_gets_a_code_and_signs_in_with_it() {
    let CodeStep { mut app, .. } = code_step();
    let effects = app.apply(submit(" 123-456 ", Some("ignored")));
    let [
        (
            _,
            ApiRequest::VerifySignInCode {
                serial,
                ticket,
                code,
                consent,
                global_name,
            },
        ),
    ] = apis(&effects)[..]
    else {
        panic!("expected one check, got {effects:?}");
    };
    assert_eq!(ticket.expose_secret(), "fixture-identify-ticket-0002");
    assert_eq!(code.expose_secret(), CODE);
    // A sign-in consents to nothing and names nobody.
    assert_eq!((*consent, global_name.as_deref()), (None, None));
    let serial = *serial;
    let effects = app.apply(verified(serial, LOGIN_OK));
    assert!(saves_token(&effects), "{effects:?}");
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::ConnectGateway { .. }))
    );
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    assert_eq!(app.session.identify.step, IdentifyStep::Entry);
}

#[test]
fn a_complete_code_arriving_twice_is_checked_once() {
    let CodeStep { mut app, .. } = code_step();
    assert!(app.apply(submit("12345", None)).is_empty(), "incomplete");
    let (_, serial) = verify_request(&app.apply(submit(CODE, None)));
    // Typed, pasted, or completed again while it is checked.
    assert!(app.apply(submit(CODE, None)).is_empty());
    assert!(app.apply(submit("123 456", None)).is_empty());
    assert!(app.apply(act(IdentifyAction::SendCode)).is_empty());
    assert!(saves_token(&app.apply(verified(serial, LOGIN_OK))));
    // The same answer again changes nothing.
    assert!(!saves_token(&app.apply(verified(serial, LOGIN_OK))));
}

#[test]
fn a_wrong_or_expired_code_keeps_the_step() {
    for (code, error) in [
        ("INVALID_SIGN_IN_CODE", IdentifyError::WrongCode),
        ("SIGN_IN_CODE_EXPIRED", IdentifyError::CodeExpired),
    ] {
        let CodeStep { mut app, .. } = code_step();
        let (id, _) = verify_request(&app.apply(submit(CODE, None)));
        app.apply(CoreEvent::EffectFailed {
            id,
            error: http(400, Some(code)),
        });
        assert!(failed_with(&app, error), "{:?}", app.session.auth);
        assert!(matches!(
            app.session.identify.step,
            IdentifyStep::Code { .. }
        ));
        // Another try is possible, with the same ticket.
        let (_, serial) = verify_request(&app.apply(submit(CODE, None)));
        assert!(saves_token(&app.apply(verified(serial, LOGIN_OK))));
    }
}

#[test]
fn a_refusal_that_names_the_code_field_is_a_wrong_code() {
    let CodeStep { mut app, .. } = code_step();
    let (_, serial) = verify_request(&app.apply(submit(CODE, None)));
    let refused = |serial| {
        CoreEvent::Api(ApiResult::IdentifyRefused {
            serial,
            fields: vec![ApiFieldError {
                path: "code".to_owned(),
                code: None,
                message: "Invalid.".to_owned(),
            }],
        })
    };
    // An earlier request's refusal is not this one's.
    app.apply(refused(serial - 1));
    assert!(matches!(app.session.auth, Auth::Identifying));
    app.apply(refused(serial));
    assert!(failed_with(&app, IdentifyError::WrongCode));
}

#[test]
fn an_account_that_needs_a_password_after_all_is_asked_for_it() {
    let CodeStep { mut app, .. } = code_step();
    let (id, _) = verify_request(&app.apply(submit(CODE, None)));
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http(400, Some("PASSWORD_SIGN_IN_REQUIRED")),
    });
    assert_eq!(app.session.identify.step, IdentifyStep::Password);
    assert_eq!(app.session.identify.login, EMAIL);
}

// --- The clocks -------------------------------------------------------------------------------

#[test]
fn an_expired_ticket_asks_for_the_login_again() {
    // The client's own clock.
    let CodeStep {
        mut app,
        ticket_timer,
        ..
    } = code_step();
    app.apply(CoreEvent::Timer(ticket_timer));
    assert!(failed_with(&app, IdentifyError::Expired));
    assert_eq!(app.session.identify.step, IdentifyStep::Entry);
    assert!(app.apply(submit(CODE, None)).is_empty());

    // The server's word.
    let CodeStep { mut app, .. } = code_step();
    let (id, _) = verify_request(&app.apply(submit(CODE, None)));
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http(400, Some("UNKNOWN_SIGN_IN_TICKET")),
    });
    assert!(failed_with(&app, IdentifyError::Expired));
    assert_eq!(app.session.identify.step, IdentifyStep::Entry);
}

#[test]
fn the_ticket_timer_does_not_interrupt_a_check_nor_a_session() {
    let CodeStep {
        mut app,
        ticket_timer,
        ..
    } = code_step();
    let (_, serial) = verify_request(&app.apply(submit(CODE, None)));
    app.apply(CoreEvent::Timer(ticket_timer));
    assert!(matches!(app.session.auth, Auth::Identifying));
    assert!(saves_token(&app.apply(verified(serial, LOGIN_OK))));
    app.apply(CoreEvent::Timer(ticket_timer));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
}

#[test]
fn a_new_code_waits_for_the_cooldown() {
    let CodeStep {
        mut app,
        resend_timer,
        ..
    } = code_step();
    assert!(!app.session.identify.can_resend());
    assert!(app.apply(act(IdentifyAction::SendCode)).is_empty());
    app.apply(CoreEvent::Timer(resend_timer));
    assert!(app.session.identify.can_resend());
    let effects = app.apply(act(IdentifyAction::SendCode));
    let (id, _) = send_request(&effects, "fixture-identify-ticket-0002");
    // Too soon for the server: held back as long as it says, within the client's bound.
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::RateLimited {
            retry_after: Duration::from_secs(86_400),
        },
    });
    assert!(failed_with(&app, IdentifyError::Cooldown));
    assert!(!app.session.identify.can_resend());
    let timer = timer_of(&effects, RESEND_WAIT_MAX);
    // The code emailed before may still be typed.
    verify_request(&app.clone().apply(submit(CODE, None)));
    app.apply(CoreEvent::Timer(timer));
    assert!(app.session.identify.can_resend());
}

// --- Cancelled and late -----------------------------------------------------------------------

#[test]
fn going_back_drops_the_answer_on_its_way() {
    for cancel in [
        act(IdentifyAction::Back),
        CoreEvent::User(UserAction::Logout),
    ] {
        let (mut app, id, serial) = identifying(capable());
        app.apply(cancel);
        assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
        assert!(app.apply(identified(serial, CODE_ACCOUNT)).is_empty());
        assert_eq!(app.session.identify.step, IdentifyStep::Entry);
        // A new attempt does not take the old one's answer or failure.
        let (_, second) = identify_request(&app.apply(start("bob@example.com")));
        assert_ne!(serial, second);
        assert!(app.apply(identified(serial, CODE_ACCOUNT)).is_empty());
        app.apply(CoreEvent::EffectFailed {
            id,
            error: http(404, None),
        });
        assert!(matches!(app.session.auth, Auth::Identifying));
        assert!(app.session.identifier_first);
    }
}

#[test]
fn a_check_cancelled_midway_signs_nobody_in() {
    let CodeStep { mut app, .. } = code_step();
    let (_, serial) = verify_request(&app.apply(submit(CODE, None)));
    app.apply(act(IdentifyAction::Back));
    let effects = app.apply(verified(serial, LOGIN_OK));
    assert!(!saves_token(&effects));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
}

#[test]
fn another_instance_drops_the_ticket_and_the_capability() {
    let CodeStep { mut app, .. } = code_step();
    app.apply(CoreEvent::User(UserAction::SetInstance(
        Url::parse("https://other.example/").expect("a URL"),
    )));
    assert_eq!(app.session.identify.step, IdentifyStep::Entry);
    assert!(!app.session.identifier_first);
    assert!(app.apply(submit(CODE, None)).is_empty());
    assert!(app.apply(act(IdentifyAction::SendCode)).is_empty());
}

// --- Discovery belongs to its request and its instance ----------------------------------------

fn other_instance() -> Url {
    Url::parse("https://other.example/").expect("instance URL")
}

/// `doc` as the other instance serves it.
fn on_other(doc: &WellKnown) -> WellKnown {
    let text = serde_json::to_string(doc)
        .expect("well_known")
        .replace("//chat.example", "//other.example");
    serde_json::from_str(&text).expect("well_known")
}

fn discovered(id: EffectId, instance: Url, doc: WellKnown) -> CoreEvent {
    CoreEvent::Api(ApiResult::Discovered {
        id,
        instance,
        answer: Box::new(doc),
    })
}

fn discover_request(effects: &[Effect]) -> EffectId {
    let [(id, ApiRequest::Discover)] = apis(effects)[..] else {
        panic!("expected one discovery, got {effects:?}");
    };
    id
}

fn gateway_host(effects: &[Effect]) -> Option<String> {
    effects.iter().find_map(|effect| match effect {
        Effect::ConnectGateway { url, .. } => url.host_str().map(str::to_owned),
        _ => None,
    })
}

/// A store that asked `instance()` with `first`, was cancelled, and now asks
/// `other_instance()` with `second`: both discoveries' ids.
fn switched_while_discovering(first: CoreEvent, second: CoreEvent) -> (App, EffectId, EffectId) {
    let mut app = App::new(CoreConfig::new(instance()));
    at(&mut app, NOW);
    let old = discover_request(&app.apply(first));
    app.apply(CoreEvent::User(UserAction::Logout));
    app.apply(CoreEvent::User(UserAction::SetInstance(other_instance())));
    let new = discover_request(&app.apply(second));
    assert_ne!(old, new);
    (app, old, new)
}

fn nothing_learned(app: &App) {
    assert!(matches!(app.session.auth, Auth::Discovering));
    assert!(app.session.endpoints.is_none());
    assert!(!app.session.identifier_first);
}

#[test]
fn identifier_start_drops_if_an_independent_instance_change_interleaves() {
    let mut app = App::new(CoreConfig::new(instance()));
    let selected = other_instance();
    let third = Url::parse("https://third.example/").expect("third instance");
    app.apply(CoreEvent::User(UserAction::SetInstance(selected.clone())));
    app.apply(CoreEvent::User(UserAction::SetInstance(third.clone())));
    assert!(app.apply(start_on(EMAIL, &selected)).is_empty());
    assert_eq!(app.session.instance, third);
    assert!(matches!(app.session.auth, Auth::LoggedOut { .. }));
    assert!(!app.session.request_in_flight());
    assert!(app.session.identify.login.is_empty());

    app.apply(CoreEvent::User(UserAction::SetInstance(selected.clone())));
    let id = discover_request(&app.apply(start_on(EMAIL, &selected)));
    let effects = app.apply(discovered(id, selected.clone(), on_other(&capable())));
    let [(
        _,
        ApiRequest::Identify {
            expected_instance,
            request,
            ..
        },
    )] = apis(&effects)[..]
    else {
        panic!("expected a single bound identify request");
    };
    assert_eq!(expected_instance, &selected);
    assert_eq!(request.email.as_deref(), Some(EMAIL));
}

#[test]
fn an_identifier_start_never_uses_invalid_or_unnamed_targets() {
    for text in [
        "https://user:password@example.invalid/",
        "https://chat.example/?q=bad",
        "https://chat.example/#bad",
        "ftp://chat.example/",
        flaxative_core::NO_INSTANCE,
    ] {
        let target = Url::parse(text).expect("fixture URL");
        let mut app = App::new(CoreConfig::new(target.clone()));
        assert!(app.apply(start_on(EMAIL, &target)).is_empty());
        assert!(!app.session.request_in_flight());
    }
}

#[test]
fn a_discovery_of_the_instance_before_is_not_the_new_ones() {
    let (mut app, old, new) = switched_while_discovering(
        start(EMAIL),
        start_on("bob@example.com", &other_instance()),
    );
    for stale in [
        discovered(old, instance(), capable()),
        // The right request with another instance's document, and the reverse.
        discovered(new, instance(), capable()),
        discovered(old, other_instance(), on_other(&capable())),
        CoreEvent::Api(ApiResult::Discover(capable())),
    ] {
        let effects = app.apply(stale);
        assert!(effects.is_empty(), "{effects:?}");
        nothing_learned(&app);
    }
    // Nor does its failure end the one on its way.
    app.apply(CoreEvent::EffectFailed {
        id: old,
        error: CoreError::Unauthorized,
    });
    nothing_learned(&app);

    let effects = app.apply(discovered(new, other_instance(), on_other(&capable())));
    let [(
        _,
        ApiRequest::Identify {
            serial,
            expected_instance,
            request,
        },
    )] = apis(&effects)[..]
    else {
        panic!("expected one identify request, got {effects:?}");
    };
    assert_eq!(expected_instance, &other_instance());
    assert_eq!(request.email.as_deref(), Some("bob@example.com"));
    let effects = app.apply(identified(*serial, CODE_ACCOUNT));
    let (_, serial) = send_request(&effects, "fixture-identify-ticket-0002");
    app.apply(sent(serial, EmailCodePurpose::SignIn));
    let (_, serial) = verify_request(&app.apply(submit(CODE, None)));
    let effects = app.apply(verified(serial, LOGIN_OK));
    assert!(saves_token(&effects));
    assert_eq!(gateway_host(&effects).as_deref(), Some("other.example"));
    assert_eq!(app.session.instance, other_instance());
}

#[test]
fn a_password_login_waits_for_its_own_instances_discovery() {
    let (mut app, old, new) = switched_while_discovering(password(), password());
    let effects = app.apply(discovered(old, instance(), legacy()));
    assert!(effects.is_empty(), "{effects:?}");
    nothing_learned(&app);

    let effects = app.apply(discovered(new, other_instance(), on_other(&legacy())));
    assert!(matches!(
        apis(&effects)[..],
        [(_, ApiRequest::Login { .. })]
    ));
    // Late again, now that nothing is being discovered.
    assert!(app.apply(discovered(old, instance(), capable())).is_empty());
    assert!(!app.session.identifier_first);
    let effects = app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok"),
    )));
    assert!(saves_token(&effects));
    assert_eq!(gateway_host(&effects).as_deref(), Some("other.example"));
}

#[test]
fn a_retry_on_the_same_instance_takes_only_its_own_discovery() {
    let mut app = App::new(CoreConfig::new(instance()));
    let old = discover_request(&app.apply(start(EMAIL)));
    app.apply(act(IdentifyAction::Back));
    let new = discover_request(&app.apply(start(EMAIL)));
    assert_ne!(old, new);
    assert!(app.apply(discovered(old, instance(), capable())).is_empty());
    nothing_learned(&app);
    identify_request(&app.apply(discovered(new, instance(), capable())));
    // Answered twice, it asks once.
    assert!(app.apply(discovered(new, instance(), capable())).is_empty());
}

#[test]
fn a_refusal_from_before_the_login_does_not_end_the_session() {
    let (mut app, old, new) = switched_while_discovering(start(EMAIL), password());
    app.apply(discovered(new, other_instance(), on_other(&legacy())));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok"),
    )));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let refused = |id| CoreEvent::EffectFailed {
        id,
        error: CoreError::Unauthorized,
    };
    let clears = |effects: &[Effect]| {
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Persist(PersistOp::ClearToken)))
    };
    for id in [old, new] {
        assert!(!clears(&app.apply(refused(id))));
        assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    }
    // One of the session's own requests still ends it.
    assert!(clears(&app.apply(refused(EffectId(u64::MAX)))));
    assert_eq!(error_of(&app), Some(&AuthError::SessionExpired));
}

// --- A password login belongs to its request --------------------------------------------------

const TICKET: &str = "fixture-mfa-ticket-0001";
const LATE_TICKET: &str = "fixture-mfa-ticket-late";

/// `fixture` as the cancelled attempt gets it: another session, another ticket.
fn late(fixture: &str) -> String {
    fixture
        .replace(SESSION, "flx_FIXTUREfixtureFIXTUREfixtureLATE000")
        .replace(TICKET, LATE_TICKET)
}

fn login_answered(id: EffectId, instance: Url, fixture: &str) -> CoreEvent {
    CoreEvent::Api(ApiResult::LoginAnswered {
        id,
        instance,
        answer: Box::new(serde_json::from_str(fixture).expect("a login answer")),
    })
}

fn code_answered(id: EffectId, instance: Url, fixture: &str) -> CoreEvent {
    CoreEvent::Api(ApiResult::LoginTotpAnswered {
        id,
        instance,
        answer: Box::new(serde_json::from_str(fixture).expect("a session")),
    })
}

fn unnamed_login(fixture: &str) -> CoreEvent {
    CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(fixture).expect("a login answer"),
    ))
}

fn failed(id: EffectId, error: CoreError) -> CoreEvent {
    CoreEvent::EffectFailed { id, error }
}

fn totp() -> CoreEvent {
    CoreEvent::User(UserAction::SubmitTotp {
        code: "654321".to_owned(),
    })
}

fn login_request(effects: &[Effect]) -> EffectId {
    let [(id, ApiRequest::Login { .. })] = apis(effects)[..] else {
        panic!("expected one login, got {effects:?}");
    };
    id
}

fn code_request(effects: &[Effect], wanted: &str) -> EffectId {
    let [(id, ApiRequest::LoginTotp { ticket, .. })] = apis(effects)[..] else {
        panic!("expected one second factor, got {effects:?}");
    };
    assert_eq!(ticket, wanted);
    id
}

/// Applies an answer that must send, save and connect nothing.
fn drop_answer(app: &mut App, event: CoreEvent) {
    let effects = app.apply(event);
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::Api { .. }
                | Effect::Persist(_)
                | Effect::ConnectGateway { .. }
                | Effect::DisconnectGateway
        )),
        "{effects:?}"
    );
}

fn signed_in_as(app: &App, session: &str) -> bool {
    matches!(app.session.auth, Auth::LoggedIn { .. })
        && app
            .session
            .token()
            .is_some_and(|token| token.expose_secret() == session)
}

fn awaits_code_for(app: &App, wanted: &str) -> bool {
    matches!(&app.session.auth, Auth::AwaitingTotp { ticket } if ticket == wanted)
}

/// A store whose password login is on its way: after "Continue" on an instance that asks for the
/// login first, or at once on one that does not.
fn logging_in(identifier_first: bool) -> (App, EffectId) {
    if identifier_first {
        let (mut app, _, serial) = identifying(capable());
        app.apply(identified(serial, PASSWORD_ACCOUNT));
        let id = login_request(&app.apply(password()));
        return (app, id);
    }
    let mut app = App::new(CoreConfig::new(instance()));
    app.apply(password());
    let id = login_request(&app.apply(CoreEvent::Api(ApiResult::Discover(legacy()))));
    (app, id)
}

/// The same account's password sent, cancelled and sent again on the same instance: both
/// logins' ids.
fn logging_in_again(identifier_first: bool) -> (App, EffectId, EffectId) {
    let (mut app, old) = logging_in(identifier_first);
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    let new = login_request(&app.apply(password()));
    assert_ne!(old, new);
    (app, old, new)
}

/// Every answer that is not the login `new`'s: the cancelled `old`'s, one that names no request,
/// and one of another instance.
fn answers_of_other_logins(old: EffectId, new: EffectId) -> Vec<CoreEvent> {
    vec![
        login_answered(old, instance(), &late(LOGIN_OK)),
        login_answered(old, instance(), &late(LOGIN_TOTP)),
        login_answered(old, instance(), LOGIN_PASSKEY),
        failed(old, CoreError::Unauthorized),
        failed(old, http(400, Some("INVALID_FORM_BODY"))),
        unnamed_login(&late(LOGIN_OK)),
        unnamed_login(&late(LOGIN_TOTP)),
        login_answered(new, other_instance(), &late(LOGIN_OK)),
    ]
}

#[test]
fn a_password_retry_takes_only_its_own_answer() {
    for identifier_first in [false, true] {
        let (mut app, old, new) = logging_in_again(identifier_first);
        for answer in answers_of_other_logins(old, new) {
            drop_answer(&mut app, answer);
            assert!(matches!(app.session.auth, Auth::LoggingIn));
            assert!(app.session.request_in_flight());
        }
        let effects = app.apply(login_answered(new, instance(), LOGIN_OK));
        assert!(saves_token(&effects));
        assert!(signed_in_as(&app, SESSION));
        // Later still, the session stays the retry's.
        for answer in answers_of_other_logins(old, new) {
            drop_answer(&mut app, answer);
            assert!(signed_in_as(&app, SESSION));
        }
    }
}

#[test]
fn a_cancelled_password_logins_answer_does_not_replace_the_retrys_challenge() {
    for identifier_first in [false, true] {
        let (mut app, old, new) = logging_in_again(identifier_first);
        app.apply(login_answered(new, instance(), LOGIN_TOTP));
        assert!(awaits_code_for(&app, TICKET));
        for answer in answers_of_other_logins(old, new) {
            drop_answer(&mut app, answer);
            assert!(awaits_code_for(&app, TICKET));
            assert!(app.session.totp_error.is_none());
        }
        let code = code_request(&app.apply(totp()), TICKET);
        for answer in answers_of_other_logins(old, new) {
            drop_answer(&mut app, answer);
            assert!(awaits_code_for(&app, TICKET));
            assert!(app.session.request_in_flight());
        }
        let effects = app.apply(code_answered(code, instance(), LOGIN_OK));
        assert!(saves_token(&effects));
        assert!(signed_in_as(&app, SESSION));
    }
}

#[test]
fn a_cancelled_second_factors_answer_is_not_the_retrys() {
    let (mut app, login) = logging_in(false);
    app.apply(login_answered(login, instance(), &late(LOGIN_TOTP)));
    let old = code_request(&app.apply(totp()), LATE_TICKET);
    app.apply(CoreEvent::User(UserAction::Logout));

    let login = login_request(&app.apply(password()));
    drop_answer(&mut app, code_answered(old, instance(), &late(LOGIN_OK)));
    assert!(matches!(app.session.auth, Auth::LoggingIn));
    app.apply(login_answered(login, instance(), LOGIN_TOTP));
    let new = code_request(&app.apply(totp()), TICKET);
    assert_ne!(old, new);
    for answer in [
        code_answered(old, instance(), &late(LOGIN_OK)),
        code_answered(new, other_instance(), &late(LOGIN_OK)),
        CoreEvent::Api(ApiResult::LoginTotp(
            serde_json::from_str(&late(LOGIN_OK)).expect("a session"),
        )),
        failed(old, CoreError::Unauthorized),
    ] {
        drop_answer(&mut app, answer);
        assert!(awaits_code_for(&app, TICKET));
        assert!(app.session.request_in_flight());
        assert!(app.session.totp_error.is_none());
    }

    // The retry's own refusal keeps its ticket for another code.
    app.apply(failed(new, CoreError::Unauthorized));
    assert!(app.session.totp_error.is_some());
    let last = code_request(&app.apply(totp()), TICKET);
    drop_answer(&mut app, code_answered(new, instance(), &late(LOGIN_OK)));
    let effects = app.apply(code_answered(last, instance(), LOGIN_OK));
    assert!(saves_token(&effects));
    assert!(signed_in_as(&app, SESSION));
}

#[test]
fn a_password_retrys_own_refusal_ends_it() {
    let (mut app, old, new) = logging_in_again(true);
    app.apply(failed(new, CoreError::Unauthorized));
    assert!(error_of(&app).is_some());
    assert_eq!(app.session.identify.step, IdentifyStep::Password);
    // Nothing is on its way: neither answer counts, and the refusal stays shown.
    for id in [old, new] {
        drop_answer(&mut app, login_answered(id, instance(), &late(LOGIN_OK)));
        assert!(error_of(&app).is_some());
    }
    let last = login_request(&app.apply(password()));
    drop_answer(&mut app, login_answered(new, instance(), &late(LOGIN_OK)));
    assert!(matches!(app.session.auth, Auth::LoggingIn));
    let effects = app.apply(login_answered(last, instance(), LOGIN_OK));
    assert!(saves_token(&effects));
}

#[test]
fn a_password_login_of_the_instance_before_signs_nobody_in() {
    let (mut app, old) = logging_in(false);
    app.apply(CoreEvent::User(UserAction::Logout));
    app.apply(CoreEvent::User(UserAction::SetInstance(other_instance())));
    let discovery = discover_request(&app.apply(password()));
    drop_answer(&mut app, login_answered(old, instance(), &late(LOGIN_OK)));
    let effects = app.apply(discovered(discovery, other_instance(), on_other(&legacy())));
    let new = login_request(&effects);
    for answer in [
        login_answered(old, instance(), &late(LOGIN_OK)),
        login_answered(new, instance(), &late(LOGIN_OK)),
    ] {
        drop_answer(&mut app, answer);
        assert!(matches!(app.session.auth, Auth::LoggingIn));
    }
    let effects = app.apply(login_answered(new, other_instance(), LOGIN_OK));
    assert!(saves_token(&effects));
    assert_eq!(gateway_host(&effects).as_deref(), Some("other.example"));
}

#[test]
fn an_answer_nobody_asked_for_is_dropped() {
    let mut app = App::new(CoreConfig::new(instance()));
    for event in [
        identified(0, CODE_ACCOUNT),
        sent(0, EmailCodePurpose::SignIn),
        verified(0, LOGIN_OK),
        verified(1, LOGIN_OK),
    ] {
        assert!(app.apply(event).is_empty());
        assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    }
    // The right serial, but the answer of another request.
    let (mut app, _, serial) = identifying(capable());
    assert!(!saves_token(&app.apply(verified(serial, LOGIN_OK))));
    assert!(matches!(app.session.auth, Auth::Identifying));
}

#[test]
fn an_answer_of_a_newer_server_is_not_guessed_at() {
    for answer in [
        r#"{"ticket":"t","account":"existing","sign_in_method":"carrier_pigeon"}"#,
        r#"{"ticket":"t","account":"existing"}"#,
        r#"{"ticket":"t","account":"suspended","sign_in_method":"password"}"#,
        r#"{"ticket":"t","account":"new"}"#,
    ] {
        let (mut app, _, serial) = identifying(capable());
        let effects = app.apply(identified(serial, answer));
        assert!(apis(&effects).is_empty(), "{answer}");
        assert!(failed_with(&app, IdentifyError::BadAnswer), "{answer}");
    }
}

#[test]
fn a_code_account_on_an_instance_that_emails_none_says_so() {
    let mut doc = capable();
    doc.features["email_codes"] = false.into();
    let (mut app, _, serial) = identifying(doc);
    let effects = app.apply(identified(serial, CODE_ACCOUNT));
    assert!(apis(&effects).is_empty());
    assert!(failed_with(&app, IdentifyError::CodesUnavailable));
}

// --- The second factor ------------------------------------------------------------------------

#[test]
fn a_right_code_still_asks_for_the_second_factor() {
    let CodeStep { mut app, .. } = code_step();
    let (_, serial) = verify_request(&app.apply(submit(CODE, None)));
    let effects = app.apply(verified(serial, LOGIN_TOTP));
    assert!(!saves_token(&effects));
    assert!(matches!(app.session.auth, Auth::AwaitingTotp { .. }));
    let effects = app.apply(CoreEvent::User(UserAction::SubmitTotp {
        code: "654321".to_owned(),
    }));
    assert!(matches!(
        apis(&effects)[..],
        [(_, ApiRequest::LoginTotp { .. })]
    ));
}

#[test]
fn a_passkey_after_a_right_code_is_offered_the_browser() {
    let CodeStep { mut app, .. } = code_step();
    let (_, serial) = verify_request(&app.apply(submit(CODE, None)));
    assert!(!saves_token(&app.apply(verified(serial, LOGIN_PASSKEY))));
    assert_eq!(
        error_of(&app),
        Some(&AuthError::SecondFactorUnsupported {
            methods: vec!["webauthn".to_owned()]
        })
    );
    let effects = app.apply(CoreEvent::User(UserAction::BrowserSignIn(
        BrowserAction::Start { login: None },
    )));
    assert!(matches!(
        apis(&effects)[..],
        [(_, ApiRequest::StartBrowserSignIn { .. })]
    ));
}

// --- A new account ----------------------------------------------------------------------------

#[test]
fn a_new_account_is_created_only_after_the_user_asks_and_consents() {
    let mut app = sign_up_code_step();
    assert!(app.session.identify.consent_required);
    let refused = app.apply(submit_consenting(CODE, Some("Ada"), false));
    assert!(refused.is_empty(), "{refused:?}");
    let effects = app.apply(submit(CODE, Some("  Ada ")));
    let [
        (
            _,
            ApiRequest::VerifySignInCode {
                serial,
                consent,
                global_name,
                ..
            },
        ),
    ] = apis(&effects)[..]
    else {
        panic!("expected one check, got {effects:?}");
    };
    assert_eq!(
        (*consent, global_name.as_deref()),
        (Some(true), Some("Ada"))
    );
    let serial = *serial;
    assert!(saves_token(&app.apply(verified(serial, LOGIN_OK))));
}

#[test]
fn consent_is_claimed_only_when_it_was_given() {
    let (mut app, _, serial) = identifying(capable());
    let mut answer: IdentifyResponse = serde_json::from_str(NEW_ACCOUNT).expect("identify");
    answer
        .registration
        .as_mut()
        .expect("registration")
        .consent_required = false;
    app.apply(identified_as(serial, answer));
    let effects = app.apply(act(IdentifyAction::SendCode));
    let (_, serial) = send_request(&effects, "fixture-identify-ticket-0003");
    app.apply(sent(serial, EmailCodePurpose::SignUp));
    let effects = app.apply(submit_consenting(CODE, None, false));
    let [(_, ApiRequest::VerifySignInCode { consent, .. })] = apis(&effects)[..] else {
        panic!("expected one check, got {effects:?}");
    };
    assert_eq!(*consent, None);
}

#[test]
fn a_code_for_something_else_than_identify_said_is_not_used() {
    for purpose in [EmailCodePurpose::SignUp, EmailCodePurpose::Unknown] {
        let (mut app, _, serial) = identifying(capable());
        let effects = app.apply(identified(serial, CODE_ACCOUNT));
        let (_, serial) = send_request(&effects, "fixture-identify-ticket-0002");
        app.apply(sent(serial, purpose));
        assert!(failed_with(&app, IdentifyError::BadAnswer), "{purpose:?}");
        assert!(app.apply(submit(CODE, None)).is_empty(), "{purpose:?}");
    }
    for purpose in [EmailCodePurpose::SignIn, EmailCodePurpose::Unknown] {
        let mut app = new_account_step();
        let effects = app.apply(act(IdentifyAction::SendCode));
        let (_, serial) = send_request(&effects, "fixture-identify-ticket-0003");
        app.apply(sent(serial, purpose));
        assert!(failed_with(&app, IdentifyError::BadAnswer), "{purpose:?}");
        assert!(app.apply(submit(CODE, None)).is_empty(), "{purpose:?}");
    }
}

#[test]
fn an_approval_that_is_not_pending_or_not_a_sign_ups_is_no_answer() {
    let mut not_pending: serde_json::Value = serde_json::from_str(PENDING).expect("pending");
    not_pending["registration_pending_approval"] = false.into();
    let not_pending = not_pending.to_string();
    let CodeStep { app: signing_in, .. } = code_step();
    for (mut app, answer) in [
        (sign_up_code_step(), not_pending.as_str()),
        (signing_in, PENDING),
    ] {
        let (_, serial) = verify_request(&app.apply(submit(CODE, None)));
        app.apply(verified(serial, answer));
        assert!(failed_with(&app, IdentifyError::BadAnswer), "{answer}");
        assert!(!app.session.registration.open);
        assert!(!app.session.registration.pending_approval);
    }
}

#[test]
fn an_account_waiting_for_approval_shows_the_registrations_notice() {
    let mut app = sign_up_code_step();
    let (_, serial) = verify_request(&app.apply(submit(CODE, None)));
    let effects = app.apply(verified(serial, PENDING));
    assert!(!saves_token(&effects));
    assert!(app.session.registration.open);
    assert!(app.session.registration.pending_approval);
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
}

#[test]
fn a_closed_instance_creates_nothing() {
    let (mut app, _, serial) = identifying(capable());
    let mut answer: IdentifyResponse = serde_json::from_str(NEW_ACCOUNT).expect("identify");
    answer.registration.as_mut().expect("registration").mode = IdentifiedRegistrationMode::Closed;
    assert!(app.apply(identified_as(serial, answer)).is_empty());
    assert!(failed_with(&app, IdentifyError::NoAccount));
    assert!(!app.session.registration.open);
}

#[test]
fn a_sign_up_that_needs_more_opens_the_registration_form() {
    let answer = || -> IdentifyResponse { serde_json::from_str(NEW_ACCOUNT).expect("identify") };
    let mut needs_password = answer();
    needs_password
        .registration
        .as_mut()
        .expect("registration")
        .requires_password = true;
    let mut no_codes = capable();
    no_codes.features["email_codes"] = false.into();
    let mut usernames = capable();
    usernames.features["account_identity"] = "username".into();
    let mut birth_date: serde_json::Value = serde_json::from_str(WELL_KNOWN).expect("well_known");
    birth_date["features"]["identifier_first"] = true.into();
    birth_date["features"]["email_codes"] = true.into();
    birth_date["app_public"]["registration"]["collect_date_of_birth"] = true.into();
    let birth_date = serde_json::from_value(birth_date).expect("a discovery document");
    for (name, doc, answer) in [
        ("password", capable(), needs_password),
        ("no codes", no_codes, answer()),
        ("username", usernames, answer()),
        ("date of birth", birth_date, answer()),
    ] {
        let (mut app, _, serial) = identifying(doc);
        let effects = app.apply(identified_as(serial, answer));
        assert!(apis(&effects).is_empty(), "{name}: {effects:?}");
        assert!(app.session.registration.open, "{name}");
        // The login the form starts with; closing the form forgets it.
        assert_eq!(app.session.identify.login, EMAIL, "{name}");
        app.apply(CoreEvent::User(UserAction::CloseRegistration));
        assert_eq!(app.session.identify.login, "", "{name}");
    }
}

#[test]
fn codes_that_stop_working_lead_a_new_account_to_the_registration_form() {
    let mut app = new_account_step();
    let effects = app.apply(act(IdentifyAction::SendCode));
    let (id, _) = send_request(&effects, "fixture-identify-ticket-0003");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http(503, Some("EMAIL_CODES_UNAVAILABLE")),
    });
    assert!(app.session.registration.open);
    assert_eq!(app.session.identify.login, EMAIL);
}

#[test]
fn a_machine_blocked_for_age_does_not_sign_up_by_code() {
    let mut settings = LocalSettings::new(Uuid::nil(), String::new());
    settings.instance_url = instance();
    settings.age_block_until = Timestamp::from_unix_millis(NOW + 60_000);
    let block = |app: &mut App| {
        std::sync::Arc::make_mut(&mut app.machine).settings = Some(settings.clone().split().0);
        assert!(app.registration_age_blocked());
    };
    let mut app = new_account_step();
    block(&mut app);
    let effects = app.apply(act(IdentifyAction::SendCode));
    assert!(apis(&effects).is_empty(), "{effects:?}");
    assert!(app.session.registration.open);

    let mut app = sign_up_code_step();
    block(&mut app);
    let effects = app.apply(submit(CODE, None));
    assert!(apis(&effects).is_empty(), "{effects:?}");
    assert!(app.session.registration.open);

    // An existing account signs in all the same.
    let CodeStep { mut app, .. } = code_step();
    block(&mut app);
    verify_request(&app.apply(submit(CODE, None)));
}

#[test]
fn nothing_is_asked_while_the_registration_form_shows() {
    let mut app = new_account_step();
    app.apply(CoreEvent::User(UserAction::OpenRegistration));
    assert!(app.apply(start(EMAIL)).is_empty());
    assert!(app.apply(act(IdentifyAction::SendCode)).is_empty());
}

// --- Secrets ----------------------------------------------------------------------------------

#[test]
fn no_secret_reaches_debug() {
    let mut printed = String::new();
    let (mut app, _, serial) = identifying(capable());
    let answer = identified(serial, CODE_ACCOUNT);
    printed.push_str(&format!("{answer:?}"));
    let effects = app.apply(answer);
    printed.push_str(&format!("{effects:?}"));
    let (_, serial) = send_request(&effects, "fixture-identify-ticket-0002");
    app.apply(sent(serial, EmailCodePurpose::SignIn));
    printed.push_str(&format!("{:?}{:?}", app.session, start(EMAIL)));
    let typed = submit(CODE, None);
    printed.push_str(&format!("{typed:?}"));
    let effects = app.apply(typed);
    printed.push_str(&format!("{effects:?}{:?}", app.session));
    let (_, serial) = verify_request(&effects);
    let answer = verified(serial, LOGIN_OK);
    printed.push_str(&format!("{answer:?}"));
    let effects = app.apply(answer);
    printed.push_str(&format!("{effects:?}"));
    for secret in ["fixture-identify-ticket", CODE, SESSION, EMAIL] {
        assert!(!printed.contains(secret), "{secret} leaked");
    }
}

// --- Several accounts -------------------------------------------------------------------------

type Out = Vec<(Option<AccountKey>, Effect)>;

fn effects_of(out: &Out) -> Vec<Effect> {
    out.iter().map(|(_, effect)| effect.clone()).collect()
}

/// Signs `account` in by code, answered with `login`; every effect of the last answer.
fn sign_in_by_code(client: &mut Client, account: AccountKey, login: &str) -> Out {
    let mut on = |event| client.apply(ClientEvent::Account(account, event));
    on(start(EMAIL));
    let out = on(CoreEvent::Api(ApiResult::Discover(capable())));
    assert!(out.iter().all(|(owner, effect)| {
        !matches!(effect, Effect::Api { .. }) || *owner == Some(account)
    }));
    let (_, serial) = identify_request(&effects_of(&out));
    let out = on(identified(serial, CODE_ACCOUNT));
    let (_, serial) = send_request(&effects_of(&out), "fixture-identify-ticket-0002");
    on(sent(serial, EmailCodePurpose::SignIn));
    let out = on(submit(CODE, None));
    let (_, serial) = verify_request(&effects_of(&out));
    on(verified(serial, login))
}

/// A client with one account signed in, adding another on the same instance: both keys.
fn adding_a_second() -> (Client, AccountKey, AccountKey) {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = instance();
    let load = ClientLoad {
        machine: settings.split().0,
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    let mut client = Client::from_load(CoreConfig::new(instance()), load).0;
    let first = client.shown().key;
    let out = sign_in_by_code(&mut client, first, LOGIN_OK);
    assert!(saves_token(&effects_of(&out)));
    assert_eq!(client.front(), Some(first));

    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(instance()),
    }));
    let adding = client.adding().expect("adding").key;
    (client, first, adding)
}

/// The sessions ended on the server, with the key each was made on.
fn revoked(out: &Out) -> Vec<(Option<AccountKey>, String)> {
    out.iter()
        .filter_map(|(owner, effect)| match effect {
            Effect::Api {
                req: ApiRequest::RevokeLogin { token, .. },
                ..
            } => Some((*owner, token.expose_secret().to_owned())),
            _ => None,
        })
        .collect()
}

const AGAIN: &str = "flx_FIXTUREfixtureFIXTUREfixtureAGAIN0";

#[test]
fn a_code_sign_in_of_an_account_listed_already_only_fronts_it() {
    let (mut client, first, adding) = adding_a_second();
    let out = sign_in_by_code(&mut client, adding, &LOGIN_OK.replace(SESSION, AGAIN));
    assert!(client.adding().is_none());
    assert_eq!(client.accounts().len(), 1);
    assert_eq!(client.front(), Some(first));
    // The session it does not keep is ended on the server, under the key it was made on.
    assert_eq!(revoked(&out), vec![(Some(adding), AGAIN.to_owned())]);
}

#[test]
fn a_cancelled_password_login_moves_no_account() {
    let (mut client, first, adding) = adding_a_second();
    let on = |client: &mut Client, event| client.apply(ClientEvent::Account(adding, event));
    on(&mut client, password());
    let out = on(&mut client, CoreEvent::Api(ApiResult::Discover(legacy())));
    let old = login_request(&effects_of(&out));
    on(&mut client, CoreEvent::User(UserAction::Logout));
    let new = login_request(&effects_of(&on(&mut client, password())));

    // The late session is of the listed account, and would bring it to the front.
    for answer in answers_of_other_logins(old, new) {
        let out = on(&mut client, answer);
        assert!(revoked(&out).is_empty(), "{out:?}");
        let app = &client.adding().expect("still adding").app;
        assert!(matches!(app.session.auth, Auth::LoggingIn));
        assert_eq!(client.accounts().len(), 1);
        assert!(signed_in_as(&client.accounts()[0].app, SESSION));
    }

    let answer = login_answered(new, instance(), &LOGIN_OK.replace(SESSION, AGAIN));
    let out = on(&mut client, answer);
    assert!(client.adding().is_none());
    assert_eq!(client.front(), Some(first));
    assert_eq!(revoked(&out), vec![(Some(adding), AGAIN.to_owned())]);
}

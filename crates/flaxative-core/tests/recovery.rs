//! "Forgot your password?" (#1350), driven only through `App::apply` and `Client::apply`:
//! the recovery kit (`POST /auth/recover`, its new key shown before the account signs in,
//! with or without a second factor), an admin's reset link (read strictly, checked with
//! `GET /auth/reset/{token}`, then `POST /auth/reset`), their refusals and failures, and what
//! a new password does to the client's other sessions of that account.

use flaxative_core::recovery::{
    KitForm, LinkError, LinkStep, Page, PasswordProblem, RecoveryAction, check_new_password,
    format_recovery_key_input, parse_reset_link,
};
use flaxative_core::shell::{InstanceMessage, ShellEvent};
use flaxative_core::{
    AccountKey, AccountsStored, ApiRequest, ApiResult, App, Auth, Client, ClientAction,
    ClientEvent, ClientLoad, CoreConfig, CoreError, CoreEvent, Effect, EffectId, GatewayState,
    LocalSettings, MachineSettings, PersistOp, RegistrationError, UserAction,
};
use fluxer_proto::errors::ApiErrorBody;
use fluxer_proto::{GatewayEvent, LoginResponse, RecoverAccountResponse, Snowflake, WellKnown};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use std::time::Duration;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const LOGIN_MFA: &str = include_str!("../../../fixtures/rest/login_mfa.json");
const RECOVER_OK: &str = include_str!("../../../fixtures/rest/recover_ok.json");
const RECOVER_MFA: &str = include_str!("../../../fixtures/rest/recover_mfa.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const INVALID_KEY: &str = include_str!("../../../fixtures/errors/invalid_recovery_key.json");
const INVALID_TOKEN: &str = include_str!("../../../fixtures/errors/invalid_reset_token.json");
const TOKEN: &str = "FixtureResetToken0123456789FixtureResetToken0123456789FixtureRes";
const NEW_KEY: &str = "RKQB-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0002";
const SESSION: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";

/// A local instance: nothing here names the live one.
fn instance() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

fn new_app() -> App {
    App::new(CoreConfig::new(instance()))
}

/// The discovery document of [`instance`], people signing in with a username when
/// `username`, sending email when `email`.
fn well_known(username: bool, email: bool) -> WellKnown {
    let base = instance().as_str().trim_end_matches('/').to_owned();
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", &base.replacen("http", "ws", 1))
        .replace("https://fluxer.forked.io", &base);
    let mut value: Value = serde_json::from_str(&text).expect("well_known");
    if username {
        value["features"]["account_identity"] = "username".into();
    }
    value["features"]["emails_enabled"] = email.into();
    serde_json::from_value(value).expect("a discovery document")
}

fn single_api(effects: &[Effect]) -> (EffectId, &ApiRequest) {
    match effects {
        [Effect::Api { id, req }] => (*id, req),
        other => panic!("expected exactly one Api effect, got {other:?}"),
    }
}

/// "Continue" on the link's page with `link` pasted (the UI sends no other origins).
fn check_link(link: impl Into<String>) -> RecoveryAction {
    RecoveryAction::CheckLink {
        link: SecretString::from(link.into()),
        others: Vec::new(),
    }
}

fn recovery(action: RecoveryAction) -> CoreEvent {
    CoreEvent::User(UserAction::Recovery(action))
}

fn link(token: &str) -> String {
    format!("http://127.0.0.1:4567/reset#token={token}")
}

fn kit_form() -> KitForm {
    KitForm {
        login: "charles".to_owned(),
        recovery_key: SecretString::from("RKQA-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0001"),
        password: SecretString::from("correct horse battery staple"),
    }
}

fn recovered(fixture: &str) -> CoreEvent {
    let answer: RecoverAccountResponse = serde_json::from_str(fixture).expect("recover fixture");
    CoreEvent::Api(ApiResult::AccountRecovered(Box::new(answer)))
}

fn refusal(fixture: &str) -> CoreEvent {
    let body: ApiErrorBody = serde_json::from_str(fixture).expect("error fixture");
    CoreEvent::Api(ApiResult::RecoveryRefused(body.errors))
}

/// "Forgot your password?" pressed and the instance discovered.
fn open_app(username: bool, email: bool) -> App {
    let mut app = new_app();
    let effects = app.apply(recovery(RecoveryAction::Open));
    assert!(matches!(single_api(&effects).1, ApiRequest::Discover));
    assert!(matches!(app.session.auth, Auth::Discovering));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(
        username, email,
    ))));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    app
}

/// [`open_app`] on a username instance with the kit's form sent: the request's id.
fn recovering_app() -> (App, EffectId) {
    let mut app = open_app(true, false);
    let effects = app.apply(recovery(RecoveryAction::SubmitKit(Box::new(kit_form()))));
    let (id, req) = single_api(&effects);
    let ApiRequest::RecoverAccount(form) = req else {
        panic!("expected RecoverAccount, got {req:?}");
    };
    assert_eq!(form.request().login, "charles");
    assert!(matches!(app.session.auth, Auth::Recovering));
    (app, id)
}

/// [`open_app`] on a username instance, the link's page, a valid link checked.
fn valid_link_app() -> App {
    let mut app = open_app(true, false);
    app.apply(recovery(RecoveryAction::UseLink));
    let effects = app.apply(recovery(check_link(link(TOKEN))));
    let (_, req) = single_api(&effects);
    let ApiRequest::CheckResetToken(token) = req else {
        panic!("expected CheckResetToken, got {req:?}");
    };
    assert_eq!(token.expose(), TOKEN);
    assert_eq!(app.session.recovery.link_step, LinkStep::Checking);
    app.apply(CoreEvent::Api(ApiResult::ResetTokenChecked { valid: true }));
    assert_eq!(app.session.recovery.link_step, LinkStep::Valid);
    app
}

fn saves_token(effects: &[Effect]) -> bool {
    effects.iter().any(|effect| {
        matches!(effect, Effect::Persist(PersistOp::SaveToken(token)) if token.expose_secret() == SESSION)
    })
}

// --- The reset link, read strictly ---------------------------------------------------------

#[test]
fn a_reset_link_of_this_instance_gives_its_token() {
    let instance = Url::parse("https://fluxer.forked.io/").expect("URL");
    let parsed = parse_reset_link(
        &format!("  https://fluxer.forked.io/reset#token={TOKEN}\n"),
        &instance,
        Some("https://fluxer.forked.io"),
    )
    .expect("a reset link");
    assert_eq!(parsed.token.expose(), TOKEN);
    // The instance's own origin needs no confirmation.
    assert_eq!(parsed.confirm, None);
    assert!(!format!("{parsed:?}").contains(TOKEN));
    // The web app on another origin, under a path: read, but to be confirmed first.
    let parsed = parse_reset_link(
        &format!("https://web.example.test/app/reset#token={TOKEN}"),
        &instance,
        Some("https://web.example.test/app/"),
    )
    .expect("the web app's reset link");
    assert_eq!(parsed.token.expose(), TOKEN);
    assert_eq!(
        parsed.confirm.as_ref().map(Url::as_str),
        Some("https://web.example.test/")
    );
}

#[test]
fn a_reset_link_of_another_instance_is_refused_and_named() {
    let instance = Url::parse("https://fluxer.forked.io/").expect("URL");
    let webapp = Some("https://fluxer.forked.io");
    for (text, host) in [
        (
            format!("https://evil.example/reset#token={TOKEN}"),
            "evil.example",
        ),
        (
            format!("http://fluxer.forked.io/reset#token={TOKEN}"),
            "fluxer.forked.io",
        ),
        (
            format!("https://fluxer.forked.io:8443/reset#token={TOKEN}"),
            "fluxer.forked.io",
        ),
        (
            format!("https://fluxer.forked.io.evil.example/reset#token={TOKEN}"),
            "fluxer.forked.io.evil.example",
        ),
    ] {
        assert_eq!(
            parse_reset_link(&text, &instance, webapp).map(|_| ()),
            Err(LinkError::OtherInstance {
                host: host.to_owned()
            }),
            "{text}"
        );
    }
}

#[test]
fn anything_else_is_not_a_reset_link() {
    let instance = Url::parse("https://fluxer.forked.io/").expect("URL");
    let webapp = Some("https://fluxer.forked.io");
    let base = "https://fluxer.forked.io";
    for text in [
        String::new(),
        "   ".to_owned(),
        TOKEN.to_owned(),
        format!("{base}/reset"),
        format!("{base}/reset#token="),
        format!("{base}/reset#token={}", &TOKEN[..63]),
        format!("{base}/reset#token={TOKEN}0"),
        format!("{base}/reset#token={}", TOKEN.replace('F', "%")),
        format!("{base}/reset#token={}", TOKEN.replace('F', "-")),
        format!("{base}/reset#token={TOKEN}&x=1"),
        format!("{base}/reset#x=1&token={TOKEN}"),
        format!("{base}/reset?token={TOKEN}"),
        format!("{base}/reset?next=/#token={TOKEN}"),
        format!("{base}/login#token={TOKEN}"),
        format!("{base}/reset/#token={TOKEN}"),
        format!("{base}/x/reset#token={TOKEN}"),
        format!("https://user:pw@fluxer.forked.io/reset#token={TOKEN}"),
        format!("fluxer://reset#token={TOKEN}"),
        format!("javascript:alert(1)//reset#token={TOKEN}"),
        format!("{base}/reset#token={TOKEN}{}", "a".repeat(3000)),
    ] {
        assert_eq!(
            parse_reset_link(&text, &instance, webapp).map(|_| ()),
            Err(LinkError::NotAResetLink),
            "{text}"
        );
    }
}

#[test]
fn recovery_key_input_is_formatted_as_the_original() {
    assert_eq!(
        format_recovery_key_input("rkqa test-bbbb cccc dddd eeee ffff 0001"),
        "RKQA-TEST-BBBB-CCCC-DDDD-EEEE-FFFF-0001"
    );
    // `O`, `I`, `L` read as digits; other characters dropped; at most 32.
    assert_eq!(format_recovery_key_input("oil!U"), "011");
    assert_eq!(
        format_recovery_key_input(&"A".repeat(40)),
        "AAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAA"
    );
    assert_eq!(format_recovery_key_input(""), "");
}

#[test]
fn the_new_password_follows_the_change_password_rule() {
    assert_eq!(
        check_new_password("short", "short"),
        Err(PasswordProblem::Length)
    );
    assert_eq!(
        check_new_password(&"x".repeat(257), &"x".repeat(257)),
        Err(PasswordProblem::Length)
    );
    assert_eq!(
        check_new_password("correct horse", "correct horsf"),
        Err(PasswordProblem::Mismatch)
    );
    assert_eq!(check_new_password("correct horse", "correct horse"), Ok(()));
}

// --- Which page --------------------------------------------------------------------------

#[test]
fn the_page_follows_how_people_sign_in() {
    let app = open_app(true, false);
    assert_eq!(
        app.session.recovery.page(app.session.username_sign_in),
        Some(Page::Kit)
    );
    assert!(!app.session.emails_enabled);
    // An email instance has no recovery kits: the reset link's page.
    let app = open_app(false, true);
    assert_eq!(
        app.session.recovery.page(app.session.username_sign_in),
        Some(Page::Link)
    );
    assert!(app.session.emails_enabled);
    let mut app = open_app(true, false);
    app.apply(recovery(RecoveryAction::UseLink));
    assert_eq!(app.session.recovery.page(true), Some(Page::Link));
    app.apply(recovery(RecoveryAction::UseKit));
    assert_eq!(app.session.recovery.page(true), Some(Page::Kit));
    app.apply(recovery(RecoveryAction::Close));
    assert_eq!(app.session.recovery.page(true), None);
}

/// An instance that sends email (#1461): the email page first; "Send reset link" asks
/// `POST /auth/forgot`, the answer says "Check your email"; "I have a reset link" is the
/// link's page and "Request a new reset link" the email page again; a refusal names `email`.
#[test]
fn an_email_instance_asks_for_the_reset_email() {
    let mut app = open_app(false, true);
    let page = |app: &App| {
        app.session
            .recovery
            .page_on(app.session.username_sign_in, app.session.emails_enabled)
    };
    assert_eq!(page(&app), Some(Page::Email));
    // An instance that sends no email has the link's page alone.
    assert_eq!(
        open_app(false, false)
            .session
            .recovery
            .page_on(false, false),
        Some(Page::Link)
    );
    // A link is not taken on the email page.
    assert!(app.apply(recovery(check_link(link(TOKEN)))).is_empty());
    let request = |email: &str| {
        RecoveryAction::RequestEmail(fluxer_proto::ForgotPasswordRequest {
            email: email.to_owned(),
        })
    };
    assert!(
        app.apply(recovery(request("   "))).is_empty(),
        "an empty address"
    );
    let effects = app.apply(recovery(request(" charles@example.com ")));
    let (_, req) = single_api(&effects);
    let ApiRequest::ForgotPassword(sent) = req else {
        panic!("expected ForgotPassword, got {req:?}");
    };
    assert_eq!(sent.email, "charles@example.com");
    assert!(!format!("{req:?}").contains("charles"), "{req:?}");
    assert!(matches!(app.session.auth, Auth::Recovering));
    app.apply(CoreEvent::Api(ApiResult::ResetEmailSent));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert!(app.session.recovery.email_sent);
    assert!(
        app.apply(recovery(request("charles@example.com")))
            .is_empty(),
        "sent once"
    );
    app.apply(recovery(RecoveryAction::UseLink));
    assert_eq!(page(&app), Some(Page::Link));
    assert!(!app.session.recovery.email_sent);
    app.apply(recovery(RecoveryAction::UseKit));
    assert_eq!(page(&app), Some(Page::Email));
    // A refused address: the field's error, the page stays.
    app.apply(recovery(request("charles@nomail.invalid")));
    app.apply(refusal(include_str!(
        "../../../fixtures/errors/forgot_email_cannot_receive_mail.json"
    )));
    assert_eq!(
        app.session.recovery.field_errors[0].path, "email",
        "{:?}",
        app.session.recovery.field_errors
    );
    assert!(!app.session.recovery.email_sent);
    assert!(matches!(app.session.auth, Auth::LoggedOut { .. }));
    // An answer nobody waits for is dropped.
    app.apply(CoreEvent::Api(ApiResult::ResetEmailSent));
    assert!(!app.session.recovery.email_sent);
}

#[test]
fn opening_on_a_known_instance_sends_nothing() {
    let mut app = open_app(true, false);
    app.apply(recovery(RecoveryAction::Close));
    assert!(app.apply(recovery(RecoveryAction::Open)).is_empty());
    assert!(app.session.recovery.open);
}

// --- The recovery kit ----------------------------------------------------------------------

#[test]
fn the_new_key_shows_before_the_account_signs_in() {
    let (mut app, _) = recovering_app();
    let effects = app.apply(recovered(RECOVER_OK));
    // Nothing is saved or connected until "Done".
    assert!(effects.is_empty(), "{effects:?}");
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    let kit = app
        .session
        .recovery
        .new_kit
        .as_ref()
        .expect("the new key shows");
    assert_eq!(kit.key().expose_secret(), NEW_KEY);
    assert!(!kit.saved);
    assert!(!format!("{:?}", app.session).contains("RKQB"));
    // "Done" needs the tick; "Back to sign-in" is not there.
    assert!(app.apply(recovery(RecoveryAction::Done)).is_empty());
    app.apply(recovery(RecoveryAction::Close));
    assert!(app.session.recovery.new_kit.is_some());
    app.apply(recovery(RecoveryAction::SetKitSaved(true)));
    let effects = app.apply(recovery(RecoveryAction::Done));
    assert!(saves_token(&effects), "{effects:?}");
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::ConnectGateway { .. }))
    );
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    // The recovery and its secrets are gone.
    assert!(!app.session.recovery.open);
    assert!(app.session.recovery.new_kit.is_none());
}

#[test]
fn a_second_factor_comes_first_then_the_new_key() {
    let (mut app, _) = recovering_app();
    app.apply(recovered(RECOVER_MFA));
    let Auth::AwaitingTotp { ticket } = &app.session.auth else {
        panic!("expected the code's step, got {:?}", app.session.auth);
    };
    assert_eq!(ticket, "fixture-mfa-ticket-0001");
    // The key works only once the code is accepted: it is not shown yet.
    assert!(app.session.recovery.new_kit.is_none());
    let effects = app.apply(CoreEvent::User(UserAction::SubmitTotp {
        code: "123456".to_owned(),
    }));
    assert!(matches!(
        single_api(&effects).1,
        ApiRequest::LoginTotp { .. }
    ));
    let token = serde_json::from_str(LOGIN_OK).expect("login_ok");
    let effects = app.apply(CoreEvent::Api(ApiResult::LoginTotp(token)));
    assert!(effects.is_empty(), "{effects:?}");
    let kit = app
        .session
        .recovery
        .new_kit
        .as_ref()
        .expect("now the new key");
    assert_eq!(kit.key().expose_secret(), NEW_KEY);
    app.apply(recovery(RecoveryAction::SetKitSaved(true)));
    let effects = app.apply(recovery(RecoveryAction::Done));
    assert!(saves_token(&effects));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
}

#[test]
fn leaving_the_code_step_forgets_the_new_key() {
    let (mut app, _) = recovering_app();
    app.apply(recovered(RECOVER_MFA));
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(matches!(app.session.auth, Auth::LoggedOut { .. }));
    // Back on the kit's page, as the original's `handleMfaCancel`.
    assert_eq!(app.session.recovery.page(true), Some(Page::Kit));
    assert!(!format!("{:?}", app.session).contains("new_kit: true"));
    let token = serde_json::from_str(LOGIN_OK).expect("login_ok");
    assert!(
        app.apply(CoreEvent::Api(ApiResult::LoginTotp(token)))
            .is_empty()
    );
    assert!(app.session.recovery.new_kit.is_none());
}

#[test]
fn a_wrong_or_used_key_is_shown_under_its_field() {
    let (mut app, _) = recovering_app();
    app.apply(refusal(INVALID_KEY));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert_eq!(
        app.session.recovery.field_error("recovery_key"),
        Some("Invalid username or recovery key.")
    );
    // Sending again clears it.
    app.apply(recovery(RecoveryAction::SubmitKit(Box::new(kit_form()))));
    assert!(app.session.recovery.field_errors.is_empty());
}

#[test]
fn rate_limits_and_server_errors_are_the_pages() {
    let (mut app, id) = recovering_app();
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::RateLimited {
            retry_after: Duration::from_secs(90),
        },
    });
    assert_eq!(
        app.session.recovery.error,
        Some(RegistrationError::RateLimited(Duration::from_secs(90)))
    );
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    let effects = app.apply(recovery(RecoveryAction::SubmitKit(Box::new(kit_form()))));
    let (id, _) = single_api(&effects);
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("USERNAME_SIGN_IN_ONLY".to_owned()),
            message: "This is only available on instances where people sign in with a username."
                .to_owned(),
        },
    });
    assert_eq!(
        app.session.recovery.error,
        Some(RegistrationError::Refused(
            "This is only available on instances where people sign in with a username.".to_owned()
        ))
    );
}

#[test]
fn back_to_sign_in_cancels_and_a_late_answer_is_dropped() {
    let (mut app, _) = recovering_app();
    app.apply(recovery(RecoveryAction::Close));
    assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
    assert!(!app.session.recovery.open);
    assert!(app.apply(recovered(RECOVER_OK)).is_empty());
    assert!(app.session.recovery.new_kit.is_none());
    assert!(app.session.user().is_none());
}

#[test]
fn the_kit_form_is_not_sent_from_the_link_page_or_while_signed_in() {
    let mut app = open_app(false, false);
    assert!(
        app.apply(recovery(RecoveryAction::SubmitKit(Box::new(kit_form()))))
            .is_empty()
    );
    let mut app = new_app();
    assert!(
        app.apply(recovery(RecoveryAction::SubmitKit(Box::new(kit_form()))))
            .is_empty()
    );
}

#[test]
fn no_secret_reaches_debug() {
    let form = kit_form();
    let request = ApiRequest::RecoverAccount(Box::new(form.clone()));
    let action = RecoveryAction::SubmitKit(Box::new(form));
    for debug in [format!("{request:?}"), format!("{action:?}")] {
        assert!(!debug.contains("RKQA"), "{debug}");
        assert!(!debug.contains("correct horse"), "{debug}");
    }
    let action = check_link(link(TOKEN));
    assert!(!format!("{action:?}").contains(TOKEN));
    let app = valid_link_app();
    assert!(!format!("{:?}", app.session).contains(TOKEN));
}

// --- The reset link ------------------------------------------------------------------------

#[test]
fn a_link_of_another_instance_is_never_sent() {
    let mut app = open_app(true, false);
    app.apply(recovery(RecoveryAction::UseLink));
    let effects = app.apply(recovery(check_link(format!(
        "https://elsewhere.example/reset#token={TOKEN}"
    ))));
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(
        app.session.recovery.link_error,
        Some(LinkError::OtherInstance {
            host: "elsewhere.example".to_owned()
        })
    );
    let effects = app.apply(recovery(check_link("not a link")));
    assert!(effects.is_empty());
    assert_eq!(
        app.session.recovery.link_error,
        Some(LinkError::NotAResetLink)
    );
    assert_eq!(app.session.recovery.link_step, LinkStep::Entry);
}

#[test]
fn an_expired_link_says_so() {
    let mut app = open_app(true, false);
    app.apply(recovery(RecoveryAction::UseLink));
    app.apply(recovery(check_link(link(TOKEN))));
    app.apply(CoreEvent::Api(ApiResult::ResetTokenChecked {
        valid: false,
    }));
    assert_eq!(app.session.recovery.link_step, LinkStep::Invalid);
    // No password can be sent for it.
    assert!(
        app.apply(recovery(RecoveryAction::SubmitReset {
            password: SecretString::from("correct horse battery staple"),
        }))
        .is_empty()
    );
    // "Use your recovery kit".
    app.apply(recovery(RecoveryAction::UseKit));
    assert_eq!(app.session.recovery.page(true), Some(Page::Kit));
}

#[test]
fn a_valid_link_sets_the_password_and_signs_in() {
    let mut app = valid_link_app();
    let effects = app.apply(recovery(RecoveryAction::SubmitReset {
        password: SecretString::from("correct horse battery staple"),
    }));
    let (_, req) = single_api(&effects);
    let ApiRequest::ResetPassword { token, password } = req else {
        panic!("expected ResetPassword, got {req:?}");
    };
    assert_eq!(token.expose(), TOKEN);
    assert_eq!(password.expose_secret(), "correct horse battery staple");
    let answer: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok");
    let effects = app.apply(CoreEvent::Api(ApiResult::PasswordReset(answer)));
    assert!(saves_token(&effects), "{effects:?}");
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    assert!(!app.session.recovery.open);
}

#[test]
fn a_used_link_turns_into_the_invalid_page() {
    let mut app = valid_link_app();
    app.apply(recovery(RecoveryAction::SubmitReset {
        password: SecretString::from("correct horse battery staple"),
    }));
    app.apply(refusal(INVALID_TOKEN));
    assert_eq!(app.session.recovery.link_step, LinkStep::Invalid);
    assert!(app.session.recovery.field_errors.is_empty());
}

#[test]
fn a_reset_with_a_second_factor_asks_for_the_code() {
    let mut app = valid_link_app();
    app.apply(recovery(RecoveryAction::SubmitReset {
        password: SecretString::from("correct horse battery staple"),
    }));
    let answer: LoginResponse = serde_json::from_str(LOGIN_MFA).expect("login_mfa");
    assert!(
        app.apply(CoreEvent::Api(ApiResult::PasswordReset(answer)))
            .is_empty()
    );
    assert!(matches!(app.session.auth, Auth::AwaitingTotp { .. }));
    app.apply(CoreEvent::User(UserAction::SubmitTotp {
        code: "123456".to_owned(),
    }));
    let token = serde_json::from_str(LOGIN_OK).expect("login_ok");
    let effects = app.apply(CoreEvent::Api(ApiResult::LoginTotp(token)));
    assert!(saves_token(&effects));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
}

#[test]
fn a_failed_check_goes_back_to_the_paste_field() {
    let mut app = open_app(true, false);
    app.apply(recovery(RecoveryAction::UseLink));
    let effects = app.apply(recovery(check_link(link(TOKEN))));
    let (id, _) = single_api(&effects);
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("connection refused".to_owned()),
    });
    assert_eq!(app.session.recovery.link_step, LinkStep::Entry);
    assert_eq!(
        app.session.recovery.error,
        Some(RegistrationError::Network("connection refused".to_owned()))
    );
}

// --- Several accounts --------------------------------------------------------------------

type Out = Vec<(Option<AccountKey>, Effect)>;

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

fn empty_client() -> Client {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = instance();
    let machine: MachineSettings = settings.split().0;
    let load = ClientLoad {
        machine,
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    Client::from_load(CoreConfig::new(instance()), load).0
}

/// A client with `charles` signed in (`a1`) after `READY`.
fn signed_in_client() -> Client {
    let mut client = empty_client();
    let first = client.shown().key;
    for event in [
        CoreEvent::User(UserAction::SubmitLogin {
            login: "charles".to_owned(),
            password: SecretString::from("old password"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known(true, false))),
        CoreEvent::Api(ApiResult::Login(
            serde_json::from_str(LOGIN_OK).expect("login_ok"),
        )),
    ] {
        client.apply(ClientEvent::Account(first, event));
    }
    let ready: Value = serde_json::from_str(READY).expect("ready");
    client.apply(ClientEvent::Account(
        first,
        CoreEvent::Gateway(
            GatewayEvent::from_dispatch("READY", ready["d"].clone()).expect("READY"),
        ),
    ));
    assert_eq!(first, key(1));
    assert!(
        client
            .account(key(1))
            .expect("a1")
            .app
            .session
            .user()
            .is_some()
    );
    client
}

fn account_app(client: &Client, key: AccountKey) -> &App {
    &client
        .account(key)
        .or_else(|| client.adding().filter(|adding| adding.key == key))
        .expect("the account")
        .app
}

#[test]
fn a_recovery_signs_out_the_same_users_other_sessions() {
    let mut client = signed_in_client();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(instance()),
    }));
    let adding = client.adding().expect("adding").key;
    let mut out: Out = Vec::new();
    for event in [
        recovery(RecoveryAction::Open),
        CoreEvent::Api(ApiResult::Discover(well_known(true, false))),
        recovery(RecoveryAction::SubmitKit(Box::new(kit_form()))),
        recovered(RECOVER_OK),
    ] {
        out.extend(client.apply(ClientEvent::Account(adding, event)));
    }
    // `charles` is `a1`'s user: a1's session ended (the gateway closed, its token cleared)
    // with no request sent with that token, and a1 shows the new key.
    assert!(out.iter().any(|(owner, effect)| *owner == Some(key(1))
        && matches!(effect, Effect::Persist(PersistOp::ClearToken))));
    assert!(out.iter().any(
        |(owner, effect)| *owner == Some(key(1)) && matches!(effect, Effect::DisconnectGateway)
    ));
    assert!(!out.iter().any(|(owner, effect)| *owner == Some(key(1))
        && matches!(
            effect,
            Effect::Api {
                req: ApiRequest::Logout,
                ..
            }
        )));
    assert!(client.adding().is_none());
    assert_eq!(client.front(), Some(key(1)));
    let a1 = account_app(&client, key(1));
    assert!(a1.session.user().is_none());
    assert!(a1.session.recovery.new_kit.is_some());
    // "Done" signs a1 in again, with the new session.
    client.apply(ClientEvent::Account(
        key(1),
        recovery(RecoveryAction::SetKitSaved(true)),
    ));
    let out = client.apply(ClientEvent::Account(key(1), recovery(RecoveryAction::Done)));
    assert!(out.iter().any(|(owner, effect)| *owner == Some(key(1))
        && matches!(effect, Effect::Persist(PersistOp::SaveToken(token)) if token.expose_secret() == SESSION)));
    assert!(account_app(&client, key(1)).session.user().is_some());
    assert_eq!(client.accounts().len(), 1);
}

#[test]
fn a_gateway_state_ends_only_matching_sessions() {
    // The rule's other half: a recovery of another user leaves a1 signed in.
    let mut client = signed_in_client();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(instance()),
    }));
    let adding = client.adding().expect("adding").key;
    let mut other: Value = serde_json::from_str(RECOVER_OK).expect("recover_ok");
    other["user"]["id"] = "1533492756721176999".into();
    other["user_id"] = "1533492756721176999".into();
    other["user"]["username"] = "dora".into();
    let other: RecoverAccountResponse = serde_json::from_value(other).expect("answer");
    let mut out: Out = Vec::new();
    for event in [
        recovery(RecoveryAction::Open),
        CoreEvent::Api(ApiResult::Discover(well_known(true, false))),
        recovery(RecoveryAction::SubmitKit(Box::new(kit_form()))),
        CoreEvent::Api(ApiResult::AccountRecovered(Box::new(other))),
    ] {
        out.extend(client.apply(ClientEvent::Account(adding, event)));
    }
    assert!(
        !out.iter().any(|(owner, _)| *owner == Some(key(1))),
        "{out:?}"
    );
    assert!(account_app(&client, key(1)).session.user().is_some());
    assert_eq!(
        account_app(&client, key(1)).session.gateway,
        GatewayState::Disconnected
    );
    assert!(
        account_app(&client, adding)
            .session
            .recovery
            .new_kit
            .is_some()
    );
}

// --- Review of #1468 -----------------------------------------------------------------------

/// The discovery document of [`instance`] whose web app is `webapp` and API `api`.
fn well_known_web(webapp: &str, api: &str) -> WellKnown {
    let mut doc: Value = serde_json::to_value(well_known(true, false)).expect("a document");
    doc["endpoints"]["webapp"] = webapp.into();
    doc["endpoints"]["api"] = api.into();
    serde_json::from_value(doc).expect("a discovery document")
}

/// "Forgot your password?" on [`instance`] whose discovery is `doc`, on the link's page.
fn link_page_with(doc: WellKnown) -> App {
    let mut app = new_app();
    app.apply(recovery(RecoveryAction::Open));
    app.apply(CoreEvent::Api(ApiResult::Discover(doc)));
    app.apply(recovery(RecoveryAction::UseLink));
    app
}

const OWN_API: &str = "http://127.0.0.1:4567/api";

#[test]
fn a_web_app_link_is_confirmed_by_that_origins_own_discovery() {
    let mut app = link_page_with(well_known_web("https://web.example.test", OWN_API));
    let effects = app.apply(recovery(check_link(format!(
        "https://web.example.test/reset#token={TOKEN}"
    ))));
    let (_, req) = single_api(&effects);
    let ApiRequest::ConfirmWebApp { origin } = req else {
        panic!("expected the web app's confirmation first, got {req:?}");
    };
    assert_eq!(origin.as_str(), "https://web.example.test/");
    // It names this instance's API: the token goes, to this instance.
    let effects = app.apply(CoreEvent::Api(ApiResult::WebAppConfirmed {
        origin: origin.clone(),
        api: format!("{OWN_API}/v1"),
    }));
    let (_, req) = single_api(&effects);
    let ApiRequest::CheckResetToken(token) = req else {
        panic!("expected the token's check, got {req:?}");
    };
    assert_eq!(token.expose(), TOKEN);
}

#[test]
fn a_web_app_naming_another_api_is_another_instance() {
    let mut app = link_page_with(well_known_web("https://victim.example", OWN_API));
    let effects = app.apply(recovery(check_link(format!(
        "https://victim.example/reset#token={TOKEN}"
    ))));
    let (_, ApiRequest::ConfirmWebApp { origin }) = single_api(&effects) else {
        panic!("expected a confirmation");
    };
    let origin = origin.clone();
    // The victim's own discovery names its own API, not this instance's.
    let effects = app.apply(CoreEvent::Api(ApiResult::WebAppConfirmed {
        origin,
        api: "https://victim.example/api".to_owned(),
    }));
    assert!(effects.is_empty(), "the token is never sent: {effects:?}");
    assert_eq!(
        app.session.recovery.link_error,
        Some(LinkError::OtherInstance {
            host: "victim.example".to_owned()
        })
    );
    assert_eq!(app.session.recovery.link_step, LinkStep::Entry);
    assert!(!format!("{:?}", app.session.recovery).contains("token: true"));
}

#[test]
fn a_web_app_that_cannot_be_confirmed_is_another_instance() {
    let mut app = link_page_with(well_known_web("https://web.example.test", OWN_API));
    let effects = app.apply(recovery(check_link(format!(
        "https://web.example.test/reset#token={TOKEN}"
    ))));
    let (id, _) = single_api(&effects);
    let effects = app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("connection refused".to_owned()),
    });
    assert!(effects.is_empty());
    assert_eq!(
        app.session.recovery.link_error,
        Some(LinkError::OtherInstance {
            host: "web.example.test".to_owned()
        })
    );
    assert_eq!(app.session.recovery.error, None);
}

#[test]
fn a_link_of_the_instance_origin_needs_no_confirmation() {
    // Charles's setup: the web app and the API on the instance's own origin.
    let mut app = link_page_with(well_known_web("http://127.0.0.1:4567", OWN_API));
    let effects = app.apply(recovery(check_link(link(TOKEN))));
    assert!(matches!(
        single_api(&effects).1,
        ApiRequest::CheckResetToken(_)
    ));
}

/// The malicious discovery of the review (M2): an account on `localhost:4568` whose discovery
/// names the first instance (`127.0.0.1:4567`, another listed account's) as its web app.
#[test]
fn a_malicious_discovery_never_gets_another_accounts_reset_token() {
    let mut client = signed_in_client();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(Url::parse("http://localhost:4568/").expect("URL")),
    }));
    let evil = client.adding().expect("adding").key;
    let mut doc: Value = serde_json::to_value(well_known(true, false)).expect("doc");
    doc["endpoints"]["webapp"] = "http://127.0.0.1:4567".into();
    doc["endpoints"]["api"] = "http://localhost:4568/api".into();
    let doc: WellKnown = serde_json::from_value(doc).expect("doc");
    let mut out: Out = Vec::new();
    for event in [
        recovery(RecoveryAction::Open),
        CoreEvent::Api(ApiResult::Discover(doc)),
        recovery(RecoveryAction::UseLink),
        recovery(check_link(link(TOKEN))),
    ] {
        out.extend(client.apply(ClientEvent::Account(evil, event)));
    }
    // Refused before anything: no confirmation, no check, nothing to the evil instance.
    assert!(
        !out.iter().any(|(owner, effect)| *owner == Some(evil)
            && matches!(
                effect,
                Effect::Api {
                    req: ApiRequest::CheckResetToken(_) | ApiRequest::ConfirmWebApp { .. },
                    ..
                }
            )),
        "{out:?}"
    );
    assert_eq!(
        account_app(&client, evil).session.recovery.link_error,
        Some(LinkError::OtherInstance {
            host: "127.0.0.1".to_owned()
        })
    );
}

#[test]
fn a_reset_link_from_outside_is_never_opened() {
    let mut client = signed_in_client();
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::Logout),
    ));
    for url in [
        link(TOKEN),
        format!("http://localhost:4568/reset#token={TOKEN}"),
    ] {
        let out = client.apply(ClientEvent::Machine(CoreEvent::Shell(
            ShellEvent::Instance(InstanceMessage::OpenUrl(url)),
        )));
        assert!(
            !out.iter()
                .any(|(_, effect)| matches!(effect, Effect::Api { .. })),
            "{out:?}"
        );
        assert!(client.adding().is_none(), "no account is added for it");
        assert!(!account_app(&client, key(1)).session.recovery.open);
    }
    assert_eq!(client.accounts().len(), 1);
}

/// An account being added on [`instance`] showing a new key, as `a1` stays signed in.
fn client_with_card() -> (Client, AccountKey) {
    let mut client = signed_in_client();
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(instance()),
    }));
    let adding = client.adding().expect("adding").key;
    let mut other: Value = serde_json::from_str(RECOVER_OK).expect("recover_ok");
    other["user"]["id"] = "1533492756721176999".into();
    other["user_id"] = "1533492756721176999".into();
    let other: RecoverAccountResponse = serde_json::from_value(other).expect("answer");
    for event in [
        recovery(RecoveryAction::Open),
        CoreEvent::Api(ApiResult::Discover(well_known(true, false))),
        recovery(RecoveryAction::SubmitKit(Box::new(kit_form()))),
        CoreEvent::Api(ApiResult::AccountRecovered(Box::new(other))),
    ] {
        client.apply(ClientEvent::Account(adding, event));
    }
    assert!(
        account_app(&client, adding)
            .session
            .recovery
            .new_kit
            .is_some()
    );
    (client, adding)
}

fn done_signs_in(client: &mut Client, key: AccountKey) {
    client.apply(ClientEvent::Account(
        key,
        recovery(RecoveryAction::SetKitSaved(true)),
    ));
    let out = client.apply(ClientEvent::Account(key, recovery(RecoveryAction::Done)));
    assert!(
        out.iter().any(|(owner, effect)| *owner == Some(key)
            && matches!(effect, Effect::Persist(PersistOp::SaveToken(_)))),
        "{out:?}"
    );
    assert!(account_app(client, key).session.user().is_some());
}

#[test]
fn the_new_key_card_outlives_whatever_would_discard_it() {
    let (mut client, adding) = client_with_card();
    let other = Url::parse("http://localhost:4568/").expect("URL");
    for event in [
        ClientEvent::Client(ClientAction::StartAdding {
            instance: Some(other.clone()),
        }),
        ClientEvent::Client(ClientAction::CancelAdding),
        ClientEvent::Client(ClientAction::StartOn {
            instance: other.clone(),
        }),
        ClientEvent::Client(ClientAction::NotificationClicked {
            key: key(1),
            channel_id: Snowflake(1),
            message_id: Snowflake(2),
            scope: None,
        }),
        ClientEvent::Client(ClientAction::Remove(adding)),
        ClientEvent::Machine(CoreEvent::Shell(ShellEvent::Instance(
            InstanceMessage::OpenUrl("http://localhost:4568/channels/@me".to_owned()),
        ))),
        ClientEvent::Account(
            adding,
            CoreEvent::User(UserAction::SetInstance(other.clone())),
        ),
        ClientEvent::Account(adding, recovery(RecoveryAction::UseLink)),
        ClientEvent::Account(adding, recovery(check_link(link(TOKEN)))),
        ClientEvent::Account(adding, recovery(RecoveryAction::Open)),
        ClientEvent::Account(adding, recovery(RecoveryAction::Close)),
    ] {
        let debug = format!("{event:?}");
        client.apply(event);
        let shown = client.adding().map(|adding| adding.key);
        assert_eq!(shown, Some(adding), "discarded by {debug}");
        let app = account_app(&client, adding);
        assert!(
            app.session.recovery.new_kit.is_some(),
            "the card went with {debug}"
        );
        assert_eq!(app.session.instance, instance(), "{debug}");
    }
    done_signs_in(&mut client, adding);
}

#[test]
fn done_works_even_when_the_instance_was_forgotten() {
    // The card on a store whose endpoints went (the review's S1c): "Done" signs in with the
    // ones kept with the card.
    let (mut app, _) = recovering_app();
    app.apply(recovered(RECOVER_OK));
    app.session.endpoints = None;
    app.apply(recovery(RecoveryAction::SetKitSaved(true)));
    let effects = app.apply(recovery(RecoveryAction::Done));
    assert!(saves_token(&effects), "{effects:?}");
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
}

#[test]
fn a_diverted_answer_closes_the_source_accounts_recovery() {
    // a1 (charles) signs out; on its screen a reset link of another user is used.
    let mut client = signed_in_client();
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::User(UserAction::Logout),
    ));
    let mut other: Value = serde_json::from_str(LOGIN_OK).expect("login_ok");
    other["user"]["id"] = "1533492756721176999".into();
    other["user_id"] = "1533492756721176999".into();
    let other: LoginResponse = serde_json::from_value(other).expect("answer");
    for event in [
        recovery(RecoveryAction::Open),
        recovery(RecoveryAction::UseLink),
        recovery(check_link(link(TOKEN))),
        CoreEvent::Api(ApiResult::ResetTokenChecked { valid: true }),
        recovery(RecoveryAction::SubmitReset {
            password: SecretString::from("correct horse battery staple"),
        }),
        CoreEvent::Api(ApiResult::PasswordReset(other)),
    ] {
        client.apply(ClientEvent::Account(key(1), event));
    }
    let a1 = account_app(&client, key(1));
    assert!(!a1.session.recovery.open, "the used link's page is gone");
    assert_eq!(a1.session.recovery.link_step, LinkStep::Entry);
    // The other user is an account of its own, signed in.
    assert_eq!(client.accounts().len(), 2);
    assert!(client.accounts()[1].app.session.user().is_some());
}

fn code_refused(code: &str, message: &str) -> CoreError {
    CoreError::Http {
        status: 400,
        code: Some(code.to_owned()),
        message: message.to_owned(),
    }
}

#[test]
fn a_dead_ticket_at_the_code_step_goes_back_to_the_form() {
    for (code, message) in [
        ("INVALID_FORM_BODY", "Invalid username or recovery key."),
        ("INVALID_FORM_BODY", "Session timeout."),
    ] {
        let (mut app, _) = recovering_app();
        app.apply(recovered(RECOVER_MFA));
        let effects = app.apply(CoreEvent::User(UserAction::SubmitTotp {
            code: "123456".to_owned(),
        }));
        let (id, _) = single_api(&effects);
        app.apply(CoreEvent::EffectFailed {
            id,
            error: code_refused(code, message),
        });
        assert!(matches!(app.session.auth, Auth::LoggedOut { error: None }));
        assert_eq!(app.session.recovery.page(true), Some(Page::Kit));
        assert_eq!(
            app.session.recovery.error,
            Some(RegistrationError::Refused(message.to_owned()))
        );
        // The held key is gone: a late answer shows nothing.
        let token = serde_json::from_str(LOGIN_OK).expect("login_ok");
        app.apply(CoreEvent::Api(ApiResult::LoginTotp(token)));
        assert!(app.session.recovery.new_kit.is_none());
    }
}

#[test]
fn a_wrong_code_keeps_the_code_step() {
    let (mut app, _) = recovering_app();
    app.apply(recovered(RECOVER_MFA));
    let effects = app.apply(CoreEvent::User(UserAction::SubmitTotp {
        code: "123456".to_owned(),
    }));
    let (id, _) = single_api(&effects);
    app.apply(CoreEvent::EffectFailed {
        id,
        error: code_refused("INVALID_CODE", "Invalid code."),
    });
    assert!(matches!(app.session.auth, Auth::AwaitingTotp { .. }));
    let token = serde_json::from_str(LOGIN_OK).expect("login_ok");
    app.apply(CoreEvent::User(UserAction::SubmitTotp {
        code: "654321".to_owned(),
    }));
    app.apply(CoreEvent::Api(ApiResult::LoginTotp(token)));
    assert!(app.session.recovery.new_kit.is_some());
}

#[test]
fn a_security_key_after_a_reset_says_the_password_changed() {
    let mut app = valid_link_app();
    app.apply(recovery(RecoveryAction::SubmitReset {
        password: SecretString::from("correct horse battery staple"),
    }));
    let mut answer: Value = serde_json::from_str(LOGIN_MFA).expect("login_mfa");
    answer["totp"] = false.into();
    answer["webauthn"] = true.into();
    answer["allowed_methods"] = serde_json::json!(["webauthn"]);
    let answer: LoginResponse = serde_json::from_value(answer).expect("answer");
    app.apply(CoreEvent::Api(ApiResult::PasswordReset(answer)));
    assert!(matches!(app.session.auth, Auth::LoggedOut { .. }));
    assert_eq!(
        app.session.recovery.error,
        Some(RegistrationError::Refused(
            flaxative_core::session::PASSWORD_CHANGED_SECOND_FACTOR.to_owned()
        ))
    );
    // Not the dead password form: the link's first step.
    assert_eq!(app.session.recovery.link_step, LinkStep::Entry);
}

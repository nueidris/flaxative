//! The login screen's model and message handling, without a window: what the screen shows
//! is `login::model(&App)`, what it emits is `login::update(..)`.

use flaxative_core::{
    ApiResult, App, Auth, AuthError, CoreConfig, CoreError, CoreEvent, Effect, LocalSettings,
    PersistResult, UserAction,
};
use flaxative_ui::screens::login::{self, CAPTCHA_MESSAGE, Form, Message};
use secrecy::{ExposeSecret, SecretString};
use url::Url;
use uuid::Uuid;

const INSTANCE: &str = "https://fluxer.example/";
const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const LOGIN_MFA: &str = include_str!("../../../fixtures/rest/login_mfa.json");

/// `login::update` on the day of the registration tests.
fn update(form: &mut Form, message: Message, app: &App) -> Vec<UserAction> {
    login::update(form, message, app, today())
}

fn today() -> time::Date {
    time::Date::from_calendar_date(2026, time::Month::November, 25).expect("a date")
}

fn app() -> App {
    App::new(CoreConfig::new(Url::parse(INSTANCE).expect("a URL")))
}

fn submit_login(app: &mut App) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }))
}

/// Fails the one REST call in `effects` with `error`.
fn fail(app: &mut App, effects: &[Effect], error: CoreError) {
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("an Api effect");
    app.apply(CoreEvent::EffectFailed { id, error });
}

/// Submits the credentials and answers discovery and the login call with `login_fixture`.
fn log_in_with(app: &mut App, login_fixture: &str) {
    submit_login(app);
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known.json"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(login_fixture).expect("a login fixture"),
    )));
}

fn filled_form() -> Form {
    let mut form = Form::default();
    let app = app();
    assert!(update(&mut form, Message::LoginChanged(" demo ".to_owned()), &app).is_empty());
    assert!(
        update(
            &mut form,
            Message::PasswordChanged("hunter2".to_owned()),
            &app
        )
        .is_empty()
    );
    form
}

#[test]
fn login_view_shows_totp_field_when_awaiting_totp() {
    let mut app = app();
    assert!(!login::model(&app).show_totp);

    log_in_with(&mut app, LOGIN_MFA);
    assert!(matches!(app.session.auth, Auth::AwaitingTotp { .. }));
    let model = login::model(&app);
    assert!(model.show_totp);
    assert_eq!(model.error_text, None);
    assert!(!model.busy);
}

/// Review Focus 3: a captcha-protected instance gets a clear message, not a generic failure
/// and not a form that stays busy.
#[test]
fn login_view_shows_captcha_message() {
    let mut app = app();
    let effects = submit_login(&mut app);
    assert!(login::model(&app).busy);

    fail(
        &mut app,
        &effects,
        CoreError::CaptchaRequired { site_key: None },
    );

    let model = login::model(&app);
    assert_eq!(model.error_text.as_deref(), Some(CAPTCHA_MESSAGE));
    assert_eq!(
        CAPTCHA_MESSAGE,
        "This instance asked for a captcha check that the client could not complete. Try again; \
         if it keeps failing, the instance may use a captcha this client does not support."
    );
    assert!(!model.busy);
    assert!(!model.show_totp);
}

#[test]
fn every_auth_error_has_its_own_text() {
    let mut texts = Vec::new();
    for error in [
        AuthError::InvalidCredentials,
        AuthError::CaptchaRequired,
        AuthError::IpAuthorizationRequired,
        AuthError::Network("connection refused".to_owned()),
        AuthError::SessionExpired,
        AuthError::Other("HTTP 500: boom".to_owned()),
        AuthError::OtherInstallation,
    ] {
        let mut app = app();
        app.session.auth = Auth::LoggedOut { error: Some(error) };
        let text = login::model(&app).error_text.expect("an error text");
        assert!(!text.is_empty());
        assert!(!texts.contains(&text), "duplicate text: {text}");
        texts.push(text);
    }
    assert!(texts[3].contains("connection refused"));
    assert!(texts[5].contains("HTTP 500: boom"));
}

#[test]
fn totp_step_shows_why_the_code_was_refused() {
    let mut app = app();
    app.session.auth = Auth::AwaitingTotp {
        ticket: "ticket".to_owned(),
    };
    app.session.totp_error = Some(AuthError::InvalidCredentials);

    let model = login::model(&app);
    assert!(model.show_totp);
    let text = model.error_text.expect("an error text");
    assert!(text.to_lowercase().contains("code"), "{text}");
}

#[test]
fn model_is_busy_while_a_request_is_in_flight() {
    let mut app = app();
    assert!(!login::model(&app).busy);
    assert_eq!(login::model(&app).status_text, None);

    submit_login(&mut app);
    assert!(matches!(app.session.auth, Auth::Discovering));
    let model = login::model(&app);
    assert!(model.busy);
    assert!(model.status_text.is_some());
}

#[test]
fn instance_is_prefilled_from_the_settings() {
    let mut app = app();
    assert_eq!(login::model(&app).instance, INSTANCE);

    let mut settings = LocalSettings::new(Uuid::nil(), "status-token".to_owned());
    settings.instance_url = Url::parse("https://chat.example/").expect("a URL");
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    assert_eq!(login::model(&app).instance, "https://chat.example/");
}

/// A fresh install (#1556): no instance is named, so the field is empty under its
/// placeholder and nothing can be sent until one is typed.
#[test]
fn a_fresh_install_asks_for_an_instance() {
    let mut app = App::new(CoreConfig::without_instance());
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "status-token".to_owned()),
        cached_ready: None,
    }));
    let model = login::model(&app);
    assert_eq!(model.instance, "");
    assert!(!login::INSTANCE_PLACEHOLDER.contains("forked.io"));

    let mut form = filled_form();
    assert!(!form.instance_ready(&model.instance));
    // No error under an untouched field: it is empty, not wrong.
    assert!(form.instance_error().is_none());
    for message in [
        Message::Submit,
        Message::SignInWithBrowser,
        Message::OpenRegistration,
        Message::OpenForgot,
    ] {
        assert!(update(&mut form, message, &app).is_empty());
    }

    update(
        &mut form,
        Message::InstanceChanged("chat.example".to_owned()),
        &app,
    );
    assert!(form.instance_ready(&model.instance));
    let actions = update(&mut form, Message::Submit, &app);
    let [
        UserAction::SetInstance(instance),
        UserAction::SubmitLogin { .. },
    ] = actions.as_slice()
    else {
        panic!("expected SetInstance then SubmitLogin, got {actions:?}");
    };
    assert_eq!(instance.as_str(), "https://chat.example/");
}

#[test]
fn submit_emits_submit_login_with_trimmed_login() {
    let app = app();
    let mut form = filled_form();

    let actions = update(&mut form, Message::Submit, &app);
    let [UserAction::SubmitLogin { login, password }] = actions.as_slice() else {
        panic!("expected one SubmitLogin, got {actions:?}");
    };
    assert_eq!(login, "demo");
    assert_eq!(password.expose_secret(), "hunter2");
}

#[test]
fn submit_sets_the_instance_first_when_it_was_edited() {
    let app = app();
    let mut form = filled_form();
    update(
        &mut form,
        Message::InstanceChanged("other.example".to_owned()),
        &app,
    );

    let actions = update(&mut form, Message::Submit, &app);
    let [
        UserAction::SetInstance(instance),
        UserAction::SubmitLogin { .. },
    ] = actions.as_slice()
    else {
        panic!("expected SetInstance then SubmitLogin, got {actions:?}");
    };
    assert_eq!(instance.as_str(), "https://other.example/");
}

#[test]
fn submit_does_nothing_with_missing_or_invalid_fields() {
    let app = app();

    let mut empty = Form::default();
    assert!(update(&mut empty, Message::Submit, &app).is_empty());

    let mut bad_instance = filled_form();
    update(
        &mut bad_instance,
        Message::InstanceChanged("ftp://files.example".to_owned()),
        &app,
    );
    assert!(update(&mut bad_instance, Message::Submit, &app).is_empty());
    assert!(bad_instance.instance_error().is_some());

    let mut blank_instance = filled_form();
    update(
        &mut blank_instance,
        Message::InstanceChanged("  ".to_owned()),
        &app,
    );
    assert!(update(&mut blank_instance, Message::Submit, &app).is_empty());
}

#[test]
fn submit_does_nothing_while_busy() {
    let mut app = app();
    submit_login(&mut app);
    let mut form = filled_form();
    assert!(update(&mut form, Message::Submit, &app).is_empty());
}

#[test]
fn totp_step_submits_the_code_and_back_cancels() {
    let mut app = app();
    app.session.auth = Auth::AwaitingTotp {
        ticket: "ticket".to_owned(),
    };
    let mut form = filled_form();

    assert!(update(&mut form, Message::Submit, &app).is_empty());

    update(
        &mut form,
        Message::CodeChanged(" 000 000 ".to_owned()),
        &app,
    );
    let actions = update(&mut form, Message::Submit, &app);
    let [UserAction::SubmitTotp { code }] = actions.as_slice() else {
        panic!("expected one SubmitTotp, got {actions:?}");
    };
    assert_eq!(code, "000000");

    let actions = update(&mut form, Message::Back, &app);
    assert!(matches!(actions.as_slice(), [UserAction::Logout]));
}

#[test]
fn form_forgets_secrets_when_the_session_moves_on() {
    let mut app = app();
    let mut form = filled_form();
    update(&mut form, Message::CodeChanged("000000".to_owned()), &app);

    // On the credentials step (cancelled, or never left): a code is of no use.
    form.sync(&app);
    assert!(form.code().is_empty());
    assert_eq!(form.password(), "hunter2");

    // A failed attempt keeps what was typed, like the web app's form.
    let effects = submit_login(&mut app);
    form.sync(&app);
    fail(&mut app, &effects, CoreError::Network("offline".to_owned()));
    form.sync(&app);
    assert_eq!(form.password(), "hunter2");

    log_in_with(&mut app, LOGIN_OK);
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    form.sync(&app);
    assert!(form.password().is_empty());
}

#[test]
fn debug_output_never_contains_the_password() {
    let form = filled_form();
    assert!(!format!("{form:?}").contains("hunter2"));
    let message = Message::PasswordChanged("hunter2".to_owned());
    assert!(!format!("{message:?}").contains("hunter2"));
}

// --- "Sign in with your browser" (#1534) -------------------------------------------------------

#[test]
fn sign_in_with_browser_starts_on_the_typed_instance_with_the_typed_login() {
    let app = app();
    let mut form = filled_form();
    update(
        &mut form,
        Message::InstanceChanged("other.example".to_owned()),
        &app,
    );
    let actions = update(&mut form, Message::SignInWithBrowser, &app);
    assert!(
        matches!(&actions[..], [UserAction::SetInstance(url), UserAction::BrowserSignIn(flaxative_core::browser_signin::BrowserAction::Start { login: Some(login) })]
            if url.as_str() == "https://other.example/" && login == "demo"),
        "{actions:?}"
    );
    // The browser signs in: the typed password is not kept.
    assert!(form.password().is_empty());
}

#[test]
fn sign_in_with_browser_needs_an_instance_and_an_idle_form() {
    let app = app();
    let mut form = Form::default();
    update(
        &mut form,
        Message::InstanceChanged("ftp://nope".to_owned()),
        &app,
    );
    assert!(update(&mut form, Message::SignInWithBrowser, &app).is_empty());
    let mut busy = app.clone();
    submit_login(&mut busy);
    assert!(update(&mut Form::default(), Message::SignInWithBrowser, &busy).is_empty());
    // Nothing typed: no prefill.
    let actions = update(&mut Form::default(), Message::SignInWithBrowser, &app);
    assert!(matches!(
        &actions[..],
        [UserAction::BrowserSignIn(
            flaxative_core::browser_signin::BrowserAction::Start { login: None }
        )]
    ));
}

#[test]
fn second_factor_and_browser_errors_say_what_to_do() {
    use flaxative_core::browser_signin::BrowserFailure;
    let mut texts = Vec::new();
    for error in [
        AuthError::SecondFactorUnsupported {
            methods: vec!["webauthn".to_owned()],
        },
        AuthError::SecondFactorUnsupported {
            methods: vec!["sms".to_owned()],
        },
        AuthError::Browser(BrowserFailure::Unavailable),
        AuthError::Browser(BrowserFailure::NoWebApp),
        AuthError::Browser(BrowserFailure::Outdated),
        AuthError::Browser(BrowserFailure::Denied),
        AuthError::Browser(BrowserFailure::Expired),
        AuthError::Browser(BrowserFailure::TooManyAttempts {
            retry_after: Some(std::time::Duration::from_secs(30)),
        }),
        AuthError::Browser(BrowserFailure::TooManyAttempts { retry_after: None }),
        AuthError::Browser(BrowserFailure::BadAnswer),
        AuthError::Browser(BrowserFailure::Network("dns error".to_owned())),
        AuthError::Browser(BrowserFailure::Refused("No.".to_owned())),
        AuthError::Browser(BrowserFailure::Superseded),
    ] {
        let mut app = app();
        app.session.auth = Auth::LoggedOut { error: Some(error) };
        let text = login::model(&app).error_text.expect("an error text");
        assert!(!text.contains("not supported yet"), "{text}");
        assert!(!texts.contains(&text), "duplicate text: {text}");
        texts.push(text);
    }
    assert_eq!(texts[0], login::SECOND_FACTOR_PASSKEY);
    assert!(texts[0].contains(login::SIGN_IN_WITH_BROWSER));
    assert!(texts[1].contains("sms") && texts[1].contains(login::SIGN_IN_WITH_BROWSER));
    assert!(texts[7].contains("30 seconds"));
    assert!(texts[10].contains("dns error"));
    assert!(texts[11].contains("No."));
    assert_eq!(
        texts[12],
        "Cancelled: a browser sign-in was started on another account."
    );
}

#[test]
fn the_waiting_card_replaces_the_credentials() {
    let mut app = app();
    app.apply(CoreEvent::User(UserAction::BrowserSignIn(
        flaxative_core::browser_signin::BrowserAction::Start { login: None },
    )));
    // The instance's own discovery (one origin): another instance's would be refused.
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(&WELL_KNOWN.replace("fluxer.forked.io", "fluxer.example"))
            .expect("well_known.json"),
    )));
    let model = login::model(&app);
    let browser = model.browser.expect("the waiting card");
    assert_eq!(browser.code, None);
    assert_eq!(model.status_text, Some("Asking the instance for a code…"));
    app.apply(CoreEvent::Api(ApiResult::BrowserSignInStarted {
        serial: 1,
        answer: serde_json::from_str(include_str!("../../../fixtures/rest/handoff_initiate.json"))
            .expect("initiate"),
    }));
    let model = login::model(&app);
    let browser = model.browser.expect("the waiting card");
    assert_eq!(browser.code.as_deref(), Some("ABCDEF-GHJKMN"));
    assert_eq!(browser.instance_host, "fluxer.example");
    assert_eq!(browser.web_host.as_deref(), Some("fluxer.example"));
    assert_eq!(model.status_text, Some("Waiting for your browser…"));
    // A submit does nothing there.
    assert!(update(&mut filled_form(), Message::Submit, &app).is_empty());
}

#[test]
fn an_unconfirmed_web_app_says_what_the_admin_needs() {
    use flaxative_core::browser_signin::BrowserFailure;
    let mut app = app();
    app.session.auth = Auth::LoggedOut {
        error: Some(AuthError::Browser(BrowserFailure::UnconfirmedWebApp {
            host: "web.chat.example".to_owned(),
        })),
    };
    let text = login::model(&app).error_text.expect("an error text");
    // The user's part first, then the administrator's.
    let user = text
        .find("cannot be handed to a browser")
        .expect("the user's part");
    let admin = text
        .find("/api/.well-known/fluxer")
        .expect("what an administrator needs");
    assert!(user < admin, "{text}");
    assert!(text.contains("web.chat.example"));
}

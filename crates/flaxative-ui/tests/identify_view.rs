//! The identifier-first sign-in on the login screen (official fluxer #4950), drawn and clicked
//! through iced's widget protocol with the software renderer (no window, no GPU): "Continue" and
//! the password form it falls back to, the password step, the emailed code typed or pasted, a new
//! account's code and consent, "Send a new code", the ways back, and what each of them forgets.

use std::time::Duration;

use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, AuthError, CoreConfig, CoreError, CoreEvent, Effect,
    EffectId, IdentifyAction, IdentifyError, IdentifyStep, TimerId, UserAction,
};
use flaxative_ui::screens::login::{self, Form, Message, forgot, register};
use fluxer_proto::{
    EmailCodePurpose, EmailCodeSendResponse, IdentifyResponse, Timestamp, WellKnown,
};
use iced::{Point, Size, mouse};
use secrecy::ExposeSecret;
use url::Url;

mod headless;
use headless::{Frame, Harness};

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const PASSWORD_ACCOUNT: &str =
    include_str!("../../../fixtures/rest/identify_existing_password.json");
const CODE_ACCOUNT: &str = include_str!("../../../fixtures/rest/identify_existing_code.json");
const NEW_ACCOUNT: &str = include_str!("../../../fixtures/rest/identify_new.json");
const CODE_SENT: &str = include_str!("../../../fixtures/rest/email_code_sent.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const LOGIN_TOTP: &str = include_str!("../../../fixtures/rest/login_mfa.json");
const EMAIL: &str = "ada@example.com";
const PASSWORD: &str = "fixture password";
const CODE: &str = "123456";
/// 2026-12-27T12:00:00Z, a minute before `email_code_sent.json` allows a new code.
const NOW: i64 = 1_798_372_800_000;

fn today() -> time::Date {
    time::Date::from_calendar_date(2026, time::Month::December, 27).expect("a date")
}

/// The discovery document of an instance without the capability.
fn legacy() -> WellKnown {
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", "wss://fluxer.example")
        .replace("https://fluxer.forked.io", "https://fluxer.example");
    serde_json::from_str(&text).expect("well_known")
}

/// One that asks for the login first and emails codes.
fn capable() -> WellKnown {
    let mut doc = legacy();
    doc.features["identifier_first"] = true.into();
    doc.features["email_codes"] = true.into();
    doc
}

/// The store and the login form as the window holds them: a message goes through
/// `login::update` to the store, and the form follows the store after every event.
struct Screen {
    app: App,
    form: Form,
    /// The last request sent.
    request: Option<EffectId>,
    timers: Vec<(TimerId, Duration)>,
}

impl Screen {
    /// A store that knows its instance's address and nothing else of it.
    fn new() -> Self {
        let mut app = App::new(CoreConfig::new(
            Url::parse("https://fluxer.example/").expect("a URL"),
        ));
        std::sync::Arc::make_mut(&mut app.machine).clock =
            Clock::Fixed(Timestamp::from_unix_millis(NOW).expect("an instant"));
        Self {
            app,
            form: Form::default(),
            request: None,
            timers: Vec::new(),
        }
    }

    fn apply(&mut self, event: CoreEvent) -> Vec<ApiRequest> {
        let mut requests = Vec::new();
        for effect in self.app.apply(event) {
            match effect {
                Effect::Api { id, req } => {
                    self.request = Some(id);
                    requests.push(req);
                }
                Effect::Schedule { id, after } => self.timers.push((id, after)),
                _ => {}
            }
        }
        self.form.sync(&self.app);
        requests
    }

    fn answer(&mut self, answer: ApiResult) -> Vec<ApiRequest> {
        self.apply(CoreEvent::Api(answer))
    }

    /// The last request refused with the server's `code`.
    fn refuse(&mut self, status: u16, code: &str) {
        let error = CoreError::Http {
            status,
            code: Some(code.to_owned()),
            message: "The server's words.".to_owned(),
        };
        let id = self.request.expect("a request");
        self.apply(CoreEvent::EffectFailed { id, error });
    }

    fn send(&mut self, message: Message) -> Vec<ApiRequest> {
        let mut requests = Vec::new();
        for action in login::update(&mut self.form, message, &self.app, today()) {
            requests.extend(self.apply(CoreEvent::User(action)));
        }
        requests
    }

    fn type_login(&mut self, login: &str) {
        assert!(
            self.send(Message::LoginChanged(login.to_owned()))
                .is_empty()
        );
    }

    fn type_password(&mut self) {
        let typed = Message::PasswordChanged(PASSWORD.to_owned());
        assert!(self.send(typed).is_empty());
    }

    fn type_code(&mut self, text: &str) -> Vec<ApiRequest> {
        self.send(Message::SignInCodeChanged(text.to_owned()))
    }

    /// Draws the screen at the screenshots' size, 1280x720.
    fn drawn<T>(&self, look: impl FnOnce(&mut Harness, &mut Frame<'_, Message>) -> T) -> T {
        let mut harness = Harness::sized(Size::new(1280.0, 720.0));
        let model = login::model(&self.app);
        let registration = register::model(&self.app, today());
        let mut frame = harness.frame(login::view(&model, &registration, &self.form));
        look(&mut harness, &mut frame)
    }

    fn shows(&self, text: &str) -> bool {
        self.drawn(|harness, frame| harness.texts(frame).iter().any(|shown| shown == text))
    }

    fn has_input(&self, id: &'static str) -> bool {
        self.drawn(|harness, frame| harness.has_focusable(frame, id))
    }

    /// Clicks the text `label`, or `left` px left of it.
    fn click_beside(&self, label: &str, left: Option<f32>) -> Vec<Message> {
        self.drawn(|harness, frame| {
            let placed = harness.placed(frame);
            let (_, bounds) = placed
                .iter()
                .find(|(text, _)| text == label)
                .unwrap_or_else(|| panic!("no {label:?} in {placed:?}"));
            // Inside the window: a person can reach it.
            assert!(
                bounds.y >= 0.0 && bounds.y + bounds.height <= 720.0,
                "{label:?} outside the window: {bounds:?}"
            );
            let x = left.map_or(bounds.x + bounds.width / 2.0, |left| bounds.x - left);
            let at = Point::new(x, bounds.y + bounds.height / 2.0);
            harness.click(frame, at, mouse::Button::Left)
        })
    }

    fn click(&self, label: &str) -> Vec<Message> {
        self.click_beside(label, None)
    }

    /// Clicks `label` and lets the screen act on it.
    fn press(&mut self, label: &str) -> Vec<ApiRequest> {
        let messages = self.click(label);
        let [message] = &messages[..] else {
            panic!("{label:?} published {messages:?}");
        };
        self.send(message.clone())
    }

    fn step(&self) -> IdentifyStep {
        self.app.session.identify.step
    }

    fn status(&self) -> Option<&'static str> {
        login::model(&self.app).status_text
    }

    fn failed_with(&self, wanted: IdentifyError) -> bool {
        matches!(
            &self.app.session.auth,
            Auth::LoggedOut { error: Some(AuthError::Identify(error)) } if *error == wanted
        )
    }
}

fn identified(serial: u64, fixture: &str) -> ApiResult {
    ApiResult::Identified {
        serial,
        answer: serde_json::from_str(fixture).expect("identify"),
    }
}

fn verified(serial: u64, fixture: &str) -> ApiResult {
    ApiResult::SignInCodeVerified {
        serial,
        answer: Box::new(serde_json::from_str(fixture).expect("verify")),
    }
}

/// The serial and the code of the only request, a check of a code.
fn check(requests: &[ApiRequest]) -> (u64, String) {
    let [ApiRequest::VerifySignInCode { serial, code, .. }] = requests else {
        panic!("expected one check, got {requests:?}");
    };
    (*serial, code.expose_secret().to_owned())
}

/// "Continue" pressed for `login` on an instance described by `doc`: the identify request's
/// serial.
fn identifying(doc: WellKnown, login: &str) -> (Screen, u64) {
    let mut screen = Screen::new();
    screen.type_login(login);
    let requests = screen.press(login::CONTINUE);
    assert!(
        matches!(requests[..], [ApiRequest::Discover]),
        "{requests:?}"
    );
    let requests = screen.answer(ApiResult::Discover(doc));
    let [ApiRequest::Identify { serial, .. }] = requests[..] else {
        panic!("expected an identify request, got {requests:?}");
    };
    (screen, serial)
}

fn password_step() -> Screen {
    let (mut screen, serial) = identifying(capable(), EMAIL);
    let requests = screen.answer(identified(serial, PASSWORD_ACCOUNT));
    assert!(requests.is_empty(), "{requests:?}");
    assert_eq!(screen.step(), IdentifyStep::Password);
    screen
}

/// The login field of an instance known to ask for the login first, a login typed.
fn entry_step() -> Screen {
    let mut screen = password_step();
    assert!(screen.send(Message::Back).is_empty());
    assert_eq!(screen.step(), IdentifyStep::Entry);
    assert_eq!(screen.form.login(), EMAIL);
    screen
}

/// Answers the code request in `requests`: the code was emailed for `purpose`.
fn code_sent(screen: &mut Screen, requests: &[ApiRequest], purpose: EmailCodePurpose) {
    let [ApiRequest::SendSignInCode { serial, .. }] = requests else {
        panic!("expected a code request, got {requests:?}");
    };
    let mut answer: EmailCodeSendResponse = serde_json::from_str(CODE_SENT).expect("code sent");
    answer.purpose = purpose;
    screen.answer(ApiResult::SignInCodeSent {
        serial: *serial,
        answer,
    });
    assert_eq!(screen.step(), IdentifyStep::Code { purpose });
}

/// The emailed code of an existing account.
fn code_step() -> Screen {
    let (mut screen, serial) = identifying(capable(), EMAIL);
    let requests = screen.answer(identified(serial, CODE_ACCOUNT));
    assert_eq!(screen.status(), Some("Sending a code…"));
    code_sent(&mut screen, &requests, EmailCodePurpose::SignIn);
    screen
}

fn new_account_step() -> Screen {
    let (mut screen, serial) = identifying(capable(), EMAIL);
    let requests = screen.answer(identified(serial, NEW_ACCOUNT));
    assert!(requests.is_empty(), "emailed unasked: {requests:?}");
    screen
}

/// The emailed code of a new account.
fn sign_up_code_step() -> Screen {
    let mut screen = new_account_step();
    let requests = screen.press(login::EMAIL_ME_A_CODE);
    code_sent(&mut screen, &requests, EmailCodePurpose::SignUp);
    screen
}

// --- The login field --------------------------------------------------------------------------

#[test]
fn continue_asks_the_instance_and_the_password_gets_its_own_step() {
    let mut screen = Screen::new();
    // Nothing typed: today's form.
    assert!(screen.shows("Password") && screen.shows("Log in"));
    screen.type_login(EMAIL);
    screen.press(login::CONTINUE);
    assert_eq!(screen.status(), Some("Contacting the instance…"));
    let requests = screen.answer(ApiResult::Discover(capable()));
    let [ApiRequest::Identify {
        serial,
        expected_instance,
        request,
    }] = &requests[..]
    else {
        panic!("expected an identify request, got {requests:?}");
    };
    assert_eq!(expected_instance, &screen.app.session.instance);
    assert_eq!(request.email.as_deref(), Some(EMAIL));
    assert_eq!(screen.status(), Some("Checking how you sign in…"));

    screen.answer(identified(*serial, PASSWORD_ACCOUNT));
    assert!(screen.shows("Enter your password"));
    assert!(screen.shows(&format!("Signing in as {EMAIL}")));
    assert!(screen.has_input(login::PASSWORD_INPUT));
    assert!(!screen.has_input(login::LOGIN_INPUT));
    assert_eq!(
        screen.click(forgot::FORGOT_YOUR_PASSWORD),
        vec![Message::OpenForgot]
    );
    assert!(screen.click("Log in").is_empty(), "no password typed");

    screen.type_password();
    let requests = screen.press("Log in");
    let [ApiRequest::Login { login, password }] = &requests[..] else {
        panic!("expected a login, got {requests:?}");
    };
    assert_eq!(login, EMAIL);
    assert_eq!(password.expose_secret(), PASSWORD);
}

#[test]
fn an_instance_that_does_not_ask_first_falls_back_to_the_password_form() {
    let mut screen = Screen::new();
    screen.type_login(EMAIL);
    screen.press(login::CONTINUE);
    let requests = screen.answer(ApiResult::Discover(legacy()));
    assert!(requests.is_empty(), "{requests:?}");
    assert!(screen.failed_with(IdentifyError::NotOffered));
    assert_eq!(screen.form.login(), EMAIL);
    assert!(screen.has_input(login::LOGIN_INPUT) && screen.has_input(login::PASSWORD_INPUT));
    // Known now not to ask: a login without a password goes nowhere.
    assert!(!screen.shows(login::CONTINUE));
    assert!(screen.click("Log in").is_empty());
    assert!(screen.send(Message::Submit).is_empty());

    screen.type_password();
    let requests = screen.press("Log in");
    assert!(
        matches!(requests[..], [ApiRequest::Login { .. }]),
        "{requests:?}"
    );
}

#[test]
fn a_login_typed_with_its_password_goes_as_it_always_did() {
    for doc in [legacy(), capable()] {
        let mut screen = Screen::new();
        screen.type_login(EMAIL);
        screen.type_password();
        assert!(!screen.shows(login::CONTINUE));
        let requests = screen.press("Log in");
        assert!(
            matches!(requests[..], [ApiRequest::Discover]),
            "{requests:?}"
        );
        let requests = screen.answer(ApiResult::Discover(doc));
        assert!(
            matches!(requests[..], [ApiRequest::Login { .. }]),
            "{requests:?}"
        );
    }
}

#[test]
fn a_known_instance_shows_the_login_field_alone() {
    let mut screen = entry_step();
    assert!(!screen.shows("Password"));
    assert!(!screen.has_input(login::PASSWORD_INPUT));
    assert_eq!(
        screen.click(login::SIGN_IN_WITH_BROWSER),
        vec![Message::SignInWithBrowser]
    );
    assert_eq!(screen.click("Register"), vec![Message::OpenRegistration]);
    // Discovery is not read again.
    let requests = screen.press(login::CONTINUE);
    assert!(
        matches!(requests[..], [ApiRequest::Identify { .. }]),
        "{requests:?}"
    );

    let mut screen = entry_step();
    assert!(screen.press(login::USE_A_PASSWORD).is_empty());
    assert_eq!(screen.step(), IdentifyStep::Password);
    assert_eq!(screen.app.session.identify.login, EMAIL);

    let mut screen = entry_step();
    screen.type_login("  ");
    assert!(screen.click(login::CONTINUE).is_empty());
    assert!(screen.click(login::USE_A_PASSWORD).is_empty());
}

#[test]
fn continue_captures_the_parsed_target_and_drops_if_it_moves_before_start() {
    let mut screen = entry_step();
    screen.send(Message::InstanceChanged("OTHER.example:443".to_owned()));
    let actions = login::update(&mut screen.form, Message::Submit, &screen.app, today());
    let [
        UserAction::SetInstance(selected),
        UserAction::Identify(IdentifyAction::Start {
            expected_instance, ..
        }),
    ] = actions.as_slice()
    else {
        panic!("expected an ordered instance selection and bound identify start");
    };
    assert_eq!(selected.as_str(), "https://other.example/");
    assert_eq!(expected_instance, selected);

    let third = Url::parse("https://third.example/").expect("third instance");
    let mut actions = actions.into_iter();
    screen.apply(CoreEvent::User(actions.next().expect("set instance")));
    screen.apply(CoreEvent::User(UserAction::SetInstance(third.clone())));
    let requests = screen.apply(CoreEvent::User(actions.next().expect("bound start")));
    assert!(requests.is_empty());
    assert_eq!(screen.app.session.instance, third);
    assert!(matches!(screen.app.session.auth, Auth::LoggedOut { .. }));
}

#[test]
fn another_instance_typed_is_asked_itself() {
    let mut screen = entry_step();
    screen.send(Message::InstanceChanged("other.example".to_owned()));
    let requests = screen.press(login::CONTINUE);
    // Not the login to an instance whose own discovery was not read.
    assert!(
        matches!(requests[..], [ApiRequest::Discover]),
        "{requests:?}"
    );
    assert_eq!(
        screen.app.session.instance.as_str(),
        "https://other.example/"
    );

    // A password can be typed for it, on the ordinary form.
    let mut screen = entry_step();
    screen.send(Message::InstanceChanged("other.example".to_owned()));
    let requests = screen.press(login::USE_A_PASSWORD);
    assert!(
        !requests
            .iter()
            .any(|request| matches!(request, ApiRequest::Identify { .. })),
        "{requests:?}"
    );
    assert_eq!(
        screen.app.session.instance.as_str(),
        "https://other.example/"
    );
    assert!(screen.has_input(login::PASSWORD_INPUT));
    assert_eq!(screen.form.login(), EMAIL);
}

// --- The emailed code -------------------------------------------------------------------------

#[test]
fn a_whole_code_signs_in_once_however_it_arrives() {
    for whole in [CODE, " 123 456\n", "Your code: 123-456.", "123456123456"] {
        let mut screen = code_step();
        assert!(screen.has_input(login::SIGN_IN_CODE_INPUT));
        assert!(!screen.has_input(login::PASSWORD_INPUT));
        assert!(screen.type_code("12345").is_empty(), "incomplete");
        assert!(screen.click("Verify").is_empty(), "incomplete");

        let (serial, code) = check(&screen.type_code(whole));
        assert_eq!(code, CODE, "{whole:?}");
        assert_eq!(screen.form.sign_in_code(), CODE);
        assert_eq!(screen.status(), Some("Checking the code…"));
        // Again while it is checked: typed, pasted, or Enter.
        assert!(screen.type_code(whole).is_empty(), "{whole:?}");
        assert!(screen.send(Message::Submit).is_empty());

        screen.answer(verified(serial, LOGIN_OK));
        assert!(matches!(screen.app.session.auth, Auth::LoggedIn { .. }));
        assert_eq!(screen.form.sign_in_code(), "");
    }
}

#[test]
fn a_refused_code_is_corrected_or_replaced_by_pasting_another() {
    let mut screen = code_step();
    check(&screen.type_code(CODE));
    screen.refuse(400, "INVALID_SIGN_IN_CODE");
    assert!(screen.failed_with(IdentifyError::WrongCode));
    assert_eq!(screen.form.sign_in_code(), CODE, "kept to be corrected");
    // The same code does not go again by itself, only when asked.
    assert!(screen.type_code(CODE).is_empty());
    check(&screen.press("Verify"));
    screen.refuse(400, "INVALID_SIGN_IN_CODE");

    // The field's text after a paste at its end.
    let (_, code) = check(&screen.type_code("123456 654-321"));
    assert_eq!(code, "654321");
    assert_eq!(screen.form.sign_in_code(), "654321");
}

#[test]
fn a_new_code_can_be_asked_for_after_the_wait() {
    let mut screen = code_step();
    assert!(screen.type_code("123").is_empty());
    assert!(screen.click(login::SEND_A_NEW_CODE).is_empty(), "too soon");
    let (timer, _) = *screen
        .timers
        .iter()
        .find(|(_, after)| *after == Duration::from_secs(60))
        .expect("the wait's timer");
    screen.apply(CoreEvent::Timer(timer));
    let requests = screen.press(login::SEND_A_NEW_CODE);
    assert!(
        matches!(requests[..], [ApiRequest::SendSignInCode { .. }]),
        "{requests:?}"
    );
    assert_eq!(screen.form.sign_in_code(), "", "the old code is of no use");
}

#[test]
fn the_second_factor_does_not_take_the_emailed_code() {
    let mut screen = code_step();
    let (serial, _) = check(&screen.type_code(CODE));
    screen.answer(verified(serial, LOGIN_TOTP));
    assert!(screen.shows("Two-factor authentication"));
    assert!(screen.has_input(login::CODE_INPUT));
    assert!(!screen.has_input(login::SIGN_IN_CODE_INPUT));
    assert_eq!((screen.form.code(), screen.form.sign_in_code()), ("", ""));
    assert!(screen.click("Verify").is_empty());

    screen.send(Message::CodeChanged("654 321".to_owned()));
    let requests = screen.press("Verify");
    let [ApiRequest::LoginTotp { code, .. }] = &requests[..] else {
        panic!("expected the second factor, got {requests:?}");
    };
    assert_eq!(code, "654321");
}

// --- A new account ----------------------------------------------------------------------------

#[test]
fn a_new_account_is_emailed_a_code_only_when_asked() {
    let mut screen = new_account_step();
    assert_eq!(screen.step(), IdentifyStep::NewAccount { approval: false });
    assert!(!screen.shows(login::APPROVAL_NEEDED));
    let requests = screen.press(login::EMAIL_ME_A_CODE);
    assert!(
        matches!(requests[..], [ApiRequest::SendSignInCode { .. }]),
        "{requests:?}"
    );
    assert_eq!(screen.status(), Some("Sending a code…"));
    assert!(screen.click(login::EMAIL_ME_A_CODE).is_empty(), "sent once");
}

#[test]
fn an_account_an_admin_approves_is_announced_as_such() {
    let (mut screen, serial) = identifying(capable(), EMAIL);
    let approval = NEW_ACCOUNT.replace("\"open\"", "\"approval\"");
    screen.answer(identified(serial, &approval));
    assert_eq!(screen.step(), IdentifyStep::NewAccount { approval: true });
    assert!(screen.shows(login::APPROVAL_NEEDED));
}

#[test]
fn an_account_is_created_only_with_consent_and_the_button() {
    let mut screen = sign_up_code_step();
    screen.send(Message::Register(register::Message::GlobalNameChanged(
        " Ada ".to_owned(),
    )));
    assert!(screen.type_code(CODE).is_empty(), "a sign-up is not sent");
    assert!(!screen.form.consent());
    assert!(screen.click("Create account").is_empty());
    assert!(screen.send(Message::Submit).is_empty(), "Enter");

    // The box: 16 px wide, 8 px left of its text.
    let ticked = screen.click_beside(login::CONSENT, Some(16.0));
    assert_eq!(ticked, vec![Message::ConsentChanged(true)]);
    assert!(screen.send(Message::ConsentChanged(true)).is_empty());
    let requests = screen.press("Create account");
    let [
        ApiRequest::VerifySignInCode {
            code,
            consent,
            global_name,
            ..
        },
    ] = &requests[..]
    else {
        panic!("expected one check, got {requests:?}");
    };
    assert_eq!(code.expose_secret(), CODE);
    assert_eq!(*consent, Some(true));
    assert_eq!(global_name.as_deref(), Some("Ada"));
}

#[test]
fn consent_is_asked_for_only_where_the_instance_wants_it() {
    let (mut screen, serial) = identifying(capable(), EMAIL);
    let mut answer: IdentifyResponse = serde_json::from_str(NEW_ACCOUNT).expect("identify");
    answer
        .registration
        .as_mut()
        .expect("registration")
        .consent_required = false;
    screen.answer(ApiResult::Identified { serial, answer });
    let requests = screen.press(login::EMAIL_ME_A_CODE);
    code_sent(&mut screen, &requests, EmailCodePurpose::SignUp);
    assert!(!screen.shows(login::CONSENT));
    assert!(screen.type_code(CODE).is_empty(), "the button sends it");
    let requests = screen.press("Create account");
    assert!(
        matches!(
            requests[..],
            [ApiRequest::VerifySignInCode { consent: None, .. }]
        ),
        "{requests:?}"
    );
}

/// What the registration form of `screen` would send.
fn registration(screen: &mut Screen) -> flaxative_core::RegistrationForm {
    for typed in [
        register::Message::PasswordChanged(PASSWORD.to_owned()),
        register::Message::ConfirmPasswordChanged(PASSWORD.to_owned()),
    ] {
        screen.send(Message::Register(typed));
    }
    let submit = Message::Register(register::Message::Submit);
    let actions = login::update(&mut screen.form, submit, &screen.app, today());
    let [UserAction::SubmitRegistration(form)] = &actions[..] else {
        panic!("expected a registration, got {actions:?}");
    };
    (**form).clone()
}

#[test]
fn a_sign_up_that_needs_more_starts_the_registration_form_with_the_login() {
    let needs_password =
        NEW_ACCOUNT.replace("\"requires_password\": false", "\"requires_password\": true");
    assert_ne!(needs_password, NEW_ACCOUNT);
    for (identity, login) in [("email", EMAIL), ("username", "ada")] {
        let mut doc = capable();
        doc.features["account_identity"] = identity.into();
        let (mut screen, serial) = identifying(doc, login);
        screen.answer(identified(serial, &needs_password));
        assert!(login::model(&screen.app).show_registration, "{identity}");
        let form = registration(&mut screen);
        let (email, username) = match identity {
            "email" => (Some(login), None),
            _ => (None, Some(login)),
        };
        assert_eq!(form.email.as_deref(), email);
        assert_eq!(form.username.as_deref(), username);
    }

    // What the person then types stays.
    let (mut screen, serial) = identifying(capable(), EMAIL);
    screen.answer(identified(serial, &needs_password));
    screen.send(Message::Register(register::Message::EmailChanged(
        "grace@example.com".to_owned(),
    )));
    screen.form.sync(&screen.app);
    let form = registration(&mut screen);
    assert_eq!(form.email.as_deref(), Some("grace@example.com"));
}

// --- What is forgotten ------------------------------------------------------------------------

#[test]
fn back_forgets_the_secrets_and_keeps_the_login() {
    let mut screen = password_step();
    screen.type_password();
    assert!(screen.press("Back to sign-in").is_empty());
    assert_eq!(screen.form.password(), "");
    assert_eq!(screen.step(), IdentifyStep::Entry);
    assert_eq!(screen.form.login(), EMAIL);

    let mut screen = sign_up_code_step();
    screen.type_code(CODE);
    screen.send(Message::ConsentChanged(true));
    assert!(screen.press("Back to sign-in").is_empty());
    assert_eq!(screen.form.sign_in_code(), "");
    assert!(!screen.form.consent());
    assert_eq!(screen.step(), IdentifyStep::Entry);
}

#[test]
fn back_works_while_a_code_is_checked_and_signs_nobody_in() {
    let mut screen = code_step();
    let (serial, _) = check(&screen.type_code(CODE));
    screen.press("Back to sign-in");
    assert_eq!(screen.form.sign_in_code(), "");
    screen.answer(verified(serial, LOGIN_OK));
    assert!(matches!(
        screen.app.session.auth,
        Auth::LoggedOut { error: None }
    ));
}

#[test]
fn another_instance_forgets_the_secrets_and_the_consent() {
    let other = || Url::parse("https://other.example/").expect("a URL");
    let mut screen = sign_up_code_step();
    screen.type_code(CODE);
    screen.send(Message::ConsentChanged(true));
    screen.apply(CoreEvent::User(UserAction::SetInstance(other())));
    assert_eq!(screen.form.sign_in_code(), "");
    assert!(!screen.form.consent());
    assert_eq!(login::model(&screen.app).identify, None);

    let mut screen = password_step();
    screen.type_password();
    screen.apply(CoreEvent::User(UserAction::SetInstance(other())));
    assert_eq!(screen.form.password(), "");
    // The other instance was not read yet: its form asks for the login again.
    assert!(screen.has_input(login::LOGIN_INPUT));
}

// --- Texts ------------------------------------------------------------------------------------

#[test]
fn every_refusal_has_its_own_words() {
    let mut texts = Vec::new();
    for error in [
        IdentifyError::NotOffered,
        IdentifyError::Expired,
        IdentifyError::WrongCode,
        IdentifyError::CodeExpired,
        IdentifyError::Cooldown,
        IdentifyError::CodesUnavailable,
        IdentifyError::NoAccount,
        IdentifyError::BadAnswer,
        IdentifyError::Refused,
    ] {
        let mut screen = Screen::new();
        screen.app.session.auth = Auth::LoggedOut {
            error: Some(AuthError::Identify(error)),
        };
        let text = login::model(&screen.app)
            .error_text
            .expect("an error text");
        assert!(screen.shows(&text), "{text}");
        assert!(!texts.contains(&text), "duplicate text: {text}");
        texts.push(text);
    }
}

#[test]
fn no_secret_reaches_debug() {
    let mut screen = sign_up_code_step();
    screen.type_code(CODE);
    let mut printed = format!("{:?}{:?}", screen.form, login::model(&screen.app));
    let mut screen = password_step();
    screen.type_password();
    printed.push_str(&format!("{:?}{:?}", screen.form, login::model(&screen.app)));
    for message in [
        Message::LoginChanged(EMAIL.to_owned()),
        Message::PasswordChanged(PASSWORD.to_owned()),
        Message::SignInCodeChanged(CODE.to_owned()),
    ] {
        printed.push_str(&format!("{message:?}"));
    }
    for secret in [EMAIL, PASSWORD, CODE] {
        assert!(!printed.contains(secret), "{secret} leaked");
    }
}

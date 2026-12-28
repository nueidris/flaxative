//! The login screen: instance URL, credentials, the TOTP step, why a login failed, the
//! registration form ([`register`], #1349) behind "Need an account? Register", and the
//! recovery ([`forgot`], #1350) behind "Forgot your password?".
//!
//! On an instance that offers it ([`LoginModel::identify`], official fluxer #4950) the login
//! goes first, "Continue" asks the instance how it signs in, and the password, the emailed
//! code or the new account's code has a step of its own. An instance not read yet gets the
//! ordinary form, whose button is "Continue" while no password is typed.
//!
//! - [`model`] computes what the screen shows from the store ([`LoginModel`]): which step,
//!   the error text, whether a request is on its way. It is the testable half of the view.
//! - [`Form`] is the view-local state: what has been typed and not yet submitted.
//! - [`update`] applies a [`Message`] to the form and returns the `UserAction`s to send to
//!   the store (`SetInstance`, `SubmitLogin`, `SubmitTotp`, `Logout` to go back,
//!   `BrowserSignIn` for "Sign in with your browser" and its waiting card, #1534).
//! - [`view`] draws a model and a form; [`view_with`] the same with the [`Options`] of an
//!   account added or signed out while others are signed in ("Back", "Remove this account";
//!   multi-instance plan Task 21). Layout and sizes follow the web app's credentials
//!   card (`fork:fluxer_app/src/features/auth/components/pages/LoginPage.module.css`,
//!   `flow/auth_login_core/AuthLoginEmailPasswordForm.module.css`, `flow/MfaScreen.module.css`).

pub mod forgot;
pub mod register;

use std::fmt;

use flaxative_core::browser_signin::{BrowserAction, BrowserFailure};
use flaxative_core::identify::{self, IdentifyAction, IdentifyError, IdentifyStep};
use flaxative_core::{App, Auth, AuthError, UserAction};
use fluxer_proto::EmailCodePurpose;
use iced::widget::{Column, checkbox, column, container, row, rule, scrollable, space, text};
use iced::{Border, Center, Fill, Pixels};
use secrecy::SecretString;
use url::Url;

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_MONO_BOLD, FONT_SANS_SEMIBOLD};
use crate::theme::palette;
use crate::widgets::{button, text_input};

/// Shown when the instance asked for a captcha that the client could not solve. The usual
/// ALTCHA proof of work is solved by `fluxer-api` while the screen shows "Logging in…"; this
/// is only for an unknown kind of captcha, a solve that timed out, or repeated rejections.
pub const CAPTCHA_MESSAGE: &str = "This instance asked for a captcha check that the client could \
     not complete. Try again; if it keeps failing, the instance may use a captcha this client \
     does not support.";

/// "Sign in with your browser" (#1534; `SIGN_IN_WITH_BROWSER_DESCRIPTOR`,
/// `fork:fluxer_app/src/features/auth/AuthMessageDescriptors.ts:26`).
pub const SIGN_IN_WITH_BROWSER: &str = "Sign in with your browser";
/// The waiting card's title (`AuthLoginBrowserStep.tsx`, "Continue in your browser").
pub const CONTINUE_IN_BROWSER: &str = "Continue in your browser";
/// "Open browser again" (`OPEN_BROWSER_AGAIN_DESCRIPTOR`).
pub const OPEN_BROWSER_AGAIN: &str = "Open browser again";
/// "Try again" after the client stopped checking.
pub const TRY_AGAIN: &str = "Try again";
/// Leaves the waiting card; the code is withdrawn.
pub const CANCEL: &str = "Cancel";
/// The waiting card's warning under its first line: approve only on the web app's own host.
#[must_use]
pub fn approve_only_on(host: &str) -> String {
    format!("Approve only on {host}. If the page is on another address, cancel.")
}

/// Above the web address on the waiting card.
pub const NO_BROWSER_OPENED: &str = "If no browser opened, enter the code at:";
/// The waiting card's footer button ("Open browser again", "Try again").
const BROWSER_BUTTON_WIDTH: f32 = 160.0;
/// The login error of an account whose second factor this client cannot answer (#1534).
pub const SECOND_FACTOR_PASSKEY: &str = "This account's second factor is a passkey or security \
     key, which this app cannot use here. Sign in with your browser instead: select “Sign in \
     with your browser” below, and your browser will ask for your passkey.";

/// Widget id of the login (e-mail or username) input; focused when the screen opens.
pub const LOGIN_INPUT: &str = "login.login";
/// Widget id of the TOTP code input; focused when the TOTP step opens.
pub const CODE_INPUT: &str = "login.code";
/// Widget id of the password input; focused when the password step opens.
pub const PASSWORD_INPUT: &str = "login.password";
/// Widget id of the emailed code's input; focused when its step opens.
pub const SIGN_IN_CODE_INPUT: &str = "login.email-code";

/// Sends the login alone: the instance says how it signs in.
pub const CONTINUE: &str = "Continue";
/// Leaves the instance unasked.
pub const USE_A_PASSWORD: &str = "Use a password instead";
/// Asks for the code that creates an account.
pub const EMAIL_ME_A_CODE: &str = "Email me a code";
pub const SEND_A_NEW_CODE: &str = "Send a new code";
/// Beside the box, on an instance that asks for consent; its documents are named above it.
pub const CONSENT: &str = "I accept this instance's terms and want to create an account.";
/// Before a code is asked for on an instance whose admins approve accounts.
pub const APPROVAL_NEEDED: &str =
    "An admin of this instance has to approve your account before you can sign in.";

/// `.loginContainer { max-width: 26.25rem }`.
const CARD_WIDTH: f32 = 420.0;
/// The empty instance field's placeholder (#1556): there is no default instance.
pub const INSTANCE_PLACEHOLDER: &str = "https://your-instance.example";
/// Under an instance field whose text is not an instance's address.
pub const INSTANCE_ERROR: &str =
    "Enter the address of a Fluxer instance, like https://your-instance.example.";

/// Space above the scrolled registration card.
const REGISTER_TOP: f32 = 48.0;
/// The submit button of the auth forms: `.footer > * { min-width: 7rem }`.
const SUBMIT_WIDTH: f32 = 112.0;

/// What the login screen shows, computed from the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoginModel {
    /// The instance a login goes to (from the settings, or `--instance`); prefills the
    /// instance field until the user edits it. Empty while no instance is named (a fresh
    /// install, #1556): the field shows [`INSTANCE_PLACEHOLDER`] and nothing can be sent.
    pub instance: String,
    /// The account has MFA and the instance is waiting for a code: show the TOTP step
    /// instead of the credentials.
    pub show_totp: bool,
    /// Why the last attempt (or the last session) ended, in the user's words.
    pub error_text: Option<String>,
    /// A request is on its way: the fields and the submit button are disabled.
    pub busy: bool,
    /// What the client is waiting for while `busy`.
    pub status_text: Option<&'static str>,
    /// The registration form is shown instead of the sign-in form (#1349).
    pub show_registration: bool,
    /// A recovery page ("Forgot your password?", #1350) is shown instead of the sign-in form.
    pub show_recovery: bool,
    /// What the recovery shows.
    pub recovery: forgot::ForgotModel,
    /// "Sign in with your browser" is under way (#1534): the waiting card shows instead of
    /// the credentials.
    pub browser: Option<BrowserModel>,
    /// The instance's discovery was read: whether it asks for the login first is known.
    pub discovered: bool,
    /// The instance asks for the login first and says how it signs in; `None` shows the
    /// login and the password together.
    pub identify: Option<IdentifyModel>,
}

/// What the steps of the identifier-first sign-in show ([`flaxative_core::identify`]).
#[derive(Clone, PartialEq, Eq)]
pub struct IdentifyModel {
    pub step: IdentifyStep,
    /// Who signs in, on the steps after the login field.
    pub login: String,
    /// "Send a new code" may be pressed.
    pub can_resend: bool,
    /// Creating the account asks for a ticked box.
    pub consent_required: bool,
}

impl fmt::Debug for IdentifyModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdentifyModel")
            .field("step", &self.step)
            .field("login", &"[redacted]")
            .field("can_resend", &self.can_resend)
            .field("consent_required", &self.consent_required)
            .finish()
    }
}

/// What the waiting card of "Sign in with your browser" shows (#1534).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserModel {
    /// The instance signed in to, as its host.
    pub instance_host: String,
    /// The host of the web app the browser opens (where the person signs in), once known.
    pub web_host: Option<String>,
    /// The code the browser must show; `None` while the instance is asked for one.
    pub code: Option<String>,
    /// Where to type the code if no browser opened.
    pub web_address: Option<String>,
    /// Why the client stopped checking; "Try again" resumes.
    pub stalled: Option<String>,
}

/// Computes the login screen's model from the store.
#[must_use]
pub fn model(app: &App) -> LoginModel {
    let session = &app.session;
    let show_totp = matches!(session.auth, Auth::AwaitingTotp { .. });
    let error = match &session.auth {
        Auth::LoggedOut { error } => error.as_ref(),
        Auth::AwaitingTotp { .. } => session.totp_error.as_ref(),
        Auth::Discovering
        | Auth::LoggingIn
        | Auth::Registering
        | Auth::Recovering
        | Auth::Browser
        | Auth::Identifying
        | Auth::LoggedIn { .. } => None,
    };
    let in_flight = session.request_in_flight();
    let status_text = match session.auth {
        Auth::Discovering => Some("Contacting the instance…"),
        Auth::LoggingIn => Some("Logging in…"),
        Auth::AwaitingTotp { .. } if in_flight => Some("Checking the code…"),
        Auth::Browser if session.browser.code.is_none() => Some("Asking the instance for a code…"),
        Auth::Browser if session.browser.stalled.is_none() => Some("Waiting for your browser…"),
        Auth::Identifying if session.identify.is_sending_code() => Some("Sending a code…"),
        Auth::Identifying if matches!(session.identify.step, IdentifyStep::Code { .. }) => {
            Some("Checking the code…")
        }
        Auth::Identifying => Some("Checking how you sign in…"),
        Auth::AwaitingTotp { .. }
        | Auth::LoggedOut { .. }
        | Auth::Registering
        | Auth::Recovering
        | Auth::Browser
        | Auth::LoggedIn { .. } => None,
    };
    let browser = matches!(session.auth, Auth::Browser).then(|| BrowserModel {
        instance_host: flaxative_core::browser_signin::bounded(
            session.instance.host_str().unwrap_or_default(),
            flaxative_core::browser_signin::HOST_MAX,
        ),
        web_host: session.browser.web_host.clone(),
        code: session.browser.code.clone(),
        web_address: session.browser.web_address.as_deref().map(|address| {
            flaxative_core::browser_signin::bounded(
                address,
                flaxative_core::browser_signin::TEXT_MAX,
            )
        }),
        stalled: session.browser.stalled.as_deref().map(|stalled| {
            flaxative_core::browser_signin::bounded(
                stalled,
                flaxative_core::browser_signin::TEXT_MAX,
            )
        }),
    });
    LoginModel {
        instance: instance_text(session),
        show_totp,
        error_text: error.map(|error| error_text(error, show_totp)),
        busy: in_flight
            || matches!(
                session.auth,
                Auth::Discovering | Auth::LoggingIn | Auth::Identifying
            ),
        status_text,
        discovered: session.endpoints.is_some(),
        identify: session.identifier_first.then(|| IdentifyModel {
            step: session.identify.step,
            login: session.identify.login.clone(),
            can_resend: session.identify.can_resend(),
            consent_required: session.identify.consent_required,
        }),
        show_registration: session.registration.open && !show_totp,
        show_recovery: session.recovery.open && !show_totp,
        recovery: forgot::model(app),
        browser,
    }
}

/// The local date, for the registration form's date of birth: the store's clock (fixed in
/// tests) in the system's time zone.
#[must_use]
pub fn today(app: &App) -> time::Date {
    app.notif_settings
        .now()
        .as_offset_date_time()
        .to_offset(app.utc_offset())
        .date()
}

/// The wording of an [`AuthError`]; `totp` says whether it answers a TOTP code.
fn error_text(error: &AuthError, totp: bool) -> String {
    match error {
        AuthError::InvalidCredentials if totp => "Invalid or expired code.".to_owned(),
        AuthError::InvalidCredentials => "Invalid login or password.".to_owned(),
        AuthError::CaptchaRequired => CAPTCHA_MESSAGE.to_owned(),
        AuthError::IpAuthorizationRequired => "This is a new login location. The instance sent \
             you an e-mail: open the link in it to authorize this IP address, then log in again."
            .to_owned(),
        AuthError::Network(detail) => format!("Could not reach the instance: {detail}"),
        AuthError::SessionExpired => "Your session has expired. Log in again.".to_owned(),
        AuthError::SecondFactorUnsupported { methods } => {
            if methods.is_empty() || methods.iter().any(|method| method == "webauthn") {
                SECOND_FACTOR_PASSKEY.to_owned()
            } else {
                format!(
                    "This account's second factor ({}) is one this app cannot ask for here. \
                     Sign in with your browser instead: select “Sign in with your browser” \
                     below.",
                    methods.join(", ")
                )
            }
        }
        AuthError::Browser(failure) => browser_failure_text(failure),
        AuthError::Identify(error) => identify_error_text(*error).to_owned(),
        AuthError::OtherInstallation => "This app already lists an account with this user ID on \
             the same server under a different address, and cannot keep the two apart. You were \
             not signed in, and the listed account was not changed. Check the instance address, \
             or remove the listed account first."
            .to_owned(),
        AuthError::Other(detail) => format!("Login failed: {detail}"),
    }
}

/// Why an identifier-first sign-in did not go on.
fn identify_error_text(error: IdentifyError) -> &'static str {
    match error {
        IdentifyError::NotOffered => "This instance signs in with a password. Enter yours.",
        IdentifyError::Expired => "This sign-in took too long. Enter your login again.",
        IdentifyError::WrongCode => "That code is not right. Check the e-mail and try again.",
        IdentifyError::CodeExpired => "That code has expired. Send a new one.",
        IdentifyError::Cooldown => "Too many tries. Wait a moment, then try again.",
        IdentifyError::CodesUnavailable => {
            "This account signs in with an e-mailed code, and the instance cannot send one now. \
             Try again later, or sign in with your browser."
        }
        IdentifyError::NoAccount => {
            "No account uses this login, and the instance does not take new accounts."
        }
        IdentifyError::BadAnswer => "The instance's answer to the sign-in was not understood.",
        IdentifyError::Refused => "The instance refused the sign-in. Check what you typed.",
    }
}

/// Why "Sign in with your browser" ended without a session (#1534; the original's
/// `BrowserHandoffDescriptors.ts` where it has a text).
fn browser_failure_text(failure: &BrowserFailure) -> String {
    use flaxative_core::browser_signin::{HOST_MAX, TEXT_MAX, bounded};
    // Server-supplied parts are bounded here too, whoever built the failure.
    let failure = &match failure {
        BrowserFailure::Network(detail) => BrowserFailure::Network(bounded(detail, TEXT_MAX)),
        BrowserFailure::Refused(detail) => BrowserFailure::Refused(bounded(detail, TEXT_MAX)),
        BrowserFailure::ForeignApi { api } => BrowserFailure::ForeignApi {
            api: bounded(api, TEXT_MAX),
        },
        BrowserFailure::UnconfirmedWebApp { host } => BrowserFailure::UnconfirmedWebApp {
            host: bounded(host, HOST_MAX),
        },
        other => other.clone(),
    };
    match failure {
        BrowserFailure::Unavailable => {
            "This instance does not offer signing in with a browser.".to_owned()
        }
        BrowserFailure::NoWebApp => "This instance does not publish a web address this app can \
             open, so sign-in cannot be handed to a browser."
            .to_owned(),
        BrowserFailure::Outdated => "This instance's browser sign-in is too old to be used \
             safely. Ask its administrator to update it."
            .to_owned(),
        BrowserFailure::Denied => "The sign-in was cancelled in your browser.".to_owned(),
        BrowserFailure::Expired => "The sign-in request expired before your browser approved \
             it. Start again."
            .to_owned(),
        BrowserFailure::TooManyAttempts { retry_after } => match retry_after {
            Some(wait) => format!(
                "Too many sign-in attempts. Try again in {} seconds.",
                wait.as_secs().max(1)
            ),
            None => "Too many sign-in attempts. Try again in a few minutes.".to_owned(),
        },
        BrowserFailure::BadAnswer => {
            "The instance's answer to the browser sign-in was not understood.".to_owned()
        }
        BrowserFailure::Network(detail) => format!(
            "Couldn't start signing in with your browser: could not reach the instance \
             ({detail})."
        ),
        BrowserFailure::Refused(detail) => {
            format!("Couldn't start signing in with your browser: {detail}")
        }
        BrowserFailure::ForeignApi { api } => format!(
            "This instance says its API is at {api}, not at the address this app talks to, so \
             sign-in cannot be handed to a browser safely. Instances that serve their API on a \
             separate address are not supported for browser sign-in."
        ),
        BrowserFailure::Superseded => {
            "Cancelled: a browser sign-in was started on another account.".to_owned()
        }
        BrowserFailure::UnconfirmedWebApp { host } => format!(
            "This instance's web app at {host} could not be confirmed as this instance's, so \
             sign-in cannot be handed to a browser. For an administrator: {host} must serve the \
             instance's discovery document (/api/.well-known/fluxer) naming this instance's API."
        ),
    }
}

/// What the login screen offers besides today's form (multi-instance spec §6.3, §6.4; plan
/// Task 21). The default offers nothing more: the screen is today's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// "Back" under the form: leave the account being added ([`Message::Leave`]).
    pub back: bool,
    /// "Remove this account" under the form: the signed-out account's way out
    /// ([`Message::RemoveAccount`]).
    pub remove: bool,
}

/// "Back": leaves the account being added (multi-instance spec §6.3).
pub const BACK: &str = "Back";
/// Removes the account whose token the instance refused (multi-instance spec §6.4).
pub const REMOVE_ACCOUNT: &str = "Remove this account";

/// What has been typed into the login screen and not yet submitted. View-local: the store
/// never sees a password before `SubmitLogin`.
#[derive(Clone, Default)]
pub struct Form {
    /// `None` until the user edits the field; the view then shows [`LoginModel::instance`].
    instance: Option<String>,
    login: String,
    /// The user has typed into the login field: a prefill ([`Form::prefill_login`]) no
    /// longer replaces it.
    login_edited: bool,
    password: String,
    /// The store was on the password step at the last [`Form::sync`]: leaving it, also for
    /// another instance, forgets the password.
    password_step: bool,
    code: String,
    /// The emailed code, only its digits.
    sign_in_code: String,
    consent: bool,
    /// The registration form's fields.
    register: register::RegisterForm,
    /// The open registration form got the login of the sign-in that led to it.
    register_prefilled: bool,
    /// The recovery's fields (#1350).
    forgot: forgot::ForgotForm,
}

impl fmt::Debug for Form {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Form")
            .field("instance", &self.instance)
            .field("login", &"[redacted]")
            .field("password", &"[redacted]")
            .field("code", &"[redacted]")
            .field("sign_in_code", &"[redacted]")
            .field("consent", &self.consent)
            .field("register", &self.register)
            .field("forgot", &self.forgot)
            .finish()
    }
}

impl Form {
    /// The instance field's text when the user has edited it.
    #[must_use]
    pub fn instance(&self) -> Option<&str> {
        self.instance.as_deref()
    }

    #[must_use]
    pub fn login(&self) -> &str {
        &self.login
    }

    #[must_use]
    pub fn password(&self) -> &str {
        &self.password
    }

    #[must_use]
    pub fn code(&self) -> &str {
        &self.code
    }

    /// The emailed code, never the TOTP one ([`Form::code`]).
    #[must_use]
    pub fn sign_in_code(&self) -> &str {
        &self.sign_in_code
    }

    /// Whether the box that accepts what creating an account requires is ticked.
    #[must_use]
    pub fn consent(&self) -> bool {
        self.consent
    }

    /// What has been typed into the registration form.
    #[must_use]
    pub fn register(&self) -> &register::RegisterForm {
        &self.register
    }

    /// What has been typed into the recovery's pages.
    #[must_use]
    pub fn forgot(&self) -> &forgot::ForgotForm {
        &self.forgot
    }

    /// Why the edited instance field cannot be used, if it cannot. An untouched field is the
    /// store's instance and shows no error, even while it is empty (no instance named yet,
    /// #1556: [`Form::instance_ready`] says so).
    #[must_use]
    pub fn instance_error(&self) -> Option<&'static str> {
        let text = self.instance.as_deref()?;
        parse_instance(text).is_none().then_some(INSTANCE_ERROR)
    }

    /// Whether the instance field names an instance to send to: the edited text when it is
    /// one, else the store's (`store_instance`, the model's `instance`), which is empty on
    /// a fresh install until the user types one (#1556).
    #[must_use]
    pub fn instance_ready(&self, store_instance: &str) -> bool {
        match &self.instance {
            Some(_) => self.instance_error().is_none(),
            None => !store_instance.is_empty(),
        }
    }

    /// Follows the store: a TOTP code is only kept during the TOTP step, and nothing secret
    /// is kept once logged in. A failed attempt keeps what was typed, like the web app. The
    /// emailed code and the consent are only kept during the code step, and on an instance
    /// that asks for the login first the password only during its own step.
    pub fn sync(&mut self, app: &App) {
        let session = &app.session;
        if !matches!(session.identify.step, IdentifyStep::Code { .. }) {
            self.forget_sign_in_code();
        }
        let password_step = session.identify.step == IdentifyStep::Password;
        if (session.identifier_first || self.password_step) && !password_step {
            self.password.clear();
        }
        self.password_step = password_step;
        // Once per opening: what the user then changes stays.
        if !session.registration.open {
            self.register_prefilled = false;
        } else if !self.register_prefilled && !session.identify.login.is_empty() {
            self.register
                .prefill(&session.identify.login, session.username_sign_in);
            self.register_prefilled = true;
        }
        match session.auth {
            Auth::AwaitingTotp { .. } => {}
            // Nothing typed into the registration form is kept once the account exists.
            Auth::LoggedIn { .. } => {
                self.clear_secrets();
                self.register.clear();
            }
            Auth::LoggedOut { .. }
            | Auth::Discovering
            | Auth::LoggingIn
            | Auth::Registering
            | Auth::Recovering
            | Auth::Browser
            | Auth::Identifying => {
                self.code.clear();
            }
        }
        // The recovery's secrets go when it closes (or ends in a sign-in), and once the new
        // key shows (#1350).
        let recovery = &app.session.recovery;
        if !recovery.open || recovery.new_kit.is_some() {
            self.forgot.clear();
        }
    }

    /// Puts `login` into the login field (who a signed-out account was, multi-instance spec
    /// §6.4) unless something is in it or the user has typed into it.
    pub fn prefill_login(&mut self, login: &str) {
        if !self.login_edited && self.login.is_empty() {
            login.clone_into(&mut self.login);
        }
    }

    /// Forgets the passwords, the code and what the recovery's pages hold.
    pub fn clear_secrets(&mut self) {
        self.password.clear();
        self.code.clear();
        self.forget_sign_in_code();
        self.register.clear_secrets();
        self.forgot.clear();
    }

    /// Forgets the emailed code and the consent given with it.
    fn forget_sign_in_code(&mut self) {
        self.sign_in_code.clear();
        self.consent = false;
    }

    /// Whether `Submit` would send something, given the model of the same store.
    fn can_submit(&self, model: &LoginModel) -> bool {
        self.submission(model).is_some()
    }

    /// Whether the submit button of the credentials asks the instance how the login signs
    /// in, pressed or not.
    fn asks_how_to_sign_in(&self, model: &LoginModel) -> bool {
        self.typed_submission(model) == Some(Submission::Identify)
    }

    /// What `Submit` sends; nothing while a request is on its way.
    fn submission(&self, model: &LoginModel) -> Option<Submission> {
        self.typed_submission(model).filter(|_| !model.busy)
    }

    fn typed_submission(&self, model: &LoginModel) -> Option<Submission> {
        if model.show_totp {
            return (!normalized_code(&self.code).is_empty()).then_some(Submission::Totp);
        }
        let named = self.instance_ready(&model.instance) && !self.login.trim().is_empty();
        let password = !self.password.is_empty();
        let Some(identify) = &model.identify else {
            // The instance may still say that it asks first; one that does not leaves the
            // password to be typed.
            let unknown = !model.discovered || self.names_another_instance(&model.instance);
            return match (named, password) {
                (true, true) => Some(Submission::Password),
                (true, false) if unknown => Some(Submission::Identify),
                _ => None,
            };
        };
        match identify.step {
            IdentifyStep::Entry => named.then_some(Submission::Identify),
            IdentifyStep::Password => password.then_some(Submission::Password),
            IdentifyStep::NewAccount { .. } => Some(Submission::SendCode),
            IdentifyStep::Code { purpose } => {
                let consented = purpose != EmailCodePurpose::SignUp
                    || !identify.consent_required
                    || self.consent;
                (consented && identify::is_complete_code(&self.sign_in_code))
                    .then_some(Submission::SignInCode)
            }
        }
    }

    /// Whether the instance field was edited to name another instance than the store's.
    fn names_another_instance(&self, store_instance: &str) -> bool {
        self.instance
            .as_deref()
            .and_then(parse_instance)
            .is_some_and(|instance| instance.as_str() != store_instance)
    }
}

/// What the submit button sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Submission {
    Totp,
    /// The login alone: the instance says how it signs in.
    Identify,
    Password,
    SendCode,
    SignInCode,
}

/// The base URL an instance field means: `fluxer.example` is `https://fluxer.example/`.
/// Only http(s) URLs with a host are instances.
fn parse_instance(text: &str) -> Option<Url> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let url = if text.contains("://") {
        Url::parse(text).ok()?
    } else {
        Url::parse(&format!("https://{text}")).ok()?
    };
    (matches!(url.scheme(), "http" | "https") && url.has_host()).then_some(url)
}

/// A code as the instance expects it: authenticator apps show `123 456`.
fn normalized_code(code: &str) -> String {
    code.chars().filter(|c| !c.is_whitespace()).collect()
}

/// A message of the login screen.
#[derive(Clone, PartialEq, Eq)]
pub enum Message {
    InstanceChanged(String),
    LoginChanged(String),
    PasswordChanged(String),
    CodeChanged(String),
    /// Enter in a field, or the submit button of the current step.
    Submit,
    /// Leave the TOTP step or a step after the login field (or cancel a request in progress)
    /// and return to the credentials.
    Back,
    /// "Use a password instead" of asking the instance how the login signs in.
    UsePassword,
    /// The emailed code.
    SignInCodeChanged(String),
    /// The box that accepts what creating an account requires.
    ConsentChanged(bool),
    /// "Send a new code".
    ResendCode,
    /// "Need an account? Register".
    OpenRegistration,
    /// A message of the registration form.
    Register(register::Message),
    /// "Forgot your password?" (#1350).
    OpenForgot,
    /// A message of the recovery's pages.
    Forgot(forgot::Message),
    /// "Back" ([`Options::back`]): leave the account being added. Its screen turns it into
    /// the client's `CancelAdding`; the form has nothing to do.
    Leave,
    /// "Remove this account" ([`Options::remove`]). Its screen turns it into the client's
    /// `Remove`; the form has nothing to do.
    RemoveAccount,
    /// "Sign in with your browser" (#1534).
    SignInWithBrowser,
    /// The waiting card's "Open browser again".
    OpenBrowserAgain,
    /// The waiting card's "Try again", after the client stopped checking.
    RetryBrowser,
    /// The waiting card's "Cancel".
    CancelBrowser,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InstanceChanged(text) => f.debug_tuple("InstanceChanged").field(text).finish(),
            Self::LoginChanged(_) => f.write_str("LoginChanged([redacted])"),
            Self::PasswordChanged(_) => f.write_str("PasswordChanged([redacted])"),
            Self::CodeChanged(_) => f.write_str("CodeChanged([redacted])"),
            Self::UsePassword => f.write_str("UsePassword"),
            Self::SignInCodeChanged(_) => f.write_str("SignInCodeChanged([redacted])"),
            Self::ConsentChanged(consent) => {
                f.debug_tuple("ConsentChanged").field(consent).finish()
            }
            Self::ResendCode => f.write_str("ResendCode"),
            Self::Submit => f.write_str("Submit"),
            Self::Back => f.write_str("Back"),
            Self::OpenRegistration => f.write_str("OpenRegistration"),
            Self::Register(message) => f.debug_tuple("Register").field(message).finish(),
            Self::OpenForgot => f.write_str("OpenForgot"),
            Self::Forgot(message) => f.debug_tuple("Forgot").field(message).finish(),
            Self::Leave => f.write_str("Leave"),
            Self::RemoveAccount => f.write_str("RemoveAccount"),
            Self::SignInWithBrowser => f.write_str("SignInWithBrowser"),
            Self::OpenBrowserAgain => f.write_str("OpenBrowserAgain"),
            Self::RetryBrowser => f.write_str("RetryBrowser"),
            Self::CancelBrowser => f.write_str("CancelBrowser"),
        }
    }
}

/// Applies `message` to the form and returns what the store has to be told, in order.
/// `today` (the local date) checks the registration form's date of birth.
pub fn update(form: &mut Form, message: Message, app: &App, today: time::Date) -> Vec<UserAction> {
    match message {
        // Nothing to open before an instance is named (#1556); the view offers neither.
        Message::OpenRegistration | Message::OpenForgot
            if !form.instance_ready(&instance_text(&app.session)) =>
        {
            return Vec::new();
        }
        Message::OpenRegistration => {
            form.password.clear();
            // The form is the typed instance's: set it first, so its registration settings
            // are read (the original's `AuthRuntimeTargetGate`), not the saved one's.
            let mut actions = Vec::with_capacity(2);
            actions.extend(edited_instance(form, app).map(UserAction::SetInstance));
            actions.push(UserAction::OpenRegistration);
            return actions;
        }
        Message::Register(message) => return register::update(form, message, app, today),
        Message::OpenForgot => {
            form.password.clear();
            // The recovery is the typed instance's, as the registration form is.
            let mut actions = Vec::with_capacity(2);
            actions.extend(edited_instance(form, app).map(UserAction::SetInstance));
            actions.push(UserAction::Recovery(flaxative_core::RecoveryAction::Open));
            return actions;
        }
        Message::Forgot(message) => return forgot::update(form, message, app),
        Message::InstanceChanged(text) => {
            form.instance = Some(text);
            form.forget_sign_in_code();
        }
        Message::LoginChanged(text) => {
            form.login = text;
            form.login_edited = true;
        }
        Message::PasswordChanged(text) => form.password = text,
        Message::CodeChanged(text) => form.code = text,
        Message::Submit => return submit(form, app),
        Message::SignInWithBrowser => return sign_in_with_browser(form, app),
        Message::OpenBrowserAgain => {
            return vec![UserAction::BrowserSignIn(BrowserAction::OpenAgain)];
        }
        Message::RetryBrowser => return vec![UserAction::BrowserSignIn(BrowserAction::Retry)],
        Message::CancelBrowser => return vec![UserAction::BrowserSignIn(BrowserAction::Cancel)],
        // For the client, not the store: the screen that offers them sends them on.
        Message::Leave | Message::RemoveAccount => {}
        Message::UsePassword => return use_password(form, app),
        Message::SignInCodeChanged(text) => {
            let code = edited_sign_in_code(&form.sign_in_code, &text);
            let changed = code != form.sign_in_code;
            form.sign_in_code = code;
            // A whole code signs in at once; one that creates an account waits for the button.
            let signs_in = app.session.identify.step
                == IdentifyStep::Code {
                    purpose: EmailCodePurpose::SignIn,
                };
            if changed && signs_in && identify::is_complete_code(&form.sign_in_code) {
                return submit(form, app);
            }
        }
        Message::ConsentChanged(consent) => form.consent = consent,
        Message::ResendCode => {
            // The code there stops working once another is sent.
            form.sign_in_code.clear();
            return vec![UserAction::Identify(IdentifyAction::SendCode)];
        }
        Message::Back => {
            form.password.clear();
            form.code.clear();
            form.forget_sign_in_code();
            return match app.session.auth {
                // While a login is in progress, `Logout` cancels it.
                Auth::Discovering | Auth::LoggingIn | Auth::AwaitingTotp { .. } => {
                    vec![UserAction::Logout]
                }
                Auth::Identifying => vec![UserAction::Identify(IdentifyAction::Back)],
                Auth::LoggedOut { .. } if app.session.identify.step != IdentifyStep::Entry => {
                    vec![UserAction::Identify(IdentifyAction::Back)]
                }
                Auth::LoggedOut { .. }
                | Auth::Registering
                | Auth::Recovering
                | Auth::Browser
                | Auth::LoggedIn { .. } => Vec::new(),
            };
        }
    }
    Vec::new()
}

/// The store's instance as the instance field shows it: empty while none is named (#1556).
fn instance_text(session: &flaxative_core::Session) -> String {
    if session.has_instance() {
        session.instance.to_string()
    } else {
        String::new()
    }
}

/// The instance typed in the instance field, when it is one and not the store's.
fn edited_instance(form: &Form, app: &App) -> Option<url::Url> {
    form.instance
        .as_deref()
        .and_then(parse_instance)
        .filter(|instance| *instance != app.session.instance)
}

/// "Sign in with your browser": on the typed instance (set first, as a login is), with the
/// typed login as the web app's prefill. Nothing while a request is on its way or the
/// instance field is not an instance.
fn sign_in_with_browser(form: &mut Form, app: &App) -> Vec<UserAction> {
    let model = model(app);
    if model.busy
        || model.browser.is_some()
        || !form.instance_ready(&model.instance)
        || !matches!(app.session.auth, Auth::LoggedOut { .. })
    {
        return Vec::new();
    }
    // The password is not needed: the browser signs in.
    form.password.clear();
    let mut actions = Vec::with_capacity(2);
    actions.extend(edited_instance(form, app).map(UserAction::SetInstance));
    let login = form.login.trim();
    actions.push(UserAction::BrowserSignIn(BrowserAction::Start {
        login: (!login.is_empty()).then(|| login.to_owned()),
    }));
    actions
}

/// "Use a password instead": the password step, or, when another instance was typed, that
/// instance's form, which has a password field until the instance says it asks first.
fn use_password(form: &Form, app: &App) -> Vec<UserAction> {
    let login = form.login.trim();
    if login.is_empty() || model(app).busy {
        return Vec::new();
    }
    vec![edited_instance(form, app).map_or_else(
        || {
            UserAction::Identify(IdentifyAction::UsePassword {
                login: login.to_owned(),
            })
        },
        UserAction::SetInstance,
    )]
}

/// The emailed code's field after an edit: the digits of `text`, or, when a whole code was
/// pasted behind the whole code already there (a refused one), the pasted one.
fn edited_sign_in_code(current: &str, text: &str) -> String {
    let pasted = text
        .strip_prefix(current)
        .filter(|_| identify::is_complete_code(current))
        .map(identify::normalize_code)
        .filter(|code| identify::is_complete_code(code));
    pasted.unwrap_or_else(|| identify::normalize_code(text))
}

fn submit(form: &Form, app: &App) -> Vec<UserAction> {
    let model = model(app);
    if !matches!(
        app.session.auth,
        Auth::LoggedOut { .. } | Auth::AwaitingTotp { .. }
    ) {
        return Vec::new();
    }
    let on_typed_instance = |action: UserAction| {
        let mut actions = Vec::with_capacity(2);
        actions.extend(edited_instance(form, app).map(UserAction::SetInstance));
        actions.push(action);
        actions
    };
    match form.submission(&model) {
        None => Vec::new(),
        Some(Submission::Totp) => vec![UserAction::SubmitTotp {
            code: normalized_code(&form.code),
        }],
        Some(Submission::Password) => {
            let password = SecretString::from(form.password.clone());
            match model.identify {
                // The step names the login it asks the password of.
                Some(identify) => vec![UserAction::SubmitLogin {
                    login: identify.login,
                    password,
                }],
                None => on_typed_instance(UserAction::SubmitLogin {
                    login: form.login.trim().to_owned(),
                    password,
                }),
            }
        }
        Some(Submission::Identify) => {
            // Capture the target at the press, not when the queued Start is reduced.
            // An invalid edited field never falls back to the previous instance.
            let expected_instance = match form.instance.as_deref() {
                Some(text) => parse_instance(text),
                None if app.session.has_instance() => Some(app.session.instance.clone()),
                None => None,
            };
            let Some(expected_instance) = expected_instance
                .filter(|instance| identify::matches_target(instance, instance))
            else {
                return Vec::new();
            };
            on_typed_instance(UserAction::Identify(IdentifyAction::Start {
                login: form.login.trim().to_owned(),
                expected_instance,
            }))
        }
        Some(Submission::SendCode) => vec![UserAction::Identify(IdentifyAction::SendCode)],
        Some(Submission::SignInCode) => {
            let name = form.register.global_name().trim();
            vec![UserAction::Identify(IdentifyAction::SubmitCode {
                code: SecretString::from(form.sign_in_code.clone()),
                global_name: (!name.is_empty()).then(|| name.to_owned()),
                consent: form.consent,
            })]
        }
    }
}

/// Draws the login screen: the card of the current step, centred in the window.
/// `registration` is the registration form's model, drawn when
/// [`LoginModel::show_registration`].
pub fn view<'a>(
    model: &LoginModel,
    registration: &register::RegisterModel,
    form: &Form,
) -> Element<'a, Message> {
    view_with(model, registration, form, Options::default())
}

/// [`view`] with what `options` adds under the credentials ("Back", "Remove this account");
/// with the default options it is [`view`].
pub fn view_with<'a>(
    model: &LoginModel,
    registration: &register::RegisterModel,
    form: &Form,
    options: Options,
) -> Element<'a, Message> {
    if !model.show_totp
        && let Some(kit) = forgot::kit_view(&model.recovery)
    {
        // The new key after a recovery: the Account page's kit card, alone (#1350).
        return container(container(kit).width(Fill).max_width(forgot::KIT_WIDTH))
            .center(Fill)
            .padding(16)
            .style(palette::container::primary)
            .into();
    }
    let step = if let Some(browser) = &model.browser {
        browser_step(browser, model.status_text)
    } else if model.show_totp {
        totp_step(model, form)
    } else if model.show_recovery {
        forgot::view(&model.recovery, form)
    } else if model.show_registration {
        register::view(registration, form)
    } else if let Some(identify) = &model.identify {
        match identify.step {
            IdentifyStep::Entry => credentials_step(model, form, options),
            IdentifyStep::Password => password_step(model, identify, form),
            IdentifyStep::NewAccount { approval } => {
                new_account_step(model, identify, form, approval)
            }
            IdentifyStep::Code { purpose } => code_step(
                model,
                identify,
                registration,
                form,
                purpose == EmailCodePurpose::SignUp,
            ),
        }
    } else {
        credentials_step(model, form, options)
    };
    let card = container(step)
        .width(Fill)
        .max_width(CARD_WIDTH)
        .padding(32)
        .style(card_style);
    if model.show_registration || model.show_recovery {
        // The registration form (and the recovery kit's page) can be taller than the window:
        // it scrolls. A scrollable's
        // content cannot fill its height, so the card sits near the top instead of centred.
        let content = container(card).center_x(Fill).padding([REGISTER_TOP, 16.0]);
        return container(scrollable(content).width(Fill).height(Fill))
            .width(Fill)
            .height(Fill)
            .style(palette::container::primary)
            .into();
    }
    // Centred while it fits; in a window too low for it (a long error, "Sign in with your
    // browser" under the form, the 480 px minimum) it scrolls instead of being cut off.
    container(scrollable(container(card).center_x(Fill).padding(16)).width(Fill))
        .center(Fill)
        .style(palette::container::primary)
        .into()
}

/// The login field, with the password under it unless the instance is asked first how the
/// login signs in ([`LoginModel::identify`]).
fn credentials_step<'a>(model: &LoginModel, form: &Form, options: Options) -> Element<'a, Message> {
    let editable = !model.busy;
    let identifier_first = model.identify.is_some();
    let submit = form.can_submit(model).then_some(Message::Submit);
    // Nothing but the instance field works until it names an instance (#1556).
    let ready = editable && form.instance_ready(&model.instance);

    let instance = text_input::input(INSTANCE_PLACEHOLDER, {
        form.instance().unwrap_or(&model.instance)
    })
    .on_input_maybe(editable.then_some(Message::InstanceChanged))
    .on_submit_maybe(submit.clone());
    let login = text_input::input("", form.login())
        .id(LOGIN_INPUT)
        .on_input_maybe(editable.then_some(Message::LoginChanged))
        .on_submit_maybe(submit.clone());
    let password = (!identifier_first).then(|| password_field(form, editable, submit.clone()));
    let link = if identifier_first {
        let ready = ready && !form.login.trim().is_empty();
        button::link(USE_A_PASSWORD).on_press_maybe(ready.then_some(Message::UsePassword))
    } else {
        button::link(forgot::FORGOT_YOUR_PASSWORD)
            .on_press_maybe(ready.then_some(Message::OpenForgot))
    };
    let label = if identifier_first || form.asks_how_to_sign_in(model) {
        CONTINUE
    } else {
        "Log in"
    };

    column![
        title("Welcome back", 20.0),
        space().height(20),
        // `.form { gap: 1.125rem }`
        column![
            text_input::field(
                "Instance",
                instance,
                form.instance_error().map(str::to_owned)
            ),
            text_input::field("Email or username", login, None),
        ]
        .push(password)
        // `.formLinks` (`AuthLoginEmailPasswordForm.tsx:92-96`): under the password.
        .push(container(link))
        .push(model.error_text.clone().map(text_input::error_text))
        .push(footer(model.status_text, label, submit))
        .spacing(18),
        space().height(16),
        // A secondary action under the form, as the original's method step lists it
        // (`AuthLoginMethodStep.tsx` `showBrowserOption`): any second factor the web app
        // supports, a passkey included (#1534).
        button::secondary(SIGN_IN_WITH_BROWSER)
            .width(Fill)
            .on_press_maybe(ready.then_some(Message::SignInWithBrowser)),
        space().height(16),
        bottom_link(
            "Need an account?",
            "Register",
            ready.then_some(Message::OpenRegistration)
        ),
    ]
    .push(account_links(options))
    .into()
}

/// The waiting card of "Sign in with your browser" (`AuthLoginBrowserStep.tsx`,
/// `WaitingContent`): the code the browser must show, where to type it if no browser opened,
/// "Open browser again", and "Cancel"; "Try again" once the client stopped checking.
fn browser_step<'a>(browser: &BrowserModel, status: Option<&'static str>) -> Element<'a, Message> {
    let intro = match (&browser.code, &browser.stalled) {
        (None, _) => format!("Asking {} for a sign-in code…", browser.instance_host),
        (Some(_), Some(stalled)) => format!(
            "This app stopped checking whether your browser approved the sign-in. Your code \
             still works. {stalled}"
        ),
        (Some(_), None) => format!(
            "Sign in at {} in your browser and approve this app. Check that the page shows \
             this code:",
            browser
                .web_host
                .as_deref()
                .unwrap_or(&browser.instance_host)
        ),
    };
    let warning = browser
        .code
        .as_ref()
        .filter(|_| browser.stalled.is_none())
        .map(|_| {
            text(approve_only_on(
                browser
                    .web_host
                    .as_deref()
                    .unwrap_or(&browser.instance_host),
            ))
            .wrapping(text::Wrapping::WordOrGlyph)
            .size(14.0)
            .line_height(Pixels(20.0))
            .width(Fill)
            .align_x(Center)
            .style(palette::text::secondary)
        });
    let code = browser.code.clone().map(|code| {
        container(
            text(code)
                .size(28.0)
                .font(FONT_MONO_BOLD)
                .width(Fill)
                .align_x(Center),
        )
        .padding([12.0, 16.0])
        .width(Fill)
        .style(code_style)
    });
    // The address on a line of its own, so it is never cut at its `?`.
    let typed = browser
        .web_address
        .clone()
        .filter(|_| browser.code.is_some())
        .map(|address| {
            column![
                muted(NO_BROWSER_OPENED.to_owned()),
                text(address)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .size(14.0)
                    .line_height(Pixels(20.0))
                    .width(Fill)
                    .align_x(Center)
                    .style(palette::text::secondary),
            ]
        });
    let waiting = browser.code.is_some();
    // Wide enough for "Open browser again" on one line (`.footer > * { min-width: 7rem }`
    // is too narrow for it).
    let again = if browser.stalled.is_some() {
        button::primary(TRY_AGAIN).on_press(Message::RetryBrowser)
    } else {
        button::secondary(OPEN_BROWSER_AGAIN)
            .on_press_maybe(waiting.then_some(Message::OpenBrowserAgain))
    }
    .width(BROWSER_BUTTON_WIDTH);
    column![
        title(CONTINUE_IN_BROWSER, 18.0),
        space().height(6),
        muted(intro),
    ]
    // The device-code phishing cue: a code someone else started is approved on their page.
    .push(warning.map(|warning| column![space().height(6), warning]))
    .push(space().height(16))
    .push(code)
    .push(typed.map(|typed| column![space().height(12), typed]))
    .push(space().height(20))
    .push(
        column![
            rule::horizontal(1).style(footer_rule),
            row![
                text(status.unwrap_or_default())
                    .size(14.0)
                    .width(Fill)
                    .style(palette::text::secondary),
                again,
            ]
            .spacing(12)
            .align_y(Center),
        ]
        .spacing(14),
    )
    .push(space().height(16))
    .push(container(button::link(CANCEL).on_press(Message::CancelBrowser)).center_x(Fill))
    .into()
}

/// The code's box: the tertiary surface with the card's border.
fn code_style(theme: &Theme) -> container::Style {
    let colors = theme.colors();
    container::Style {
        border: Border {
            color: colors.background_modifier_accent,
            width: 1.0,
            radius: theme.tokens().radii.md.into(),
        },
        ..palette::container::primary(theme)
    }
}

/// "Back" and "Remove this account" ([`Options`]) under the credentials, centred, as the
/// TOTP step's "Back to sign-in"; nothing with the default options.
fn account_links<'a>(options: Options) -> Option<Element<'a, Message>> {
    if !options.back && !options.remove {
        return None;
    }
    let links = row![]
        .push(
            options
                .back
                .then(|| button::link(BACK).on_press(Message::Leave)),
        )
        .push(options.remove.then(|| {
            iced::widget::button(text(REMOVE_ACCOUNT).size(14.0).line_height(Pixels(20.0)))
                .padding(0)
                .style(|theme: &Theme, _status| iced::widget::button::Style {
                    background: None,
                    text_color: theme.colors().status_danger,
                    ..iced::widget::button::Style::default()
                })
                .on_press(Message::RemoveAccount)
        }))
        .spacing(24)
        .align_y(Center);
    Some(
        column![space().height(16), container(links).center_x(Fill)]
            .width(Fill)
            .into(),
    )
}

fn totp_step<'a>(model: &LoginModel, form: &Form) -> Element<'a, Message> {
    let submit = form.can_submit(model).then_some(Message::Submit);
    let code = text_input::input("", form.code())
        .id(CODE_INPUT)
        .on_input_maybe((!model.busy).then_some(Message::CodeChanged))
        .on_submit_maybe(submit.clone());

    column![
        title("Two-factor authentication", 18.0),
        space().height(6),
        muted("Enter the 6-digit code from your authenticator app or a backup code.".to_owned()),
        space().height(20),
        // `.form { gap: 1rem }`
        column![text_input::field("Code", code, model.error_text.clone())]
            .push(footer(model.status_text, "Verify", submit))
            .spacing(16),
        space().height(16),
        back_to_sign_in(),
    ]
    .into()
}

/// The steps of the identifier-first sign-in after the login field, under one title: what
/// the step says, its form, and the way back, which works while a request is on its way.
fn identify_card<'a>(
    heading: &'static str,
    intro: String,
    form: Column<'a, Message, Theme>,
) -> Element<'a, Message> {
    column![
        title(heading, 18.0),
        space().height(6),
        muted(intro),
        space().height(20),
        form.spacing(16),
        space().height(16),
        back_to_sign_in(),
    ]
    .into()
}

/// The password of the login typed before.
fn password_step<'a>(
    model: &LoginModel,
    identify: &IdentifyModel,
    form: &Form,
) -> Element<'a, Message> {
    let submit = form.can_submit(model).then_some(Message::Submit);
    identify_card(
        "Enter your password",
        format!("Signing in as {}", identify.login),
        column![
            password_field(form, !model.busy, submit.clone()),
            container(
                button::link(forgot::FORGOT_YOUR_PASSWORD)
                    .on_press_maybe((!model.busy).then_some(Message::OpenForgot)),
            ),
        ]
        .push(model.error_text.clone().map(text_input::error_text))
        .push(footer(model.status_text, "Log in", submit)),
    )
}

/// No account uses the login: nothing is emailed until the person asks for the code.
fn new_account_step<'a>(
    model: &LoginModel,
    identify: &IdentifyModel,
    form: &Form,
    approval: bool,
) -> Element<'a, Message> {
    let submit = form.can_submit(model).then_some(Message::Submit);
    identify_card(
        "Create an account",
        format!(
            "No account uses {} yet. Get a code by e-mail to create one.",
            identify.login
        ),
        Column::new()
            .push(approval.then(|| register::notice_box(APPROVAL_NEEDED.to_owned())))
            .push(model.error_text.clone().map(text_input::error_text))
            .push(status_line(model.status_text))
            .push(
                button::primary(EMAIL_ME_A_CODE)
                    .width(Fill)
                    .on_press_maybe(submit),
            ),
    )
}

/// The emailed code. For a new account also its display name and what creating it accepts:
/// the instance's documents, and a box to tick where the instance asks for consent.
fn code_step<'a>(
    model: &LoginModel,
    identify: &IdentifyModel,
    registration: &register::RegisterModel,
    form: &Form,
    signs_up: bool,
) -> Element<'a, Message> {
    let editable = !model.busy;
    let submit = form.can_submit(model).then_some(Message::Submit);
    let code = text_input::input("", form.sign_in_code())
        .id(SIGN_IN_CODE_INPUT)
        .on_input_maybe(editable.then_some(Message::SignInCodeChanged))
        .on_submit_maybe(submit.clone());
    let mut fields = column![text_input::field("Code", code, model.error_text.clone())];
    if signs_up {
        let name = text_input::input("What should people call you?", form.register.global_name())
            .on_input_maybe(editable.then_some(|text: String| {
                Message::Register(register::Message::GlobalNameChanged(text))
            }))
            .on_submit_maybe(submit.clone());
        let consent = identify.consent_required.then(|| {
            row![
                checkbox(form.consent)
                    .on_toggle_maybe(editable.then_some(Message::ConsentChanged))
                    .size(16)
                    .style(palette::checkbox::default),
                text(CONSENT)
                    .size(14.0)
                    .line_height(Pixels(20.0))
                    .width(Fill),
            ]
            .spacing(8)
            .align_y(Center)
        });
        fields = fields
            .push(text_input::field("Display name (optional)", name, None))
            .push(register::legal_notice(registration))
            .push(consent)
            .push(status_line(model.status_text))
            .push(
                button::primary("Create account")
                    .width(Fill)
                    .on_press_maybe(submit),
            );
    } else {
        fields = fields.push(footer(model.status_text, "Verify", submit));
    }
    let resend = (editable && identify.can_resend).then_some(Message::ResendCode);
    identify_card(
        "Check your e-mail",
        format!("Enter the 6-digit code sent to {}.", identify.login),
        fields.push(container(button::link(SEND_A_NEW_CODE).on_press_maybe(resend)).center_x(Fill)),
    )
}

fn password_field<'a>(
    form: &Form,
    editable: bool,
    submit: Option<Message>,
) -> Element<'a, Message> {
    let password = text_input::input("", form.password())
        .id(PASSWORD_INPUT)
        .secure(true)
        .on_input_maybe(editable.then_some(Message::PasswordChanged))
        .on_submit_maybe(submit);
    text_input::field("Password", password, None)
}

fn back_to_sign_in<'a>() -> Element<'a, Message> {
    container(button::link("Back to sign-in").on_press(Message::Back))
        .center_x(Fill)
        .into()
}

/// What the client waits for, above a button as wide as the card.
fn status_line<'a>(status: Option<&'static str>) -> Option<Element<'a, Message>> {
    status.map(|status| {
        text(status)
            .size(14.0)
            .line_height(Pixels(20.0))
            .style(palette::text::secondary)
            .into()
    })
}

/// A step's centred explanation.
fn muted<'a>(content: String) -> Element<'a, Message> {
    text(content)
        .wrapping(text::Wrapping::WordOrGlyph)
        .size(14.0)
        .line_height(Pixels(20.0))
        .width(Fill)
        .align_x(Center)
        .style(palette::text::muted)
        .into()
}

/// `AuthBottomLink` (`fork:fluxer_app/src/features/auth/flow/AuthBottomLink.tsx`): `.bottomLinkText`
/// (14 px, `--text-tertiary`), a space, and the `.bottomLinkAnchor` (14 px, `--text-link`; the
/// hover underline is not drawn: iced's text has none).
/// `on_press` is `None` while the link cannot be followed (no instance named, #1556): the
/// anchor is then muted.
fn bottom_link<'a>(
    prompt: &'static str,
    link: &'static str,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let anchor = iced::widget::button(text(link).size(14.0).line_height(Pixels(20.0)))
        .padding(0)
        .style(|theme: &Theme, status| iced::widget::button::Style {
            background: None,
            text_color: match status {
                iced::widget::button::Status::Disabled => theme.colors().text_tertiary,
                _ => theme.colors().text_link,
            },
            ..iced::widget::button::Style::default()
        })
        .on_press_maybe(on_press);
    row![
        text(prompt)
            .size(14.0)
            .line_height(Pixels(20.0))
            .style(palette::text::muted),
        anchor,
    ]
    .spacing(4)
    .align_y(Center)
    .into()
}

/// `.title`: centred, semibold.
fn title<'a>(label: &'static str, size: f32) -> Element<'a, Message> {
    text(label)
        .size(size)
        .font(FONT_SANS_SEMIBOLD)
        .width(Fill)
        .align_x(Center)
        .into()
}

/// The form's footer: a rule, then the status on the left and the submit button on the
/// right (`AuthLoginEmailPasswordForm.module.css`, `.footer`).
fn footer<'a>(
    status_text: Option<&'static str>,
    submit_label: &str,
    submit: Option<Message>,
) -> Element<'a, Message> {
    let status = text(status_text.unwrap_or_default())
        .size(14.0)
        .width(Fill)
        .style(palette::text::secondary);
    column![
        rule::horizontal(1).style(footer_rule),
        row![
            status,
            button::primary(submit_label)
                .width(SUBMIT_WIDTH)
                .on_press_maybe(submit),
        ]
        .spacing(12)
        .align_y(Center),
    ]
    // `.footer { padding-top: 0.875rem }`
    .spacing(14)
    .into()
}

/// The card around a step: the secondary surface with the notice border of the auth pages
/// (`.loginNotice`: `--background-secondary`, 1 px `--background-modifier-accent`).
fn card_style(theme: &Theme) -> container::Style {
    let colors = theme.colors();
    container::Style {
        border: Border {
            color: colors.background_modifier_accent,
            width: 1.0,
            radius: theme.tokens().radii.xl.into(),
        },
        ..palette::container::secondary(theme)
    }
}

/// `.footer { border-top: 1px solid color-mix(in srgb, var(--background-modifier-accent) 72%, transparent) }`.
fn footer_rule(theme: &Theme) -> rule::Style {
    let accent = theme.colors().background_modifier_accent;
    rule::Style {
        color: accent.scale_alpha(0.72),
        ..palette::rule::default(theme)
    }
}

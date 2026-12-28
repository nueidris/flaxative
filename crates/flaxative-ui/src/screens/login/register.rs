//! The registration form of the login screen (#1349), cloned from the original's
//! `fork:fluxer_app/src/features/auth/components/pages/RegisterPage.tsx` and
//! `flow/AuthRegisterFormCore.tsx` with `credentialRegisterFields` (`flow/RegisterFormFields.ts`):
//!
//! - "Create an account", then the instance field (as on the sign-in form), then the fields
//!   the instance asks for: Email (e-mail instances), Display name (optional), Username
//!   (optional on e-mail instances, required on username instances), Password, Confirm
//!   password, and the date of birth when the instance collects it (`asksDateOfBirthAtSignUp`);
//!   "Create account"; "Already have an account? Sign in".
//! - The original's checks: the username helper (32 characters, letters, digits and
//!   underscores), "The passwords don't match.", "Enter your real date of birth.", and the
//!   button disabled while a required field is empty.
//! - The username helpers (#1351, `useUsernameSuggestions`, `useUsernameAvailability`):
//!   "How about: <name>" from the display name while the username is empty (a click fills
//!   it), and on an instance with unique usernames "This username is already taken" (the
//!   button disabled) or "This username is available". The store asks, after its delays
//!   ([`flaxative_core::registration::UsernameHelpers`]).
//! - The server's answers: its field errors under their fields, any other refusal under the
//!   first field (`getAuthErrorMessage`), a rate limit above the form; a closed instance and
//!   an account waiting for approval replace the form with the original's notices.
//! - For a day after an instance refused a date of birth under its minimum age, "You need to
//!   be a little older to have an account." above the form, which cannot be sent (#1352,
//!   `isAgeBlocked`).
//!
//! See `docs/parity/registration.md` for what differs.

use std::fmt;
use std::time::Duration;

use flaxative_core::registration::{self, Availability, UsernameError};
use flaxative_core::{App, Auth, RegistrationError, RegistrationForm, UserAction};
use iced::widget::{Column, column, container, row, space, text};
use iced::{Border, Center, Fill, Pixels};
use secrecy::SecretString;

use super::Message as LoginMessage;
use super::{CAPTCHA_MESSAGE, Form, INSTANCE_PLACEHOLDER, edited_instance, instance_text, title};
use crate::Element;
use crate::theme::Theme;
use crate::theme::palette;
use crate::widgets::text_input;

/// Widget id of the first input of the form (Email, or Display name on username instances).
pub const FIRST_INPUT: &str = "register.first";

/// `RATE_LIMITED_DURATION_BODY_DESCRIPTOR`.
const RATE_LIMITED: &str = "You're being rate limited. Wait {duration} before trying again.";
/// `PASSWORDS_DO_NOT_MATCH_DESCRIPTOR`.
pub const PASSWORDS_DO_NOT_MATCH: &str = "The passwords don't match.";
/// `ENTER_YOUR_REAL_DATE_OF_BIRTH_DESCRIPTOR` (`DateOfBirthField.tsx`).
pub const ENTER_REAL_DATE_OF_BIRTH: &str = "Enter your real date of birth.";
/// The notice of a closed instance that hands out registration links.
pub const CLOSED_WITH_LINKS: &str =
    "Registration is currently closed. Use a registration link from an admin to create an account.";
/// The notice of a closed instance without registration links.
pub const CLOSED: &str = "Registration is currently closed.";
/// `USERNAME_TAKEN_DESCRIPTOR`, `USERNAME_AVAILABLE_DESCRIPTOR` (`AuthRegisterFormCore.tsx`).
pub const USERNAME_TAKEN: &str = "This username is already taken";
pub const USERNAME_AVAILABLE: &str = "This username is available";
/// The suggestion's line before the name (`AuthRegisterFormCore.tsx`, `<Trans>How about:`).
pub const HOW_ABOUT: &str = "How about:";
/// `AGE_BLOCKED_BODY_DESCRIPTOR` (`AgeBlockedNotice.tsx`): above the form for a day after an
/// instance refused a date of birth under its minimum age (#1352).
pub const AGE_BLOCKED: &str = "You need to be a little older to have an account.";
/// The notice after an `approval` instance registered the account.
pub const PENDING_APPROVAL: &str =
    "Your account request is pending approval. You can sign in after an admin approves it.";

/// The fields the server's errors can name, as the form shows them; an error for another
/// field (`consent`, `date_of_birth` while the field is not shown) goes above the form.
const SHOWN_FIELDS: [&str; 5] = [
    "email",
    "global_name",
    "username",
    "password",
    "date_of_birth",
];

/// What the registration form shows, computed from the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisterModel {
    /// The instance the form goes to; prefills the instance field.
    pub instance: String,
    /// People sign in with a username here: no e-mail field, a required username.
    pub username_sign_in: bool,
    /// The instance asks for the date of birth.
    pub collect_date_of_birth: bool,
    /// The form gives way to this notice: registration is closed, or the account waits for
    /// an admin's approval.
    pub notice: Option<&'static str>,
    /// Above the form: a rate limit, or a server error for a field the form does not show.
    pub form_error: Option<String>,
    /// Registration is blocked on this machine after an under-age date of birth
    /// ([`App::registration_age_blocked`]): [`AGE_BLOCKED`] above the form, which cannot be
    /// sent (`ageBlocked` in `submitDisabled`).
    pub age_blocked: bool,
    /// Under the first field: a refusal that names no field, a captcha or network failure.
    pub first_field_error: Option<String>,
    /// The server's errors by field (`email`, `global_name`, `username`, `password`,
    /// `date_of_birth`).
    pub field_errors: Vec<(String, String)>,
    /// A request is on its way: the fields and the button are disabled.
    pub busy: bool,
    /// What the client is waiting for while `busy`.
    pub status_text: Option<&'static str>,
    /// The day the date of birth is checked against.
    pub today: time::Date,
    /// The instance's terms of service and privacy policy, for the notice above the button
    /// (`RegistrationLegalNotice.tsx`).
    pub terms_url: Option<url::Url>,
    pub privacy_url: Option<url::Url>,
    /// "How about: <name>" (#1351).
    pub suggestion: Option<String>,
    /// Whether the username typed is free, on an instance with unique usernames.
    pub availability: Availability,
}

impl RegisterModel {
    fn field_error(&self, path: &str) -> Option<String> {
        self.field_errors
            .iter()
            .find(|(field, _)| field == path)
            .map(|(_, message)| message.clone())
    }

    /// The first field's path: the original's `firstFieldName`.
    fn first_field(&self) -> &'static str {
        if self.username_sign_in {
            "username"
        } else {
            "email"
        }
    }
}

/// Computes the form's model from the store; `today` is the local date.
#[must_use]
pub fn model(app: &App, today: time::Date) -> RegisterModel {
    let session = &app.session;
    let registration = &session.registration;
    let policy = registration.policy.clone().unwrap_or_default();
    let notice = if registration.closed() {
        Some(if policy.admin_registration_urls_enabled {
            CLOSED_WITH_LINKS
        } else {
            CLOSED
        })
    } else if registration.pending_approval {
        Some(PENDING_APPROVAL)
    } else {
        None
    };
    let (form_error, first_field_error) = match &registration.error {
        Some(RegistrationError::RateLimited(after)) => (Some(rate_limited(*after)), None),
        Some(RegistrationError::CaptchaRequired) => (None, Some(CAPTCHA_MESSAGE.to_owned())),
        Some(RegistrationError::Network(detail)) => (
            None,
            Some(format!("Could not reach the instance: {detail}")),
        ),
        Some(RegistrationError::Refused(message)) => (None, Some(message.clone())),
        None => (None, None),
    };
    let shown = |path: &str| {
        SHOWN_FIELDS.contains(&path)
            && (path != "email" || !session.username_sign_in)
            && (path != "date_of_birth" || policy.collect_date_of_birth)
    };
    let mut field_errors = Vec::new();
    let mut elsewhere = Vec::new();
    for field in &registration.field_errors {
        if shown(&field.path) {
            field_errors.push((field.path.clone(), field.message.clone()));
        } else {
            elsewhere.push(field.message.as_str());
        }
    }
    let form_error = form_error.or_else(|| (!elsewhere.is_empty()).then(|| elsewhere.join(" ")));
    let busy = session.request_in_flight()
        || matches!(session.auth, Auth::Discovering | Auth::Registering);
    let status_text = match session.auth {
        Auth::Discovering => Some("Contacting the instance…"),
        Auth::Registering => Some("Creating the account…"),
        _ => None,
    };
    RegisterModel {
        instance: instance_text(session),
        username_sign_in: session.username_sign_in,
        collect_date_of_birth: policy.collect_date_of_birth,
        notice,
        form_error,
        age_blocked: app.registration_age_blocked(),
        first_field_error,
        field_errors,
        busy,
        status_text,
        today,
        terms_url: policy
            .terms_url
            .as_deref()
            .and_then(|url| url::Url::parse(url).ok()),
        privacy_url: policy
            .privacy_url
            .as_deref()
            .and_then(|url| url::Url::parse(url).ok()),
        suggestion: registration.helpers.suggestion().map(str::to_owned),
        availability: if session.unique_usernames {
            registration.helpers.availability()
        } else {
            Availability::Idle
        },
    }
}

/// `formatRateLimitDuration` in `RATE_LIMITED_DURATION_BODY_DESCRIPTOR`.
pub(super) fn rate_limited(after: Duration) -> String {
    let plural = |count: u64, unit: &str| {
        if count == 1 {
            format!("1 {unit}")
        } else {
            format!("{count} {unit}s")
        }
    };
    let total = after.as_secs_f64().ceil().max(1.0);
    // Whole seconds of a `Duration`: at most `u64::MAX`, which a cast saturates to.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a positive whole number of seconds"
    )]
    let total = total as u64;
    let duration = if total < 60 {
        plural(total, "second")
    } else if total.is_multiple_of(60) {
        plural(total / 60, "minute")
    } else {
        format!(
            "{} and {}",
            plural(total / 60, "minute"),
            plural(total % 60, "second")
        )
    };
    RATE_LIMITED.replace("{duration}", &duration)
}

/// What has been typed into the registration form. View-local, like the sign-in form's.
#[derive(Clone, Default)]
pub struct RegisterForm {
    email: String,
    global_name: String,
    username: String,
    password: String,
    confirm_password: String,
    month: String,
    day: String,
    year: String,
    /// "The passwords don't match.", set by a submit and cleared by an edit of either.
    mismatch: bool,
}

impl fmt::Debug for RegisterForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RegisterForm")
            .field("email", &"[redacted]")
            .field("global_name", &self.global_name)
            .field("username", &"[redacted]")
            .field("password", &"[redacted]")
            .field("confirm_password", &"[redacted]")
            .field("date_of_birth", &"[redacted]")
            .field("mismatch", &self.mismatch)
            .finish()
    }
}

impl RegisterForm {
    /// Forgets the passwords.
    pub fn clear_secrets(&mut self) {
        self.password.clear();
        self.confirm_password.clear();
    }

    /// Forgets everything typed (after the account was created).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Fills in the login an identifier-first sign-in found no account for: the username on
    /// a username instance, else the e-mail address.
    pub(super) fn prefill(&mut self, login: &str, username_sign_in: bool) {
        let field = if username_sign_in {
            &mut self.username
        } else {
            &mut self.email
        };
        login.clone_into(field);
    }

    /// The display name typed; a sign-up by emailed code asks for it too.
    pub(super) fn global_name(&self) -> &str {
        &self.global_name
    }

    /// "The passwords don't match." is shown: the last submit found them different, and
    /// neither was edited since.
    #[must_use]
    pub fn passwords_differ(&self) -> bool {
        self.mismatch
    }

    /// The date typed, when the three fields make a plausible one.
    #[must_use]
    pub fn date_of_birth(&self, today: time::Date) -> Option<String> {
        registration::date_of_birth(&self.year, &self.month, &self.day, today)
    }

    /// "Enter your real date of birth.": all three typed, and not a plausible date.
    #[must_use]
    pub fn date_of_birth_error(&self, today: time::Date) -> Option<&'static str> {
        let typed = [&self.year, &self.month, &self.day]
            .iter()
            .all(|part| !part.trim().is_empty());
        (typed && self.date_of_birth(today).is_none()).then_some(ENTER_REAL_DATE_OF_BIRTH)
    }

    /// The two names, for the store's username helpers.
    fn names(&self) -> UserAction {
        UserAction::RegistrationNames {
            global_name: self.global_name.clone(),
            username: self.username.clone(),
        }
    }

    /// The username helper's error.
    #[must_use]
    pub fn username_error(&self) -> Option<&'static str> {
        registration::username_error(&self.username).map(|error| match error {
            UsernameError::TooLong => "Username must be 32 characters or fewer",
            UsernameError::Characters => "Only letters, numbers, and underscores",
        })
    }

    /// Whether "Create account" may be pressed (`submitDisabled`): nothing on its way, every
    /// required field typed, a required username well-formed.
    #[must_use]
    pub fn can_submit(&self, model: &RegisterModel, instance_ok: bool) -> bool {
        let required_username = model.username_sign_in;
        !model.busy
            && model.notice.is_none()
            && !model.age_blocked
            && instance_ok
            && (model.username_sign_in || !self.email.trim().is_empty())
            && (!required_username
                || (!self.username.trim().is_empty() && self.username_error().is_none()))
            && model.availability != Availability::Taken
            && !self.password.is_empty()
            && !self.confirm_password.is_empty()
            && (!model.collect_date_of_birth || self.date_of_birth(model.today).is_some())
    }
}

/// A message of the registration form.
#[derive(Clone, PartialEq, Eq)]
pub enum Message {
    EmailChanged(String),
    GlobalNameChanged(String),
    UsernameChanged(String),
    PasswordChanged(String),
    ConfirmPasswordChanged(String),
    MonthChanged(String),
    DayChanged(String),
    YearChanged(String),
    /// "Create account", or Enter in a field.
    Submit,
    /// "Already have an account? Sign in".
    SignIn,
    /// A link of the legal notice: open it in the browser.
    OpenLink(url::Url),
    /// The suggested username clicked: it fills the field (#1351).
    UseSuggestion(String),
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmailChanged(_) => f.write_str("EmailChanged([redacted])"),
            Self::GlobalNameChanged(text) => {
                f.debug_tuple("GlobalNameChanged").field(text).finish()
            }
            Self::UsernameChanged(text) => f.debug_tuple("UsernameChanged").field(text).finish(),
            Self::PasswordChanged(_) => f.write_str("PasswordChanged([redacted])"),
            Self::ConfirmPasswordChanged(_) => f.write_str("ConfirmPasswordChanged([redacted])"),
            Self::MonthChanged(_) => f.write_str("MonthChanged([redacted])"),
            Self::DayChanged(_) => f.write_str("DayChanged([redacted])"),
            Self::YearChanged(_) => f.write_str("YearChanged([redacted])"),
            Self::Submit => f.write_str("Submit"),
            Self::SignIn => f.write_str("SignIn"),
            Self::OpenLink(url) => f.debug_tuple("OpenLink").field(&url.as_str()).finish(),
            Self::UseSuggestion(name) => f.debug_tuple("UseSuggestion").field(name).finish(),
        }
    }
}

/// Applies `message` to the form and returns what the store has to be told, in order.
pub fn update(form: &mut Form, message: Message, app: &App, today: time::Date) -> Vec<UserAction> {
    let register = &mut form.register;
    match message {
        Message::EmailChanged(text) => register.email = text,
        // The helpers follow the two names (#1351).
        Message::GlobalNameChanged(text) => {
            register.global_name = text;
            return vec![register.names()];
        }
        Message::UsernameChanged(text) | Message::UseSuggestion(text) => {
            register.username = text;
            return vec![register.names()];
        }
        Message::PasswordChanged(text) => {
            register.password = text;
            register.mismatch = false;
        }
        Message::ConfirmPasswordChanged(text) => {
            register.confirm_password = text;
            register.mismatch = false;
        }
        Message::MonthChanged(text) => register.month = digits(&text, 2),
        Message::DayChanged(text) => register.day = digits(&text, 2),
        Message::YearChanged(text) => register.year = digits(&text, 4),
        Message::Submit => return submit(form, app, today),
        Message::OpenLink(url) => return vec![UserAction::OpenUrl(url)],
        Message::SignIn => {
            register.clear_secrets();
            register.mismatch = false;
            return vec![UserAction::CloseRegistration];
        }
    }
    Vec::new()
}

/// The digits of `text`, at most `max` of them: the date fields take numbers only.
fn digits(text: &str, max: usize) -> String {
    text.chars()
        .filter(char::is_ascii_digit)
        .take(max)
        .collect()
}

fn submit(form: &mut Form, app: &App, today: time::Date) -> Vec<UserAction> {
    let model = model(app, today);
    if !model.busy
        && let Some(instance) = edited_instance(form, app)
    {
        // Another instance was typed: the form shown (its fields, a closed notice) is the
        // previous one's. Set it and read its settings first, as the original only shows a
        // form for an instance it knows (`AuthRuntimeTargetGate`); the next press sends.
        return vec![
            UserAction::SetInstance(instance),
            UserAction::OpenRegistration,
        ];
    }
    let instance_ok = form.instance_ready(&model.instance);
    if !form.register.can_submit(&model, instance_ok) {
        return Vec::new();
    }
    let register = &mut form.register;
    if register.password != register.confirm_password {
        register.mismatch = true;
        return Vec::new();
    }
    let optional = |text: &str| {
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    let registration = RegistrationForm {
        email: (!model.username_sign_in).then(|| register.email.trim().to_owned()),
        username: optional(&register.username),
        global_name: optional(&register.global_name),
        password: SecretString::from(register.password.clone()),
        date_of_birth: model
            .collect_date_of_birth
            .then(|| register.date_of_birth(today))
            .flatten(),
        // The session adds the registration link's code (#1550).
        registration_url_code: None,
    };
    vec![UserAction::SubmitRegistration(Box::new(registration))]
}

/// Draws the registration form: the card's content.
pub fn view<'a>(model: &RegisterModel, form: &Form) -> Element<'a, LoginMessage> {
    let register = &form.register;
    let editable = !model.busy;
    let instance_ok = form.instance_ready(&model.instance);
    let submit = register
        .can_submit(model, instance_ok)
        .then_some(LoginMessage::Register(Message::Submit));
    let on = |make: fn(String) -> Message| {
        editable.then_some(move |text: String| LoginMessage::Register(make(text)))
    };

    let instance = text_input::input(INSTANCE_PLACEHOLDER, {
        form.instance().unwrap_or(&model.instance)
    })
    .on_input_maybe(editable.then_some(LoginMessage::InstanceChanged))
    // Enter here always reaches `submit`, which reads an edited instance even when the form
    // cannot be sent (under a closed notice, or with fields still empty).
    .on_submit_maybe(editable.then_some(LoginMessage::Register(Message::Submit)));

    let mut fields: Column<'a, LoginMessage, Theme> = column![text_input::field(
        "Instance",
        instance,
        form.instance_error().map(str::to_owned)
    )]
    .spacing(18);

    if let Some(notice) = model.notice {
        fields = fields.push(notice_box(notice.to_owned()));
        return column![
            title("Create an account", 20.0),
            space().height(20),
            fields,
            space().height(16),
            bottom_link(),
        ]
        .into();
    }

    let first_error = |path: &str| {
        model.field_error(path).or_else(|| {
            (model.first_field() == path)
                .then(|| model.first_field_error.clone())
                .flatten()
        })
    };
    if let Some(error) = &model.form_error {
        fields = fields.push(notice_box(error.clone()));
    }
    if model.age_blocked {
        fields = fields.push(notice_box(AGE_BLOCKED.to_owned()));
    }
    if !model.username_sign_in {
        let email = text_input::input("", &register.email)
            .id(FIRST_INPUT)
            .on_input_maybe(on(Message::EmailChanged))
            .on_submit_maybe(submit.clone());
        fields = fields.push(text_input::field("Email", email, first_error("email")));
    }
    let mut global_name = text_input::input("What should people call you?", &register.global_name)
        .on_input_maybe(on(Message::GlobalNameChanged))
        .on_submit_maybe(submit.clone());
    if model.username_sign_in {
        global_name = global_name.id(FIRST_INPUT);
    }
    fields = fields.push(text_input::field(
        "Display name (optional)",
        global_name,
        model.field_error("global_name"),
    ));
    fields = fields.push(username_field(
        model,
        register,
        &first_error,
        submit.clone(),
        editable,
    ));
    let password = text_input::input("", &register.password)
        .secure(true)
        .on_input_maybe(on(Message::PasswordChanged))
        .on_submit_maybe(submit.clone());
    fields = fields.push(text_input::field(
        "Password",
        password,
        model.field_error("password"),
    ));
    let confirm = text_input::input("", &register.confirm_password)
        .secure(true)
        .on_input_maybe(on(Message::ConfirmPasswordChanged))
        .on_submit_maybe(submit.clone());
    fields = fields.push(text_input::field(
        "Confirm password",
        confirm,
        register.mismatch.then(|| PASSWORDS_DO_NOT_MATCH.to_owned()),
    ));
    if model.collect_date_of_birth {
        fields = fields.push(date_of_birth_field(
            model,
            register,
            submit.clone(),
            editable,
        ));
    }
    fields = fields.push(legal_notice(model));
    // `<Button type="submit" fitContainer>`: the whole width; what the client waits for
    // above it while a request is on its way.
    fields = fields.push(model.status_text.map(|status| {
        text(status)
            .size(14.0)
            .line_height(Pixels(20.0))
            .style(palette::text::secondary)
    }));
    fields = fields.push(
        crate::widgets::button::primary("Create account")
            .width(Fill)
            .on_press_maybe(submit),
    );

    column![
        title("Create an account", 20.0),
        space().height(20),
        fields,
        space().height(16),
        bottom_link(),
    ]
    .into()
}

/// The username field and its helper line (`AuthRegisterFormCore.tsx` `helperTextState`): the
/// format error, or on username instances the sign-in hint.
fn username_field<'a>(
    model: &RegisterModel,
    register: &RegisterForm,
    first_error: &dyn Fn(&str) -> Option<String>,
    submit: Option<LoginMessage>,
    editable: bool,
) -> Element<'a, LoginMessage> {
    let (label, placeholder) = if model.username_sign_in {
        ("Username", "")
    } else {
        ("Username (optional)", "Leave blank for a random username")
    };
    let input = text_input::input(placeholder, &register.username)
        .on_input_maybe(
            editable
                .then_some(|text: String| LoginMessage::Register(Message::UsernameChanged(text))),
        )
        .on_submit_maybe(submit);
    // `helperTextState`, in its order.
    let helper: Option<Element<'a, LoginMessage>> = match register.username_error() {
        Some(error) => Some(helper_text(error, true)),
        None if model.availability == Availability::Taken => {
            Some(helper_text(USERNAME_TAKEN, true))
        }
        None if model.availability == Availability::Available => {
            Some(helper_text(USERNAME_AVAILABLE, false))
        }
        None if register.username.trim().is_empty() && model.suggestion.is_some() => model
            .suggestion
            .clone()
            .map(|name| suggestion_line(name, editable)),
        None if model.username_sign_in && model.first_field_error.is_none() => Some(helper_text(
            "You sign in with this username. Pick one you will remember.",
            false,
        )),
        None => None,
    };
    column![text_input::field(label, input, first_error("username"))]
        .push(helper)
        .spacing(4)
        .into()
}

/// "How about: <name>" (`.usernameHint` with `.suggestionLink`): the name a link that fills
/// the field.
fn suggestion_line<'a>(name: String, editable: bool) -> Element<'a, LoginMessage> {
    let link = iced::widget::button(text(name.clone()).size(12.0).line_height(Pixels(16.0)))
        .padding(0)
        .style(|theme: &Theme, _status| iced::widget::button::Style {
            background: None,
            text_color: theme.colors().text_link,
            ..iced::widget::button::Style::default()
        })
        .on_press_maybe(editable.then_some(LoginMessage::Register(Message::UseSuggestion(name))));
    row![helper_text(HOW_ABOUT, false), link]
        .spacing(4)
        .align_y(Center)
        .into()
}

/// `.usernameHint` / `.usernameError`: 12 px under the field.
fn helper_text<'a>(label: &'static str, error: bool) -> Element<'a, LoginMessage> {
    text(label)
        .size(12.0)
        .line_height(Pixels(16.0))
        .style(move |theme: &Theme| {
            let colors = theme.colors();
            text::Style {
                color: Some(if error {
                    palette::mix(colors.status_danger, colors.text_primary, 22.0)
                } else {
                    colors.text_tertiary
                }),
            }
        })
        .into()
}

/// `DateOfBirthField`: "Date of birth" over Month, Day and Year (the en-US order), with the
/// plausibility error or the server's below.
fn date_of_birth_field<'a>(
    model: &RegisterModel,
    register: &RegisterForm,
    submit: Option<LoginMessage>,
    editable: bool,
) -> Element<'a, LoginMessage> {
    let part = |placeholder: &str, value: &str, make: fn(String) -> Message| {
        text_input::input(placeholder, value)
            .on_input_maybe(
                editable.then_some(move |text: String| LoginMessage::Register(make(text))),
            )
            .on_submit_maybe(submit.clone())
            .width(Fill)
    };
    let error = model
        .field_error("date_of_birth")
        .or_else(|| register.date_of_birth_error(model.today).map(str::to_owned));
    // `.fieldset { gap: 0.5rem }`, `.fieldsRow { gap: 0.5rem }`.
    column![
        text("Date of birth")
            .size(text_input::TEXT_SIZE)
            .line_height(Pixels(text_input::LINE_HEIGHT))
            .font(crate::theme::fonts::FONT_SANS_MEDIUM),
        row![
            part("Month", &register.month, Message::MonthChanged),
            part("Day", &register.day, Message::DayChanged),
            part("Year", &register.year, Message::YearChanged),
        ]
        .spacing(8),
    ]
    .push(error.map(text_input::error_text))
    .spacing(8)
    .into()
}

/// `RegistrationLegalNotice`: what creating the account accepts, with the instance's links;
/// nothing when it publishes neither (`.legalNotice`: 14 px, `--text-primary`, the links in
/// `--text-link`, underlined).
pub(super) fn legal_notice<'a>(model: &RegisterModel) -> Option<Element<'a, LoginMessage>> {
    use iced::widget::span;
    use iced::widget::text::{Rich, Span};

    let link = |label: &'static str, url: &url::Url| -> Span<'a, LoginMessage, iced::Font> {
        span(label)
            .link(LoginMessage::Register(Message::OpenLink(url.clone())))
            .underline(true)
            .color(palette::view_color(|colors| colors.text_link))
    };
    let spans: Vec<Span<'a, LoginMessage, iced::Font>> =
        match (&model.terms_url, &model.privacy_url) {
            (Some(terms), Some(privacy)) => vec![
                span("By creating an account, you agree to the "),
                link("terms of service", terms),
                span(". The "),
                link("privacy policy", privacy),
                span(" explains how we handle your data."),
            ],
            (Some(terms), None) => vec![
                span("By creating an account, you agree to the "),
                link("terms of service", terms),
                span("."),
            ],
            (None, Some(privacy)) => vec![
                span("The "),
                link("privacy policy", privacy),
                span(" explains how we handle your data."),
            ],
            (None, None) => return None,
        };
    let rich: Rich<'a, LoginMessage, LoginMessage, Theme> = iced::widget::rich_text(spans)
        .on_link_click(std::convert::identity)
        .size(14.0)
        .line_height(Pixels(20.0))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        });
    Some(rich.into())
}

/// `.registrationNotice`: a bordered box, centred text.
pub(super) fn notice_box<'a>(notice: String) -> Element<'a, LoginMessage> {
    container(
        text(notice)
            .size(14.0)
            .line_height(Pixels(20.0))
            .width(Fill)
            .align_x(Center),
    )
    .width(Fill)
    .padding([12, 16])
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            border: Border {
                color: colors.background_modifier_accent,
                width: 1.0,
                radius: 8.0.into(),
            },
            text_color: Some(colors.text_primary),
            ..palette::container::secondary(theme)
        }
    })
    .into()
}

/// `AuthBottomLink` `variant="login"`: "Already have an account? Sign in".
fn bottom_link<'a>() -> Element<'a, LoginMessage> {
    super::bottom_link(
        "Already have an account?",
        "Sign in",
        Some(LoginMessage::Register(Message::SignIn)),
    )
}

//! Identifier-first sign-in (official fluxer #4950): the instance says how an e-mail address or
//! username signs in before a password is asked for, and may email a code instead.
//!
//! ```text
//! Entry --Start: POST /auth/identify--> password account ----------> Password (the login as before)
//!   ^                                   code account --email-code/send--> Code --verify--> LoggedIn
//!   |                                   new, by code --> NewAccount --send--> Code           | MFA
//!   |                                   new, needs more --> the registration form            v
//!   +--- Back / ticket expired                                                     as after a login
//! ```
//!
//! Only on an instance whose discovery advertises it ([`Session::identifier_first`]); elsewhere the
//! password form works as it always did. The server decides everything that matters: which method
//! an account uses, whether a code is right, whether a second factor follows. The ticket and the
//! code never leave the session but in the bodies sent to the account's own instance. While a
//! request is on its way the session is [`Auth::Identifying`]; its answer names the request's
//! serial, so the answer of a cancelled attempt is dropped.
//!
//! A sign-up that needs more than a code (a password, a username, a date of birth, a registration
//! link) opens the registration form ([`crate::registration`]) with the address filled in.
//!
//! [`Session::identifier_first`]: crate::Session::identifier_first
//! [`Auth::Identifying`]: crate::Auth::Identifying

use std::fmt;
use std::time::Duration;

use fluxer_proto::errors::ApiFieldError;
use fluxer_proto::{AuthToken, EmailCodePurpose, EmailCodeVerifyResponse, LoginResponse, Timestamp};
use secrecy::{ExposeSecret, SecretString};
use url::Url;

use crate::browser_signin::{TEXT_MAX, bounded};
use crate::error::{AuthError, CoreError};
use crate::ids::TimerId;

/// How long the server keeps an identify ticket.
pub const TICKET_LIFETIME: Duration = Duration::from_secs(15 * 60);
/// The digits of an emailed code.
pub const CODE_LENGTH: usize = 6;
/// The longest the client itself holds "Send a new code" back, whatever the server's clock says.
pub const RESEND_WAIT_MAX: Duration = Duration::from_secs(5 * 60);
/// How long it is held back after a refusal that names no wait.
pub const RESEND_WAIT: Duration = Duration::from_secs(30);

/// The code in `text`, typed or pasted with spaces, dashes or words around it: its first
/// [`CODE_LENGTH`] ASCII digits, fewer while it is incomplete. The same code pasted twice is one
/// code.
#[must_use]
pub fn normalize_code(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_digit)
        .take(CODE_LENGTH)
        .collect()
}

/// Whether `code`, as [`normalize_code`] gives it, has every digit.
#[must_use]
pub fn is_complete_code(code: &str) -> bool {
    code.len() == CODE_LENGTH && code.bytes().all(|byte| byte.is_ascii_digit())
}

/// Whether the selected identifier-sign-in target is still the active instance.
/// `Url` normalizes an origin's host and default port. Match its full base URL too, because
/// the REST client appends its route to that base (same-origin path prefixes can differ).
/// No fallback to another instance or to a browser alias; an ambiguous URL is refused.
#[must_use]
pub fn matches_target(expected: &Url, active: &Url) -> bool {
    expected == active
        && !crate::is_no_instance(expected)
        && matches!(expected.scheme(), "http" | "https")
        && expected.has_host()
        && expected.username().is_empty()
        && expected.password().is_none()
        && expected.query().is_none()
        && expected.fragment().is_none()
}

/// What the login screen asks of the identifier-first sign-in. `Debug` leaves the login and the
/// code out.
#[derive(Clone)]
pub enum IdentifyAction {
    /// "Continue" with what the login field holds, only on the instance selected then.
    Start {
        login: String,
        expected_instance: Url,
    },
    /// "Email me a code" for a new account, or "Send a new code".
    SendCode,
    /// The emailed code. For a new account, `global_name` is its display name and `consent`
    /// whether the person accepted the terms; neither is sent when an account signs in.
    SubmitCode {
        code: SecretString,
        global_name: Option<String>,
        consent: bool,
    },
    /// "Use a password instead": the password step without asking the instance.
    UsePassword { login: String },
    /// Back to the login field; a request on its way is cancelled.
    Back,
}

impl fmt::Debug for IdentifyAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Start { .. } => "Start",
            Self::SendCode => "SendCode",
            Self::SubmitCode { .. } => "SubmitCode",
            Self::UsePassword { .. } => "UsePassword",
            Self::Back => "Back",
        })
    }
}

/// The step the login screen shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdentifyStep {
    /// The login field.
    #[default]
    Entry,
    /// The password of [`Identify::login`], sent as a login always was.
    Password,
    /// No account uses the address and a code can create one; nothing was emailed yet.
    NewAccount {
        /// An admin has to approve the account.
        approval: bool,
    },
    /// A code was emailed.
    Code { purpose: EmailCodePurpose },
}

/// Why an identifier-first sign-in did not go on. The login screen words it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdentifyError {
    /// The instance has no identifier-first sign-in: the password form shows.
    NotOffered,
    /// The ticket ran out: the login has to be entered again.
    Expired,
    /// The code is not the one emailed; another may be typed.
    WrongCode,
    /// The code ran out; a new one can be sent.
    CodeExpired,
    /// Too many tries, or a new code asked for too soon.
    Cooldown,
    /// The account signs in by code and the instance cannot email one.
    CodesUnavailable,
    /// No account uses the login, and the instance takes no new ones.
    NoAccount,
    /// An answer this client cannot use.
    BadAnswer,
    /// Refused, in words that repeat what was typed: they are not shown.
    Refused,
}

/// The request an [`Identify`] waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Request {
    Identify,
    Send,
    Verify,
}

/// The identifier-first sign-in of a session. Its `Debug` leaves the login and the ticket out.
#[derive(Clone, Default)]
pub struct Identify {
    pub step: IdentifyStep,
    /// The login the step is about; empty on [`IdentifyStep::Entry`] before a request. While
    /// the registration form is open, the login it starts with.
    pub login: String,
    /// The new account is not created before the person accepts the terms.
    pub consent_required: bool,
    pub(crate) ticket: Option<SecretString>,
    /// Discovery runs first; the request goes once it answers.
    pub(crate) pending_start: bool,
    /// The selected target from Start, held until the first identify request is emitted.
    pub(crate) expected_instance: Option<Url>,
    pub(crate) ticket_timer: Option<TimerId>,
    pub(crate) resend_timer: Option<TimerId>,
    /// The serial of the last request sent; never reset, so an answer is tied to its request.
    serial: u64,
    pub(crate) request: Option<Request>,
}

impl fmt::Debug for Identify {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identify")
            .field("step", &self.step)
            .field("ticket", &self.ticket.as_ref().map(|_| "<redacted>"))
            .field("pending_start", &self.pending_start)
            .field("serial", &self.serial)
            .field("request", &self.request)
            .finish_non_exhaustive()
    }
}

impl Identify {
    /// Whether "Send a new code" may be pressed.
    #[must_use]
    pub fn can_resend(&self) -> bool {
        matches!(self.step, IdentifyStep::Code { .. })
            && self.ticket.is_some()
            && self.resend_timer.is_none()
    }

    /// Whether the request on its way is the one that emails a code.
    #[must_use]
    pub fn is_sending_code(&self) -> bool {
        self.request == Some(Request::Send)
    }

    /// Whether the code creates an account.
    pub(crate) fn signs_up(&self) -> bool {
        matches!(
            self.step,
            IdentifyStep::NewAccount { .. }
                | IdentifyStep::Code {
                    purpose: EmailCodePurpose::SignUp
                }
        )
    }

    /// How the server's `message` shows: not at all when it repeats the login, the ticket or
    /// what may be the code being checked.
    fn told(&self, message: &str) -> AuthError {
        let folded = message.to_lowercase();
        let repeats = |typed: &str| !typed.is_empty() && folded.contains(&typed.to_lowercase());
        if repeats(&self.login)
            || self
                .ticket
                .as_ref()
                .is_some_and(|ticket| repeats(ticket.expose_secret()))
            || (self.request == Some(Request::Verify)
                && is_complete_code(&normalize_code(message)))
        {
            AuthError::Identify(IdentifyError::Refused)
        } else {
            AuthError::Other(bounded(message, TEXT_MAX))
        }
    }

    /// Back to the start, dropping the ticket; a late answer finds nothing to wait for.
    pub(crate) fn reset(&mut self) {
        self.go_to(IdentifyStep::Entry, String::new());
    }

    /// `step` for `login`, without a ticket.
    pub(crate) fn go_to(&mut self, step: IdentifyStep, login: String) {
        *self = Self {
            step,
            login,
            serial: self.serial,
            ..Self::default()
        };
    }

    /// A request is about to be sent: the serial it carries.
    pub(crate) fn sending(&mut self, request: Request) -> u64 {
        self.serial = self.serial.wrapping_add(1);
        self.request = Some(request);
        self.serial
    }

    /// Whether the answer `serial` of a `request` is the one waited for.
    pub(crate) fn awaits(&self, serial: u64, request: Request) -> bool {
        self.request == Some(request) && self.serial == serial
    }

    /// Whether the refusal `serial` is of the request waited for.
    pub(crate) fn awaits_any(&self, serial: u64) -> bool {
        self.request.is_some() && self.serial == serial
    }

    pub(crate) fn owns_timer(&self, id: TimerId) -> bool {
        self.ticket_timer == Some(id) || self.resend_timer == Some(id)
    }
}

/// How long "Send a new code" is held back, at most [`RESEND_WAIT_MAX`]; `None` when it is
/// allowed already.
pub(crate) fn resend_wait(available_at: Timestamp, now: Timestamp) -> Option<Duration> {
    let millis = available_at.unix_millis().saturating_sub(now.unix_millis());
    let wait = u64::try_from(millis).ok().filter(|millis| *millis > 0)?;
    Some(Duration::from_millis(wait).min(RESEND_WAIT_MAX))
}

/// The session a verify answer carries, if it signs in.
pub(crate) fn session_of(answer: &EmailCodeVerifyResponse) -> Option<&AuthToken> {
    match answer {
        EmailCodeVerifyResponse::Login(login) => match &**login {
            LoginResponse::Ok(token) => Some(token),
            LoginResponse::Mfa { .. } => None,
        },
        EmailCodeVerifyResponse::PendingApproval { .. } => None,
    }
}

/// A refusal that means something to the flow; any other is shown with the server's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    TicketGone,
    WrongCode,
    CodeExpired,
    Cooldown,
    CodesUnavailable,
    PasswordRequired,
    NotOffered,
}

fn refusal_by_code(code: &str) -> Option<Refusal> {
    Some(match code {
        "UNKNOWN_SIGN_IN_TICKET" => Refusal::TicketGone,
        "INVALID_SIGN_IN_CODE" | "INVALID_CODE" => Refusal::WrongCode,
        "SIGN_IN_CODE_EXPIRED" => Refusal::CodeExpired,
        "EMAIL_CODE_RESEND_COOLDOWN" => Refusal::Cooldown,
        "EMAIL_CODES_UNAVAILABLE" => Refusal::CodesUnavailable,
        "PASSWORD_SIGN_IN_REQUIRED" => Refusal::PasswordRequired,
        _ => return None,
    })
}

/// What the failure of `request` means to the flow.
pub(crate) fn refusal(error: &CoreError, request: Request) -> Option<Refusal> {
    match error {
        CoreError::Http { status, code, .. } => {
            code.as_deref().and_then(refusal_by_code).or_else(|| {
                (request == Request::Identify && matches!(*status, 404 | 405))
                    .then_some(Refusal::NotOffered)
            })
        }
        CoreError::RateLimited { .. } => Some(Refusal::Cooldown),
        // These requests carry no session: a 401 is about the ticket or the code.
        CoreError::Unauthorized => match request {
            Request::Identify => None,
            Request::Send => Some(Refusal::TicketGone),
            Request::Verify => Some(Refusal::WrongCode),
        },
        _ => None,
    }
}

/// What a refusal that names fields means to the flow.
pub(crate) fn refusal_of_fields(fields: &[ApiFieldError]) -> Option<Refusal> {
    fields.iter().find_map(|field| {
        field
            .code
            .as_deref()
            .and_then(refusal_by_code)
            .or(match field.path.as_str() {
                "ticket" => Some(Refusal::TicketGone),
                "code" => Some(Refusal::WrongCode),
                _ => None,
            })
    })
}

/// How a failure without a [`Refusal`] shows.
pub(crate) fn shown_error(error: &CoreError, identify: &Identify) -> AuthError {
    match error {
        CoreError::Http { message, .. } if !message.trim().is_empty() => identify.told(message),
        CoreError::Decode(_) => AuthError::Identify(IdentifyError::BadAnswer),
        other => AuthError::from_request_failure(other),
    }
}

/// How refused fields without a [`Refusal`] show: the first one's message.
pub(crate) fn shown_fields(fields: &[ApiFieldError], identify: &Identify) -> AuthError {
    fields
        .iter()
        .map(|field| field.message.trim())
        .find(|message| !message.is_empty())
        .map_or(AuthError::Identify(IdentifyError::BadAnswer), |message| {
            identify.told(message)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifier_target_requires_the_same_normalized_base_and_a_usable_url() {
        let parse = |text| Url::parse(text).expect("fixture URL");
        let selected = parse("https://CHAT.example:443/base");
        let equivalent = parse("https://chat.example/base");
        assert!(matches_target(&selected, &equivalent));
        let http = parse("http://chat.example:80/base");
        assert!(matches_target(&http, &parse("http://CHAT.example/base")));
        for changed in [
            "https://chat.example/other",
            "https://chat.example:444/base",
            "http://chat.example/base",
            "https://other.example/base",
        ] {
            assert!(!matches_target(&selected, &parse(changed)));
        }
        for invalid in [
            "https://user:password@chat.example/base",
            "https://chat.example/base?query",
            "https://chat.example/base#fragment",
            "ftp://chat.example/base",
            crate::NO_INSTANCE,
        ] {
            let url = parse(invalid);
            assert!(!matches_target(&url, &url));
        }
    }

    #[test]
    fn a_pasted_code_loses_everything_but_its_digits() {
        for text in [
            "123456",
            " 123 456\n",
            "123-456",
            "Your code: 123456.",
            "123456123456",
            "1234567",
        ] {
            let code = normalize_code(text);
            assert_eq!(code, "123456", "{text:?}");
            assert!(is_complete_code(&code));
        }
        assert_eq!(normalize_code("12a3"), "123");
        assert!(!is_complete_code("123"));
        // Digits of other scripts are not the server's.
        assert_eq!(normalize_code("١٢٣٤٥٦"), "");
    }

    #[test]
    fn the_resend_wait_is_bounded_whatever_the_clocks_say() {
        let at = |millis| Timestamp::from_unix_millis(millis).expect("in range");
        let now = at(1_800_000_000_000);
        assert_eq!(resend_wait(now, now), None);
        assert_eq!(resend_wait(at(1_799_999_000_000), now), None);
        assert_eq!(
            resend_wait(at(1_800_000_060_000), now),
            Some(Duration::from_secs(60))
        );
        assert_eq!(
            resend_wait(at(1_900_000_000_000), now),
            Some(RESEND_WAIT_MAX)
        );
    }

    #[test]
    fn a_message_that_repeats_what_was_typed_is_not_shown() {
        let refused = AuthError::Identify(IdentifyError::Refused);
        let mut identify = Identify {
            login: "fixture@example.com".to_owned(),
            ticket: Some(SecretString::from("fixture-ticket")),
            ..Identify::default()
        };
        identify.sending(Request::Identify);
        let error = |message: &str| CoreError::Http {
            status: 400,
            code: None,
            message: message.to_owned(),
        };
        let field = |message: &str| ApiFieldError {
            path: "global_name".to_owned(),
            code: None,
            message: message.to_owned(),
        };
        for message in ["Fixture@Example.com is blocked", "no fixture-ticket here"] {
            assert_eq!(shown_error(&error(message), &identify), refused);
            assert_eq!(shown_fields(&[field(message)], &identify), refused);
        }
        let plain = "Error 100200: try later";
        assert_eq!(
            shown_error(&error(plain), &identify),
            AuthError::Other(plain.to_owned())
        );
        // While a code is checked, six digits may be that code.
        identify.sending(Request::Verify);
        assert_eq!(shown_error(&error("123 456 is wrong"), &identify), refused);
    }

    #[test]
    fn refusals_are_read_from_the_code_the_field_or_the_status() {
        let http = |status, code: Option<&str>| CoreError::Http {
            status,
            code: code.map(str::to_owned),
            message: "no".to_owned(),
        };
        let gone = http(404, Some("UNKNOWN_SIGN_IN_TICKET"));
        assert_eq!(refusal(&gone, Request::Verify), Some(Refusal::TicketGone));
        assert_eq!(
            refusal(&http(404, None), Request::Identify),
            Some(Refusal::NotOffered)
        );
        assert_eq!(refusal(&http(404, None), Request::Verify), None);
        assert_eq!(refusal(&http(500, None), Request::Identify), None);
        assert_eq!(
            refusal(&CoreError::Unauthorized, Request::Verify),
            Some(Refusal::WrongCode)
        );
        let field = |path: &str, code: Option<&str>| ApiFieldError {
            path: path.to_owned(),
            code: code.map(str::to_owned),
            message: "no".to_owned(),
        };
        assert_eq!(
            refusal_of_fields(&[field("code", Some("SIGN_IN_CODE_EXPIRED"))]),
            Some(Refusal::CodeExpired)
        );
        assert_eq!(
            refusal_of_fields(&[field("ticket", None)]),
            Some(Refusal::TicketGone)
        );
        assert_eq!(refusal_of_fields(&[field("global_name", None)]), None);
    }
}

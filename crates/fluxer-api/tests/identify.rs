//! `POST /auth/identify`, `/auth/email-code/send` and `/auth/email-code/verify` against
//! `wiremock` (official fluxer #4950).

use fluxer_api::{ApiClient, ApiError, FormOutcome};
use fluxer_proto::{
    EmailCodePurpose, EmailCodeSendRequest, EmailCodeVerifyRequest, EmailCodeVerifyResponse,
    IdentifiedAccount, IdentifyRequest, LoginResponse, SignInMethod,
};
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const EXISTING_CODE: &str = include_str!("../../../fixtures/rest/identify_existing_code.json");
const CODE_SENT: &str = include_str!("../../../fixtures/rest/email_code_sent.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const LOGIN_MFA: &str = include_str!("../../../fixtures/rest/login_mfa.json");
const REGISTER_PENDING: &str = include_str!("../../../fixtures/rest/register_pending.json");
const TICKET: &str = "fixture-identify-ticket-0002";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::parse_str("7b0c1f0e-58a4-4c55-9d3e-2f6f1f0a9b11").expect("installation id"),
    )
}

/// A server that answers one `POST` of `body` to `route`, and nothing else.
async fn server(route: &str, body: Value, status: u16, answer: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(format!("/api/v1{route}")))
        .and(body_json(body))
        .respond_with(
            ResponseTemplate::new(status).set_body_raw(answer.to_owned(), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;
    server
}

fn verify_request() -> EmailCodeVerifyRequest {
    EmailCodeVerifyRequest {
        ticket: TICKET.to_owned(),
        code: "123456".to_owned(),
        consent: None,
        global_name: None,
    }
}

async fn verify(
    status: u16,
    answer: &str,
) -> Result<FormOutcome<EmailCodeVerifyResponse>, ApiError> {
    let server = server(
        "/auth/email-code/verify",
        json!({"ticket": TICKET, "code": "123456"}),
        status,
        answer,
    )
    .await;
    client(&server).verify_email_code(&verify_request()).await
}

#[tokio::test]
async fn identify_sends_only_the_identifier_and_reads_the_method() {
    let server = server(
        "/auth/identify",
        json!({"email": "ada@example.com"}),
        200,
        EXISTING_CODE,
    )
    .await;
    let outcome = client(&server)
        .identify(&IdentifyRequest {
            email: Some("ada@example.com".to_owned()),
            login: None,
        })
        .await
        .expect("identify");
    let FormOutcome::Answered(answer) = outcome else {
        panic!("expected an answer, got {outcome:?}");
    };
    assert_eq!(answer.ticket, TICKET);
    assert_eq!(answer.account, IdentifiedAccount::Existing);
    assert_eq!(answer.sign_in_method, Some(SignInMethod::Code));
}

#[tokio::test]
async fn a_refused_identifier_names_its_field() {
    let server = server(
        "/auth/identify",
        json!({"login": "??"}),
        400,
        r#"{"code": "INVALID_FORM_BODY", "message": "Input Validation Error",
            "errors": [{"path": "login", "message": "Invalid login.", "code": "INVALID_FORMAT"}]}"#,
    )
    .await;
    let outcome = client(&server)
        .identify(&IdentifyRequest {
            email: None,
            login: Some("??".to_owned()),
        })
        .await
        .expect("an answer");
    let FormOutcome::Refused(fields) = outcome else {
        panic!("expected field errors, got {outcome:?}");
    };
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].path, "login");
}

#[tokio::test]
async fn sending_a_code_reads_its_times() {
    let server = server(
        "/auth/email-code/send",
        json!({"ticket": TICKET}),
        200,
        CODE_SENT,
    )
    .await;
    let outcome = client(&server)
        .send_email_code(&EmailCodeSendRequest {
            ticket: TICKET.to_owned(),
        })
        .await
        .expect("send");
    let FormOutcome::Answered(sent) = outcome else {
        panic!("expected an answer, got {outcome:?}");
    };
    assert_eq!(sent.purpose, EmailCodePurpose::SignIn);
    assert!(sent.resend_available_at < sent.code_expires_at);
}

/// Every send emails a code, so a refusal is reported and never tried again (`expect(1)`).
#[tokio::test]
async fn a_refused_send_is_an_error_with_its_code_and_is_not_repeated() {
    let server = server(
        "/auth/email-code/send",
        json!({"ticket": TICKET}),
        400,
        r#"{"code": "EMAIL_CODE_RESEND_COOLDOWN", "message": "Wait before asking again."}"#,
    )
    .await;
    let refused = client(&server)
        .send_email_code(&EmailCodeSendRequest {
            ticket: TICKET.to_owned(),
        })
        .await;
    assert!(
        matches!(
            &refused,
            Err(ApiError::Http { status: 400, code: Some(code), .. })
                if code == "EMAIL_CODE_RESEND_COOLDOWN"
        ),
        "{refused:?}"
    );
}

#[tokio::test]
async fn verifying_reads_a_session_a_challenge_and_a_pending_approval() {
    let session = verify(200, LOGIN_OK).await.expect("verify");
    assert!(
        matches!(
            &session,
            FormOutcome::Answered(EmailCodeVerifyResponse::Login(answer))
                if matches!(**answer, LoginResponse::Ok(_))
        ),
        "{session:?}"
    );
    let challenge = verify(200, LOGIN_MFA).await.expect("verify");
    assert!(
        matches!(
            &challenge,
            FormOutcome::Answered(EmailCodeVerifyResponse::Login(answer))
                if matches!(**answer, LoginResponse::Mfa { .. })
        ),
        "{challenge:?}"
    );
    let pending = verify(200, REGISTER_PENDING).await.expect("verify");
    assert!(
        matches!(
            pending,
            FormOutcome::Answered(EmailCodeVerifyResponse::PendingApproval { .. })
        ),
        "{pending:?}"
    );
}

#[tokio::test]
async fn a_wrong_code_is_an_error_with_its_code() {
    let refused = verify(
        400,
        r#"{"code": "INVALID_SIGN_IN_CODE", "message": "That code is not right."}"#,
    )
    .await;
    assert!(
        matches!(
            &refused,
            Err(ApiError::Http { code: Some(code), .. }) if code == "INVALID_SIGN_IN_CODE"
        ),
        "{refused:?}"
    );
}

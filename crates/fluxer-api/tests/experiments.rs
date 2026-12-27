//! Authenticated `GET /experiments` assignment fetch.

use fluxer_api::ApiClient;
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const RESPONSE: &str = include_str!("../../../fixtures/rest/experiment_assignments.json");

#[tokio::test]
async fn fetches_assignments_once_with_the_authenticated_account() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/experiments"))
        .and(header("authorization", TOKEN))
        .respond_with(ResponseTemplate::new(200).set_body_raw(RESPONSE, "application/json"))
        .expect(1)
        .mount(&server)
        .await;

    let client = ApiClient::new(Url::parse(&server.uri()).expect("server URL"), Uuid::nil())
        .with_token(SecretString::from(TOKEN));
    let assignments = client.experiment_assignments().await.expect("assignments");
    let self_assignable = assignments.assignments.self_assignable_roles.expect("assignment");
    assert!(self_assignable.enabled);
    assert!(self_assignable.experiment_enabled);
}

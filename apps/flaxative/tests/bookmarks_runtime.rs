//! Where a new bookmark is written: the Favorites library, or the saved messages of an
//! instance whose library is missing or not ready. Never both, and never twice.

use flaxative::runtime::perform_chat;
use flaxative_core::{ApiRequest, ApiResult};
use fluxer_api::ApiClient;
use fluxer_proto::Snowflake;
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const FAVORITES: &str = "/api/v1/users/@me/favorites";
const LEGACY: &str = "/api/v1/users/@me/saved-messages";
const MESSAGE: Snowflake = Snowflake(20);

/// Bookmarks a message on an instance that answers so; whether it was saved, and the paths
/// written to.
async fn save(state: ResponseTemplate, favorites: u16, legacy: u16) -> (bool, Vec<String>) {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("{FAVORITES}/state")))
        .respond_with(state)
        .mount(&server)
        .await;
    for (route, status) in [(FAVORITES, favorites), (LEGACY, legacy)] {
        Mock::given(method("POST"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;
    }
    let client = ApiClient::new(Url::parse(&server.uri()).expect("local mock"), Uuid::nil());
    let request = ApiRequest::SaveMessage {
        channel_id: Snowflake(10),
        message_id: MESSAGE,
    };
    let result = perform_chat(&client, request).await;
    let saved = matches!(
        result,
        Ok(ApiResult::Saved {
            message_id: MESSAGE,
            saved: true,
        })
    );
    let written = server
        .received_requests()
        .await
        .expect("recorded requests")
        .iter()
        .filter(|request| request.method.as_str() == "POST")
        .map(|request| request.url.path().to_owned())
        .collect();
    (saved, written)
}

fn ready(ready: bool) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"ready": ready, "version": "v"}))
}

#[tokio::test]
async fn a_ready_library_takes_the_bookmark() {
    assert_eq!(
        save(ready(true), 201, 204).await,
        (true, vec![FAVORITES.to_owned()])
    );
}

#[tokio::test]
async fn without_a_ready_library_the_saved_messages_take_it() {
    for state in [
        ready(false),
        ResponseTemplate::new(403),
        ResponseTemplate::new(404),
    ] {
        assert_eq!(
            save(state, 201, 204).await,
            (true, vec![LEGACY.to_owned()])
        );
    }
}

#[tokio::test]
async fn a_failed_write_is_not_repeated_on_either_route() {
    for status in [403, 404, 500] {
        assert_eq!(
            save(ready(true), status, 204).await,
            (false, vec![FAVORITES.to_owned()]),
            "{status}"
        );
        assert_eq!(
            save(ready(false), 201, status).await,
            (false, vec![LEGACY.to_owned()]),
            "{status}"
        );
    }
}

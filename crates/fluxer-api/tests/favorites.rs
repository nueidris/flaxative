//! Offline transport contract, including upload framing and the two disjoint libraries.
use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::Snowflake;
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{body_json, body_string, header, method, path, query_param, query_param_is_missing},
};

const ROOT: &str = "/api/v1/users/@me/favorites";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(Url::parse(&server.uri()).expect("local mock"), Uuid::nil())
}

#[tokio::test]
async fn state_and_cursor_pages_are_separate_from_saved_messages() {
    let server = MockServer::start().await;
    let api = client(&server);
    Mock::given(method("GET"))
        .and(path(format!("{ROOT}/state")))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"ready":true,"version":"opaque"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let page = json!({"items":[],"next_cursor":"123"});
    Mock::given(method("GET"))
        .and(path(ROOT))
        .and(query_param("kind", "image,video,gif,audio,sticker,link"))
        .and(query_param("limit", "50"))
        .and(query_param_is_missing("cursor"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&page))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(ROOT))
        .and(query_param("kind", "message"))
        .and(query_param("cursor", "123"))
        .respond_with(ResponseTemplate::new(200).set_body_json(&page))
        .expect(1)
        .mount(&server)
        .await;
    assert!(api.favorites_ready().await.expect("state").ready);
    let media = api.favorites_page(false, None).await.expect("media");
    assert_eq!(media.next_cursor, Some(Snowflake(123)));
    api.favorites_page(true, Some(Snowflake(123)))
        .await
        .expect("messages");
}

#[tokio::test]
async fn search_pages_by_an_opaque_cursor_and_keeps_messages_apart() {
    let server = MockServer::start().await;
    let api = client(&server).with_observer(std::sync::Arc::new(|_| {
        panic!("a search is not shown to the observer")
    }));
    let item = json!({"id":"123","kind":"link","name":"private","tags":[],"status":"ready"});
    Mock::given(method("GET"))
        .and(path(format!("{ROOT}/search")))
        .and(query_param("q", "a&b c"))
        .and(query_param("kind", "image,video,gif,audio,sticker,link"))
        .and(query_param("limit", "25"))
        .and(query_param_is_missing("cursor"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"items":[item],"next_cursor":"p/2+=","partial":false,"scanned":0}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{ROOT}/search")))
        .and(query_param("q", "a&b c"))
        .and(query_param("kind", "message"))
        .and(query_param("cursor", "p/2+="))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"items":[],"next_cursor":null,"partial":true,"scanned":40}),
        ))
        .expect(1)
        .mount(&server)
        .await;
    let first = api
        .search_favorites(false, "a&b c", None)
        .await
        .expect("media");
    assert_eq!(first.items[0].id, Snowflake(123));
    assert!(!format!("{first:?}").contains("private"));
    let next = api
        .search_favorites(true, "a&b c", first.next_cursor.as_deref())
        .await
        .expect("messages");
    assert!(next.partial && next.next_cursor.is_none());
    assert_eq!(next.scanned, 40);
}

#[tokio::test]
async fn a_failed_search_does_not_name_its_text() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
    let address = listener.local_addr().expect("local address");
    drop(listener);
    let url = Url::parse(&format!("http://{address}")).expect("local URL");
    let error = ApiClient::new(url, Uuid::nil())
        .search_favorites(false, "secretword", None)
        .await
        .expect_err("nothing listens");
    assert!(matches!(error, ApiError::Transport(_)), "{error:?}");
    assert!(!format!("{error} {error:?}").contains("secretword"));
}

#[tokio::test]
async fn a_message_bookmark_names_its_source_and_is_sent_once() {
    // 201: added; 200: already bookmarked; 500: not tried again.
    for (status, saved) in [(201, true), (200, true), (500, false)] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(ROOT))
            .and(body_json(json!({
                "source": {"type": "message", "channel_id": "10", "message_id": "20"}
            })))
            .respond_with(ResponseTemplate::new(status).set_body_json(json!({})))
            .expect(1)
            .mount(&server)
            .await;
        let result = client(&server)
            .favorite_message(Snowflake(10), Snowflake(20))
            .await;
        assert_eq!(result.is_ok(), saved, "{status}: {result:?}");
    }
}

#[tokio::test]
async fn archive_metadata_reports_created_or_existing_and_is_unobserved() {
    for (status, created) in [(201, true), (200, false)] {
        let server = MockServer::start().await;
        let api = client(&server).with_observer(std::sync::Arc::new(|_| {
            panic!("private archive metadata must not reach the observer")
        }));
        let metadata = json!({
            "source": {"type":"url","url":"https://example.invalid/archive"},
            "name":"private archive name",
            "tags":["private-tag"]
        });
        let item = json!({"id":"123","kind":"link","name":"private archive name","tags":[]});
        Mock::given(method("POST"))
            .and(path(ROOT))
            .and(body_json(metadata.clone()))
            .respond_with(ResponseTemplate::new(status).set_body_json(item))
            .expect(1)
            .mount(&server)
            .await;

        let (saved, was_created) = api
            .create_favorite_archive_item(&metadata)
            .await
            .expect("archive metadata");
        assert_eq!(saved.id, Snowflake(123));
        assert_eq!(was_created, created);
    }
}

#[tokio::test]
async fn archive_restore_puts_raw_bytes_and_returns_stored_flag_unobserved() {
    for stored in [true, false] {
        let server = MockServer::start().await;
        let api = client(&server).with_observer(std::sync::Arc::new(|_| {
            panic!("private restore bytes must not reach the observer")
        }));
        let response = json!({
            "id":"123","kind":"image","tags":[],"status":"ready","stored":stored
        });
        Mock::given(method("PUT"))
            .and(path(format!("{ROOT}/123/file")))
            .and(header("Content-Type", "image/png"))
            .and(header("X-Filename", "restore%20name%2B.png"))
            .and(body_string("raw-image-bytes"))
            .respond_with(ResponseTemplate::new(200).set_body_json(response))
            .expect(1)
            .mount(&server)
            .await;

        let (item, did_store) = api
            .restore_favorite_file(
                Snowflake(123),
                "restore name+.png",
                "image/png",
                b"raw-image-bytes".to_vec(),
            )
            .await
            .expect("restore file");
        assert_eq!(item.id, Snowflake(123));
        assert_eq!(did_store, stored);
    }
}

#[tokio::test]
async fn archive_writes_are_not_retried_and_error_messages_are_redacted() {
    let server = MockServer::start().await;
    let metadata = json!({"name":"archive-private-sentinel"});
    Mock::given(method("POST"))
        .and(path(ROOT))
        .respond_with(ResponseTemplate::new(500).set_body_json(json!({
            "code":"ARCHIVE_FAILURE",
            "message":"archive-private-sentinel"
        })))
        .expect(1)
        .mount(&server)
        .await;
    let error = client(&server)
        .create_favorite_archive_item(&metadata)
        .await
        .expect_err("server refusal");
    match error {
        ApiError::Http { status, code, message } => {
            assert_eq!(status, 500);
            assert_eq!(code.as_deref(), Some("ARCHIVE_FAILURE"));
            assert!(!message.contains("archive-private-sentinel"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(format!("{ROOT}/123/file")))
        .respond_with(ResponseTemplate::new(429).set_body_json(json!({
            "code":"RATE_LIMITED",
            "message":"archive-private-sentinel"
        })))
        .expect(1)
        .mount(&server)
        .await;
    assert!(matches!(
        client(&server)
            .restore_favorite_file(
                Snowflake(123),
                "private.png",
                "image/png",
                b"bytes".to_vec()
            )
            .await,
        Err(ApiError::RateLimited { .. })
    ));
}

#[tokio::test]
async fn archive_restore_rejects_mismatched_id_and_redacts_bad_json() {
    for response in [
        json!({"id":"999","kind":"image","tags":[],"stored":true}),
        json!({"id":"123","kind":"image","tags":[],"stored":"archive-private-sentinel"}),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path(format!("{ROOT}/123/file")))
            .respond_with(ResponseTemplate::new(200).set_body_json(response))
            .expect(1)
            .mount(&server)
            .await;
        let error = client(&server)
            .restore_favorite_file(Snowflake(123), "private.png", "image/png", b"bytes".to_vec())
            .await
            .expect_err("invalid restore response");
        assert!(matches!(error, ApiError::Decode(_)));
        assert!(!format!("{error:?} {error}").contains("archive-private-sentinel"));
    }
}

#[tokio::test]
async fn archive_response_body_is_capped() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(ROOT))
        .respond_with(ResponseTemplate::new(201).set_body_bytes(vec![b'x'; 512 * 1024 + 1]))
        .expect(1)
        .mount(&server)
        .await;
    assert!(matches!(
        client(&server)
            .create_favorite_archive_item(&json!({"name":"item"}))
            .await,
        Err(ApiError::Decode(_))
    ));
}

#[tokio::test]
async fn link_raw_upload_metadata_and_delete_use_distinct_requests() {
    let server = MockServer::start().await;
    let api = client(&server);
    let url = "https://example.invalid/item";
    let item = json!({"id":"123","kind":"link","tags":[],"url":url,"status":"ready"});
    Mock::given(method("POST"))
        .and(path(ROOT))
        .and(body_json(json!({"source":{"type":"url","url":url}})))
        .respond_with(ResponseTemplate::new(201).set_body_json(&item))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{ROOT}/upload")))
        .and(header("Content-Type", "image/png"))
        .and(header("X-Filename", "a%20b%2B.png"))
        .and(body_string("png"))
        .respond_with(
            ResponseTemplate::new(201).set_body_json(json!({"id":"124","kind":"image","tags":[]})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(format!("{ROOT}/123")))
        .and(body_json(json!({"name":"Title","tags":["a,b"]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(&item))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("{ROOT}/123")))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let link = api.favorite_link(url).await.expect("link");
    assert!(!format!("{link:?}").contains(url));
    api.favorite_upload("a b+.png", "image/png", b"png".to_vec())
        .await
        .expect("upload");
    api.edit_favorite(link.id, "Title", &["a,b".to_owned()])
        .await
        .expect("edit");
    api.delete_favorite(link.id).await.expect("delete");
}

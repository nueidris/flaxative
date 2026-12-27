//! Text chat endpoints against `wiremock`: reactions, pins, search, bookmarks and mentions,
//! DMs and group DMs, user settings, threads and the manual ack (Text chat plan, Task 6).
//! Answers are the REST fixtures, which are shaped like the server's.

use std::sync::{Arc, Mutex};

use fluxer_api::{ApiClient, ApiError, Exchange, Observer};
use fluxer_proto::models::{
    CreateGroupDmRequest, EditChannelRequest, MentionsQuery, PinsPage, PinsQuery,
    ReactionUsersPage, Relationship, SavedMessage, SearchRequest, SearchResponse, SearchResults,
    UserSettingsPatch,
};
use fluxer_proto::{
    Channel, ChannelType, Message, ReactionEmoji, Snowflake, ThreadCreate, ThreadCreateFromMessage,
    Timestamp, UserSettings,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{
    body_json, body_string, header, method, path, query_param, query_param_is_missing,
};
use wiremock::{Mock, MockServer, ResponseTemplate};

const REACTION_USERS: &str = include_str!("../../../fixtures/rest/reaction_users.json");
const MESSAGE_POLL: &str = include_str!("../../../fixtures/rest/message_poll.json");
const PINS_PAGE: &str = include_str!("../../../fixtures/rest/pins_page.json");
const SEARCH_RESULTS: &str = include_str!("../../../fixtures/rest/search_results.json");
const SEARCH_INDEXING: &str = include_str!("../../../fixtures/rest/search_indexing.json");
const SAVED_MESSAGES: &str = include_str!("../../../fixtures/rest/saved_messages.json");
const MESSAGE_WITH_SAVED: &str = include_str!("../../../fixtures/rest/message_with_saved.json");
const MENTIONS: &str = include_str!("../../../fixtures/rest/mentions.json");
const RELATIONSHIPS: &str = include_str!("../../../fixtures/rest/relationships.json");
const GROUP_DM: &str = include_str!("../../../fixtures/rest/group_dm.json");
const THREAD_CREATED: &str = include_str!("../../../fixtures/rest/thread_created.json");
const ACTIVE_THREADS: &str = include_str!("../../../fixtures/rest/active_threads.json");
const SETTINGS_UPDATE: &str =
    include_str!("../../../fixtures/gateway/user_settings_update_prefs.json");

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const CHANNEL: Snowflake = Snowflake(1_533_494_601_355_112_451);
const MESSAGE: Snowflake = Snowflake(1_569_823_346_768_498_692);
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
const GROUP: Snowflake = Snowflake(1_554_246_065_299_914_760);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const BOB: Snowflake = Snowflake(1_554_240_000_000_000_003);
const THREAD: Snowflake = Snowflake(1_569_900_000_000_000_006);

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn json_body(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

fn no_content() -> ResponseTemplate {
    ResponseTemplate::new(204)
}

async fn expect_empty(server: &MockServer, verb: &str, route: &str) {
    Mock::given(method(verb))
        .and(path(route))
        .and(header("authorization", TOKEN))
        .respond_with(no_content())
        .expect(1)
        .mount(server)
        .await;
}

fn thumbs_up() -> ReactionEmoji {
    ReactionEmoji {
        id: None,
        name: "👍".to_owned(),
        animated: false,
    }
}

fn blobwave() -> ReactionEmoji {
    ReactionEmoji {
        id: Some(Snowflake(1_539_982_384_693_272_577)),
        name: "blobwave".to_owned(),
        animated: false,
    }
}

const REACTIONS: &str =
    "/api/v1/channels/1533494601355112451/messages/1569823346768498692/reactions";

#[tokio::test]
async fn reaction_path_encodes_unicode_and_custom() {
    let server = MockServer::start().await;
    // `👍` is F0 9F 91 8D in UTF-8; `:` is encoded as `encodeURIComponent` does.
    let unicode = format!("{REACTIONS}/%F0%9F%91%8D");
    let custom = format!("{REACTIONS}/blobwave%3A1539982384693272577");
    expect_empty(&server, "PUT", &format!("{unicode}/@me")).await;
    expect_empty(&server, "DELETE", &format!("{unicode}/@me")).await;
    expect_empty(&server, "PUT", &format!("{custom}/@me")).await;
    expect_empty(&server, "DELETE", &format!("{custom}/1554240000000000002")).await;
    expect_empty(&server, "DELETE", &custom).await;
    expect_empty(&server, "DELETE", REACTIONS).await;

    let api = client(&server);
    api.add_reaction(CHANNEL, MESSAGE, &thumbs_up())
        .await
        .expect("add unicode");
    api.remove_own_reaction(CHANNEL, MESSAGE, &thumbs_up())
        .await
        .expect("remove own");
    api.add_reaction(CHANNEL, MESSAGE, &blobwave())
        .await
        .expect("add custom");
    api.remove_user_reaction(CHANNEL, MESSAGE, &blobwave(), ADA)
        .await
        .expect("remove user's");
    api.remove_emoji_reactions(CHANNEL, MESSAGE, &blobwave())
        .await
        .expect("remove emoji");
    api.remove_all_reactions(CHANNEL, MESSAGE)
        .await
        .expect("remove all");
}

#[tokio::test]
async fn reaction_users_paging() {
    let server = MockServer::start().await;
    let users = format!("{REACTIONS}/%F0%9F%91%8D/users");
    Mock::given(method("GET"))
        .and(path(users.as_str()))
        .and(query_param("limit", "2"))
        .and(query_param_is_missing("after"))
        .respond_with(json_body(200, REACTION_USERS))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(users.as_str()))
        .and(query_param("limit", "2"))
        .and(query_param("after", "1554240000000000003"))
        .respond_with(json_body(
            200,
            r#"{"items": [], "has_more": false, "next_after": null}"#,
        ))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let first = api
        .reaction_users(CHANNEL, MESSAGE, &thumbs_up(), None, 2)
        .await
        .expect("first page");
    let expected: ReactionUsersPage = serde_json::from_str(REACTION_USERS).expect("fixture");
    assert_eq!(first, expected);
    assert!(first.has_more);
    assert_eq!(first.next_after, Some(BOB));

    let last = api
        .reaction_users(CHANNEL, MESSAGE, &thumbs_up(), first.next_after, 2)
        .await
        .expect("last page");
    assert!(last.items.is_empty() && !last.has_more && last.next_after.is_none());
}

const POLL: &str = "/api/v1/channels/1533494601355112451/polls/1569823346768498692";

#[tokio::test]
async fn poll_vote_replaces_the_whole_choice() {
    let server = MockServer::start().await;
    for answers in [json!([1, 3]), json!([])] {
        Mock::given(method("PUT"))
            .and(path(format!("{POLL}/answers/@me").as_str()))
            .and(query_param_is_missing("session_id"))
            .and(body_json(json!({ "answer_ids": answers })))
            .respond_with(no_content())
            .expect(1)
            .mount(&server)
            .await;
    }

    let api = client(&server);
    api.vote_poll(CHANNEL, MESSAGE, vec![1, 3])
        .await
        .expect("vote");
    api.vote_poll(CHANNEL, MESSAGE, Vec::new())
        .await
        .expect("retract");
}

#[tokio::test]
async fn poll_voters_page_by_the_last_user() {
    let server = MockServer::start().await;
    let route = format!("{POLL}/answers/2");
    Mock::given(method("GET"))
        .and(path(route.as_str()))
        .and(query_param("limit", "25"))
        .and(query_param_is_missing("after"))
        .respond_with(json_body(
            200,
            r#"{"users": [{"id": "1554240000000000003", "username": "bob",
                "discriminator": "0001", "avatar": null}]}"#,
        ))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(route.as_str()))
        .and(query_param("limit", "100"))
        .and(query_param("after", "1554240000000000003"))
        .respond_with(json_body(200, r#"{"users": []}"#))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let first = api
        .poll_voters(CHANNEL, MESSAGE, 2, None, 25)
        .await
        .expect("first page");
    assert_eq!(first.users.iter().map(|u| u.id).collect::<Vec<_>>(), [BOB]);
    let last = api
        .poll_voters(CHANNEL, MESSAGE, 2, Some(BOB), 100)
        .await
        .expect("last page");
    assert!(last.users.is_empty());
}

#[tokio::test]
async fn poll_end_and_refresh_return_the_message() {
    let server = MockServer::start().await;
    for (verb, route) in [
        ("POST", format!("{POLL}/expire")),
        (
            "GET",
            "/api/v1/channels/1533494601355112451/messages/1569823346768498692".to_owned(),
        ),
    ] {
        Mock::given(method(verb))
            .and(path(route.as_str()))
            .respond_with(json_body(200, MESSAGE_POLL))
            .expect(1)
            .mount(&server)
            .await;
    }

    let api = client(&server);
    let expected: Message = serde_json::from_str(MESSAGE_POLL).expect("fixture");
    assert!(expected.poll.is_some());
    assert_eq!(api.end_poll(CHANNEL, MESSAGE).await.expect("end"), expected);
    assert_eq!(
        api.message(CHANNEL, MESSAGE).await.expect("refresh"),
        expected
    );
}

#[tokio::test]
async fn poll_vote_error_keeps_the_servers_code() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(format!("{POLL}/answers/@me").as_str()))
        .respond_with(json_body(
            400,
            r#"{"code": "POLL_EXPIRED", "message": "This poll has ended."}"#,
        ))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server)
        .vote_poll(CHANNEL, MESSAGE, vec![1])
        .await
        .expect_err("expired");
    assert_eq!(error.code(), Some("POLL_EXPIRED"));
}

#[tokio::test]
async fn pins_query_and_page() {
    let server = MockServer::start().await;
    let before: Timestamp = "2026-11-12T09:35:00.000Z".parse().expect("timestamp");
    Mock::given(method("GET"))
        .and(path("/api/v1/channels/1533494601355112451/messages/pins"))
        .and(query_param("limit", "25"))
        .and(query_param("before", before.to_string().as_str()))
        .respond_with(json_body(200, PINS_PAGE))
        .expect(1)
        .mount(&server)
        .await;
    expect_empty(
        &server,
        "PUT",
        "/api/v1/channels/1533494601355112451/pins/1569823346768498692",
    )
    .await;
    expect_empty(
        &server,
        "DELETE",
        "/api/v1/channels/1533494601355112451/pins/1569823346768498692",
    )
    .await;
    expect_empty(
        &server,
        "POST",
        "/api/v1/channels/1533494601355112451/pins/ack",
    )
    .await;

    let api = client(&server);
    let page = api
        .pins(
            CHANNEL,
            &PinsQuery {
                limit: 25,
                before: Some(before),
            },
        )
        .await
        .expect("pins");
    let expected: PinsPage = serde_json::from_str(PINS_PAGE).expect("fixture");
    assert_eq!(page, expected);
    assert!(!page.items.is_empty());

    api.pin(CHANNEL, MESSAGE).await.expect("pin");
    api.unpin(CHANNEL, MESSAGE).await.expect("unpin");
    api.ack_pins(CHANNEL).await.expect("ack pins");
}

#[tokio::test]
async fn search_indexing_then_results() {
    let server = MockServer::start().await;
    let body = json!({"content": "rollout", "channel_id": ["1533494601355112451"]});
    // While the server indexes it answers HTTP 200 `{indexing: true}`; then the results.
    Mock::given(method("POST"))
        .and(path("/api/v1/search/messages"))
        .and(body_json(&body))
        .respond_with(json_body(200, SEARCH_INDEXING))
        .up_to_n_times(1)
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/search/messages"))
        .and(body_json(&body))
        .respond_with(json_body(200, SEARCH_RESULTS))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let request = SearchRequest {
        content: Some("rollout".to_owned()),
        channel_id: vec![CHANNEL],
        ..SearchRequest::default()
    };
    let first = api.search_messages(&request).await.expect("first search");
    assert_eq!(first, SearchResponse::Indexing);
    let second = api.search_messages(&request).await.expect("second search");
    let expected: SearchResults = serde_json::from_str(SEARCH_RESULTS).expect("fixture");
    assert_eq!(second, SearchResponse::Results(expected));
}

#[tokio::test]
async fn saved_messages_and_mentions() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me/saved-messages"))
        .and(query_param("limit", "25"))
        .and(query_param("before", "1569823346768498692"))
        .respond_with(json_body(200, SAVED_MESSAGES))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/users/@me/saved-messages"))
        .and(body_json(json!({
            "channel_id": "1533494601355112451",
            "message_id": "1569823346768498692",
        })))
        .respond_with(no_content())
        .expect(1)
        .mount(&server)
        .await;
    expect_empty(
        &server,
        "DELETE",
        "/api/v1/users/@me/saved-messages/1569823346768498692",
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me/mentions"))
        .and(query_param("limit", "25"))
        .and(query_param("everyone", "false"))
        .and(query_param_is_missing("before"))
        .and(query_param_is_missing("roles"))
        .and(query_param_is_missing("guilds"))
        .respond_with(json_body(200, MENTIONS))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let saved = api
        .saved_messages(25, Some(MESSAGE))
        .await
        .expect("saved messages");
    let expected: Vec<SavedMessage> = serde_json::from_str(SAVED_MESSAGES).expect("fixture");
    assert_eq!(saved, expected);
    api.save_message(CHANNEL, MESSAGE).await.expect("save");
    api.unsave_message(MESSAGE).await.expect("unsave");

    let mentions = api
        .recent_mentions(&MentionsQuery {
            limit: 25,
            before: None,
            roles: None,
            everyone: Some(false),
            guilds: None,
        })
        .await
        .expect("mentions");
    let expected: Vec<Message> = serde_json::from_str(MENTIONS).expect("fixture");
    assert_eq!(mentions, expected);
}

/// One message with the user's bookmark; a server that leaves `saved` out does not fail it.
#[tokio::test]
async fn saved_state_of_one_message() {
    let server = MockServer::start().await;
    let route = "/api/v1/channels/1533494601355112451/messages/1569823346768498692";
    for body in [
        MESSAGE_WITH_SAVED,
        r#"{"id": "1569823346768498692", "content": "words"}"#,
    ] {
        Mock::given(method("GET"))
            .and(path(route))
            .and(query_param("with_saved", "true"))
            .and(header("authorization", TOKEN))
            .respond_with(json_body(200, body))
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;
    }

    let api = client(&server);
    let state = api.saved_state(CHANNEL, MESSAGE).await.expect("state");
    assert_eq!(state.saved, Some(true));
    let state = api.saved_state(CHANNEL, MESSAGE).await.expect("no state");
    assert_eq!(state.saved, None);
}

/// `DELETE /users/@me/mentions/{id}` (204) removes a recent mention (#362); a refusal is the
/// server's error, and nothing is sent twice.
#[tokio::test]
async fn delete_recent_mention() {
    let server = MockServer::start().await;
    expect_empty(
        &server,
        "DELETE",
        "/api/v1/users/@me/mentions/1569823346768498692",
    )
    .await;
    let other = Snowflake(1_569_823_346_768_498_693);
    Mock::given(method("DELETE"))
        .and(path("/api/v1/users/@me/mentions/1569823346768498693"))
        .respond_with(json_body(
            404,
            r#"{"code":"UNKNOWN_MESSAGE","message":"Unknown message"}"#,
        ))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    api.delete_recent_mention(MESSAGE)
        .await
        .expect("mention removed");
    let error = api
        .delete_recent_mention(other)
        .await
        .expect_err("unknown mention");
    assert!(
        matches!(&error, ApiError::Http { status: 404, code, .. } if code.as_deref() == Some("UNKNOWN_MESSAGE")),
        "{error:?}"
    );
}

#[tokio::test]
async fn group_dm_create_and_recipients() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/users/@me/channels"))
        .and(body_json(json!({
            "recipients": ["1554240000000000002", "1554240000000000003"],
        })))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, GROUP_DM))
        .expect(1)
        .mount(&server)
        .await;
    expect_empty(
        &server,
        "PUT",
        "/api/v1/channels/1554246065299914760/recipients/1554240000000000003",
    )
    .await;
    expect_empty(
        &server,
        "DELETE",
        "/api/v1/channels/1554246065299914760/recipients/1554240000000000003",
    )
    .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me/relationships"))
        .respond_with(json_body(200, RELATIONSHIPS))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let channel = api
        .create_group_dm(&CreateGroupDmRequest {
            recipients: vec![ADA, BOB],
        })
        .await
        .expect("create group DM");
    assert_eq!(channel.id, GROUP);
    assert_eq!(channel.r#type, ChannelType::GroupDm);
    api.add_recipient(GROUP, BOB).await.expect("add recipient");
    api.remove_recipient(GROUP, BOB)
        .await
        .expect("remove recipient");

    let relationships = api.relationships().await.expect("relationships");
    let expected: Vec<Relationship> = serde_json::from_str(RELATIONSHIPS).expect("fixture");
    assert_eq!(relationships, expected);
}

#[tokio::test]
async fn edit_channel_icon_data_uri() {
    let server = MockServer::start().await;
    let icon = "data:image/png;base64,iVBORw0KGgo=";
    Mock::given(method("PATCH"))
        .and(path("/api/v1/channels/1554246065299914760"))
        .and(body_json(json!({"name": "Crew", "icon": icon})))
        .respond_with(json_body(200, GROUP_DM))
        .expect(1)
        .mount(&server)
        .await;
    // Removing the icon sends `null`; leaving it alone leaves the key out.
    Mock::given(method("PATCH"))
        .and(path("/api/v1/channels/1554246065299914760"))
        .and(body_json(json!({"name": null, "icon": null})))
        .respond_with(json_body(200, GROUP_DM))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/v1/channels/1554246065299914760"))
        .and(body_string(String::new()))
        .respond_with(no_content())
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let edited = api
        .edit_channel(
            GROUP,
            &EditChannelRequest {
                name: Some("Crew".to_owned()),
                icon: Some(Some(icon.to_owned())),
            },
        )
        .await
        .expect("edit");
    let expected: Channel = serde_json::from_str(GROUP_DM).expect("fixture");
    assert_eq!(edited, expected);
    api.edit_channel(
        GROUP,
        &EditChannelRequest {
            name: None,
            icon: Some(None),
        },
    )
    .await
    .expect("clear");
    api.close_channel(GROUP).await.expect("close");
}

/// A group DM icon is the user's image as a `data:` URI: the exchange that carries it must not
/// reach the observer (the application's `--record` mode), as no file content may.
#[tokio::test]
async fn edit_channel_icon_is_not_observed() {
    let server = MockServer::start().await;
    let icon = "data:image/png;base64,iVBORw0KGgoFIXTUREICONBYTES=";
    Mock::given(method("PATCH"))
        .and(path("/api/v1/channels/1554246065299914760"))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"name": null, "icon": icon})))
        .respond_with(json_body(200, GROUP_DM))
        .expect(1)
        .mount(&server)
        .await;

    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&seen);
    let observer: Observer = Arc::new(move |exchange: &Exchange<'_>| {
        let mut text = format!("{} {}", exchange.method, exchange.url);
        if let Some(body) = exchange.request_body {
            text.push_str(&String::from_utf8_lossy(body));
        }
        text.push_str(&String::from_utf8_lossy(exchange.response_body));
        sink.lock().expect("lock").push(text);
    });
    let api = client(&server).with_observer(observer);
    api.edit_channel(
        GROUP,
        &EditChannelRequest {
            name: None,
            icon: Some(Some(icon.to_owned())),
        },
    )
    .await
    .expect("edit");

    let seen = seen.lock().expect("lock");
    assert!(
        seen.iter().all(|text| !text.contains("iVBORw0KGgo")),
        "the icon reached the observer: {seen:?}"
    );
}

#[tokio::test]
async fn patch_user_settings_only_set_fields() {
    let server = MockServer::start().await;
    let envelope: Value = serde_json::from_str(SETTINGS_UPDATE).expect("fixture");
    let settings = envelope["d"].to_string();
    Mock::given(method("PATCH"))
        .and(path("/api/v1/users/@me/settings"))
        .and(body_json(json!({
            "render_embeds": false,
            "synced_preferences": "CgA=",
            "synced_preferences_base_hash": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        })))
        .respond_with(json_body(200, &settings))
        .expect(1)
        .mount(&server)
        .await;

    let answer = client(&server)
        .patch_user_settings(&UserSettingsPatch {
            render_embeds: Some(false),
            synced_preferences: Some(Some("CgA=".to_owned())),
            synced_preferences_base_hash: Some(
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_owned(),
            ),
            ..UserSettingsPatch::default()
        })
        .await
        .expect("patch settings");
    assert_eq!(answer, UserSettings::from(envelope["d"].clone()));
}

#[tokio::test]
async fn user_settings_are_fetched() {
    let server = MockServer::start().await;
    let envelope: Value = serde_json::from_str(SETTINGS_UPDATE).expect("fixture");
    let settings = envelope["d"].to_string();
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me/settings"))
        .respond_with(json_body(200, &settings))
        .expect(1)
        .mount(&server)
        .await;

    let answer = client(&server).user_settings().await.expect("get settings");
    assert_eq!(answer, UserSettings::from(envelope["d"].clone()));
}

#[tokio::test]
async fn patch_user_settings_conflict_is_not_retried() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/users/@me/settings"))
        .respond_with(json_body(
            400,
            r#"{"code": "SYNCED_PREFERENCES_CONFLICT", "message": "Synced preferences changed"}"#,
        ))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server)
        .patch_user_settings(&UserSettingsPatch {
            synced_preferences: Some(Some("CgA=".to_owned())),
            ..UserSettingsPatch::default()
        })
        .await
        .expect_err("conflict");
    assert!(
        matches!(&error, ApiError::Http { status: 400, code, .. } if code.as_deref() == Some("SYNCED_PREFERENCES_CONFLICT")),
        "{error:?}"
    );
}

#[tokio::test]
async fn thread_create_from_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path(
            "/api/v1/channels/1533494601355112451/messages/1569823346768498692/threads",
        ))
        .and(body_json(
            json!({"name": "Text chat rollout", "auto_archive_duration": 1440}),
        ))
        .respond_with(json_body(201, THREAD_CREATED))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1533494601355112451/threads"))
        .and(body_json(
            json!({"name": "Text chat rollout", "type": 12, "invitable": false}),
        ))
        .respond_with(json_body(201, THREAD_CREATED))
        .expect(1)
        .mount(&server)
        .await;
    expect_empty(
        &server,
        "PUT",
        "/api/v1/channels/1569900000000000006/thread-members/@me",
    )
    .await;
    expect_empty(
        &server,
        "DELETE",
        "/api/v1/channels/1569900000000000006/thread-members/@me",
    )
    .await;

    let api = client(&server);
    let thread = api
        .create_thread_from_message(
            CHANNEL,
            MESSAGE,
            &ThreadCreateFromMessage {
                name: "Text chat rollout".to_owned(),
                auto_archive_duration: Some(1440),
            },
        )
        .await
        .expect("thread from message");
    let expected: Channel = serde_json::from_str(THREAD_CREATED).expect("fixture");
    assert_eq!(thread, expected);
    assert_eq!(thread.id, THREAD);
    assert_eq!(thread.parent_id, Some(CHANNEL));

    let private = api
        .create_thread(
            CHANNEL,
            &ThreadCreate {
                name: "Text chat rollout".to_owned(),
                r#type: ChannelType::PrivateThread,
                invitable: Some(false),
                auto_archive_duration: None,
            },
        )
        .await
        .expect("thread");
    assert_eq!(private.id, THREAD);

    api.join_thread(THREAD).await.expect("join");
    api.leave_thread(THREAD).await.expect("leave");
}

#[tokio::test]
async fn active_threads_lists_threads_and_memberships() {
    let server = MockServer::start().await;
    // `ActiveThreadsResponse` (`S/channel/ThreadRequestSchemas.ts:109-112`): the threads,
    // newest first, and the viewer's membership of each joined one.
    Mock::given(method("GET"))
        .and(path("/api/v1/guilds/1533494601170563073/threads/active"))
        .respond_with(json_body(200, ACTIVE_THREADS))
        .expect(1)
        .mount(&server)
        .await;

    let active = client(&server).active_threads(GUILD).await.expect("active");
    assert_eq!(active.threads.len(), 2);
    assert_eq!(active.threads[1].id, THREAD);
    assert_eq!(active.members.len(), 1);
    assert_eq!(active.members[0].id, Some(THREAD));
}

#[tokio::test]
async fn manual_ack_body() {
    let server = MockServer::start().await;
    let route = "/api/v1/channels/1533494601355112451/messages/1569823346768498692/ack";
    Mock::given(method("POST"))
        .and(path(route))
        .and(body_json(json!({"manual": true})))
        .respond_with(no_content())
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(route))
        .and(body_json(json!({})))
        .respond_with(no_content())
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    api.ack(
        CHANNEL,
        MESSAGE,
        &fluxer_proto::models::AckBody {
            manual: true,
            mention_count: None,
        },
    )
    .await
    .expect("manual ack");
    api.ack(CHANNEL, MESSAGE, &fluxer_proto::models::AckBody::default())
        .await
        .expect("ack");
}

#[tokio::test]
async fn reaction_429_surfaces_rate_limited_without_retry() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(format!("{REACTIONS}/%F0%9F%91%8D/@me").as_str()))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "1")
                .set_body_raw(
                    r#"{"code": "RATE_LIMITED", "message": "slow down", "retry_after": 1}"#,
                    "application/json",
                ),
        )
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server)
        .add_reaction(CHANNEL, MESSAGE, &thumbs_up())
        .await
        .expect_err("rate limited");
    assert!(matches!(error, ApiError::RateLimited { .. }), "{error:?}");
}

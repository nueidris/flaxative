//! Roles against `wiremock`: create, edit, delete, reorder, and the refusals a role write
//! meets.
//!
//! Routes as `api/guild/controllers/GuildRoleController.ts` serves them (POST
//! `/guilds/{id}/roles` and PATCH `…/roles/{role}` answer the role, DELETE `…/roles/{role}`
//! and PATCH `…/roles` answer 204); bodies as `S/guild/GuildRequestSchemas.ts:188-221,380-385`
//! shapes them (the fixtures of `fixtures/rest`). A reorder already running is the
//! `ResourceLockedError` of `api/guild/services/GuildRoleService.ts:450-453`
//! (`packages/errors/src/domains/core/ResourceLockedError.ts`): HTTP 423, code
//! `GENERAL_ERROR`, `Retry-After: 2`, which the original does not send again.

use std::time::Duration;

use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::models::{
    RoleCreateRequest, RolePosition, RoleUpdateRequest, SelfAssignableRoleSectionUpdate,
    SelfAssignableRoleSectionsUpdateRequest, SelfAssignableRoleUpdate,
};
use fluxer_proto::{Permissions, Role, Snowflake, errors};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const ROLE: &str = include_str!("../../../fixtures/rest/role.json");
const ROLE_CREATE: &str = include_str!("../../../fixtures/rest/role_create.json");
const ROLE_UPDATE: &str = include_str!("../../../fixtures/rest/role_update.json");
const ROLE_POSITIONS: &str = include_str!("../../../fixtures/rest/role_positions.json");
const NO_PERMISSION: &str = include_str!("../../../fixtures/errors/missing_permissions.json");
const LOCKED: &str = include_str!("../../../fixtures/errors/resource_locked.json");
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
const MODERATORS: Snowflake = Snowflake(1_533_504_967_690_694_662);
const ROLES_PATH: &str = "/api/v1/guilds/1533494601170563073/roles";
const ROLE_PATH: &str = "/api/v1/guilds/1533494601170563073/roles/1533504967690694662";

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).expect("fixture is JSON")
}

fn role_answer() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(ROLE.to_owned(), "application/json")
}

fn positions() -> Vec<RolePosition> {
    serde_json::from_str(ROLE_POSITIONS).expect("positions")
}

#[tokio::test]
async fn role_crud_paths_and_bodies() {
    let server = MockServer::start().await;
    // "Create role" sends the name only.
    Mock::given(method("POST"))
        .and(path(ROLES_PATH))
        .and(body_json(fixture(ROLE_CREATE)))
        .respond_with(role_answer())
        .expect(1)
        .mount(&server)
        .await;
    // "Duplicate role" also sends the copied colour, permissions and the icon's source.
    Mock::given(method("POST"))
        .and(path(ROLES_PATH))
        .and(body_json(json!({
            "name": "Moderators (copy)",
            "color": 3_447_003,
            "permissions": "2257297614433863",
            "icon_source_role_id": "1533504967690694662",
        })))
        .respond_with(role_answer())
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(ROLE_PATH))
        .and(body_json(fixture(ROLE_UPDATE)))
        .respond_with(role_answer())
        .expect(1)
        .mount(&server)
        .await;
    // @everyone's permissions: only that field.
    Mock::given(method("PATCH"))
        .and(path(format!("{ROLES_PATH}/1533494601170563073")))
        .and(body_json(json!({"permissions": "0"})))
        .respond_with(role_answer())
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(ROLE_PATH))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let expected: Role = serde_json::from_str(ROLE).expect("role");
    let created = api
        .create_role(GUILD, &RoleCreateRequest::named("New role".into()))
        .await
        .expect("created");
    assert_eq!(created, expected);

    let duplicate = RoleCreateRequest {
        name: "Moderators (copy)".into(),
        color: Some(3_447_003),
        permissions: Some(Permissions::from_bits_retain(2_257_297_614_433_863)),
        icon_source_role_id: Some(MODERATORS),
    };
    api.create_role(GUILD, &duplicate)
        .await
        .expect("duplicated");

    let edit: RoleUpdateRequest = serde_json::from_str(ROLE_UPDATE).expect("edit");
    let edited = api
        .update_role(GUILD, MODERATORS, &edit)
        .await
        .expect("edited");
    assert_eq!(edited, expected);

    let everyone = RoleUpdateRequest {
        permissions: Some(Permissions::empty()),
        ..RoleUpdateRequest::default()
    };
    api.update_role(GUILD, GUILD, &everyone)
        .await
        .expect("@everyone edited");

    api.delete_role(GUILD, MODERATORS).await.expect("deleted");
}

#[tokio::test]
async fn role_positions_204() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(ROLES_PATH))
        .and(body_json(fixture(ROLE_POSITIONS)))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .update_role_positions(GUILD, &positions())
        .await
        .expect("reordered");
}

#[tokio::test]
async fn self_assignable_sections_use_verified_replace_route_and_body() {
    let server = MockServer::start().await;
    let section = json!({
        "id": "1533504967690694663",
        "content": "Choose your access",
        "roles": [{"id": "1533504967690694662", "description": "Read updates"}],
        "max_roles": 1,
        "required_role_ids": []
    });
    Mock::given(method("PUT"))
        .and(path("/api/v1/guilds/1533494601170563073/self-assignable-roles"))
        .and(body_json(json!({"sections": [section.clone()]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([section.clone()])))
        .expect(1)
        .mount(&server)
        .await;

    let request = SelfAssignableRoleSectionsUpdateRequest {
        sections: vec![SelfAssignableRoleSectionUpdate {
            id: Some(Snowflake(1_533_504_967_690_694_663)),
            content: "Choose your access".to_owned(),
            roles: vec![SelfAssignableRoleUpdate {
                id: MODERATORS,
                description: "Read updates".to_owned(),
            }],
            max_roles: Some(1),
            required_role_ids: Vec::new(),
        }],
    };
    let returned = client(&server)
        .update_self_assignable_role_sections(GUILD, &request)
        .await
        .expect("updated");
    assert_eq!(returned.len(), 1);
    assert_eq!(returned[0].id, Snowflake(1_533_504_967_690_694_663));
}

#[tokio::test]
async fn missing_permissions_and_resource_locked_typed() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(ROLE_PATH))
        .respond_with(
            ResponseTemplate::new(403).set_body_raw(NO_PERMISSION.to_owned(), "application/json"),
        )
        .mount(&server)
        .await;
    // The role-order lock answers 423 `GENERAL_ERROR` with `Retry-After: 2`.
    Mock::given(method("PATCH"))
        .and(path(ROLES_PATH))
        .respond_with(
            ResponseTemplate::new(423)
                .insert_header("retry-after", "2")
                .set_body_raw(LOCKED.to_owned(), "application/json"),
        )
        .mount(&server)
        .await;

    let api = client(&server);
    let refused = api
        .delete_role(GUILD, MODERATORS)
        .await
        .expect_err("refused");
    assert!(
        matches!(
            &refused,
            ApiError::Http { status: 403, code: Some(code), .. } if code == errors::MISSING_PERMISSIONS
        ),
        "{refused:?}"
    );
    assert_eq!(refused.code(), Some(errors::MISSING_PERMISSIONS));

    // A locked reorder is not sent again (the original retries only 429 and gateway
    // statuses, `RestTransport.ts` `reactToOutcome`): it surfaces as the 423 itself.
    let locked = api
        .update_role_positions(GUILD, &positions())
        .await
        .expect_err("locked");
    assert!(
        matches!(
            &locked,
            ApiError::Http { status: 423, code: Some(code), message }
                if code == "GENERAL_ERROR"
                    && message == "Something went wrong. Please try again later."
        ),
        "{locked:?}"
    );
    let sent = server.received_requests().await.expect("recorded");
    assert_eq!(
        sent.iter().filter(|r| r.method.as_str() == "PATCH").count(),
        1,
        "a 423 is not sent again"
    );
}

/// The rate limiter's answer (`RATE_LIMITED`, as `tests/ratelimit.rs` shapes it).
fn rate_limited(retry_after: &str) -> ResponseTemplate {
    ResponseTemplate::new(429)
        .insert_header("retry-after", retry_after)
        .set_body_json(json!({
            "code": "RATE_LIMITED",
            "message": "You are being rate limited.",
            "global": false,
            "retry_after": 0.05
        }))
}

#[tokio::test]
async fn reorder_succeeds_after_one_rate_limit() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(ROLES_PATH))
        .respond_with(rate_limited("0"))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("PATCH"))
        .and(path(ROLES_PATH))
        .and(body_json(fixture(ROLE_POSITIONS)))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .update_role_positions(GUILD, &positions())
        .await
        .expect("reordered on the second send");
}

#[tokio::test]
async fn reorder_rate_limited_twice_surfaces_rate_limited() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path(ROLES_PATH))
        .respond_with(rate_limited("0"))
        .expect(2)
        .mount(&server)
        .await;

    let limited = client(&server)
        .update_role_positions(GUILD, &positions())
        .await
        .expect_err("still limited");
    assert!(
        matches!(limited, ApiError::RateLimited { retry_after } if retry_after == Duration::ZERO),
        "{limited:?}"
    );
}

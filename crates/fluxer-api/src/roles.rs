//! Roles (`api/guild/controllers/GuildRoleController.ts`): create, edit, delete and reorder,
//! as the original's role settings send them. Every change is announced by the gateway
//! (`GUILD_ROLE_CREATE`, `GUILD_ROLE_UPDATE`, `GUILD_ROLE_DELETE`, `GUILD_ROLE_UPDATE_BULK`);
//! a refusal keeps its code (`MISSING_PERMISSIONS`, `MAX_GUILD_ROLES`, `UNKNOWN_ROLE`, the
//! validation codes such as `CANNOT_REORDER_EVERYONE_ROLE`).

use fluxer_proto::models::{
    RoleCreateRequest, RolePosition, RoleUpdateRequest, SelfAssignableRoleSection,
    SelfAssignableRoleSectionsUpdateRequest,
};
use fluxer_proto::{Role, Snowflake};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `PUT /guilds/{id}/self-assignable-roles` (200): replaces configured sections.
    pub async fn update_self_assignable_role_sections(
        &self,
        guild: Snowflake,
        request_body: &SelfAssignableRoleSectionsUpdateRequest,
    ) -> Result<Vec<SelfAssignableRoleSection>> {
        let request = self
            .request(
                Method::PUT,
                self.api_url(&format!("/guilds/{guild}/self-assignable-roles")),
            )
            .json(request_body);
        self.execute_invalid_form_json(request, Retry::Never).await
    }

    /// `POST /guilds/{id}/roles` (`GuildRoleController.ts:45-73`): `{name}` for "Create
    /// role", plus colour, permissions and `icon_source_role_id` for "Duplicate role"; the
    /// role as created.
    pub async fn create_role(&self, guild: Snowflake, req: &RoleCreateRequest) -> Result<Role> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/guilds/{guild}/roles")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `PATCH /guilds/{id}/roles/{role}` (`GuildRoleController.ts:130-160`) with only the
    /// fields of `req` that are set (@everyone: `permissions` only); the role as saved.
    pub async fn update_role(
        &self,
        guild: Snowflake,
        role: Snowflake,
        req: &RoleUpdateRequest,
    ) -> Result<Role> {
        let request = self
            .request(
                Method::PATCH,
                self.api_url(&format!("/guilds/{guild}/roles/{role}")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `DELETE /guilds/{id}/roles/{role}` (204, `GuildRoleController.ts:198-220`).
    pub async fn delete_role(&self, guild: Snowflake, role: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/guilds/{guild}/roles/{role}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `PATCH /guilds/{id}/roles` (204, `GuildRoleController.ts:165-195`): the new positions,
    /// the array of `{id, position}` the caller built (@everyone and locked roles left out).
    ///
    /// The positions are absolute, so sending them twice is harmless: unlike the other
    /// writes, a 429 is waited for once and the request sent again (the original's
    /// `requestRoleOrder` allows up to five retries; this crate's convention is one), and a
    /// second 429 surfaces as [`ApiError::RateLimited`](crate::ApiError::RateLimited). A
    /// reorder already running holds the role-order lock: the server answers
    /// `ResourceLockedError` (`GuildRoleService.ts:450-453`), HTTP 423 with code
    /// `GENERAL_ERROR` and `Retry-After: 2`, which the original does not send again; it
    /// surfaces as [`ApiError::Http`](crate::ApiError::Http) with status 423.
    pub async fn update_role_positions(
        &self,
        guild: Snowflake,
        positions: &[RolePosition],
    ) -> Result<()> {
        let request = self
            .request(
                Method::PATCH,
                self.api_url(&format!("/guilds/{guild}/roles")),
            )
            .json(positions);
        self.execute_empty(request, Retry::Once).await
    }
}

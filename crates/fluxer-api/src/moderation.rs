//! Member moderation, bans and member search (Server administration spec §3.5), as
//! `api/guild/controllers/GuildMemberController.ts` and `GuildMemberSearchController.ts`
//! serve them and the original sends them (`feat/member/commands/GuildMemberCommands.ts`,
//! `feat/guild/commands/GuildCommands.ts`, `guild_members_page/SearchApi.ts`).
//!
//! The server announces every change on the gateway (`GUILD_MEMBER_UPDATE`,
//! `GUILD_MEMBER_REMOVE`, `GUILD_BAN_ADD`, `GUILD_BAN_REMOVE`); the store follows the events,
//! not these answers.

use fluxer_proto::Snowflake;
use fluxer_proto::errors::validation;
use fluxer_proto::models::{
    BanCreateRequest, GuildBan, GuildMember, MemberProfilePatch, MemberSearchRequest,
    MemberSearchResponse, MemberUpdateRequest,
};
use reqwest::Method;
use serde_json::Value;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

/// The validation codes of these routes a caller acts on. They arrive nested in a 400
/// `INVALID_FORM_BODY` and come back as the error's own code, with that entry's message
/// (`GuildModerationService.ts:263`, `GuildMemberOperationsService.ts:603`).
pub(crate) const MODERATION_VALIDATION_CODES: [&str; 2] = [
    validation::USER_IS_NOT_BANNED,
    validation::TIMEOUT_CANNOT_EXCEED_365_DAYS,
];

impl ApiClient {
    /// `PATCH /guilds/{g}/members/{u}` with only the set fields of `req` (nickname, roles,
    /// timeout); the member as it is now. A refusal keeps its code (`MISSING_PERMISSIONS`,
    /// `UNKNOWN_MEMBER`, `TIMEOUT_CANNOT_EXCEED_365_DAYS`).
    pub async fn update_member(
        &self,
        guild: Snowflake,
        user: Snowflake,
        req: &MemberUpdateRequest,
    ) -> Result<GuildMember> {
        let request = self
            .request(
                Method::PATCH,
                self.api_url(&format!("/guilds/{guild}/members/{user}")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `PATCH /guilds/{g}/members/@me`: the user's own nickname. The route takes no `roles`;
    /// leave it unset.
    pub async fn update_own_member(
        &self,
        guild: Snowflake,
        req: &MemberUpdateRequest,
    ) -> Result<GuildMember> {
        let request = self
            .request(
                Method::PATCH,
                self.api_url(&format!("/guilds/{guild}/members/@me")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `PATCH /guilds/{g}/members/@me` with the profile members of `patch` (#1092, the
    /// original's `MyGuildMemberUpdateRequest`): absent is unchanged, `null` removes; pictures
    /// as `data:` URIs. Returns the member as saved (`GUILD_MEMBER_UPDATE` follows). Never
    /// repeated: a 429 is [`ApiError::RateLimited`](crate::ApiError::RateLimited). A
    /// validation refusal naming fields is [`ApiError::Invalid`](crate::ApiError::Invalid) with
    /// their paths, for the community form to show under its fields.
    pub async fn update_own_member_profile(
        &self,
        guild: Snowflake,
        patch: &MemberProfilePatch,
    ) -> Result<GuildMember> {
        let request = self
            .request(
                Method::PATCH,
                self.api_url(&format!("/guilds/{guild}/members/@me")),
            )
            .json(patch);
        self.execute_invalid_form_json(request, Retry::Never).await
    }

    /// `PUT /guilds/{g}/members/{u}/roles/{r}` (204): gives the member the role.
    pub async fn add_member_role(
        &self,
        guild: Snowflake,
        user: Snowflake,
        role: Snowflake,
    ) -> Result<()> {
        let request = self.request(Method::PUT, member_role_url(self, guild, user, role));
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE /guilds/{g}/members/{u}/roles/{r}` (204): takes the role from the member.
    pub async fn remove_member_role(
        &self,
        guild: Snowflake,
        user: Snowflake,
        role: Snowflake,
    ) -> Result<()> {
        let request = self.request(Method::DELETE, member_role_url(self, guild, user, role));
        self.execute_empty(request, Retry::Never).await
    }

    /// `PUT /guilds/{g}/members/@me/roles/{r}` (204): self-assigns an eligible role.
    pub async fn add_own_member_role(&self, guild: Snowflake, role: Snowflake) -> Result<()> {
        let request = self.request(
            Method::PUT,
            self.api_url(&format!("/guilds/{guild}/members/@me/roles/{role}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE /guilds/{g}/members/@me/roles/{r}` (204): removes one's role.
    pub async fn remove_own_member_role(&self, guild: Snowflake, role: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/guilds/{guild}/members/@me/roles/{role}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE /guilds/{g}/members/{u}` (204): kicks the member. The original sends no reason.
    pub async fn kick_member(&self, guild: Snowflake, user: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/guilds/{guild}/members/{user}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `PUT /guilds/{g}/bans/{u}` (204) with `{delete_message_seconds, reason,
    /// ban_duration_seconds}`.
    pub async fn ban_member(
        &self,
        guild: Snowflake,
        user: Snowflake,
        req: &BanCreateRequest,
    ) -> Result<()> {
        let request = self
            .request(
                Method::PUT,
                self.api_url(&format!("/guilds/{guild}/bans/{user}")),
            )
            .json(req);
        self.execute_empty(request, Retry::Never).await
    }

    /// `GET /guilds/{g}/bans`: the whole list. An entry that does not parse is dropped (with
    /// a warning); an answer that is not a list is an empty list.
    pub async fn list_bans(&self, guild: Snowflake) -> Result<Vec<GuildBan>> {
        let request = self.request(Method::GET, self.api_url(&format!("/guilds/{guild}/bans")));
        let value: Value = self.execute_json(request, Retry::Once).await?;
        Ok(GuildBan::list_from_value(value))
    }

    /// `DELETE /guilds/{g}/bans/{u}` (204): "Revoke ban". Someone who is not banned is a 400
    /// with code `USER_IS_NOT_BANNED`.
    pub async fn unban_member(&self, guild: Snowflake, user: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/guilds/{guild}/bans/{user}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `POST /guilds/{g}/members-search`: one page of the members page. While the server
    /// indexes the community the answer has `indexing: true` and no members; ask again (the
    /// original waits 5 s).
    pub async fn search_members(
        &self,
        guild: Snowflake,
        req: &MemberSearchRequest,
    ) -> Result<MemberSearchResponse> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/guilds/{guild}/members-search")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }
}

fn member_role_url(api: &ApiClient, guild: Snowflake, user: Snowflake, role: Snowflake) -> String {
    api.api_url(&format!("/guilds/{guild}/members/{user}/roles/{role}"))
}

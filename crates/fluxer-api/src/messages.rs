//! Channel messages: list, send, edit, delete, typing, acks (per message, the bulk
//! `/read-states/ack` and the older `/read-states/ack-bulk`), the fork's unread counts
//! (`/read-states/unread-counts`), purging personal notes, and preloading the newest message
//! of DMs.

use fluxer_proto::models::{
    AckBody, PreloadMessagesRequest, PreloadedMessages, PurgeResult, ReadState, ReadStatesAck,
    ReadStatesAckBulk, TypingCooldowns, UnreadCountsRequest, UnreadCountsResponse,
};
use fluxer_proto::{EditMessageRequest, Message, MessagesQuery, SendMessageRequest, Snowflake};
use reqwest::Method;
use serde::Deserialize;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

/// `ReadStateAckResponse` (`ChannelRequestSchemas.ts:458-460`).
#[derive(Deserialize)]
struct ReadStatesAckResponse {
    #[serde(default)]
    read_states: Vec<ReadState>,
}

impl ApiClient {
    /// `GET /channels/{id}/messages`: one page, in the server's order (newest first).
    pub async fn messages(&self, channel: Snowflake, q: &MessagesQuery) -> Result<Vec<Message>> {
        let request = self
            .request(
                Method::GET,
                self.api_url(&format!("/channels/{channel}/messages")),
            )
            .query(q);
        self.execute_json(request, Retry::Once).await
    }

    /// `GET /channels/{id}/messages/{id}`: one message as the user sees it now.
    pub async fn message(&self, channel: Snowflake, message: Snowflake) -> Result<Message> {
        let request = self.request(
            Method::GET,
            self.api_url(&format!("/channels/{channel}/messages/{message}")),
        );
        self.execute_json(request, Retry::Once).await
    }

    /// `POST /users/@me/preload-messages`: the newest message of each channel, `None` for one
    /// without (the fork answers only for the user's DMs and group DMs). The caller keeps to
    /// [`PreloadMessagesRequest::MAX_CHANNELS`] ids per call, which the server enforces. Safe
    /// to repeat: it reads.
    pub async fn preload_messages(&self, channels: &[Snowflake]) -> Result<PreloadedMessages> {
        let body = PreloadMessagesRequest {
            channels: channels.to_vec(),
        };
        let request = self
            .request(Method::POST, self.api_url("/users/@me/preload-messages"))
            .json(&body);
        self.execute_json(request, Retry::Once).await
    }

    /// `POST /channels/{id}/messages`: the created message, echoing the request's nonce.
    pub async fn send_message(
        &self,
        channel: Snowflake,
        req: &SendMessageRequest,
    ) -> Result<Message> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/channels/{channel}/messages")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `PATCH /channels/{id}/messages/{id}`: the edited message.
    pub async fn edit_message(
        &self,
        channel: Snowflake,
        message: Snowflake,
        req: &EditMessageRequest,
    ) -> Result<Message> {
        let request = self
            .request(
                Method::PATCH,
                self.api_url(&format!("/channels/{channel}/messages/{message}")),
            )
            .json(req);
        self.execute_json(request, Retry::Never).await
    }

    /// `DELETE /channels/{id}/messages/{id}` (204).
    pub async fn delete_message(&self, channel: Snowflake, message: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/channels/{channel}/messages/{message}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `POST /channels/{id}/typing`: 204, or 200 with the slowmode cooldowns (#307). A 204,
    /// an empty body or a body that is not the cooldowns object are no cooldowns (zero): the
    /// typing indicator went out either way.
    pub async fn typing(&self, channel: Snowflake) -> Result<TypingCooldowns> {
        let request = self.request(
            Method::POST,
            self.api_url(&format!("/channels/{channel}/typing")),
        );
        let body = self.execute(request, Retry::Never).await?;
        if body.is_empty() {
            return Ok(TypingCooldowns::default());
        }
        Ok(serde_json::from_slice(&body).unwrap_or_else(|error| {
            tracing::debug!(%error, "typing answer is not the cooldowns; ignored");
            TypingCooldowns::default()
        }))
    }

    /// `POST /channels/{cid}/messages/{mid}/ack` (204): marks the channel read up to
    /// `message`. An automatic ack sends `{}` ([`AckBody::default`]); "Mark as unread" acks
    /// the message before the one marked with `{"manual": true, "mention_count": n}`. This is
    /// also the fallback when [`ApiClient::ack_read_states`] fails with
    /// [`ApiError::is_missing_endpoint`](crate::ApiError::is_missing_endpoint).
    pub async fn ack(&self, channel: Snowflake, message: Snowflake, body: &AckBody) -> Result<()> {
        let request = self
            .request(
                Method::POST,
                self.api_url(&format!("/channels/{channel}/messages/{message}/ack")),
            )
            .json(body);
        self.execute_empty(request, Retry::Never).await
    }

    /// `POST /read-states/ack` (`ReadStateController.ts:19`): applies 1 to
    /// [`ReadStatesAck::MAX_ENTRIES`] acknowledgements and returns the read states as the
    /// server holds them afterwards (`ReadStateAckResponse`). An instance without the route
    /// answers 404 or 405 ([`ApiError::is_missing_endpoint`](crate::ApiError::is_missing_endpoint));
    /// the caller then sends the automatic entries through [`ApiClient::ack_bulk`] and each
    /// manual one through [`ApiClient::ack`] (`ReadStates.ts` `postLegacyAckEntries`).
    pub async fn ack_read_states(&self, acks: &ReadStatesAck) -> Result<Vec<ReadState>> {
        let request = self
            .request(Method::POST, self.api_url("/read-states/ack"))
            .json(acks);
        let response: ReadStatesAckResponse = self.execute_json(request, Retry::Never).await?;
        Ok(response.read_states)
    }

    /// `POST /read-states/unread-counts` (the fork, operation `get_unread_counts`): how many
    /// messages are unread in each of 1 to [`UnreadCountsRequest::MAX_CHANNELS`] community
    /// channels, in request order. A channel the user may not view, or that is unknown, is
    /// left out of the answer without a reason; an unreadable entry is dropped
    /// ([`UnreadCountsResponse`]). Sent only to a server whose live `READY` listed
    /// `unread_counts`.
    ///
    /// The route is rate-limited (10 per 10 s) and the call is not retried here: a 429 is
    /// [`ApiError::RateLimited`](crate::ApiError::RateLimited) with the server's wait, which
    /// the caller schedules. An instance without the route answers 404 or 405
    /// ([`ApiError::is_missing_endpoint`](crate::ApiError::is_missing_endpoint)).
    pub async fn unread_counts(
        &self,
        request: &UnreadCountsRequest,
    ) -> Result<UnreadCountsResponse> {
        let request = self
            .request(Method::POST, self.api_url("/read-states/unread-counts"))
            .json(request);
        self.execute_json(request, Retry::Never).await
    }

    /// `POST /read-states/ack-bulk` (204): marks each channel read up to its message, the
    /// older route an instance without `/read-states/ack` has (`ReadStates.ts`
    /// `postLegacyAckEntries`). Automatic acks only: it carries no mention count.
    pub async fn ack_bulk(&self, acks: &ReadStatesAckBulk) -> Result<()> {
        let request = self
            .request(Method::POST, self.api_url("/read-states/ack-bulk"))
            .json(acks);
        self.execute_empty(request, Retry::Never).await
    }

    /// `POST /channels/{notes}/messages/purge` (`MessageController.ts:414-436`): deletes
    /// every message of the user's personal notes; how many went. Any other channel is
    /// refused by the server.
    pub async fn purge_personal_notes(&self, channel: Snowflake) -> Result<PurgeResult> {
        let request = self.request(
            Method::POST,
            self.api_url(&format!("/channels/{channel}/messages/purge")),
        );
        self.execute_json(request, Retry::Never).await
    }
}

//! Bookmarks ("saved messages") and recent mentions
//! (`api/user/controllers/UserContentController.ts`).

use fluxer_proto::models::{MentionsQuery, SaveMessageRequest, SavedMessage, SavedState};
use fluxer_proto::{Message, Snowflake};
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `GET /users/@me/saved-messages?limit=&before=`: the user's bookmarks, newest first.
    /// `limit` is 1–100; `before` is a message id.
    pub async fn saved_messages(
        &self,
        limit: u8,
        before: Option<Snowflake>,
    ) -> Result<Vec<SavedMessage>> {
        let mut request = self
            .request(Method::GET, self.api_url("/users/@me/saved-messages"))
            .query(&[("limit", limit.to_string())]);
        if let Some(before) = before {
            request = request.query(&[("before", before.to_string())]);
        }
        self.execute_json(request, Retry::Once).await
    }

    /// `GET /channels/{channel}/messages/{message}?with_saved=true`: whether the user has
    /// bookmarked this message.
    pub async fn saved_state(&self, channel: Snowflake, message: Snowflake) -> Result<SavedState> {
        let request = self
            .request(
                Method::GET,
                self.api_url(&format!("/channels/{channel}/messages/{message}")),
            )
            .query(&[("with_saved", "true")]);
        self.execute_json(request, Retry::Once).await
    }

    /// `POST /users/@me/saved-messages` (204): bookmarks a message. The entry arrives as
    /// `SAVED_MESSAGE_CREATE`.
    pub async fn save_message(&self, channel: Snowflake, message: Snowflake) -> Result<()> {
        let request = self
            .request(Method::POST, self.api_url("/users/@me/saved-messages"))
            .json(&SaveMessageRequest {
                channel_id: channel,
                message_id: message,
            });
        self.execute_empty(request, Retry::Never).await
    }

    /// `DELETE /users/@me/saved-messages/{message}` (204): removes a bookmark.
    pub async fn unsave_message(&self, message: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/users/@me/saved-messages/{message}")),
        );
        self.execute_empty(request, Retry::Never).await
    }

    /// `GET /users/@me/mentions`: the messages that mentioned the user, newest first.
    pub async fn recent_mentions(&self, query: &MentionsQuery) -> Result<Vec<Message>> {
        let request = self
            .request(Method::GET, self.api_url("/users/@me/mentions"))
            .query(query);
        self.execute_json(request, Retry::Once).await
    }

    /// `DELETE /users/@me/mentions/{message}` (204): removes a message from the user's recent
    /// mentions; the message itself stays.
    pub async fn delete_recent_mention(&self, message: Snowflake) -> Result<()> {
        let request = self.request(
            Method::DELETE,
            self.api_url(&format!("/users/@me/mentions/{message}")),
        );
        self.execute_empty(request, Retry::Never).await
    }
}

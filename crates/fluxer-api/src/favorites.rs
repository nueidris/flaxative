//! Account Favorites. Writes are never replayed automatically.
use crate::auth::without_url;
use crate::client::{ApiClient, Retry};
use crate::error::{ApiError, Result};
use fluxer_proto::Snowflake;
use fluxer_proto::models::favorites::{Availability, Item, Page, SearchPage};
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

// A page can contain 50 message snapshots.
const PAGE_BYTES: usize = 8 * 1024 * 1024;
const ITEM_BYTES: usize = 512 * 1024;
const ROOT: &str = "/users/@me/favorites";

fn kinds(messages: bool) -> &'static str {
    if messages {
        "message"
    } else {
        "image,video,gif,audio,sticker,link"
    }
}

fn redact_archive_error(error: ApiError) -> ApiError {
    match without_url(error) {
        ApiError::Http { status, code, .. } => ApiError::Http {
            status,
            code,
            message: "Favorites request failed".to_owned(),
        },
        ApiError::Unavailable {
            retry_after, code, ..
        } => ApiError::Unavailable {
            retry_after,
            code,
            message: "Favorites request failed".to_owned(),
        },
        ApiError::Decode(_) => ApiError::Decode(
            <serde_json::Error as serde::de::Error>::custom("invalid Favorites response"),
        ),
        ApiError::Invalid { .. } => ApiError::Http {
            status: 400,
            code: None,
            message: "Favorites request failed".to_owned(),
        },
        other => other,
    }
}

#[derive(Deserialize)]
struct RestoreFavoriteWire {
    #[serde(flatten)]
    item: Item,
    stored: bool,
}

impl ApiClient {
    pub async fn favorites_ready(&self) -> Result<Availability> {
        let request = self.request(Method::GET, self.api_url(&format!("{ROOT}/state")));
        self.execute_json_limited(request, Retry::Once, PAGE_BYTES)
            .await
    }

    pub async fn favorites_page(&self, messages: bool, cursor: Option<Snowflake>) -> Result<Page> {
        let mut request = self
            .request(Method::GET, self.api_url(ROOT))
            .query(&[("kind", kinds(messages)), ("limit", "50")]);
        if let Some(cursor) = cursor {
            request = request.query(&[("cursor", cursor.to_string())]);
        }
        self.execute_json_limited(request, Retry::Once, PAGE_BYTES)
            .await
    }

    /// `query` is 1–100 characters; `cursor` is the previous page's `next_cursor`.
    pub async fn search_favorites(
        &self,
        messages: bool,
        query: &str,
        cursor: Option<&str>,
    ) -> Result<SearchPage> {
        let mut request = self
            .request(Method::GET, self.api_url(&format!("{ROOT}/search")))
            .query(&[("q", query), ("kind", kinds(messages)), ("limit", "25")]);
        if let Some(cursor) = cursor {
            request = request.query(&[("cursor", cursor)]);
        }
        // The URL holds the search text, which must not reach a log or a recording.
        self.unobserved()
            .execute_json_limited(request, Retry::Once, PAGE_BYTES)
            .await
            .map_err(without_url)
    }

    /// Creates a Favorites item from archive metadata. Returns whether the item was new.
    ///
    /// Archive metadata is private and must not be recorded. No automatic rate-limit retry.
    pub async fn create_favorite_archive_item(
        &self,
        metadata: &Value,
    ) -> Result<(Item, bool)> {
        let request = self
            .request(Method::POST, self.api_url(ROOT))
            .json(metadata);
        let (item, status) = self
            .unobserved()
            .execute_json_limited_with_status(request, Retry::Never, ITEM_BYTES)
            .await
            .map_err(redact_archive_error)?;
        match status {
            201 => Ok((item, true)),
            200 => Ok((item, false)),
            status => Err(ApiError::Http {
                status,
                code: None,
                message: "unexpected Favorites response status".to_owned(),
            }),
        }
    }

    pub async fn favorite_link(&self, url: &str) -> Result<Item> {
        let request = self
            .request(Method::POST, self.api_url(ROOT))
            .json(&json!({"source":{"type":"url","url":url}}));
        self.execute_json_limited(request, Retry::Never, ITEM_BYTES)
            .await
    }

    /// Bookmarks a message; one that is bookmarked already is a success too.
    pub async fn favorite_message(&self, channel: Snowflake, message: Snowflake) -> Result<()> {
        let source = json!({"type":"message","channel_id":channel,"message_id":message});
        let request = self
            .request(Method::POST, self.api_url(ROOT))
            .json(&json!({ "source": source }));
        self.execute_empty(request, Retry::Never).await
    }

    pub async fn favorite_upload(&self, name: &str, mime: &str, bytes: Vec<u8>) -> Result<Item> {
        let encoded: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
        let request = self
            .request(Method::POST, self.api_url(&format!("{ROOT}/upload")))
            .header("Content-Type", mime)
            .header("X-Filename", encoded.replace('+', "%20"))
            .body(bytes);
        self.execute_json_limited(request, Retry::Never, ITEM_BYTES)
            .await
    }

    /// Restores bytes for a newly created unavailable item. Returns the item and the
    /// server's `stored` flag; false means the existing copy was unchanged.
    pub async fn restore_favorite_file(
        &self,
        id: Snowflake,
        name: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<(Item, bool)> {
        let encoded: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
        let request = self
            .request(Method::PUT, self.api_url(&format!("{ROOT}/{id}/file")))
            .header("Content-Type", mime)
            .header("X-Filename", encoded.replace('+', "%20"))
            .body(bytes);
        let (wire, _): (RestoreFavoriteWire, u16) = self
            .unobserved()
            .execute_json_limited_with_status(request, Retry::Never, ITEM_BYTES)
            .await
            .map_err(redact_archive_error)?;
        if wire.item.id != id {
            return Err(ApiError::Decode(
                <serde_json::Error as serde::de::Error>::custom("unexpected Favorites item ID"),
            ));
        }
        Ok((wire.item, wire.stored))
    }

    pub async fn edit_favorite(&self, id: Snowflake, name: &str, tags: &[String]) -> Result<Item> {
        let request = self
            .request(Method::PATCH, self.api_url(&format!("{ROOT}/{id}")))
            .json(&json!({"name":name,"tags":tags}));
        self.execute_json_limited(request, Retry::Never, ITEM_BYTES)
            .await
    }

    pub async fn delete_favorite(&self, id: Snowflake) -> Result<()> {
        let request = self.request(Method::DELETE, self.api_url(&format!("{ROOT}/{id}")));
        self.execute_empty(request, Retry::Never).await
    }
}

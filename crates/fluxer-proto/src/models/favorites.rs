//! Read only what the library needs. The snapshot of a hidden or unavailable message,
//! proxy URLs and media credentials never enter the UI model.
use super::Message;
use crate::{MessageType, Snowflake};
use serde::Deserialize;
use serde_json::Value;
use std::{fmt, sync::Arc};

#[derive(Clone, Debug, Deserialize)]
pub struct Availability {
    pub ready: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Page {
    pub items: Vec<Item>,
    pub next_cursor: Option<Snowflake>,
}

#[derive(Clone, Deserialize)]
pub struct SearchPage {
    pub items: Vec<Item>,
    /// Opaque, unlike [`Page::next_cursor`].
    pub next_cursor: Option<String>,
    /// Only the newest `scanned` items were searched.
    pub partial: bool,
    #[serde(default)]
    pub scanned: u64,
}

impl fmt::Debug for SearchPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FavoriteSearch(..)")
    }
}

#[derive(Clone, PartialEq, Deserialize)]
#[serde(from = "WireItem")]
pub struct Item {
    pub id: Snowflake,
    pub kind: String,
    pub name: Option<String>,
    pub tags: Vec<String>,
    pub url: Option<String>,
    pub status: Option<String>,
    pub available: Option<bool>,
    pub content_hidden: Option<bool>,
    /// Where a bookmarked message was posted.
    pub source: Option<MessageSource>,
    /// The saved copy of a message that is still available and not hidden.
    pub message: Option<Arc<Message>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct MessageSource {
    pub guild_id: Option<Snowflake>,
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
}

#[derive(Deserialize)]
struct WireItem {
    id: Snowflake,
    kind: String,
    name: Option<String>,
    tags: Vec<String>,
    url: Option<String>,
    status: Option<String>,
    available: Option<bool>,
    content_hidden: Option<bool>,
    // Media items have a `source` of another shape.
    source: Option<Value>,
    message: Option<Value>,
}

impl From<WireItem> for Item {
    fn from(wire: WireItem) -> Self {
        let bookmark = wire.kind == "message";
        let mut item = Self {
            id: wire.id,
            kind: wire.kind,
            name: wire.name,
            tags: wire.tags,
            url: wire.url,
            status: wire.status,
            available: wire.available,
            content_hidden: wire.content_hidden,
            source: wire
                .source
                .filter(|_| bookmark)
                .and_then(|source| serde_json::from_value(source).ok()),
            message: None,
        };
        if bookmark && item.readable() {
            item.message = wire
                .message
                .and_then(|message| serde_json::from_value(message).ok())
                .map(|message| Arc::new(snapshot(message)));
        }
        item
    }
}

impl Item {
    /// Whether the content of a bookmarked message may be shown.
    pub fn readable(&self) -> bool {
        self.available == Some(true) && self.content_hidden != Some(true)
    }
}

/// The copy without what it can't show: a reply's target, and what changes after the save.
fn snapshot(mut message: Message) -> Message {
    if message.message_reference.is_some() && message.message_snapshots.is_empty() {
        message.r#type = MessageType::Default;
        message.message_reference = None;
    }
    message.referenced_message = None;
    message.reactions.clear();
    message.poll = None;
    message.thread = None;
    message
}

impl fmt::Debug for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FavoriteItem(..)")
    }
}

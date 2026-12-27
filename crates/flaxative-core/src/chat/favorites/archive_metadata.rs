//! Build the small, review-approved API payload for one Favorites archive item.
//!
//! The archive parser owns ZIP validation and byte integrity. This module deliberately
//! turns only review-approved item metadata into a request; archive ids, message/attachment ids,
//! local filenames, durations, and file bytes are not part of the create request.

use super::archive::Item;
use serde_json::{Map, Value, json};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const MAX_PROVIDER_SLUG_BYTES: usize = 128;
const MAX_NAME_BYTES: usize = 512;
const MAX_ALT_TEXT_BYTES: usize = 4_096;
const MAX_PREVIEW_DIMENSION: u64 = 32_768;

/// Construct the metadata body used by the Favorites archive importer.
///
/// Invalid URLs are rejected. Provider attribution is retained only for the two providers
/// understood by the canonical client, and only for a conservative URL-safe slug. A past,
/// valid RFC3339 timestamp is preserved verbatim; future and malformed timestamps are omitted.
#[must_use]
pub fn request_metadata(item: &Item, now: OffsetDateTime) -> Option<Value> {
    let url = super::normalize(item.import_url())?;
    let mut source = Map::new();
    if let Some((provider, slug)) = provider(item) {
        source.insert("type".into(), Value::String("provider".into()));
        source.insert("provider".into(), Value::String(provider));
        source.insert("slug".into(), Value::String(slug));
        source.insert("url".into(), Value::String(url));
    } else {
        source.insert("type".into(), Value::String("url".into()));
        source.insert("url".into(), Value::String(url));
    }

    let mut body = Map::new();
    body.insert("source".into(), Value::Object(source));
    if valid_text(&item.name, MAX_NAME_BYTES) {
        body.insert("name".into(), Value::String(item.name.clone()));
    }
    if let Some(alt_text) = item
        .alt_text
        .as_deref()
        .filter(|text| valid_text(text, MAX_ALT_TEXT_BYTES))
    {
        body.insert("alt_text".into(), Value::String(alt_text.to_owned()));
    }
    body.insert("tags".into(), json!(item.tags));
    if matches!(item.kind.as_str(), "sticker" | "link") {
        body.insert("kind".into(), Value::String(item.kind.clone()));
    }
    if let Some((timestamp, _)) = past_timestamp(item, now) {
        // Keep the source spelling (including its offset and fractional precision).
        body.insert("favorited_at".into(), Value::String(timestamp.to_owned()));
    }

    let (width, height) = preview_dimensions(item.width, item.height);
    let mut preview = Map::new();
    preview.insert("width".into(), width.map_or(Value::Null, |v| json!(v)));
    preview.insert("height".into(), height.map_or(Value::Null, |v| json!(v)));
    preview.insert(
        "content_type".into(),
        preview_content_type(&item.kind, item.content_type.as_deref())
            .map_or(Value::Null, |v| Value::String(v.to_owned())),
    );
    body.insert("preview".into(), Value::Object(preview));
    Some(Value::Object(body))
}

fn provider(item: &Item) -> Option<(String, String)> {
    let provider = item.source.provider.as_deref()?.trim().to_ascii_lowercase();
    if !matches!(provider.as_str(), "klipy" | "tenor") {
        return None;
    }
    let slug = item.source.slug.as_deref()?;
    if slug.is_empty()
        || slug.starts_with('.')
        || slug.contains("..")
        || slug.len() > MAX_PROVIDER_SLUG_BYTES
        || !slug
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~'))
    {
        return None;
    }
    Some((provider, slug.to_owned()))
}

fn valid_text(text: &str, max_bytes: usize) -> bool {
    !text.trim().is_empty()
        && text.len() <= max_bytes
        && !text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
}

pub(super) fn past_timestamp(item: &Item, now: OffsetDateTime) -> Option<(&str, OffsetDateTime)> {
    let value = item.favorited_at.as_deref()?;
    let at = OffsetDateTime::parse(value, &Rfc3339).ok()?;
    (at < now).then_some((value, at))
}

fn preview_dimensions(width: Option<u64>, height: Option<u64>) -> (Option<u64>, Option<u64>) {
    match (width, height) {
        (Some(width), Some(height))
            if (1..=MAX_PREVIEW_DIMENSION).contains(&width)
                && (1..=MAX_PREVIEW_DIMENSION).contains(&height) =>
        {
            (Some(width), Some(height))
        }
        _ => (None, None),
    }
}

pub(super) fn checked_mime(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| valid_mime(value))
}

fn preview_content_type(kind: &str, content_type: Option<&str>) -> Option<String> {
    let content_type = checked_mime(content_type).map(str::to_ascii_lowercase);
    let fallback = match kind {
        "gif" => Some("image/gif"),
        "video" => Some("video/mp4"),
        "audio" => Some("audio/mpeg"),
        _ => None,
    };
    let Some(fallback) = fallback else {
        return content_type;
    };
    let Some(content_type) = content_type else {
        return Some(fallback.to_owned());
    };
    let compatible = match kind {
        "gif" => content_type == "image/gif" || content_type.starts_with("video/"),
        _ => content_type.starts_with(&format!("{kind}/")),
    };
    Some(if compatible {
        content_type
    } else {
        fallback.to_owned()
    })
}

fn valid_mime(value: &str) -> bool {
    value.len() <= 128
        && value.split_once('/').is_some_and(|(kind, subtype)| {
            !kind.is_empty()
                && !subtype.is_empty()
                && kind.bytes().chain(subtype.bytes()).all(|byte| {
                    byte.is_ascii_alphanumeric()
                        || matches!(
                            byte,
                            b'!' | b'#'
                                ..=b'\''
                                    | b'*'
                                    | b'+'
                                    | b'-'
                                    | b'.'
                                    | b'^'
                                    | b'_'
                                    | b'`'
                                    | b'|'
                                    | b'~'
                        )
                })
        })
}

#[cfg(test)]
mod tests {
    use super::request_metadata;
    use crate::chat::favorites::archive::{Item, Source};
    use time::OffsetDateTime;

    fn item() -> Item {
        Item {
            id: Some("private-archive-id".into()),
            kind: "gif".into(),
            name: "A saved reaction".into(),
            tags: vec!["friends".into()],
            alt_text: Some("A useful caption".into()),
            favorited_at: Some("2024-01-02T03:04:05Z".into()),
            url: "https://media.example.invalid/gif".into(),
            source: Source {
                url: Some("https://media.example.invalid/source".into()),
                channel_id: Some("private-channel".into()),
                message_id: Some("private-message".into()),
                attachment_id: Some("private-attachment".into()),
                embed_index: Some(3),
                provider: Some("TENOR".into()),
                slug: Some("party-abc123".into()),
            },
            width: Some(320),
            height: Some(240),
            duration: Some(1.5),
            content_type: Some("video/mp4".into()),
            restore: None,
        }
    }

    #[test]
    fn emits_only_canonical_provider_metadata_and_past_timestamp() {
        let now = OffsetDateTime::parse(
            "2025-01-01T00:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )
        .expect("fixed clock");
        let body = request_metadata(&item(), now).expect("valid URL");
        assert_eq!(body["source"]["type"], "provider");
        assert_eq!(body["source"]["provider"], "tenor");
        assert_eq!(body["source"]["slug"], "party-abc123");
        assert_eq!(body["preview"]["width"], 320);
        assert_eq!(body["preview"]["height"], 240);
        assert_eq!(body["preview"]["content_type"], "video/mp4");
        assert_eq!(body["favorited_at"], "2024-01-02T03:04:05Z");
        let encoded = body.to_string();
        for private in [
            "private-archive-id",
            "private-channel",
            "private-message",
            "private-attachment",
        ] {
            assert!(!encoded.contains(private));
        }
    }

    #[test]
    fn incompatible_preview_content_type_uses_canonical_fallback() {
        let mut item = item();
        item.content_type = Some("text/html".into());
        let body = request_metadata(&item, OffsetDateTime::UNIX_EPOCH).expect("valid URL");
        assert_eq!(body["preview"]["content_type"], "image/gif");
    }

    #[test]
    fn falls_back_to_url_for_unknown_or_unsafe_provider_and_omits_future_time() {
        let mut item = item();
        item.source.provider = Some("unknown".into());
        item.source.slug = Some("../../unsafe".into());
        item.favorited_at = Some("2099-01-01T00:00:00Z".into());
        let now = OffsetDateTime::parse(
            "2025-01-01T00:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )
        .expect("fixed clock");
        let body = request_metadata(&item, now).expect("valid URL");
        assert_eq!(body["source"]["type"], "url");
        assert!(body.get("favorited_at").is_none());
    }

    #[test]
    fn malformed_url_and_out_of_range_dimensions_are_rejected_or_omitted() {
        let mut item = item();
        item.url = "file:///etc/passwd".into();
        item.source.url = None;
        assert!(request_metadata(&item, OffsetDateTime::UNIX_EPOCH).is_none());

        item.url = "https://example.invalid/item".into();
        item.width = Some(99_999);
        let body = request_metadata(&item, OffsetDateTime::UNIX_EPOCH).expect("valid URL");
        assert!(body["preview"]["width"].is_null());
        assert!(body["preview"]["height"].is_null());
    }

    #[test]
    fn preview_content_type_uses_only_canonical_fallbacks_and_lowercases() {
        let mut item = item();
        item.content_type = Some("text/html".into());
        let body = request_metadata(&item, OffsetDateTime::UNIX_EPOCH).expect("valid URL");
        assert_eq!(body["preview"]["content_type"], "image/gif");

        item.kind = "audio".into();
        item.content_type = Some("AUDIO/OGG".into());
        let body = request_metadata(&item, OffsetDateTime::UNIX_EPOCH).expect("valid URL");
        assert_eq!(body["preview"]["content_type"], "audio/ogg");

        item.kind = "image".into();
        item.content_type = Some("IMAGE/WEBP".into());
        let body = request_metadata(&item, OffsetDateTime::UNIX_EPOCH).expect("valid URL");
        assert_eq!(body["preview"]["content_type"], "image/webp");
    }
}

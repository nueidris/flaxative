//! Pure review data for Fluxer's v1 Favorites export. No paths are opened and no URLs are fetched.
use super::{FILE_BUDGET, MAX_ITEMS, normalize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::{Cursor, Read},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use zip::ZipArchive;

const MANIFEST: &str = "manifest.json";
const MANIFEST_LIMIT: usize = 1024 * 1024;

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("Favorites archive exceeds review limits")]
    Limit,
    #[error("Invalid or unsafe Favorites ZIP")]
    Zip,
    #[error("Expected a fluxer-favorites v1 manifest")]
    Manifest,
    #[error("Archived file does not match its metadata")]
    Integrity,
}

// No derived Debug on review data: URLs, filenames and bytes can all be private.
pub struct Review {
    pub items: Vec<Item>,
    pub skipped: usize,
}

pub struct Item {
    pub id: Option<String>,
    pub kind: String,
    pub name: String,
    pub tags: Vec<String>,
    pub alt_text: Option<String>,
    pub favorited_at: Option<String>,
    pub url: String,
    pub source: Source,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub duration: Option<f64>,
    pub content_type: Option<String>,
    /// Present only for a non-link with verified bytes. Never a local filesystem path.
    pub restore: Option<File>,
}

impl Item {
    pub fn import_url(&self) -> &str {
        self.source.url.as_deref().unwrap_or(&self.url)
    }
}

pub struct Source {
    pub url: Option<String>,
    pub channel_id: Option<String>,
    pub message_id: Option<String>,
    pub attachment_id: Option<String>,
    pub embed_index: Option<u64>,
    pub provider: Option<String>,
    pub slug: Option<String>,
}

pub struct File {
    pub name: String,
    pub bytes: std::sync::Arc<Vec<u8>>,
}

fn valid_path(path: &str) -> bool {
    path.starts_with("files/")
        && path.len() <= 400
        && !path
            .chars()
            .any(|c| c.is_control() || r#"<>:"\|?*"#.contains(c))
        && path
            .split('/')
            .all(|part| !part.is_empty() && !part.ends_with(['.', ' ']))
}

// Fluxer's ZipPassThrough writes a single-disk, comment-free classic ZIP. Bound the
// entry count before ZipArchive allocates its index. zip validates the headers and CRC.
fn entry_count(data: &[u8]) -> Result<usize, Error> {
    if data.len() > FILE_BUDGET {
        return Err(Error::Limit);
    }
    let end = data.len().checked_sub(22).ok_or(Error::Zip)?;
    let footer = &data[end..];
    if !footer.starts_with(b"PK\x05\x06\0\0\0\0")
        || footer[20..] != [0, 0]
        || footer[8..10] != footer[10..12]
        || end >= 20 && &data[end - 20..end - 16] == b"PK\x06\x07"
    {
        return Err(Error::Zip);
    }
    let count = usize::from(u16::from_le_bytes([footer[10], footer[11]]));
    if count > MAX_ITEMS + 1 {
        return Err(Error::Limit);
    }
    Ok(count)
}

fn entries(data: &[u8]) -> Result<HashMap<String, Vec<u8>>, Error> {
    let count = entry_count(data)?;
    let mut zip = ZipArchive::new(Cursor::new(data)).map_err(|_| Error::Zip)?;
    if zip.offset() != 0 || zip.len() != count || zip.has_duplicate_names() {
        return Err(Error::Zip);
    }
    zip.validate_header_consistency().map_err(|_| Error::Zip)?;
    // ZipArchive::decompressed_size returns None for the exporter's data descriptors.
    // Check every central record before inflating even the first entry.
    let mut left = FILE_BUDGET;
    for index in 0..count {
        let file = zip.by_index_data(index).map_err(|_| Error::Zip)?;
        let name = file.name().map_err(|_| Error::Zip)?;
        if !file.is_file()
            || file.encrypted()
            || name.as_bytes() != file.name_raw()
            || (name != MANIFEST && !valid_path(&name))
        {
            return Err(Error::Zip);
        }
        let size = usize::try_from(file.size()).map_err(|_| Error::Limit)?;
        left = left.checked_sub(size).ok_or(Error::Limit)?;
        if name == MANIFEST && size > MANIFEST_LIMIT {
            return Err(Error::Limit);
        }
    }
    let mut files = HashMap::new();
    for index in 0..count {
        let mut file = zip.by_index(index).map_err(|_| Error::Zip)?;
        let name = file.name().map_err(|_| Error::Zip)?.into_owned();
        let size = usize::try_from(file.size()).map_err(|_| Error::Limit)?;
        // A further read at EOF triggers the library's CRC check, including for empty files.
        let mut bytes = vec![0; size];
        file.read_exact(&mut bytes).map_err(|_| Error::Integrity)?;
        if file.read(&mut [0]).map_err(|_| Error::Integrity)? != 0 {
            return Err(Error::Integrity);
        }
        if files.insert(name, bytes).is_some() {
            return Err(Error::Zip);
        }
    }
    Ok(files)
}

fn text(v: &Value, max: usize) -> Option<String> {
    Some(v.as_str()?.chars().take(max).collect::<String>()).filter(|s| !s.is_empty())
}

fn metadata(v: &Value, tag_limit: usize) -> Option<Item> {
    let s = &v["source"];
    let source_url = s["url"].as_str().and_then(normalize);
    let url = v["url"]
        .as_str()
        .and_then(normalize)
        .or_else(|| source_url.clone())?;
    let kind = match v["kind"].as_str() {
        Some(k @ ("gif" | "image" | "video" | "audio" | "sticker" | "link")) => k,
        _ => "image",
    };
    let mut seen = HashSet::new();
    let tags = v["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|tag| {
            tag.trim()
                .chars()
                .take(super::MAX_TAG_CHARS)
                .collect::<String>()
        })
        .filter(|tag| !tag.is_empty() && seen.insert(tag.clone()))
        .take(tag_limit.min(super::MAX_TAGS))
        .collect();
    Some(Item {
        id: text(&v["id"], 32),
        kind: kind.into(),
        url,
        name: text(&v["name"], 100).unwrap_or_default().trim().to_owned(),
        tags,
        alt_text: text(&v["alt_text"], 2048),
        favorited_at: text(&v["favorited_at"], 64)
            .filter(|t| OffsetDateTime::parse(t, &Rfc3339).is_ok()),
        width: v["width"].as_u64(),
        height: v["height"].as_u64(),
        duration: v["duration"].as_f64().filter(|d| *d >= 0.0),
        content_type: text(&v["content_type"], 128),
        source: Source {
            url: source_url,
            channel_id: text(&s["channel_id"], 32),
            message_id: text(&s["message_id"], 32),
            attachment_id: text(&s["attachment_id"], 32),
            embed_index: s["embed_index"].as_u64(),
            provider: text(&s["provider"], 32),
            slug: text(&s["slug"], 300),
        },
        restore: None,
    })
}

/// The caller supplies the active account's tag limit. The returned items are untrusted
/// review candidates, never authorization to create or restore a server item.
pub fn parse(data: &[u8], tag_limit: usize) -> Result<Review, Error> {
    let mut files = entries(data)?;
    let manifest: Value = serde_json::from_slice(&files.remove(MANIFEST).ok_or(Error::Manifest)?)
        .map_err(|_| Error::Manifest)?;
    if manifest["format"] != "fluxer-favorites" || manifest["version"].as_u64() != Some(1) {
        return Err(Error::Manifest);
    }
    let rows = manifest["items"].as_array().ok_or(Error::Manifest)?;
    if rows.len() > MAX_ITEMS {
        return Err(Error::Limit);
    }
    let mut items = Vec::new();
    let mut used = HashSet::new();
    for v in rows {
        let Some(mut item) = metadata(v, tag_limit) else {
            continue;
        };
        if !v["file"].is_null() {
            let Some(path) = v["file"].as_str() else {
                continue;
            };
            if !valid_path(path) || !used.insert(path) {
                return Err(Error::Zip);
            }
            // A missing copy is valid. The exporter can still report remote size/hash.
            if let Some(bytes) = files.remove(path) {
                if !v["size"].is_null() && v["size"].as_u64() != Some(bytes.len() as u64) {
                    return Err(Error::Integrity);
                }
                if !v["sha256"].is_null() {
                    let hash = v["sha256"].as_str().ok_or(Error::Integrity)?;
                    let actual: String = Sha256::digest(&bytes)
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect();
                    if !actual.eq_ignore_ascii_case(hash) {
                        return Err(Error::Integrity);
                    }
                }
                if item.kind != "link" {
                    item.restore = Some(File {
                        name: path.rsplit('/').next().ok_or(Error::Zip)?.to_owned(),
                        bytes: std::sync::Arc::new(bytes),
                    });
                }
            }
        }
        items.push(item);
    }
    Ok(Review {
        skipped: rows.len() - items.len(),
        items,
    })
}

#[cfg(test)]
mod tests {
    use super::super::{
        Action, ArchiveReview, ArchiveTicket, EffectId, Effects, Library, Reply, Request,
    };
    use super::*;
    use crate::effect::{ApiRequest, Effect};
    use serde_json::json;
    use std::io::Write;
    use std::sync::Arc;
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    const PATH: &str = "files/images/Cat 123456.png";

    fn server(status: &str) -> fluxer_proto::models::favorites::Item {
        serde_json::from_value(json!({"id":"501","kind":"image","tags":[],"url":"https://source.example/cat","status":status})).unwrap()
    }
    fn confirmed(effects: &mut Effects<'_>) -> (Library, ArchiveTicket) {
        confirmed_item(effects, item())
    }

    fn confirmed_item(effects: &mut Effects<'_>, row: Value) -> (Library, ArchiveTicket) {
        let mut library = Library::default();
        let view = EffectId(9);
        library.view = Some(view);
        library.ready = true;
        let ticket = ArchiveTicket::default();
        let mut duplicate = row.clone();
        duplicate["file"] = Value::Null;
        let bytes = archive(
            json!([row, duplicate]),
            &[(PATH, b"abc")],
            CompressionMethod::Stored,
        );
        let review = ArchiveReview(Arc::new(parse(&bytes, 3).unwrap()));
        library.act(&Action::BeginArchive(view, ticket.clone()), effects);
        library.act(
            &Action::ArchivePicked(view, ticket.clone(), Ok(Some(review))),
            effects,
        );
        let now = OffsetDateTime::parse("2027-01-01T00:00:00Z", &Rfc3339).unwrap();
        let confirm = |library: &mut Library, v, t: &ArchiveTicket, e: &mut Effects<'_>| {
            library.confirm_archive(v, t, now, 100, e)
        };
        confirm(&mut library, view, &ArchiveTicket::default(), effects);
        confirm(&mut library, EffectId(10), &ticket, effects);
        assert!(library.archive_selection().is_some());
        confirm(&mut library, view, &ticket, effects);
        confirm(&mut library, view, &ticket, effects);
        assert!(library.archive_selection().is_none());
        assert_eq!(library.total, 2);
        assert_eq!(library.skipped, 1);
        (library, ticket)
    }

    fn request(effect: &Effect) -> &Request {
        match effect {
            Effect::Api {
                req: ApiRequest::Favorites(req),
                ..
            } => req.as_ref(),
            _ => panic!("expected a Favorites request"),
        }
    }

    #[test]
    fn confirmed_metadata_excludes_archive_ids_and_file_bytes() {
        let mut next = 1;
        let mut effects = Effects::new(&mut next);
        let _ = confirmed(&mut effects);
        let sent = effects.finish();
        assert_eq!(sent.len(), 1);
        let Request::ArchiveCreate(body) = request(&sent[0]) else {
            panic!("expected an archive create");
        };
        assert_eq!(
            body,
            &json!({
                "source":{"type":"url","url":"https://source.example/cat"},
                "name":"Cat", "tags":["cat","play","extra"], "alt_text":"A sleeping cat",
                "favorited_at":"2026-12-25T12:00:00.000Z",
                "preview":{"width":32,"height":16,"content_type":"image/png"}
            })
        );
    }

    #[test]
    fn only_created_unavailable_restores_and_cancel_invalidates_the_reply() {
        for created in [false, true] {
            let mut next = 1;
            let mut effects = Effects::new(&mut next);
            let (mut library, ticket) = confirmed(&mut effects);
            let reply = Reply::ArchiveCreated(server("unavailable"), created);
            library.reply(EffectId(99), &reply, &mut effects);
            library.reply(EffectId(1), &reply, &mut effects);
            let sent = effects.finish();
            assert!(matches!(request(&sent[0]), Request::ArchiveCreate(_)));
            if !created {
                assert_eq!(sent.len(), 1);
                assert_eq!(library.skipped, 2);
                assert!(!library.busy());
                continue;
            }
            assert_eq!(sent.len(), 2);
            let Request::ArchiveRestore { id, bytes, .. } = request(&sent[1]) else {
                panic!("expected restore for a new unavailable item");
            };
            assert_eq!(*id, server("unavailable").id);
            assert_eq!(bytes.as_slice(), b"abc");
            let mut effects = Effects::new(&mut next);
            library.act(&Action::CancelArchive(ticket), &mut effects);
            library.reply(
                EffectId(2),
                &Reply::ArchiveRestored(server("available"), true),
                &mut effects,
            );
            assert_eq!(library.saved, 1);
            assert_eq!(library.archive_processed(), library.total);
            assert_eq!(library.archive_outcomes.as_ref().unwrap().restored, 0);
            assert!(!library.has_archive());
            assert!(effects.finish().is_empty());
        }
    }

    #[test]
    fn file_outcomes_never_recount_a_created_favorite() {
        for outcome in ["restored", "unchanged", "failed", "removed"] {
            let mut next = 1;
            let mut effects = Effects::new(&mut next);
            let (mut library, _) = confirmed(&mut effects);
            let created = Reply::ArchiveCreated(server("unavailable"), true);
            library.reply(EffectId(1), &created, &mut effects);
            assert_eq!(library.saved, 1);
            assert_eq!(library.staged(), 0);
            assert!(library.busy());
            if outcome == "removed" {
                library.remove(super::super::Target::Items(vec![server("unavailable").id]));
            }
            if outcome == "failed" {
                let error = crate::CoreError::Http {
                    status: 413,
                    code: None,
                    message: String::new(),
                };
                library.fail(EffectId(2), &error, &mut effects);
            } else {
                let reply = Reply::ArchiveRestored(server("available"), outcome != "unchanged");
                library.reply(EffectId(2), &reply, &mut effects);
            }
            let counts = library.archive_outcomes.as_ref().unwrap();
            assert_eq!(counts.restored, usize::from(outcome == "restored"));
            assert_eq!(counts.unchanged, usize::from(outcome == "unchanged"));
            assert_eq!(counts.restore_failed, usize::from(outcome == "failed"));
            assert_eq!(counts.removed, usize::from(outcome == "removed"));
            assert_eq!((library.saved, library.failed, library.skipped), (1, 0, 1));
            assert_eq!(library.archive_processed(), library.total);
            assert!(!library.busy());
        }
    }

    #[test]
    fn cancelling_resolution_does_not_skip_an_already_added_favorite() {
        let mut next = 1;
        let mut effects = Effects::new(&mut next);
        let (mut library, ticket) = confirmed(&mut effects);
        library.reply(
            EffectId(1),
            &Reply::ArchiveCreated(server("resolving"), true),
            &mut effects,
        );
        library.act(&Action::CancelArchive(ticket), &mut effects);
        library.archive_timer(crate::TimerId(2), &mut effects);
        assert_eq!(library.saved, 1);
        assert_eq!(library.archive_processed(), library.total);
        assert!(!library.busy());
        assert_eq!(effects.finish().len(), 2);
    }

    #[test]
    fn raw_restore_uses_a_valid_header_even_without_a_mime_type() {
        for (value, expected) in [
            (Value::Null, "application/octet-stream"),
            (json!("image/png\r\ninvalid"), "application/octet-stream"),
            (json!("not-a-type"), "application/octet-stream"),
            (json!(" image/png "), "image/png"),
        ] {
            let mut row = item();
            row["content_type"] = value;
            let mut next = 1;
            let mut effects = Effects::new(&mut next);
            let (mut library, _) = confirmed_item(&mut effects, row);
            library.reply(
                EffectId(1),
                &Reply::ArchiveCreated(server("unavailable"), true),
                &mut effects,
            );
            let sent = effects.finish();
            let Request::ArchiveRestore { mime, .. } = request(&sent[1]) else {
                panic!("expected file restore");
            };
            assert_eq!(mime, expected);
        }
    }

    #[test]
    fn oldest_first_keeps_equal_and_unusable_dates_stable() {
        let times = [
            None,
            Some("2026-04-02T00:00:00Z"),
            Some("2030-01-01T00:00:00Z"),
            Some("2025-01-01T00:00:00Z"),
            Some("2025-01-01T01:00:00+01:00"),
            Some("bad"),
        ];
        let rows: Vec<_> = times
            .iter()
            .enumerate()
            .map(|(i, at)| json!({"url":format!("https://example.org/{i}"), "favorited_at":at}))
            .collect();
        let data = archive(json!(rows), &[], CompressionMethod::Stored);
        let review = ArchiveReview(Arc::new(parse(&data, 3).unwrap()));
        let view = EffectId(99);
        let ticket = ArchiveTicket::default();
        let mut library = Library::default();
        library.ready = true;
        library.view = Some(view);
        let mut next = 1;
        let mut effects = Effects::new(&mut next);
        library.act(&Action::BeginArchive(view, ticket.clone()), &mut effects);
        library.act(
            &Action::ArchivePicked(view, ticket.clone(), Ok(Some(review))),
            &mut effects,
        );
        let now = OffsetDateTime::parse("2027-01-01T00:00:00Z", &Rfc3339).unwrap();
        library.confirm_archive(view, &ticket, now, 100, &mut effects);
        let mut sent = effects.finish();
        for (i, row) in [3, 4, 1, 0, 2, 5].into_iter().enumerate() {
            assert_eq!(sent.len(), 1);
            let Request::ArchiveCreate(body) = request(&sent[0]) else {
                panic!("expected create")
            };
            assert_eq!(body["source"]["url"], format!("https://example.org/{row}"));
            let mut effects = Effects::new(&mut next);
            library.reply(
                EffectId(i as u64 + 1),
                &Reply::ArchiveCreated(server("available"), false),
                &mut effects,
            );
            sent = effects.finish();
        }
        assert!(sent.is_empty());
        assert_eq!(library.archive_processed(), library.total);
    }

    #[test]
    fn skips_loaded_urls_and_creates_serially_until_cancelled() {
        let mut library = Library::default();
        let view = EffectId(4);
        library.ready = true;
        library.view = Some(view);
        library.items = Arc::new(vec![server("available")]);
        let urls = [
            "https://Source.example/cat",
            "https://a.example/",
            "https://b.example/",
            "https://c.example/",
        ];
        let rows: Vec<_> = urls
            .iter()
            .map(|url| json!({"url":url,"kind":"image","file":null}))
            .collect();
        let data = archive(json!(rows), &[], CompressionMethod::Stored);
        let review = ArchiveReview(Arc::new(parse(&data, 3).unwrap()));
        let ticket = ArchiveTicket::default();
        let mut next = 1;
        let mut effects = Effects::new(&mut next);
        library.act(&Action::BeginArchive(view, ticket.clone()), &mut effects);
        library.act(
            &Action::ArchivePicked(view, ticket.clone(), Ok(Some(review))),
            &mut effects,
        );
        library.confirm_archive(view, &ticket, OffsetDateTime::UNIX_EPOCH, 100, &mut effects);
        assert_eq!(library.skipped, 1);
        assert_eq!(library.staged(), 3);
        assert_eq!(effects.finish().len(), 1);
        let mut effects = Effects::new(&mut next);
        let existing = Reply::ArchiveCreated(server("unavailable"), false);
        library.reply(EffectId(1), &existing, &mut effects);
        assert_eq!(effects.finish().len(), 1);
        assert_eq!(library.staged(), 2);
        let mut effects = Effects::new(&mut next);
        library.leave_archive();
        library.reply(EffectId(2), &existing, &mut effects);
        assert!(!library.busy());
        assert!(effects.finish().is_empty());
    }

    #[test]
    fn resolving_checks_local_status_at_most_four_times() {
        for updated in [false, true] {
            let mut next = 1;
            let mut effects = Effects::new(&mut next);
            let (mut library, _) = confirmed(&mut effects);
            library.reply(
                EffectId(1),
                &Reply::ArchiveCreated(server("resolving"), true),
                &mut effects,
            );
            let mut sent = effects.finish();
            for round in 1..=4 {
                let Some(Effect::Schedule { id, after }) = sent.last() else {
                    panic!("missing poll")
                };
                assert_eq!(*after, std::time::Duration::from_millis(1500));
                let mut effects = Effects::new(&mut next);
                if updated && round == 2 {
                    library.put(&server("unavailable"), false);
                }
                library.archive_timer(*id, &mut effects);
                library.archive_timer(*id, &mut effects);
                sent = effects.finish();
                if updated && round == 2 {
                    assert_eq!(sent.len(), 1);
                    assert!(matches!(request(&sent[0]), Request::ArchiveRestore { .. }));
                    break;
                }
                if round < 4 {
                    assert_eq!(sent.len(), 1);
                }
            }
            if !updated {
                assert!(sent.is_empty());
                assert!(!library.busy());
            }
        }
    }

    fn item() -> Value {
        json!({
            "id":"123456", "kind":"image", "name":" Cat ", "tags":[" cat ","cat",3,"play","extra"],
            "alt_text":"A sleeping cat", "file":PATH, "size":3,
            "sha256":"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            "width":32,"height":16,"duration":null,"content_type":"image/png",
            "url":"https://cdn.example/image", "send_as":"file", "favorited_at":"2026-12-25T12:00:00.000Z",
            "source":{"url":"https://Source.example/cat","provider":"example","slug":"cat",
                "channel_id":"12","message_id":"34","attachment_id":"56","embed_index":0}
        })
    }

    fn archive(rows: Value, files: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
        let manifest = json!({"format":"fluxer-favorites","version":1,"exported_at":"2026-12-26T13:00:00Z","items":rows});
        pack(manifest, files, method)
    }

    fn pack(manifest: Value, files: &[(&str, &[u8])], method: CompressionMethod) -> Vec<u8> {
        let mut zip = ZipWriter::new_stream(Vec::new());
        let options = SimpleFileOptions::default().compression_method(method);
        for &(path, bytes) in files {
            zip.start_file(path, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.start_file(MANIFEST, options).unwrap();
        zip.write_all(manifest.to_string().as_bytes()).unwrap();
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn requires_v1_and_rejects_unsafe_references_even_when_missing() {
        for manifest in [
            json!({"format":"other","version":1,"items":[]}),
            json!({"format":"fluxer-favorites","version":2,"items":[]}),
            json!({"format":"fluxer-favorites","version":1,"items":{}}),
        ] {
            let data = pack(manifest, &[], CompressionMethod::Stored);
            assert_eq!(parse(&data, 2).err(), Some(Error::Manifest));
        }
        let mut row = item();
        row["file"] = json!("files/../outside");
        let data = archive(json!([row]), &[], CompressionMethod::Stored);
        assert_eq!(parse(&data, 2).err(), Some(Error::Zip));
    }

    #[test]
    fn review_is_one_shot_shared_and_never_creates_an_effect() {
        let view = EffectId(17);
        let mut library = Library::default();
        library.ready = true;
        library.view = Some(view);
        let mut next = 1;
        let mut effects = Effects::new(&mut next);
        let ticket = ArchiveTicket::default();
        let other = ArchiveTicket::default();
        let bytes = archive(
            json!([item()]),
            &[(PATH, b"abc")],
            CompressionMethod::Stored,
        );
        let shared = Arc::new(parse(&bytes, 3).unwrap());
        let picked = |view, ticket| {
            Action::ArchivePicked(view, ticket, Ok(Some(ArchiveReview(Arc::clone(&shared)))))
        };
        library.act(&Action::BeginArchive(view, ticket.clone()), &mut effects);
        library.act(&picked(view, other.clone()), &mut effects);
        library.act(&picked(EffectId(16), ticket.clone()), &mut effects);
        assert!(library.archive_selection().unwrap().1.is_none());
        let action = picked(view, ticket.clone());
        assert_eq!(format!("{action:?}"), "Action(..)");
        library.act(&action, &mut effects);
        library.act(
            &Action::ArchivePicked(view, ticket.clone(), Ok(None)),
            &mut effects,
        );
        library.act(&Action::CancelArchive(other), &mut effects);
        library.act(&Action::Import, &mut effects);
        library.act(
            &Action::Links(view, "https://example.org/".into()),
            &mut effects,
        );
        assert_eq!(library.staged(), 0);
        assert!(std::ptr::eq(
            library.clone().archive_selection().unwrap().1.unwrap(),
            shared.as_ref()
        ));
        library.act(&Action::CancelArchive(ticket), &mut effects);
        library.act(&action, &mut effects);
        assert!(library.archive_selection().is_none());
        assert!(effects.finish().is_empty());
    }

    #[test]
    fn failed_or_cancelled_picker_releases_only_its_own_slot() {
        let view = EffectId(23);
        let mut library = Library::default();
        library.view = Some(view);
        let mut next = 1;
        let mut effects = Effects::new(&mut next);
        let ticket = ArchiveTicket::default();
        let begin = Action::BeginArchive(view, ticket.clone());
        library.act(&begin, &mut effects);
        assert!(library.archive_selection().is_none());
        library.ready = true;
        library.messages = true;
        library.act(&begin, &mut effects);
        assert!(library.archive_selection().is_none());
        library.messages = false;
        library.act(&begin, &mut effects);
        library.act(&Action::CancelArchive(ticket.clone()), &mut effects);
        let fresh = ArchiveTicket::default();
        library.act(&Action::BeginArchive(view, fresh.clone()), &mut effects);
        library.act(&Action::ArchivePicked(view, ticket, Ok(None)), &mut effects);
        assert_eq!(library.archive_selection().unwrap().0, &fresh);
        library.act(
            &Action::ArchivePicked(view, fresh, Err("Invalid ZIP")),
            &mut effects,
        );
        assert!(library.can_pick_archive(view));
        assert_eq!(library.notice, "Invalid ZIP");
        assert!(effects.finish().is_empty());
    }

    #[test]
    fn canonical_export_keeps_review_metadata_and_restore_bytes() {
        for method in [CompressionMethod::Stored, CompressionMethod::Deflated] {
            let data = archive(json!([item()]), &[(PATH, b"abc")], method);
            let result = parse(&data, 2).unwrap();
            let row = &result.items[0];
            assert_eq!(row.import_url(), "https://source.example/cat");
            assert_eq!(row.url, "https://cdn.example/image");
            assert_eq!(row.source.message_id.as_deref(), Some("34"));
            assert_eq!(row.source.slug.as_deref(), Some("cat"));
            assert_eq!(row.source.embed_index, Some(0));
            assert_eq!(row.tags, ["cat", "play"]);
            assert_eq!(row.name, "Cat");
            assert_eq!(row.alt_text.as_deref(), Some("A sleeping cat"));
            assert_eq!(
                row.favorited_at.as_deref(),
                Some("2026-12-25T12:00:00.000Z")
            );
            let file = row.restore.as_ref().unwrap();
            assert_eq!(file.name, "Cat 123456.png");
            assert_eq!(file.bytes.as_slice(), b"abc");
        }
    }

    #[test]
    fn missing_copy_and_link_preview_are_url_only() {
        let mut absent = item();
        absent["file"] = json!("files/images/Missing.png");
        absent["source"]["url"] = json!("file:///local");
        let mut link = item();
        link["kind"] = json!("link");
        let mut remote = item();
        remote["file"] = Value::Null;
        remote["url"] = Value::Null;
        let data = archive(
            json!([absent,remote,link,null,{"url":"https://u:p@example.com"}]),
            &[(PATH, b"abc")],
            CompressionMethod::Stored,
        );
        let review = parse(&data, 0).unwrap();
        assert_eq!(review.skipped, 2);
        assert_eq!(review.items.len(), 3);
        assert_eq!(review.items[0].import_url(), "https://cdn.example/image");
        assert!(
            review
                .items
                .iter()
                .all(|v| v.restore.is_none() && v.tags.is_empty())
        );
    }

    #[test]
    fn rejects_corrupt_bytes_and_false_metadata() {
        for (key, value) in [("sha256", json!("0".repeat(64))), ("size", json!(4))] {
            let mut row = item();
            row[key] = value;
            let data = archive(json!([row]), &[(PATH, b"abc")], CompressionMethod::Stored);
            assert_eq!(parse(&data, 2).err(), Some(Error::Integrity));
        }
        let mut data = archive(json!([]), &[(PATH, b"abc")], CompressionMethod::Stored);
        let at = data.windows(3).position(|w| w == b"abc").unwrap();
        data[at] ^= 1;
        assert!(parse(&data, 2).is_err());
    }

    #[test]
    fn rejects_duplicate_encrypted_and_unsafe_entries() {
        for path in [
            "../a",
            "files/../a",
            "files/C:/a",
            r"files\a",
            "/files/a",
            "files//a",
        ] {
            assert!(!valid_path(path));
        }
        let mut duplicate = archive(
            json!([]),
            &[("files/a", b"a"), ("files/b", b"b")],
            CompressionMethod::Stored,
        );
        while let Some(i) = duplicate.windows(7).position(|w| w == b"files/b") {
            duplicate[i + 6] = b'a';
        }
        assert_eq!(parse(&duplicate, 2).err(), Some(Error::Zip));
        let mut encrypted = archive(json!([]), &[], CompressionMethod::Stored);
        let central = encrypted
            .windows(4)
            .position(|w| w == b"PK\x01\x02")
            .unwrap();
        encrypted[6] |= 1;
        encrypted[central + 8] |= 1;
        assert_eq!(parse(&encrypted, 2).err(), Some(Error::Zip));
    }

    #[test]
    fn limits_count_and_aggregate_inflated_size() {
        let data = archive(
            json!(vec![Value::Null; MAX_ITEMS + 1]),
            &[],
            CompressionMethod::Stored,
        );
        assert_eq!(parse(&data, 2).err(), Some(Error::Limit));
        let half = vec![0; FILE_BUDGET / 2];
        let data = archive(
            json!([]),
            &[("files/a", &half), ("files/b", &half)],
            CompressionMethod::Deflated,
        );
        assert_eq!(parse(&data, 2).err(), Some(Error::Limit));
    }
}

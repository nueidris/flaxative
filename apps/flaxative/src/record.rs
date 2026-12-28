//! `--record <dir>`: a tee of the session's gateway frames and REST exchanges into files, for
//! turning a real session into fixtures (Foundation spec §3.5).
//!
//! Two JSON-lines files are written, one object per line:
//!
//! - `gateway.jsonl`: `{"at_ms", "dir": "recv" | "send", "frame": {op, d, s, t}}`
//! - `rest.jsonl`: `{"at_ms", "method", "path", "query", "status", "request", "response"}`
//!
//! `at_ms` is the time since recording started. Before anything is written, the value of
//! every JSON member (and URL query parameter) whose name marks a secret is replaced by
//! [`REDACTED`]: see [`is_secret_key`]; the signature of a signed attachment URL (its query,
//! see [`unsigned_attachment_url`]) is replaced the same way, wherever the URL appears, and so
//! is the content of a `data:` URI ([`without_data`]: a community's icon or banner), and every
//! member of a presence's `activities` entries but `type` and `started_at` (the games people
//! play, Game activity spec §9.4: `without_games`), and the id and hash of a member's own
//! name banner (a nameplate with `personal: true`, and `personal_nameplate_id` in a body). Upload and presigned URLs never reach
//! the recording: those exchanges are not shown to it (and `upload_url` is a secret key
//! besides). Headers are not recorded at all, so the
//! `Authorization` value and the identity check's token (`X-Fluxer-Sudo-Mode-JWT`, both ways)
//! never reach a file. Bodies that are not JSON are recorded by
//! size only. What this cannot catch is a secret someone typed into a message; read a
//! recording before committing it as a fixture.

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use fluxer_proto::Envelope;
use serde_json::{Value, json};
use url::Url;

/// What a secret's value is replaced with.
pub const REDACTED: &str = "<redacted>";

/// File of the gateway frames, in the record directory.
pub const GATEWAY_FILE: &str = "gateway.jsonl";
/// File of the REST exchanges, in the record directory.
pub const REST_FILE: &str = "rest.jsonl";

/// Member names whose values are secrets or personal data, compared case-insensitively.
const SECRET_KEYS: [&str; 22] = [
    "authorization",
    // A recovery kit's key (#1350; the Settings kit's answer too), the authenticator's
    // secret, backup codes, a data export's download link, a session's id hash.
    "recovery_key",
    "secret",
    "backup_codes",
    "download_url",
    "auth_session_id_hash",
    // Personal data of the registration form (#1349).
    "date_of_birth",
    "token",
    "e2ee_key",
    "email",
    // What an account signs in with: often its address.
    "login",
    "password",
    "new_password",
    "mfa_code",
    "phone",
    "ticket",
    "upload_url",
    "thumbnail",
    // The member's own banner a wear request names (personal name banners, lesson b): it
    // pairs the account with a picture anyone can load.
    "personal_nameplate_id",
    // A browser sign-in's poll secret and grant (#1534; its `token` is covered above).
    "poll_secret",
    "grant",
    // What lets a known device skip the mailed code (its `ticket` and `email` are above).
    "device_proof",
];

/// Whether the value under `key` is replaced: one of the names above (credentials, the
/// login, e-mail address and phone number of the account, MFA tickets, the identity check's
/// password and authenticator code, the end-to-end key of a voice channel, a stream
/// preview's presigned upload URL and its inline JPEG) or anything ending in `_token`. `code` is not among them: it is also the member the API's error bodies name
/// the error with, and a TOTP code is worthless half a minute later.
#[must_use]
pub fn is_secret_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    SECRET_KEYS.contains(&key.as_str()) || key.ends_with("_token")
}

/// Path prefixes whose last segment is a secret: `GET /auth/reset/{token}` (#1350).
const SECRET_PATH_TAILS: [&str; 1] = ["/auth/reset/"];

/// The prefix of the browser sign-in routes whose next segment is the hand-off's code
/// (`/auth/handoff/{code}`, `/auth/handoff/{code}/status`; #1534). `initiate` and `complete`
/// are route names, not codes.
const HANDOFF_PREFIX: &str = "/auth/handoff/";

/// `url`'s path with a secret last segment replaced ([`SECRET_PATH_TAILS`]), and a browser
/// sign-in's code ([`HANDOFF_PREFIX`]).
fn redacted_path(url: &Url) -> String {
    let path = url.path();
    if let Some(start) = path.find(HANDOFF_PREFIX) {
        let rest = &path[start + HANDOFF_PREFIX.len()..];
        let (segment, tail) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        if !segment.is_empty() && segment != "initiate" && segment != "complete" {
            return format!("{}{REDACTED}{tail}", &path[..start + HANDOFF_PREFIX.len()]);
        }
    }
    for tail in SECRET_PATH_TAILS {
        if let Some(start) = path.find(tail) {
            let segment = &path[start + tail.len()..];
            if !segment.is_empty() && !segment.contains('/') {
                return format!("{}{REDACTED}", &path[..start + tail.len()]);
            }
        }
    }
    path.to_owned()
}

/// [`redact`] for a request body, which also loses every `code` member: a request's `code`
/// is an authenticator or backup code (an answer's is the API's error code, kept).
pub fn redact_request(value: &mut Value) {
    redact(value);
    redact_member("code", value);
}

/// Path tails of the identifier-first sign-in's routes (official fluxer #4950).
const SIGN_IN_PATH_TAILS: [&str; 3] = [
    "/auth/identify",
    "/auth/email-code/send",
    "/auth/email-code/verify",
];

/// [`redact`] for a refusal of the [`SIGN_IN_PATH_TAILS`] routes, which also loses its
/// messages: they can repeat the login or the code that was refused.
fn redact_sign_in_refusal(value: &mut Value) {
    redact(value);
    redact_member("message", value);
}

/// Replaces the members called `name` in `value`, at any depth.
fn redact_member(name: &str, value: &mut Value) {
    match value {
        Value::Object(members) => {
            for (key, member) in members.iter_mut() {
                if key.eq_ignore_ascii_case(name) && !member.is_null() {
                    *member = Value::String(REDACTED.to_owned());
                } else {
                    redact_member(name, member);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact_member(name, item);
            }
        }
        _ => {}
    }
}

/// Replaces every secret value in `value`, at any depth. `null` stays `null` (there is
/// nothing to hide, and the shape of the data is what a fixture is for).
pub fn redact(value: &mut Value) {
    match value {
        Value::Object(members) => {
            // A member's own banner (`{id, asset, personal: true}`): its id and hash build its
            // URL and pair it with the member, so neither is kept (personal name banners,
            // lesson b). A community or instance banner's are kept.
            let personal = members.get(PERSONAL) == Some(&Value::Bool(true));
            for (key, member) in members.iter_mut() {
                if personal && PERSONAL_SECRETS.contains(&key.as_str()) && !member.is_null() {
                    *member = Value::String(REDACTED.to_owned());
                } else if is_secret_key(key) {
                    if !member.is_null() {
                        *member = Value::String(REDACTED.to_owned());
                    }
                } else if key.eq_ignore_ascii_case(ACTIVITIES) {
                    without_games(member);
                } else {
                    redact(member);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact),
        Value::String(text) => {
            if let Some(unsigned) = unsigned_attachment_url(text) {
                *text = unsigned;
            } else if let Some(stripped) = without_data(text) {
                *text = stripped;
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// The member that marks a banner reference as a member's own.
const PERSONAL: &str = "personal";

/// The members of a member's own banner reference that are replaced.
const PERSONAL_SECRETS: [&str; 2] = ["id", "asset"];

/// The member of a presence (Identify's, op 3, `READY`, `PRESENCE_UPDATE`, member-list
/// rows) that names the games people play (Game activity spec §9.4, #1151).
const ACTIVITIES: &str = "activities";

/// The members of an activity that are kept as they are: its kind and its start, which name
/// nothing.
const ACTIVITY_KEPT: [&str; 2] = ["type", "started_at"];

/// Strikes out every member of each activity in `activities` but its kind and start: the
/// game's name, and whatever text or object a newer server adds. The shape stays (an empty
/// list, `null`, how many entries), which is what a fixture is for.
fn without_games(activities: &mut Value) {
    let Value::Array(entries) = activities else {
        redact(activities);
        return;
    };
    for entry in entries {
        match entry {
            Value::Object(members) => {
                for (key, member) in members.iter_mut() {
                    if !ACTIVITY_KEPT.contains(&key.as_str()) && !member.is_null() {
                        *member = Value::String(REDACTED.to_owned());
                    }
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
            other => *other = Value::String(REDACTED.to_owned()),
        }
    }
}

/// `text` with its content replaced by [`REDACTED`] when it is a `data:` URI (a community's
/// icon or banner as it is sent): file content has no place in a recording. `None` for
/// anything else.
#[must_use]
pub fn without_data(text: &str) -> Option<String> {
    let rest = text.strip_prefix("data:")?;
    let (kind, _) = rest.split_once(',')?;
    Some(format!("data:{kind},{REDACTED}"))
}

/// The signature fields of an attachment URL (`ex`, `is`, `hm`, `uc`:
/// `fork:fluxer_app/src/features/messaging/utils/AttachmentCdnUrl.ts:111-114`).
const SIGNATURE_FIELDS: [&str; 4] = ["ex", "is", "hm", "uc"];

/// `text` with its query replaced by [`REDACTED`] when it is a signed attachment URL (an
/// `/attachments/` path with one of the [`SIGNATURE_FIELDS`] in its query); `None` for
/// anything else. A signed URL lets anyone fetch the file until it expires.
#[must_use]
pub fn unsigned_attachment_url(text: &str) -> Option<String> {
    if !text.contains("/attachments/") {
        return None;
    }
    let (base, rest) = text.split_once('?')?;
    let query = rest.split('#').next().unwrap_or_default();
    let signed = query.split('&').any(|pair| {
        let name = pair.split('=').next().unwrap_or_default();
        SIGNATURE_FIELDS.contains(&name)
    });
    signed.then(|| format!("{base}?{REDACTED}"))
}

/// Writes a session's traffic into a directory. Shared by the REST client's observer and the
/// gateway connection's frame tap; each call writes one complete line.
#[derive(Debug)]
pub struct Recorder {
    started: Instant,
    gateway: Mutex<File>,
    rest: Mutex<File>,
}

impl Recorder {
    /// Creates `dir` if needed and starts both files afresh.
    ///
    /// # Errors
    ///
    /// The directory or the files cannot be created.
    pub fn create(dir: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self {
            started: Instant::now(),
            gateway: Mutex::new(File::create(dir.join(GATEWAY_FILE))?),
            rest: Mutex::new(File::create(dir.join(REST_FILE))?),
        })
    }

    /// Records one gateway frame; `sent` is whether the client sent it.
    pub fn gateway_frame(&self, sent: bool, frame: &Envelope) {
        let mut frame = match serde_json::to_value(frame) {
            Ok(frame) => frame,
            Err(error) => {
                tracing::warn!(%error, "cannot record a gateway frame");
                return;
            }
        };
        redact(&mut frame);
        let line = json!({
            "at_ms": self.elapsed_ms(),
            "dir": if sent { "send" } else { "recv" },
            "frame": frame,
        });
        Self::write_line(&self.gateway, &line);
    }

    /// Records one REST exchange that got a response.
    pub fn rest_exchange(
        &self,
        method: &str,
        url: &Url,
        request_body: Option<&[u8]>,
        status: u16,
        response_body: &[u8],
    ) {
        let ok = (200..300).contains(&status);
        let signs_in = SIGN_IN_PATH_TAILS
            .iter()
            .any(|tail| url.path().ends_with(tail));
        let line = json!({
            "at_ms": self.elapsed_ms(),
            "method": method,
            "path": redacted_path(url),
            "query": redacted_query(url),
            "status": status,
            "request": request_body.map_or(Value::Null, |body| body_value_with(body, redact_request)),
            // A browser sign-in's answer names its code (#1534): lost too, as a request's.
            "response": if url.path().contains(HANDOFF_PREFIX) && ok {
                body_value_with(response_body, redact_request)
            } else if signs_in && !ok {
                body_value_with(response_body, redact_sign_in_refusal)
            } else {
                body_value(response_body)
            },
        });
        Self::write_line(&self.rest, &line);
    }

    fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn write_line(file: &Mutex<File>, line: &Value) {
        // A panic while holding the lock leaves at worst a partial line behind; keep going.
        let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
        let mut text = line.to_string();
        text.push('\n');
        if let Err(error) = file.write_all(text.as_bytes()) {
            tracing::warn!(%error, "cannot write to the recording");
        }
    }
}

/// A body as it is recorded: the redacted JSON, `null` when empty, or a placeholder for
/// anything else (its content cannot be searched for secrets).
fn body_value(body: &[u8]) -> Value {
    body_value_with(body, redact)
}

/// [`body_value`] with `redact` as the redaction.
fn body_value_with(body: &[u8], redact: fn(&mut Value)) -> Value {
    if body.is_empty() {
        return Value::Null;
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(mut value) => {
            redact(&mut value);
            value
        }
        Err(_) => json!({ "not_json_bytes": body.len() }),
    }
}

/// The query of `url` as an object, secrets replaced; `null` without a query.
fn redacted_query(url: &Url) -> Value {
    if url.query().is_none() {
        return Value::Null;
    }
    let members = url
        .query_pairs()
        .map(|(key, value)| {
            let value = if is_secret_key(&key) {
                REDACTED.to_owned()
            } else {
                value.into_owned()
            };
            (key.into_owned(), Value::String(value))
        })
        .collect();
    Value::Object(members)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";

    fn lines(path: &Path) -> Vec<Value> {
        std::fs::read_to_string(path)
            .expect("read the recording")
            .lines()
            .map(|line| serde_json::from_str(line).expect("a JSON line"))
            .collect()
    }

    #[test]
    fn redact_replaces_secrets_at_any_depth_and_keeps_the_rest() {
        let mut value = json!({
            "token": TOKEN,
            "user": { "id": "1", "email": "someone@example.org", "phone": null, "username": "u" },
            "sessions": [{ "Authorization": TOKEN, "mfa_token": "abc", "name": "kept" }],
            "password": "hunter2",
            "ticket": "t",
            "content": "the word token in a value is not a key",
        });
        redact(&mut value);
        assert_eq!(
            value,
            json!({
                "token": REDACTED,
                "user": { "id": "1", "email": REDACTED, "phone": null, "username": "u" },
                "sessions": [{ "Authorization": REDACTED, "mfa_token": REDACTED, "name": "kept" }],
                "password": REDACTED,
                "ticket": REDACTED,
                "content": "the word token in a value is not a key",
            })
        );
    }

    #[test]
    fn activity_names_are_redacted_in_every_presence() {
        // Game activity spec §9.4 (#1151): a game is named nowhere on disk. The own op 3 and
        // Identify's presence, and other members' presences (READY, `PRESENCE_UPDATE`,
        // member-list rows), keep the shape and the start but lose every text.
        let mut value = json!({
            "op": 3,
            "d": {
                "status": "online",
                "activities": [{ "type": 0, "name": "Example Quest", "started_at": 1_795_285_800_000_u64 }],
            },
            "presences": [
                { "user": { "id": "2" }, "activities": [{ "type": 0, "name": "Example Racer" }] },
                { "user": { "id": "3" }, "activities": [{ "type": 2, "name": "Example Farm", "details": "level 3", "extra": { "x": 1 } }] },
                { "user": { "id": "4" }, "activities": [] },
                { "user": { "id": "5" }, "activities": null },
            ],
            "name": "a community keeps its name",
        });
        redact(&mut value);
        assert_eq!(
            value,
            json!({
                "op": 3,
                "d": {
                    "status": "online",
                    "activities": [{ "type": 0, "name": REDACTED, "started_at": 1_795_285_800_000_u64 }],
                },
                "presences": [
                    { "user": { "id": "2" }, "activities": [{ "type": 0, "name": REDACTED }] },
                    { "user": { "id": "3" }, "activities": [{ "type": 2, "name": REDACTED, "details": REDACTED, "extra": REDACTED }] },
                    { "user": { "id": "4" }, "activities": [] },
                    { "user": { "id": "5" }, "activities": null },
                ],
                "name": "a community keeps its name",
            })
        );
        assert!(!value.to_string().contains("Example"));
    }

    #[test]
    fn signed_attachment_urls_lose_their_signature() {
        let signed =
            "https://fluxer.forked.io/media/attachments/1/2/a.png?ex=6935b1c0&is=69346040&hm=4f1d";
        let mut value = json!({
            "attachments": [{ "url": signed, "proxy_url": signed, "filename": "a.png" }],
            "unsigned": "https://fluxer.forked.io/media/attachments/1/2/b.png",
            "elsewhere": "https://example.org/page?ex=1",
            "upload_url": "http://127.0.0.1/uploads/abc",
        });
        redact(&mut value);
        let unsigned = format!("https://fluxer.forked.io/media/attachments/1/2/a.png?{REDACTED}");
        assert_eq!(
            value,
            json!({
                "attachments": [{ "url": unsigned, "proxy_url": unsigned, "filename": "a.png" }],
                "unsigned": "https://fluxer.forked.io/media/attachments/1/2/b.png",
                "elsewhere": "https://example.org/page?ex=1",
                "upload_url": REDACTED,
            })
        );
    }

    #[test]
    fn identity_check_answers_and_data_uris_are_redacted() {
        let mut value = json!({
            "password": "hunter2",
            "mfa_method": "totp",
            "mfa_code": "123456",
            "icon": "data:image/png;base64,iVBORw0KGgo=",
            "name": "data: not a URI without a comma",
        });
        redact(&mut value);
        assert_eq!(
            value,
            json!({
                "password": REDACTED,
                "mfa_method": "totp",
                "mfa_code": REDACTED,
                "icon": format!("data:image/png;base64,{REDACTED}"),
                "name": "data: not a URI without a comma",
            })
        );
    }

    /// A member's own banner pairs the account with a picture anyone can build the URL of
    /// (personal name banners, lesson b): its id and hash never reach a recording, in a
    /// member object or in a wear request's body. A community banner's stay.
    #[test]
    fn personal_banner_ids_and_hashes_are_redacted() {
        let mut member = json!({
            "user": {"id": "42"},
            "cosmetics": {
                "nameplate": {"id": "1445000000000000001", "asset": "a_5d41402a", "personal": true},
                "name_font": {"id": "7", "asset": "f00d"},
            },
        });
        redact(&mut member);
        assert_eq!(
            member["cosmetics"]["nameplate"],
            json!({"id": REDACTED, "asset": REDACTED, "personal": true})
        );
        assert_eq!(member["cosmetics"]["name_font"]["id"], "7");
        assert_eq!(member["user"]["id"], "42");

        let mut community =
            json!({"nameplate": {"id": "9", "asset": "5e6f7a8b", "personal": false}});
        redact(&mut community);
        assert_eq!(community["nameplate"]["id"], "9");
        assert_eq!(community["nameplate"]["asset"], "5e6f7a8b");

        let mut wear = json!({"nameplate_id": "9", "personal_nameplate_id": "1445000000000000001"});
        redact_request(&mut wear);
        assert_eq!(
            wear,
            json!({"nameplate_id": "9", "personal_nameplate_id": REDACTED})
        );
        let mut off = json!({"personal_nameplate_id": null});
        redact_request(&mut off);
        assert_eq!(off, json!({"personal_nameplate_id": null}));
    }

    #[test]
    fn stream_preview_upload_urls_and_thumbnails_are_redacted() {
        let mut value = json!({
            "upload_url": "https://uploads.example/stream-previews/abc?sig=1",
            "method": "PUT",
            "thumbnail": "/9j/4AAQ",
            "channel_id": "2",
        });
        redact(&mut value);
        assert_eq!(
            value,
            json!({
                "upload_url": REDACTED,
                "method": "PUT",
                "thumbnail": REDACTED,
                "channel_id": "2",
            })
        );
    }

    #[test]
    fn voice_server_update_loses_its_token_and_e2ee_key() {
        let mut value = json!({
            "t": "VOICE_SERVER_UPDATE",
            "d": {
                "token": "livekit-jwt",
                "endpoint": "wss://voice.example/livekit",
                "connection_id": "c",
                "e2ee_key": "shared-key",
            },
        });
        redact(&mut value);
        assert_eq!(value["d"]["token"], REDACTED);
        assert_eq!(value["d"]["e2ee_key"], REDACTED);
        assert_eq!(value["d"]["endpoint"], "wss://voice.example/livekit");
    }

    #[test]
    fn gateway_frames_are_written_one_per_line_without_the_token() {
        let dir = tempfile::tempdir().expect("temp dir");
        let recorder = Recorder::create(dir.path()).expect("recorder");
        let identify: Envelope = serde_json::from_value(json!({
            "op": 2,
            "d": { "token": TOKEN, "properties": { "os": "linux" }, "flags": 14 },
        }))
        .expect("an IDENTIFY frame");
        let dispatch: Envelope = serde_json::from_value(json!({
            "op": 0, "s": 1, "t": "READY",
            "d": { "session_id": "abc", "user": { "email": "someone@example.org" } },
        }))
        .expect("a dispatch frame");
        recorder.gateway_frame(true, &identify);
        recorder.gateway_frame(false, &dispatch);

        let path = dir.path().join(GATEWAY_FILE);
        assert!(
            !std::fs::read_to_string(&path)
                .expect("read")
                .contains(TOKEN)
        );
        let lines = lines(&path);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["dir"], "send");
        assert_eq!(lines[0]["frame"]["d"]["token"], REDACTED);
        assert_eq!(lines[0]["frame"]["d"]["flags"], 14);
        assert_eq!(lines[1]["dir"], "recv");
        assert_eq!(lines[1]["frame"]["t"], "READY");
        assert_eq!(lines[1]["frame"]["d"]["user"]["email"], REDACTED);
        assert_eq!(lines[1]["frame"]["d"]["session_id"], "abc");
    }

    #[test]
    fn rest_exchanges_are_redacted_in_bodies_and_query() {
        let dir = tempfile::tempdir().expect("temp dir");
        let recorder = Recorder::create(dir.path()).expect("recorder");
        let login = Url::parse("https://fluxer.example/api/v1/auth/login").expect("url");
        recorder.rest_exchange(
            "POST",
            &login,
            Some(br#"{"login":"demo","password":"hunter2"}"#),
            200,
            format!(r#"{{"token":"{TOKEN}","user_id":"1"}}"#).as_bytes(),
        );
        let page = Url::parse(&format!(
            "https://fluxer.example/api/v1/channels/5/messages?limit=50&token={TOKEN}"
        ))
        .expect("url");
        recorder.rest_exchange("GET", &page, None, 502, b"<html>Bad Gateway</html>");
        let typing = Url::parse("https://fluxer.example/api/v1/channels/5/typing").expect("url");
        recorder.rest_exchange("POST", &typing, None, 204, b"");

        let path = dir.path().join(REST_FILE);
        let text = std::fs::read_to_string(&path).expect("read");
        assert!(!text.contains(TOKEN));
        assert!(!text.contains("hunter2"));
        assert!(!text.contains("Bad Gateway"));
        let lines = lines(&path);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0]["path"], "/api/v1/auth/login");
        assert_eq!(lines[0]["query"], Value::Null);
        assert_eq!(lines[0]["request"]["login"], REDACTED);
        assert_eq!(lines[0]["request"]["password"], REDACTED);
        assert_eq!(lines[0]["response"]["token"], REDACTED);
        assert_eq!(lines[0]["response"]["user_id"], "1");
        assert_eq!(lines[1]["query"]["limit"], "50");
        assert_eq!(lines[1]["query"]["token"], REDACTED);
        assert_eq!(lines[1]["status"], 502);
        assert_eq!(lines[1]["response"]["not_json_bytes"], 24);
        assert_eq!(lines[2]["request"], Value::Null);
        assert_eq!(lines[2]["response"], Value::Null);
    }

    /// #1350: the recovery kit's old and new keys, and a reset link's token in the path.
    #[test]
    fn recovery_keys_and_reset_tokens_are_redacted() {
        const RESET: &str = "FixtureResetToken0123456789FixtureResetToken0123456789FixtureRes";
        let dir = tempfile::tempdir().expect("temp dir");
        let recorder = Recorder::create(dir.path()).expect("recorder");
        let recover = Url::parse("https://fluxer.example/api/v1/auth/recover").expect("url");
        recorder.rest_exchange(
            "POST",
            &recover,
            Some(include_bytes!(
                "../../../fixtures/rest/recover_request.json"
            )),
            200,
            include_bytes!("../../../fixtures/rest/recover_ok.json"),
        );
        let check =
            Url::parse(&format!("https://fluxer.example/api/v1/auth/reset/{RESET}")).expect("url");
        recorder.rest_exchange("GET", &check, None, 200, br#"{"valid":true}"#);
        let reset = Url::parse("https://fluxer.example/api/v1/auth/reset").expect("url");
        recorder.rest_exchange(
            "POST",
            &reset,
            Some(include_bytes!("../../../fixtures/rest/reset_request.json")),
            200,
            include_bytes!("../../../fixtures/rest/login_ok.json"),
        );
        let kit = Url::parse("https://fluxer.example/api/v1/users/@me/recovery-kit").expect("url");
        recorder.rest_exchange(
            "POST",
            &kit,
            Some(br#"{"mfa_method":"totp","mfa_code":"123456"}"#),
            200,
            br#"{"recovery_key":"DEVK-EY00-0000-0000-0000-0000-0000-0001","created_at":"2026-11-26T00:00:00Z"}"#,
        );
        let path = dir.path().join(REST_FILE);
        let text = std::fs::read_to_string(&path).expect("read");
        for secret in ["RKQA", "RKQB", RESET, "DEVK", "correct horse"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        let lines = lines(&path);
        assert_eq!(lines[0]["request"]["login"], REDACTED);
        assert_eq!(lines[0]["request"]["recovery_key"], REDACTED);
        assert_eq!(lines[0]["response"]["recovery_key"], REDACTED);
        assert_eq!(
            lines[0]["response"]["recovery_kit_created_at"],
            "2026-11-26T15:04:05.000Z"
        );
        assert_eq!(lines[1]["path"], format!("/api/v1/auth/reset/{REDACTED}"));
        assert_eq!(lines[1]["response"]["valid"], true);
        assert_eq!(lines[2]["path"], "/api/v1/auth/reset");
        assert_eq!(lines[2]["request"]["token"], REDACTED);
        assert_eq!(lines[3]["response"]["recovery_key"], REDACTED);
    }

    /// #1534: a browser sign-in's poll secret (answer and requests), its session token and
    /// its code in the routes' paths; the route names `initiate` and `complete` stay.
    #[test]
    fn browser_sign_in_secrets_are_redacted() {
        const SECRET: &str = "FIXTUREpollSECRETfixturePOLLsecretFIXTUREpo";
        let dir = tempfile::tempdir().expect("temp dir");
        let recorder = Recorder::create(dir.path()).expect("recorder");
        let base = "https://fluxer.example/api/v1/auth/handoff";
        let initiate = Url::parse(&format!("{base}/initiate")).expect("url");
        recorder.rest_exchange(
            "POST",
            &initiate,
            None,
            200,
            include_bytes!("../../../fixtures/rest/handoff_initiate.json"),
        );
        let poll = Url::parse(&format!("{base}/ABCDEFGHJKMN/status")).expect("url");
        recorder.rest_exchange(
            "POST",
            &poll,
            Some(include_bytes!(
                "../../../fixtures/rest/handoff_status_request.json"
            )),
            200,
            include_bytes!("../../../fixtures/rest/handoff_status_completed.json"),
        );
        let cancel = Url::parse(&format!("{base}/ABCDEFGHJKMN")).expect("url");
        recorder.rest_exchange(
            "DELETE",
            &cancel,
            Some(format!(r#"{{"poll_secret":"{SECRET}"}}"#).as_bytes()),
            204,
            b"",
        );
        let path = dir.path().join(REST_FILE);
        let text = std::fs::read_to_string(&path).expect("read");
        // The code as the answer writes it (dashed) and as the path carries it.
        for secret in [SECRET, TOKEN, "ABCDEFGHJKMN", "ABCDEF-GHJKMN"] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        let lines = lines(&path);
        assert_eq!(lines[0]["path"], "/api/v1/auth/handoff/initiate");
        assert_eq!(lines[0]["response"]["poll_secret"], REDACTED);
        assert_eq!(lines[0]["response"]["code"], REDACTED);
        assert_eq!(
            lines[1]["path"],
            format!("/api/v1/auth/handoff/{REDACTED}/status")
        );
        assert_eq!(lines[1]["request"]["poll_secret"], REDACTED);
        assert_eq!(lines[1]["response"]["token"], REDACTED);
        assert_eq!(lines[1]["response"]["status"], "completed");
        assert_eq!(lines[2]["path"], format!("/api/v1/auth/handoff/{REDACTED}"));
    }

    /// Identifier-first sign-in (official fluxer #4950): the login however it is sent, the
    /// ticket, the emailed code and the session, and a refusal that repeats what was typed.
    #[test]
    fn identifier_first_sign_in_secrets_are_redacted() {
        const EMAIL: &str = "ada@example.com";
        let dir = tempfile::tempdir().expect("temp dir");
        let recorder = Recorder::create(dir.path()).expect("recorder");
        let route = |path: &str| {
            Url::parse(&format!("https://fluxer.example/api/v1/auth/{path}")).expect("url")
        };
        recorder.rest_exchange(
            "POST",
            &route("identify"),
            Some(include_bytes!(
                "../../../fixtures/rest/identify_request.json"
            )),
            200,
            include_bytes!("../../../fixtures/rest/identify_existing_code.json"),
        );
        recorder.rest_exchange(
            "POST",
            &route("identify"),
            Some(format!(r#"{{"login":"{EMAIL}"}}"#).as_bytes()),
            400,
            format!(
                r#"{{"code":"INVALID_FORM_BODY","message":"{EMAIL} is odd","errors":[{{"path":"login","message":"not {EMAIL}"}}]}}"#
            )
            .as_bytes(),
        );
        recorder.rest_exchange(
            "POST",
            &route("email-code/send"),
            Some(br#"{"ticket":"fixture-identify-ticket-0002"}"#),
            200,
            include_bytes!("../../../fixtures/rest/email_code_sent.json"),
        );
        recorder.rest_exchange(
            "POST",
            &route("email-code/verify"),
            Some(include_bytes!(
                "../../../fixtures/rest/email_code_verify_request.json"
            )),
            200,
            include_bytes!("../../../fixtures/rest/login_ok.json"),
        );
        let path = dir.path().join(REST_FILE);
        let text = std::fs::read_to_string(&path).expect("read");
        for secret in [EMAIL, "fixture-identify-ticket", "123456", TOKEN] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
        let lines = lines(&path);
        assert_eq!(lines[0]["request"]["email"], REDACTED);
        assert_eq!(lines[0]["response"]["ticket"], REDACTED);
        assert_eq!(lines[0]["response"]["sign_in_method"], "code");
        assert_eq!(lines[1]["request"]["login"], REDACTED);
        assert_eq!(lines[1]["response"]["code"], "INVALID_FORM_BODY");
        assert_eq!(lines[1]["response"]["errors"][0]["path"], "login");
        assert_eq!(lines[2]["response"]["purpose"], "sign_in");
        assert_eq!(lines[3]["request"]["code"], REDACTED);
        assert_eq!(lines[3]["response"]["token"], REDACTED);
    }

    /// The other durable secrets the API carries: the authenticator's secret, backup codes
    /// (in an answer, and as the code a request sends), a data export's download link and a
    /// session's id hash.
    #[test]
    fn authenticator_secrets_backup_codes_and_download_links_are_redacted() {
        let mut answer = json!({
            "backup_codes": [{ "code": "abcd-efgh", "consumed": false }],
            "download_url": "https://cdn.example/export.zip?sig=1",
            "auth_session_id_hash": "HASH",
            "code": "INVALID_FORM_BODY",
        });
        redact(&mut answer);
        assert_eq!(answer["backup_codes"], REDACTED);
        assert_eq!(answer["download_url"], REDACTED);
        assert_eq!(answer["auth_session_id_hash"], REDACTED);
        // An answer's `code` is the API's error code and stays.
        assert_eq!(answer["code"], "INVALID_FORM_BODY");
        let mut request = json!({ "secret": "JBSWY3DPEHPK3PXP", "code": "abcd-efgh" });
        redact_request(&mut request);
        assert_eq!(request, json!({ "secret": REDACTED, "code": REDACTED }));
    }

    /// The recorder cannot fall behind the API: every member that `fluxer-proto` keeps in a
    /// `SecretString` or hides from `Debug` is a secret here, but for the listed exceptions.
    #[test]
    fn every_secret_member_of_the_api_is_redacted() {
        // `code` is redacted in request bodies only (an answer's `code` is the error code);
        // `original` and `refreshed` are attachment URLs, recorded as every message's are,
        // their signature cut (`unsigned_attachment_urls`).
        // `sudo` is the identity check's object, whose members (`password`, `mfa_code`, ...)
        // are redacted by name.
        const EXCEPTIONS: [&str; 4] = ["code", "original", "refreshed", "sudo"];
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates");
        let mut names = std::collections::BTreeSet::new();
        let mut files = Vec::new();
        for dir in ["fluxer-proto/src", "fluxer-api/src"] {
            let mut stack = vec![root.join(dir)];
            while let Some(dir) = stack.pop() {
                for entry in std::fs::read_dir(&dir).expect("a source dir") {
                    let path = entry.expect("an entry").path();
                    if path.is_dir() {
                        stack.push(path);
                    } else if path.extension().is_some_and(|ext| ext == "rs") {
                        files.push(path);
                    }
                }
            }
        }
        for file in files {
            let text = std::fs::read_to_string(&file).expect("a source file");
            for line in text.lines() {
                let line = line.trim();
                // `pub name: SecretString,` and `Variant { name: SecretString }`.
                if let Some((before, _)) = line.split_once(": SecretString") {
                    let name = before
                        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .next()
                        .unwrap_or_default();
                    if !name.is_empty() && name != "self" {
                        names.insert(name.to_owned());
                    }
                }
                // `.field("name", &REDACTED)` and the like.
                if let Some(rest) = line.strip_prefix(".field(\"")
                    && let Some((name, value)) = rest.split_once("\", ")
                    && (value.contains("REDACTED")
                        || value.to_ascii_lowercase().contains("redacted"))
                {
                    names.insert(name.to_owned());
                }
            }
        }
        // Function parameters named like members are not wire members.
        names.remove("token_param");
        assert!(names.contains("recovery_key"), "{names:?}");
        assert!(names.contains("secret"), "{names:?}");
        let missing: Vec<&String> = names
            .iter()
            .filter(|name| !is_secret_key(name) && !EXCEPTIONS.contains(&name.as_str()))
            .collect();
        assert!(
            missing.is_empty(),
            "not redacted by the recorder: {missing:?}"
        );
    }
}

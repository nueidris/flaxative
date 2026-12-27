//! Text chat: the `[textchat]` table of a scenario, and the chat side of the [`World`] —
//! sending (JSON, multipart, presigned uploads), editing and deleting messages, reactions,
//! pins, bookmarks and mentions, DMs and group DMs, relationships, settings, saved media,
//! expressions, threads, search and unfurls — each validated and echoed as the fork's API
//! does (`fluxer_api/src/api/channel/services/**`, cited per method).
//!
//! Messages are kept as the JSON the server answers with; every change rewrites that JSON
//! and sends the dispatch the server sends for it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fluxer_proto::limits::MAX_VOICE_MESSAGE_DURATION;
use fluxer_proto::models::{FavoriteMeme, Gif, GifFeatured};
use fluxer_proto::{Channel, FLUXER_EPOCH, Message, Permissions, Snowflake};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::Error;
use crate::personas::PersonaId;
use crate::scenario::{Broadcast, Mutable, World, read_json};
use crate::uploads::{Bucket, BucketError, FormPart, Presigned};

/// Bits of a snowflake below its timestamp.
const TIMESTAMP_SHIFT: u32 = 22;
const MIB: u64 = 1024 * 1024;
/// `MessageFlags` a client may set (`SENDABLE_MESSAGE_FLAGS`, `C/ChannelConstants.ts:116-132`):
/// SUPPRESS_EMBEDS, SUPPRESS_NOTIFICATIONS, VOICE_MESSAGE.
const SENDABLE_FLAGS: u64 = 4 | 4096 | 8192;
const SUPPRESS_EMBEDS: u64 = 4;
/// `MessageFlags.HAS_THREAD`.
const HAS_THREAD: u64 = 32;
/// `MessageFlags.VOICE_MESSAGE`.
const VOICE_MESSAGE: u64 = 8192;
/// `MAX_VOICE_MESSAGE_DURATION` of `LimitConstants.ts:74`.
const VOICE_DURATION_DEFAULT: u64 = 1200;
/// Attachment flag IS_ANIMATED.
const IS_ANIMATED: u64 = 32;
/// Message types (`MessageTypes`).
const DEFAULT: u64 = 0;
const RECIPIENT_ADD: u64 = 1;
const RECIPIENT_REMOVE: u64 = 2;
const CHANNEL_NAME_CHANGE: u64 = 4;
const CHANNEL_ICON_CHANGE: u64 = 5;
const CHANNEL_PINNED_MESSAGE: u64 = 6;
const THREAD_CREATED: u64 = 18;
const REPLY: u64 = 19;
/// Channel types.
const GROUP_DM: u64 = 3;
const PUBLIC_THREAD: u64 = 11;
/// Most recipients of a group DM, the user included (`MAX_GROUP_DM_RECIPIENTS`).
const MAX_GROUP_DM_RECIPIENTS: usize = 10;

fn default_unfurl_delay_ms() -> u64 {
    1000
}

fn default_thread_search() -> bool {
    true
}

/// `[textchat]` of a scenario. Every key is optional: a scenario without the table still serves
/// every chat endpoint, with no bookmarks, saved media or GIFs.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChatConfig {
    /// Messages to add after the generated histories: a file under `fixtures/` holding
    /// `{"messages": [...]}`, oldest first, each joining its `channel_id`.
    #[serde(default)]
    history: Option<String>,
    /// Serve the presigned upload flow, and say so in the discovery document.
    #[serde(default)]
    pub(crate) presigned: bool,
    /// Bookmarked messages, newest first.
    #[serde(default)]
    saved: Vec<Snowflake>,
    /// `GET /users/@me/memes`: a file under `fixtures/` (an array of `FavoriteMemeResponse`).
    #[serde(default)]
    memes: Option<String>,
    /// `GET /gifs/featured` (and `trending`, its GIFs): a file under `fixtures/`.
    #[serde(default)]
    gifs_featured: Option<String>,
    /// `GET /gifs/search`: a file under `fixtures/` (an array of `GifResponse`).
    #[serde(default)]
    gifs_search: Option<String>,
    /// Delay of the unfurl `MESSAGE_UPDATE` after a sent message with a link.
    #[serde(default = "default_unfurl_delay_ms")]
    unfurl_delay_ms: u64,
    /// Threads beyond `READY`'s (forum and media posts, private and announcement threads,
    /// threads the user did not join): files under `fixtures/` holding `{"threads": [...],
    /// "messages": [...], "thread_members": {thread: [user, ...]}}`, each thread and message
    /// shaped like the server's.
    #[serde(default)]
    threads: Vec<String>,
    /// Whether the thread search backend is on; off, `GET /channels/{id}/threads/search` is a
    /// 404 like on an instance without it.
    #[serde(default = "default_thread_search")]
    thread_search: bool,
    /// Scripted chat steps (`[[textchat.step]]`).
    #[serde(default, rename = "step")]
    steps: Vec<StepConfig>,
    /// `max_voice_message_duration` in the discovery document's default rule, in seconds
    /// (voice messages, sub-project 15); the server's 1200 when not set.
    #[serde(default)]
    pub(crate) voice_message_limit: Option<u64>,
    /// How many of the first presigned `PUT`s, and separately of the first multipart sends,
    /// are refused with a 503 (an edge that fails now and then).
    #[serde(default)]
    upload_failures: u32,
    /// How long each presigned `PUT` takes to answer, in milliseconds (an upload under way,
    /// to be cancelled).
    #[serde(default)]
    upload_delay_ms: u64,
    /// Slowmode of guild channels, in seconds, by channel id: `rate_limit_per_user` in
    /// `READY`.
    #[serde(default)]
    pub(crate) slowmode: BTreeMap<Snowflake, u32>,
}

impl Default for ChatConfig {
    fn default() -> Self {
        Self {
            history: None,
            presigned: false,
            saved: Vec::new(),
            memes: None,
            gifs_featured: None,
            gifs_search: None,
            unfurl_delay_ms: default_unfurl_delay_ms(),
            threads: Vec::new(),
            thread_search: default_thread_search(),
            steps: Vec::new(),
            voice_message_limit: None,
            upload_failures: 0,
            upload_delay_ms: 0,
            slowmode: BTreeMap::new(),
        }
    }
}

/// `[[textchat.step]]`: a step, its optional name (tests trigger it) and time.
#[derive(Clone, Debug, Deserialize)]
struct StepConfig {
    #[serde(default)]
    name: Option<String>,
    /// Played that long after the server's first `READY`.
    #[serde(default)]
    after_ms: Option<u64>,
    #[serde(flatten)]
    step: ChatStep,
}

/// What other members do in a chat, scripted.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatStep {
    /// Members react with one emoji (`name` or `name:id`) at once. The gateway batches what
    /// it receives within 650 ms for a session that identified with
    /// `DEBOUNCE_MESSAGE_REACTIONS`: one user is a `MESSAGE_REACTION_ADD`, several are one
    /// `MESSAGE_REACTION_ADD_MANY` (`gw/session/session_dispatch_voice.erl:150-195`).
    Reactions {
        channel_id: Snowflake,
        message_id: Snowflake,
        user_ids: Vec<Snowflake>,
        emoji: String,
    },
    /// A member sends a message (`MESSAGE_CREATE`, mentions resolved).
    Message {
        channel_id: Snowflake,
        user_id: Snowflake,
        content: String,
    },
    /// A member sends a `/tts` message (read aloud): as [`ChatStep::Message`] with `tts` set.
    TtsMessage {
        channel_id: Snowflake,
        user_id: Snowflake,
        content: String,
    },
}

/// Why a scripted chat step could not be played.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ChatScriptError {
    /// No step of the scenario has this name.
    #[error("the scenario has no chat step named {0:?}")]
    UnknownStep(String),
    /// The step names a channel, message, user or emoji the scenario does not have.
    #[error("the chat step cannot be played: {0}")]
    Invalid(String),
}

/// A refused chat request: the HTTP status, the API's error code, and for a form error the
/// `errors[].code` of the field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refused {
    pub(crate) status: u16,
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) field: Option<(&'static str, &'static str)>,
    /// The field error's own message, as the server words it; the code when `None`.
    pub(crate) field_message: Option<String>,
    /// Fields the error carries beside `code` and `message` (`FluxerError.toJSON` spreads its
    /// `data` into the body), such as the identity check's `has_mfa` and `methods`.
    pub(crate) data: Option<Box<serde_json::Map<String, Value>>>,
}

impl Refused {
    pub(crate) fn new(status: u16, code: &'static str, message: &str) -> Self {
        Self {
            status,
            code,
            message: message.to_owned(),
            field: None,
            field_message: None,
            data: None,
        }
    }

    /// `InputValidationError.fromCode(path, code)`: 400 `INVALID_FORM_BODY`.
    pub(crate) fn form(path: &'static str, code: &'static str) -> Self {
        Self {
            status: 400,
            code: "INVALID_FORM_BODY",
            message: "Invalid Form Body".to_owned(),
            field: Some((path, code)),
            field_message: None,
            data: None,
        }
    }

    /// [`Refused::form`] whose field error has the server's own `message`.
    pub(crate) fn form_message(path: &'static str, code: &'static str, message: &str) -> Self {
        Self {
            field_message: Some(message.to_owned()),
            ..Self::form(path, code)
        }
    }
}

type Result<T, E = Refused> = std::result::Result<T, E>;

/// `[textchat] voice_message_limit`: `max_voice_message_duration` in the discovery
/// document's default rule.
pub(crate) fn announce_voice_message_limit(well_known: &mut Value, seconds: u64) {
    let limits = &mut well_known["limits"];
    if !limits["rules"].is_array() {
        limits["rules"] = json!([]);
    }
    let Some(rules) = limits["rules"].as_array_mut() else {
        return;
    };
    let index = match rules.iter().position(|rule| rule["id"] == "default") {
        Some(index) => index,
        None => {
            rules.push(json!({"id": "default", "overrides": {}}));
            rules.len() - 1
        }
    };
    rules[index]["overrides"][MAX_VOICE_MESSAGE_DURATION] = json!(seconds);
}

/// `[textchat] slowmode`: `rate_limit_per_user` of these guild channels in `READY`.
pub(crate) fn apply_slowmode(ready: &mut Value, slowmode: &BTreeMap<Snowflake, u32>) {
    if slowmode.is_empty() {
        return;
    }
    for guild in ready["guilds"].as_array_mut().into_iter().flatten() {
        for channel in guild["channels"].as_array_mut().into_iter().flatten() {
            let id = channel["id"]
                .as_str()
                .and_then(|id| id.parse::<Snowflake>().ok());
            if let Some(seconds) = id.and_then(|id| slowmode.get(&id)) {
                channel["rate_limit_per_user"] = json!(seconds);
            }
        }
    }
}

/// The server's rules for a message with `VOICE_MESSAGE` (`MessageValidationService.ts:230-293`,
/// `AttachmentProcessingService.ts:318-324`), in its order, with its codes, paths and
/// texts (`packages/errors/src/i18n`).
fn validate_voice_message(
    body: &Value,
    content: &str,
    files: &[(NewFile, Value)],
    has_stickers: bool,
    has_meme: bool,
    max_duration: u64,
) -> Result<()> {
    if !content.is_empty() {
        return Err(Refused::form_message(
            "content",
            "VOICE_MESSAGES_CANNOT_HAVE_CONTENT",
            "Voice messages can't have text content.",
        ));
    }
    if body["embeds"]
        .as_array()
        .is_some_and(|embeds| !embeds.is_empty())
    {
        return Err(Refused::form_message(
            "embeds",
            "VOICE_MESSAGES_CANNOT_HAVE_EMBEDS",
            "Voice messages can't have embeds.",
        ));
    }
    if has_meme {
        return Err(Refused::form_message(
            "favorite_meme_id",
            "VOICE_MESSAGES_CANNOT_HAVE_FAVORITE_MEMES",
            "Voice messages can't have saved media.",
        ));
    }
    if has_stickers {
        return Err(Refused::form_message(
            "sticker_ids",
            "VOICE_MESSAGES_CANNOT_HAVE_STICKERS",
            "Voice messages can't have stickers.",
        ));
    }
    let [(file, item)] = files else {
        return Err(Refused::form_message(
            "attachments",
            "VOICE_MESSAGES_REQUIRE_SINGLE_ATTACHMENT",
            "Voice messages must contain exactly one attachment.",
        ));
    };
    if item["waveform"].as_str().is_none_or(str::is_empty) {
        return Err(Refused::form_message(
            "attachments.0.waveform",
            "VOICE_MESSAGES_ATTACHMENT_WAVEFORM_REQUIRED",
            "Voice message attachments must include waveform data.",
        ));
    }
    let Some(duration) = item["duration"].as_f64() else {
        return Err(Refused::form_message(
            "attachments.0.duration",
            "VOICE_MESSAGES_ATTACHMENT_DURATION_REQUIRED",
            "Voice message attachments must specify a duration.",
        ));
    };
    if duration > max_duration as f64 {
        let unit = if max_duration == 1 {
            "second"
        } else {
            "seconds"
        };
        return Err(Refused::form_message(
            "attachments.0.duration",
            "VOICE_MESSAGES_DURATION_EXCEEDS_LIMIT",
            &format!("Voice message duration can't exceed {max_duration} {unit}."),
        ));
    }
    if !file.content_type.starts_with("audio/") {
        return Err(Refused::form_message(
            "attachments.0.upload_filename",
            "VOICE_MESSAGES_ATTACHMENT_MUST_BE_AUDIO",
            "Voice message attachments must be audio files.",
        ));
    }
    Ok(())
}

pub(crate) fn unknown_channel() -> Refused {
    Refused::new(404, "UNKNOWN_CHANNEL", "Unknown Channel")
}

pub(crate) fn unknown_message() -> Refused {
    Refused::new(404, "UNKNOWN_MESSAGE", "Unknown Message")
}

pub(crate) fn missing_permissions() -> Refused {
    Refused::new(403, "MISSING_PERMISSIONS", "Missing Permissions")
}

fn missing_access() -> Refused {
    Refused::new(403, "MISSING_ACCESS", "Missing Access")
}

fn system_message() -> Refused {
    // `CannotEditSystemMessageError` carries this code in the fork.
    Refused::new(
        400,
        "CANNOT_MODIFY_SYSTEM_WEBHOOK",
        "Cannot edit or pin a system message",
    )
}

/// The instance's limits (`packages/limits/src/LimitDefaults.ts`), with the overrides of the
/// discovery document's `default` rule.
#[derive(Clone, Copy, Debug)]
struct Limits {
    max_message_length: usize,
    max_attachments: usize,
    max_file_size: u64,
    max_reactions: usize,
    /// `max_voice_message_duration`, whole seconds.
    max_voice_duration: u64,
}

impl Limits {
    fn from_well_known(well_known: &Value) -> Self {
        let overrides = well_known["limits"]["rules"]
            .as_array()
            .and_then(|rules| rules.iter().find(|rule| rule["id"] == "default"))
            .map(|rule| rule["overrides"].clone())
            .unwrap_or(Value::Null);
        let get = |key: &str, default: u64| overrides[key].as_u64().unwrap_or(default);
        let size =
            |key: &str, default: u64| usize::try_from(get(key, default)).unwrap_or(usize::MAX);
        Self {
            max_message_length: size("max_message_length", 2000),
            max_attachments: size("max_attachments_per_message", 10),
            max_file_size: get("max_attachment_file_size", 25 * MIB),
            max_reactions: size("max_reactions_per_message", 30),
            max_voice_duration: overrides[MAX_VOICE_MESSAGE_DURATION]
                .as_f64()
                .filter(|value| value.is_finite() && *value >= 0.0)
                .map_or(VOICE_DURATION_DEFAULT, |value| value.floor() as u64),
        }
    }
}

/// One emoji's reactors on one message. Reactions of the fixtures name a count, not the
/// users: those not known are counted in `anonymous`.
#[derive(Clone, Debug)]
struct ReactionState {
    emoji: Value,
    users: Vec<Snowflake>,
    anonymous: u32,
}

impl ReactionState {
    fn key(&self) -> String {
        emoji_key(&self.emoji)
    }

    fn count(&self) -> usize {
        self.users.len() + usize::try_from(self.anonymous).unwrap_or(0)
    }
}

/// `name` or `name:id`, as the reaction paths spell an emoji.
fn emoji_key(emoji: &Value) -> String {
    let name = emoji["name"].as_str().unwrap_or_default();
    match emoji["id"].as_str() {
        Some(id) => format!("{name}:{id}"),
        None => name.to_owned(),
    }
}

/// The fixed chat data of a scenario.
#[derive(Debug, Default)]
pub(crate) struct Chat {
    presigned: bool,
    unfurl_delay: Duration,
    steps: Vec<StepConfig>,
    limits: Option<Limits>,
    pub(crate) gifs_featured: Value,
    pub(crate) gifs_search: Value,
    /// Every guild's emoji and stickers, as `GET /guilds/{id}/emojis|stickers` answers them.
    guild_emojis: HashMap<Snowflake, Vec<Value>>,
    guild_stickers: HashMap<Snowflake, Vec<Value>>,
    /// Custom emoji by id: their guild and whether they are animated.
    emojis: HashMap<Snowflake, bool>,
    /// Stickers by id: whether they are animated.
    stickers: HashMap<Snowflake, (String, bool)>,
    /// The guild channels of `READY`, as JSON (for search answers).
    pub(crate) channels: HashMap<Snowflake, Value>,
    /// The guilds of `READY`: name, icon, banner and counts (crosspost sources, follower
    /// webhook names).
    pub(crate) guilds: HashMap<Snowflake, Value>,
    /// The guilds whose `READY` entry has the `threads` key: thread-enabled.
    pub(crate) thread_guilds: HashSet<Snowflake>,
    /// Whether the thread search backend is on.
    pub(crate) thread_search: bool,
    timeline_started: std::sync::atomic::AtomicBool,
    /// Presigned `PUT`s still to refuse with a 503 (`[textchat] upload_failures`).
    put_failures: std::sync::atomic::AtomicU32,
    /// Multipart sends still to refuse with a 503 (`[textchat] upload_failures`).
    send_failures: std::sync::atomic::AtomicU32,
    /// How long each presigned `PUT` takes (`[textchat] upload_delay_ms`).
    pub(crate) upload_delay: Duration,
    /// The video fixtures of `fixtures/media` (Text chat 68), when they are there.
    videos: Option<Videos>,
    /// The audio files of `fixtures/media` by file name (Daily use 25): an audio attachment
    /// of that name is served from it.
    audio: HashMap<String, Arc<[u8]>>,
}

/// The files the media route serves for video names: a clip with sound for attachments
/// (`clip_h264_aac.mp4`), a silent loop for proxied GIFV embeds (`gifv_h264.mp4`). Both made by
/// `tools/ffmpeg/make-fixtures.sh`.
#[derive(Debug)]
struct Videos {
    clip: Arc<[u8]>,
    gifv: Arc<[u8]>,
}

impl Videos {
    fn load(fixtures_dir: &Path) -> Option<Self> {
        let dir = fixtures_dir.join("media");
        Some(Self {
            clip: Arc::from(std::fs::read(dir.join("clip_h264_aac.mp4")).ok()?),
            gifv: Arc::from(std::fs::read(dir.join("gifv_h264.mp4")).ok()?),
        })
    }
}

/// The audio files of `fixtures/media`, by name (`three_minutes.ogg`, made by
/// `tools/ffmpeg/make-fixtures.sh`; the soundboard's WAVs).
fn load_audio(fixtures_dir: &Path) -> HashMap<String, Arc<[u8]>> {
    let Ok(entries) = std::fs::read_dir(fixtures_dir.join("media")) else {
        return HashMap::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if !crate::uploads::content_type_of(&name).starts_with("audio/") {
                return None;
            }
            let bytes = std::fs::read(entry.path()).ok()?;
            Some((name, Arc::from(bytes)))
        })
        .collect()
}

/// How long a signed attachment URL lasts once refreshed (`ATTACHMENT_URL_TTL_SECS` of the
/// media proxy's signing; a day here).
const SIGNED_URL_TTL_SECS: u64 = 24 * 60 * 60;

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Whether the `ex` of a signed attachment URL (hex Unix seconds, as
/// `fluxer_media_proxy/src/server/attachment_signature.rs` reads it) is in the past. One that
/// does not parse is expired too: the proxy refuses a malformed signature the same way.
pub(crate) fn signature_expired(ex: &str) -> bool {
    u64::from_str_radix(ex, 16).map_or(true, |expires| expires <= unix_now())
}

impl Chat {
    /// A scripted `GUILD_EMOJIS_UPDATE` (`[[event]]`, payload `d`): its emoji become the
    /// guild's, served as READY's are (an animated one as an animation with
    /// `animated=true`), so a scenario can add one without changing its READY (#1525).
    pub(crate) fn guild_emojis_updated(&mut self, d: &Value) {
        let Some(guild_id) = snowflake(&d["guild_id"]) else {
            return;
        };
        let emojis: Vec<Value> = d["emojis"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|emoji| {
                let mut emoji = emoji.clone();
                emoji["nsfw"] = json!(false);
                emoji
            })
            .collect();
        for emoji in &emojis {
            if let Some(id) = snowflake(&emoji["id"]) {
                self.emojis
                    .insert(id, emoji["animated"].as_bool().unwrap_or(false));
            }
        }
        self.guild_emojis.insert(guild_id, emojis);
    }

    /// Whether the custom emoji `id` is animated; `None` for one the scenario does not have.
    pub(crate) fn emoji_animated(&self, id: Snowflake) -> Option<bool> {
        self.emojis.get(&id).copied()
    }

    /// Whether the sticker `id` is animated; `None` for one the scenario does not have.
    pub(crate) fn sticker_animated(&self, id: Snowflake) -> Option<bool> {
        self.stickers.get(&id).map(|(_, animated)| *animated)
    }

    /// The video fixture for a media file called `name` (by its extension), the GIFV loop
    /// for proxied embed media: content type and bytes.
    pub(crate) fn video(&self, name: &str, gifv: bool) -> Option<(String, Vec<u8>)> {
        let content_type = crate::uploads::content_type_of(name);
        if !content_type.starts_with("video/") {
            return None;
        }
        let videos = self.videos.as_ref()?;
        let bytes = if gifv { &videos.gifv } else { &videos.clip };
        Some(("video/mp4".to_owned(), bytes.to_vec()))
    }

    /// The audio fixture called `name`, for an audio attachment of that name: content type
    /// and bytes.
    pub(crate) fn audio(&self, name: &str) -> Option<(String, Vec<u8>)> {
        let bytes = self.audio.get(name)?;
        Some((
            crate::uploads::content_type_of(name).to_owned(),
            bytes.to_vec(),
        ))
    }

    fn limits(&self) -> Limits {
        self.limits.unwrap_or(Limits {
            max_message_length: 2000,
            max_attachments: 10,
            max_file_size: 25 * MIB,
            max_reactions: 30,
            max_voice_duration: VOICE_DURATION_DEFAULT,
        })
    }
}

/// What changes in the chat while the server runs.
#[derive(Debug, Default)]
pub(crate) struct ChatState {
    reactions: HashMap<Snowflake, Vec<ReactionState>>,
    /// Pinned messages per channel, newest pin first, with their pin time.
    pins: HashMap<Snowflake, Vec<(Snowflake, String)>>,
    /// The time of each channel's newest pin (`last_pin_timestamp`).
    last_pin: HashMap<Snowflake, String>,
    /// Bookmarked messages, newest first.
    saved: Vec<Snowflake>,
    /// Mentions removed from the inbox.
    dismissed_mentions: HashSet<Snowflake>,
    memes: Vec<Value>,
    /// Search scopes already "indexed": the first search of a scope answers `{indexing: true}`.
    pub(crate) indexed: HashSet<String>,
    /// `user_settings`, changed by `PATCH /users/@me/settings`.
    pub(crate) settings: Value,
    /// Relationships, each with its user.
    pub(crate) relationships: Vec<Value>,
    /// DMs and group DMs, by id.
    pub(crate) private_channels: BTreeMap<Snowflake, Value>,
    /// Threads, by id; the user's own membership under `member`.
    pub(crate) threads: BTreeMap<Snowflake, Value>,
    /// Every membership of each thread (`ThreadMemberResponse`), the user's included.
    pub(crate) thread_members: BTreeMap<Snowflake, Vec<Value>>,
    /// Channels whose thread search index is "built": the first search answers 202.
    pub(crate) thread_search_ready: HashSet<Snowflake>,
    /// Followed announcement channels: source, target, follower webhook and its name.
    pub(crate) follows: Vec<(Snowflake, Snowflake, Snowflake, String)>,
    /// Files of attachments sent while the server runs.
    files: HashMap<Snowflake, (String, Arc<[u8]>)>,
    /// The size of every attachment known, for drawing its picture.
    sizes: HashMap<Snowflake, (u32, u32)>,
    /// The presigned upload bucket.
    pub(crate) bucket: Bucket,
}

impl ChatState {
    /// `private_channels` of `READY` as they are now.
    pub(crate) fn private_channels(&self) -> Vec<Value> {
        self.private_channels.values().cloned().collect()
    }

    /// `relationships` of `READY` as they are now: without their users, which `READY` lists
    /// apart.
    pub(crate) fn ready_relationships(&self) -> Vec<Value> {
        self.relationships
            .iter()
            .map(|relationship| {
                let mut relationship = relationship.clone();
                if let Some(fields) = relationship.as_object_mut() {
                    fields.remove("user");
                }
                relationship
            })
            .collect()
    }

    /// Forgets what is kept beside a deleted message: its reactions and pin.
    pub(crate) fn forget_message(&mut self, id: Snowflake) {
        self.reactions.remove(&id);
        for pins in self.pins.values_mut() {
            pins.retain(|(pinned, _)| *pinned != id);
        }
        self.saved.retain(|saved| *saved != id);
    }
}

/// Everything [`World::load`](crate::scenario::World) needs to build the chat side.
pub(crate) struct ChatLoad {
    pub(crate) chat: Chat,
    pub(crate) state: ChatState,
    /// Messages of the history file, by channel, oldest first.
    pub(crate) history: Vec<(Snowflake, Snowflake, Value)>,
}

/// Rewrites the hosts of fixture URLs to this server: the fork instance, and the placeholder
/// media host of the expression fixtures.
pub(crate) fn rewrite_hosts(value: &mut Value, instance: &str) {
    match value {
        Value::String(text) => {
            for (from, to) in [
                ("https://fluxer.forked.io/media/", "media/"),
                ("https://media.example.invalid/", "media/"),
            ] {
                if let Some(rest) = text.strip_prefix(from) {
                    *text = format!("{instance}{to}{rest}");
                    return;
                }
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| rewrite_hosts(item, instance)),
        Value::Object(map) => map
            .values_mut()
            .for_each(|item| rewrite_hosts(item, instance)),
        _ => {}
    }
}

impl ChatLoad {
    /// Builds the chat side from `[textchat]`, the `READY` payload and the discovery document.
    pub(crate) fn load(
        fixtures_dir: &Path,
        scenario_path: &Path,
        config: ChatConfig,
        ready: &Value,
        well_known: &Value,
        instance: &str,
    ) -> Result<Self, Error> {
        let file = |name: &Option<String>| -> Result<Value, Error> {
            match name {
                Some(name) => {
                    let mut value = read_json(&fixtures_dir.join(name))?;
                    rewrite_hosts(&mut value, instance);
                    Ok(value)
                }
                None => Ok(Value::Null),
            }
        };
        let invalid = |reason: String| Error::Fixture {
            path: scenario_path.to_owned(),
            reason,
        };

        let gifs_featured = file(&config.gifs_featured)?;
        if !gifs_featured.is_null() {
            GifFeatured::deserialize(&gifs_featured).map_err(|error| invalid(error.to_string()))?;
        }
        let gifs_search = file(&config.gifs_search)?;
        if !gifs_search.is_null() {
            Vec::<Gif>::deserialize(&gifs_search).map_err(|error| invalid(error.to_string()))?;
        }
        let me = ready["user"]["id"].clone();
        let mut memes = match file(&config.memes)? {
            Value::Array(memes) => memes,
            Value::Null => Vec::new(),
            _ => return Err(invalid("memes must be an array".to_owned())),
        };
        for meme in &mut memes {
            // Saved media belongs to the signed-in user.
            meme["user_id"] = me.clone();
            FavoriteMeme::deserialize(&*meme).map_err(|error| invalid(error.to_string()))?;
        }

        let mut history = Vec::new();
        if let Some(name) = &config.history {
            let path = fixtures_dir.join(name);
            let value = file(&config.history)?;
            let messages = value["messages"].as_array().cloned().unwrap_or_default();
            for message in messages {
                let typed = Message::deserialize(&message).map_err(|source| Error::Json {
                    path: path.clone(),
                    source,
                })?;
                history.push((typed.channel_id, typed.id, message));
            }
        }

        let mut chat = Chat {
            presigned: config.presigned,
            unfurl_delay: Duration::from_millis(config.unfurl_delay_ms),
            steps: config.steps,
            limits: Some(Limits::from_well_known(well_known)),
            gifs_featured,
            gifs_search,
            thread_search: config.thread_search,
            videos: Videos::load(fixtures_dir),
            audio: load_audio(fixtures_dir),
            put_failures: std::sync::atomic::AtomicU32::new(config.upload_failures),
            send_failures: std::sync::atomic::AtomicU32::new(config.upload_failures),
            upload_delay: Duration::from_millis(config.upload_delay_ms),
            ..Chat::default()
        };
        let mut state = ChatState {
            settings: ready["user_settings"].clone(),
            memes,
            saved: config.saved,
            ..ChatState::default()
        };

        let users: HashMap<String, Value> = ready["users"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|user| Some((user["id"].as_str()?.to_owned(), partial_user(user))))
            .collect();
        for guild in ready["guilds"].as_array().into_iter().flatten() {
            let Some(id) = guild["id"]
                .as_str()
                .and_then(|id| id.parse::<Snowflake>().ok())
            else {
                continue;
            };
            let owner = guild["properties"]["owner_id"]
                .as_str()
                .and_then(|owner| users.get(owner))
                .cloned()
                .unwrap_or(Value::Null);
            let with_owner = |items: &Value| -> Vec<Value> {
                items
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|item| {
                        let mut item = item.clone();
                        item["nsfw"] = json!(false);
                        item["user"] = owner.clone();
                        item
                    })
                    .collect()
            };
            let emojis = with_owner(&guild["emojis"]);
            for emoji in &emojis {
                if let Some(emoji_id) = snowflake(&emoji["id"]) {
                    chat.emojis
                        .insert(emoji_id, emoji["animated"].as_bool().unwrap_or(false));
                }
            }
            let stickers = with_owner(&guild["stickers"]);
            for sticker in &stickers {
                if let Some(sticker_id) = snowflake(&sticker["id"]) {
                    chat.stickers.insert(
                        sticker_id,
                        (
                            sticker["name"].as_str().unwrap_or_default().to_owned(),
                            sticker["animated"].as_bool().unwrap_or(false),
                        ),
                    );
                }
            }
            if guild.get("threads").is_some() {
                chat.thread_guilds.insert(id);
            }
            let properties = &guild["properties"];
            chat.guilds.insert(
                id,
                json!({
                    "name": properties["name"],
                    "icon": properties["icon"],
                    "banner": properties["banner"],
                    "member_count": guild["member_count"],
                    "online_count": guild["online_count"],
                }),
            );
            chat.guild_emojis.insert(id, emojis);
            chat.guild_stickers.insert(id, stickers);
            for channel in guild["channels"].as_array().into_iter().flatten() {
                if let Some(channel_id) = snowflake(&channel["id"]) {
                    let mut channel = channel.clone();
                    channel["guild_id"] = json!(id);
                    chat.channels.insert(channel_id, channel);
                }
            }
            for thread in guild["threads"].as_array().into_iter().flatten() {
                if let Some(thread_id) = snowflake(&thread["id"]) {
                    let mut thread = thread.clone();
                    thread["guild_id"] = json!(id);
                    state.threads.insert(thread_id, thread);
                }
            }
        }
        for channel in ready["private_channels"].as_array().into_iter().flatten() {
            if let Some(id) = snowflake(&channel["id"]) {
                state.private_channels.insert(id, channel.clone());
            }
        }
        for relationship in ready["relationships"].as_array().into_iter().flatten() {
            let mut relationship = relationship.clone();
            if relationship.get("user").is_none_or(Value::is_null) {
                relationship["user"] = relationship["id"]
                    .as_str()
                    .and_then(|id| users.get(id))
                    .cloned()
                    .unwrap_or(Value::Null);
            }
            state.relationships.push(relationship);
        }

        // Threads beyond READY's, their messages and members.
        let mut members: BTreeMap<Snowflake, Vec<Snowflake>> = BTreeMap::new();
        for name in &config.threads {
            let path = fixtures_dir.join(name);
            let value = file(&Some(name.clone()))?;
            let parse = |what: &Value| -> Result<(), Error> {
                Channel::deserialize(what)
                    .map(|_| ())
                    .map_err(|source| Error::Json {
                        path: path.clone(),
                        source,
                    })
            };
            for thread in value["threads"].as_array().into_iter().flatten() {
                parse(thread)?;
                if let Some(id) = snowflake(&thread["id"]) {
                    state.threads.insert(id, thread.clone());
                }
            }
            for message in value["messages"].as_array().into_iter().flatten() {
                let typed = Message::deserialize(message).map_err(|source| Error::Json {
                    path: path.clone(),
                    source,
                })?;
                history.push((typed.channel_id, typed.id, message.clone()));
            }
            for (thread, users) in value["thread_members"].as_object().into_iter().flatten() {
                if let (Ok(thread), Some(users)) = (thread.parse(), users.as_array()) {
                    members.insert(thread, users.iter().filter_map(snowflake).collect());
                }
            }
        }
        let me_id = snowflake(&me).unwrap_or(Snowflake(0));
        for (id, thread) in &state.threads {
            let own = thread.get("member").filter(|member| !member.is_null());
            let joined = thread["thread_metadata"]["create_timestamp"]
                .as_str()
                .map_or_else(|| id.timestamp().to_string(), str::to_owned);
            let users = members.get(id).cloned().unwrap_or_else(|| {
                let mut users: Vec<Snowflake> =
                    snowflake(&thread["owner_id"]).into_iter().collect();
                if own.is_some() && !users.contains(&me_id) {
                    users.push(me_id);
                }
                users
            });
            let list = users
                .into_iter()
                .map(|user| match own {
                    Some(own) if user == me_id => own.clone(),
                    _ => crate::forums::thread_member(*id, user, &joined),
                })
                .collect();
            state.thread_members.insert(*id, list);
        }

        // Reactions, pins and sizes of the history.
        let others: Vec<Snowflake> = users
            .keys()
            .filter_map(|id| id.parse::<Snowflake>().ok())
            .filter(|id| Some(id.to_string().as_str()) != me.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut pin_times: HashMap<Snowflake, String> = HashMap::new();
        for (_, _, message) in &history {
            if message["type"].as_u64() == Some(CHANNEL_PINNED_MESSAGE)
                && let Some(target) = snowflake(&message["message_reference"]["message_id"])
            {
                pin_times.insert(
                    target,
                    message["timestamp"].as_str().unwrap_or_default().to_owned(),
                );
            }
        }
        for (channel, id, message) in &history {
            state.note_sizes(message);
            if let Some(reactions) = message["reactions"].as_array() {
                let states = reactions
                    .iter()
                    .map(|reaction| {
                        let count =
                            usize::try_from(reaction["count"].as_u64().unwrap_or(0)).unwrap_or(0);
                        let mut users = Vec::new();
                        if reaction["me"].as_bool() == Some(true) {
                            users.push(me_id);
                        }
                        for other in &others {
                            if users.len() >= count {
                                break;
                            }
                            users.push(*other);
                        }
                        let anonymous =
                            u32::try_from(count.saturating_sub(users.len())).unwrap_or(0);
                        users.truncate(count);
                        ReactionState {
                            emoji: reaction["emoji"].clone(),
                            users,
                            anonymous,
                        }
                    })
                    .collect();
                state.reactions.insert(*id, states);
            }
            if message["pinned"].as_bool() == Some(true) {
                let at = pin_times.get(id).cloned().unwrap_or_else(|| {
                    message["timestamp"].as_str().unwrap_or_default().to_owned()
                });
                let pins = state.pins.entry(*channel).or_default();
                pins.push((*id, at.clone()));
                pins.sort_by(|a, b| b.1.cmp(&a.1));
                let newest = state.last_pin.entry(*channel).or_default();
                if at > *newest {
                    *newest = at;
                }
            }
        }
        Ok(Self {
            chat,
            state,
            history,
        })
    }
}

impl ChatState {
    fn note_sizes(&mut self, message: &Value) {
        let attachments = message["attachments"].as_array().into_iter().flatten();
        let snapshots = message["message_snapshots"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|snapshot| snapshot["attachments"].as_array().into_iter().flatten());
        for attachment in attachments.chain(snapshots) {
            let size = (
                attachment["width"]
                    .as_u64()
                    .and_then(|w| u32::try_from(w).ok()),
                attachment["height"]
                    .as_u64()
                    .and_then(|h| u32::try_from(h).ok()),
            );
            if let (Some(id), (Some(width), Some(height))) = (snowflake(&attachment["id"]), size) {
                self.sizes.insert(id, (width, height));
            }
        }
    }
}

/// A snowflake written as a JSON string.
pub(crate) fn snowflake(value: &Value) -> Option<Snowflake> {
    value.as_str()?.parse().ok()
}

/// Rewrites the fork instance's invite links in a message's `content` to `invite_base` (this
/// server's invite endpoint, `<instance>invite/`), as the discovery document names it.
pub(crate) fn rewrite_invite_links(message: &mut Value, invite_base: &str) {
    if let Some(content) = message["content"].as_str()
        && content.contains(FORK_INVITE_BASE)
    {
        message["content"] = json!(content.replace(FORK_INVITE_BASE, invite_base));
    }
}

/// Invite links of the fork instance, as fixtures write them.
const FORK_INVITE_BASE: &str = "https://fluxer.forked.io/invite/";

/// A user as messages carry it (`UserPartialResponse`).
pub(crate) fn partial_user(user: &Value) -> Value {
    let mut partial = Map::new();
    for key in [
        "id",
        "username",
        "discriminator",
        "global_name",
        "avatar",
        "avatar_color",
        "flags",
    ] {
        partial.insert(
            key.to_owned(),
            user.get(key).cloned().unwrap_or(Value::Null),
        );
    }
    if user["bot"].as_bool() == Some(true) {
        partial.insert("bot".to_owned(), json!(true));
    }
    Value::Object(partial)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(FLUXER_EPOCH)
}

/// An ISO timestamp for now, with milliseconds, as the server writes them.
pub(crate) fn now_iso() -> String {
    Snowflake((now_ms().saturating_sub(FLUXER_EPOCH)) << TIMESTAMP_SHIFT)
        .timestamp()
        .to_string()
}

/// Length in UTF-16 units, as the server's JavaScript counts it.
fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Ids in `<@id>` / `<@!id>` (users) and `<@&id>` (roles) mentions of a text.
fn mention_ids(content: &str, marker: &str) -> Vec<Snowflake> {
    let mut ids = Vec::new();
    let mut rest = content;
    while let Some(at) = rest.find(marker) {
        rest = &rest[at + marker.len()..];
        let rest_trimmed = if marker == "<@" {
            rest.strip_prefix('!').unwrap_or(rest)
        } else {
            rest
        };
        if marker == "<@" && rest_trimmed.starts_with('&') {
            continue;
        }
        if let Some((digits, _)) = rest_trimmed.split_once('>')
            && let Ok(id) = digits.parse::<Snowflake>()
            && !ids.contains(&id)
        {
            ids.push(id);
        }
    }
    ids
}

/// The first `http(s)://` link of a text, unless it is in `<...>` (no preview).
fn first_link(content: &str) -> Option<String> {
    content.split_whitespace().find_map(|word| {
        let word = word.trim_end_matches(['.', ',', ')', '!', '?']);
        (word.starts_with("https://") || word.starts_with("http://")).then(|| word.to_owned())
    })
}

/// Whether a reaction path segment is one Unicode emoji, near enough for a fixture server:
/// no ASCII letters, digits or spaces, at most a few code points.
fn plausible_unicode_emoji(text: &str) -> bool {
    !text.is_empty()
        && text.chars().count() <= 16
        && text.chars().next().is_some_and(|c| !c.is_ascii())
        && !text
            .chars()
            .any(|c| c.is_ascii_alphanumeric() || c.is_whitespace())
}

/// A file of a message send, from a multipart part or a finished presigned upload.
#[derive(Clone, Debug)]
pub(crate) struct NewFile {
    pub(crate) filename: String,
    pub(crate) content_type: String,
    pub(crate) bytes: Arc<[u8]>,
}

/// What the HTTP side does after a send.
pub(crate) struct Sent {
    pub(crate) message: Value,
    /// The link to unfurl, and when.
    pub(crate) unfurl: Option<(String, Duration)>,
}

impl World {
    /// `POST /users/@me/preload-messages` (#1259): the newest message of each channel asked
    /// for that is one of the user's DMs or group DMs, `null` when it has none, as the fork
    /// answers (`fork:fluxer_api/src/api/user/services/UserChannelService.ts:257-290`): a
    /// channel that exists but is not a DM is left out, one that does not exist is `null`.
    /// The 100-channel limit is the route's. With personas, a DM `persona` does not see
    /// ([`World::persona_sees`]) is left out like a channel that is not a DM.
    pub(crate) fn preload_messages(&self, persona: PersonaId, channels: &[Snowflake]) -> Value {
        let mut answer = Map::new();
        for channel in channels {
            let private = {
                let mutable = self.lock();
                mutable
                    .chat
                    .private_channels
                    .get(channel)
                    .map(|dm| matches!(dm["type"].as_u64(), Some(1 | 3)))
            };
            let newest = match private {
                Some(true) if !self.persona_sees(persona, *channel) => continue,
                Some(true) => self
                    .page(*channel, 1, crate::scenario::Cursor::Latest)
                    .into_iter()
                    .next()
                    .unwrap_or(Value::Null),
                Some(false) => continue,
                None if self.has_channel(*channel) => continue,
                None => Value::Null,
            };
            answer.insert(channel.to_string(), newest);
        }
        Value::Object(answer)
    }

    /// A dispatch for every gateway session; an account's own event (settings, read states,
    /// relationships, a new DM: [`crate::personas::first_persona_only`]) only for the first
    /// persona's, whose handlers send them.
    pub(crate) fn dispatch(&self, t: &str, d: Value) {
        let persona = crate::personas::first_persona_only(t, &d).then_some(PersonaId::FIRST);
        // No receiver just means no gateway session is connected.
        let _ = self.dispatches.send(Broadcast {
            t: t.to_owned(),
            d,
            to: None,
            persona,
        });
    }

    /// A dispatch for the sessions of `persona` only.
    pub(crate) fn dispatch_to(&self, persona: PersonaId, t: &str, d: Value) {
        // No receiver just means no gateway session is connected.
        let _ = self.dispatches.send(Broadcast {
            t: t.to_owned(),
            d,
            to: None,
            persona: Some(persona),
        });
    }

    pub(crate) fn new_id(mutable: &mut Mutable) -> Snowflake {
        let now = (now_ms().saturating_sub(FLUXER_EPOCH)) << TIMESTAMP_SHIFT;
        let id = now.max(mutable.last_id.saturating_add(1 << TIMESTAMP_SHIFT));
        mutable.last_id = id;
        Snowflake(id)
    }

    /// A known user as messages carry it.
    fn user_partial(&self, user: Snowflake) -> Option<Value> {
        if user == self.me_id {
            return Some(self.author.clone());
        }
        self.users.get(&user).map(partial_user)
    }

    /// The thread's parent channel, or the channel itself.
    fn permission_channel(mutable: &Mutable, channel: Snowflake) -> Snowflake {
        mutable
            .chat
            .threads
            .get(&channel)
            .and_then(|thread| snowflake(&thread["parent_id"]))
            .unwrap_or(channel)
    }

    /// The signed-in user's permissions in a channel; `None` in DMs (no permissions there).
    pub(crate) fn my_permissions(
        &self,
        mutable: &Mutable,
        channel: Snowflake,
    ) -> Option<Permissions> {
        let channel = Self::permission_channel(mutable, channel);
        self.voice.guild_permissions(self.me_id, channel)
    }

    pub(crate) fn require(
        &self,
        mutable: &Mutable,
        channel: Snowflake,
        needed: Permissions,
    ) -> Result<()> {
        match self.my_permissions(mutable, channel) {
            Some(permissions) if !permissions.contains(Permissions::VIEW_CHANNEL) => {
                Err(missing_access())
            }
            Some(permissions) if !permissions.contains(needed) => Err(missing_permissions()),
            _ => Ok(()),
        }
    }

    /// A channel the user can see: its guild (`None` for DMs).
    pub(crate) fn chat_channel(&self, channel: Snowflake) -> Result<Option<Snowflake>> {
        self.guild_of(channel).ok_or_else(unknown_channel)
    }

    /// `d` of a message event: the message with its guild and, in a guild, the author's
    /// member without its user (guild message events carry `member` that way).
    pub(crate) fn event_of(&self, guild: Option<Snowflake>, message: &Value) -> Value {
        let mut d = message.clone();
        if let Some(guild) = guild {
            d["guild_id"] = json!(guild);
            if let Some(author) = snowflake(&message["author"]["id"])
                && let Some(member) = self.members.member(guild, author)
                && let Ok(mut member) = serde_json::to_value(member)
            {
                if let Some(member) = member.as_object_mut() {
                    member.remove("user");
                }
                d["member"] = member;
            }
        }
        d
    }

    pub(crate) fn find_mut(
        mutable: &mut Mutable,
        channel: Snowflake,
        id: Snowflake,
    ) -> Option<&mut Value> {
        mutable
            .history
            .get_mut(&channel)?
            .iter_mut()
            .find(|(message, _)| *message == id)
            .map(|(_, message)| message)
    }

    fn find_any(mutable: &Mutable, id: Snowflake) -> Option<(Snowflake, Value)> {
        mutable.history.iter().find_map(|(channel, messages)| {
            messages
                .iter()
                .find(|(message, _)| *message == id)
                .map(|(_, message)| (*channel, message.clone()))
        })
    }

    /// Stores a message and sends `MESSAGE_CREATE`.
    pub(crate) fn store_and_announce(
        &self,
        mutable: &mut Mutable,
        guild: Option<Snowflake>,
        message: Value,
    ) {
        let (Some(channel), Some(id)) =
            (snowflake(&message["channel_id"]), snowflake(&message["id"]))
        else {
            return;
        };
        mutable.chat.note_sizes(&message);
        mutable
            .history
            .entry(channel)
            .or_default()
            .push((id, message.clone()));
        if let Some(dm) = mutable.chat.private_channels.get_mut(&channel) {
            dm["last_message_id"] = json!(id);
        }
        if let Some(thread) = mutable.chat.threads.get_mut(&channel) {
            thread["last_message_id"] = json!(id);
            let sent = thread["total_message_sent"].as_u64().unwrap_or(0) + 1;
            thread["total_message_sent"] = json!(sent);
            // The starter of a post is not counted in `message_count`.
            if id != channel {
                let count = thread["message_count"].as_u64().unwrap_or(0) + 1;
                thread["message_count"] = json!(count);
            }
        }
        self.dispatch("MESSAGE_CREATE", self.event_of(guild, &message));
    }

    /// A message of `author` in `channel`, as the server writes a new one.
    pub(crate) fn new_message(
        &self,
        mutable: &mut Mutable,
        channel: Snowflake,
        author: &Value,
        r#type: u64,
        content: &str,
    ) -> Value {
        let id = Self::new_id(mutable);
        let mentions: Vec<Value> = mention_ids(content, "<@")
            .into_iter()
            .filter_map(|user| self.user_partial(user))
            .collect();
        let roles: Vec<String> = mention_ids(content, "<@&")
            .into_iter()
            .map(|role| role.to_string())
            .collect();
        json!({
            "id": id,
            "channel_id": channel,
            "author": author,
            "type": r#type,
            "flags": 0,
            "content": content,
            "timestamp": id.timestamp(),
            "edited_timestamp": null,
            "pinned": false,
            "mention_everyone": content.contains("@everyone") || content.contains("@here"),
            "tts": false,
            "mentions": mentions,
            "mention_roles": roles,
            "embeds": [],
            "attachments": [],
            "stickers": [],
        })
    }

    /// A system message by the user (pins, group DM changes), stored and announced.
    fn system_message(
        &self,
        mutable: &mut Mutable,
        guild: Option<Snowflake>,
        channel: Snowflake,
        r#type: u64,
        mentions: Vec<Value>,
        reference: Option<Value>,
    ) {
        let mut message = self.new_message(mutable, channel, &self.author.clone(), r#type, "");
        message["mentions"] = json!(mentions);
        if let Some(reference) = reference {
            message["message_reference"] = reference;
        }
        self.store_and_announce(mutable, guild, message);
    }

    // ---- sending ---------------------------------------------------------------------------

    /// `POST /channels/{id}/messages` (`MessageSendService.ts`, `MessageValidationService.ts`,
    /// `MessageRequestParser.ts`): `body` is the JSON body (or `payload_json`), `files` the
    /// multipart files by index. `author` is a persona other than the first (multi-instance
    /// plan, Task 2); `None` is the first persona.
    pub(crate) fn post_message_by(
        &self,
        channel: Snowflake,
        body: &Value,
        files: Vec<(u32, NewFile)>,
        author: Option<Value>,
    ) -> Result<Sent> {
        self.post_message_full(channel, body, files, None, author)
    }

    /// [`World::post_message_by`] as the first persona, the new message taking the id `forced` when given: a forum
    /// post's starter has the post's id.
    pub(crate) fn post_message_as(
        &self,
        channel: Snowflake,
        body: &Value,
        files: Vec<(u32, NewFile)>,
        forced: Option<Snowflake>,
    ) -> Result<Sent> {
        self.post_message_full(channel, body, files, forced, None)
    }

    fn post_message_full(
        &self,
        channel: Snowflake,
        body: &Value,
        files: Vec<(u32, NewFile)>,
        forced: Option<Snowflake>,
        author: Option<Value>,
    ) -> Result<Sent> {
        let guild = self.chat_channel(channel)?;
        self.refuse_messages(channel)?;
        let limits = self.chat.limits();
        let mut mutable = self.lock();
        self.require(&mutable, channel, Permissions::SEND_MESSAGES)?;
        if !files.is_empty()
            || body["attachments"]
                .as_array()
                .is_some_and(|a| !a.is_empty())
        {
            self.require(&mutable, channel, Permissions::ATTACH_FILES)?;
        }
        let content = body["content"].as_str().unwrap_or_default().to_owned();
        if !body["content"].is_null() && !body["content"].is_string() {
            return Err(Refused::form("message_data", "INVALID_MESSAGE_DATA"));
        }
        if utf16_len(&content) > limits.max_message_length {
            return Err(Refused::form("content", "CONTENT_EXCEEDS_MAX_LENGTH"));
        }
        if files.len() > limits.max_attachments {
            return Err(Refused::form("files", "TOO_MANY_FILES"));
        }
        let max = limits.max_file_size;
        if files.iter().any(|(_, file)| file.bytes.len() as u64 > max) {
            return Err(Refused::new(
                400,
                "FILE_SIZE_TOO_LARGE",
                "The file is too large",
            ));
        }

        // Attachments: inline files matched to their metadata by index, or presigned uploads.
        let metadata = body["attachments"].as_array().cloned().unwrap_or_default();
        if metadata.len().max(files.len()) > limits.max_attachments {
            return Err(Refused::form("attachments", "TOO_MANY_FILES"));
        }
        let mut new_files: Vec<(NewFile, Value)> = Vec::new();
        let mut matched = HashSet::new();
        for item in &metadata {
            let index = match &item["id"] {
                Value::String(text) => text.parse::<u32>().ok(),
                Value::Number(number) => number.as_u64().and_then(|n| u32::try_from(n).ok()),
                _ => None,
            };
            if let Some(file) = index
                .and_then(|index| files.iter().find(|(at, _)| *at == index))
                .map(|(at, file)| (*at, file))
            {
                matched.insert(file.0);
                new_files.push((file.1.clone(), item.clone()));
                continue;
            }
            if let Some(key) = item["upload_filename"].as_str() {
                let Some(object) = mutable.chat.bucket.object(key) else {
                    return Err(Refused::form("attachments", "NO_FILE_FOR_ATTACHMENT"));
                };
                if object.bytes.len() as u64 > max {
                    return Err(Refused::new(
                        400,
                        "FILE_SIZE_TOO_LARGE",
                        "The file is too large",
                    ));
                }
                let filename = item["filename"].as_str().unwrap_or("file").to_owned();
                new_files.push((
                    NewFile {
                        filename,
                        content_type: item["content_type"]
                            .as_str()
                            .map_or(object.content_type, str::to_owned),
                        bytes: object.bytes,
                    },
                    item.clone(),
                ));
                continue;
            }
            return Err(Refused::form("attachments", "NO_FILE_FOR_ATTACHMENT"));
        }
        for (index, file) in &files {
            if !matched.contains(index) {
                new_files.push((file.clone(), json!({"filename": file.filename})));
            }
        }

        let sticker_ids: Vec<Snowflake> = body["sticker_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(snowflake)
            .collect();
        if sticker_ids.len() > 3 {
            return Err(Refused::form("sticker_ids", "TOO_MANY_STICKERS"));
        }
        let meme = match snowflake(&body["favorite_meme_id"]) {
            Some(id) => Some(
                mutable
                    .chat
                    .memes
                    .iter()
                    .find(|meme| snowflake(&meme["id"]) == Some(id))
                    .cloned()
                    .ok_or_else(|| {
                        Refused::new(404, "UNKNOWN_FAVORITE_MEME", "Unknown saved media")
                    })?,
            ),
            None => None,
        };
        let reference = &body["message_reference"];
        let forward = reference["type"].as_u64() == Some(1);
        if content.is_empty()
            && new_files.is_empty()
            && sticker_ids.is_empty()
            && meme.is_none()
            && !forward
        {
            return Err(Refused::new(
                400,
                "CANNOT_SEND_EMPTY_MESSAGE",
                "Cannot send an empty message",
            ));
        }

        let flags = body["flags"].as_u64().unwrap_or(0) & SENDABLE_FLAGS;
        if flags & VOICE_MESSAGE != 0 {
            validate_voice_message(
                body,
                &content,
                &new_files,
                !sticker_ids.is_empty(),
                meme.is_some(),
                limits.max_voice_duration,
            )?;
        }
        let author = author.unwrap_or_else(|| self.author.clone());
        let mut message = self.new_message(&mut mutable, channel, &author, DEFAULT, &content);
        if let Some(forced) = forced {
            message["id"] = json!(forced);
            message["timestamp"] = json!(forced.timestamp());
        }
        let id = snowflake(&message["id"]).unwrap_or_default();
        message["flags"] = json!(flags);
        if let Some(nonce) = body["nonce"].as_str() {
            message["nonce"] = json!(nonce);
        }
        // The API keeps `tts` only with SEND_TTS_MESSAGES in a guild channel, always in a DM
        // (`MessageSendService.ts:268-273`; read aloud Task 14).
        let may_tts = self
            .my_permissions(&mutable, channel)
            .is_none_or(|permissions| permissions.contains(Permissions::SEND_TTS_MESSAGES));
        if body["tts"].as_bool() == Some(true) && may_tts {
            message["tts"] = json!(true);
        }

        // Reply or forward.
        if !reference.is_null() {
            let target_channel = snowflake(&reference["channel_id"]).unwrap_or(channel);
            let target_id = snowflake(&reference["message_id"]).ok_or_else(unknown_message)?;
            let target = mutable
                .history
                .get(&target_channel)
                .and_then(|messages| messages.iter().find(|(at, _)| *at == target_id))
                .map(|(_, message)| message.clone())
                .ok_or_else(unknown_message)?;
            let target_guild = self.guild_of_in(&mutable, target_channel).flatten();
            let mut stored_reference = json!({
                "channel_id": target_channel,
                "message_id": target_id,
                "type": if forward { 1 } else { 0 },
            });
            if let Some(guild) = target_guild {
                stored_reference["guild_id"] = json!(guild);
            }
            message["message_reference"] = stored_reference;
            if forward {
                if !content.is_empty() {
                    return Err(Refused::form("content", "FORWARD_CANNOT_HAVE_CONTENT"));
                }
                let mut snapshot = Map::new();
                for key in [
                    "content",
                    "timestamp",
                    "edited_timestamp",
                    "mentions",
                    "mention_roles",
                    "embeds",
                    "attachments",
                    "stickers",
                    "type",
                    "flags",
                ] {
                    if let Some(value) = target.get(key) {
                        snapshot.insert(key.to_owned(), value.clone());
                    }
                }
                message["message_snapshots"] = json!([Value::Object(snapshot)]);
            } else {
                message["type"] = json!(REPLY);
                let mut referenced = target.clone();
                if let Some(referenced) = referenced.as_object_mut() {
                    referenced.remove("referenced_message");
                }
                message["referenced_message"] = referenced;
                // A reply mentions its target's author unless `replied_user` is false.
                let replied = body["allowed_mentions"]["replied_user"].as_bool() != Some(false);
                if replied
                    && let Some(author) = target.get("author").cloned()
                    && let Some(mentions) = message["mentions"].as_array_mut()
                    && !mentions.iter().any(|user| user["id"] == author["id"])
                {
                    mentions.push(author);
                }
            }
        }

        // Stickers of the scenario's guilds.
        let mut stickers = Vec::new();
        for sticker in &sticker_ids {
            let (name, animated) = self
                .chat
                .stickers
                .get(sticker)
                .cloned()
                .ok_or_else(|| Refused::new(404, "UNKNOWN_STICKER", "Unknown Sticker"))?;
            stickers.push(json!({"id": sticker, "name": name, "animated": animated}));
        }
        message["stickers"] = json!(stickers);

        // Attachments get ids, URLs on this server and, for pictures, their size.
        let mut attachments = Vec::new();
        for (offset, (file, item)) in new_files.into_iter().enumerate() {
            let attachment_id =
                Snowflake(id.0.saturating_sub(1000 << TIMESTAMP_SHIFT) + offset as u64);
            let filename = item["filename"]
                .as_str()
                .map_or(file.filename.clone(), str::to_owned);
            let url = format!(
                "{}media/attachments/{channel}/{attachment_id}/{}",
                self.instance, filename
            );
            let mut attachment = json!({
                "id": attachment_id,
                "filename": filename,
                "title": item["title"].as_str(),
                "description": item["description"].as_str(),
                "content_type": file.content_type,
                "content_hash": null,
                "size": file.bytes.len(),
                "url": url,
                "proxy_url": url,
                "flags": item["flags"].as_u64().unwrap_or(0),
                "nsfw": false,
                "expires_at": null,
            });
            // A voice message's attachment keeps its length and waveform.
            if let Some(duration) = item["duration"].as_f64() {
                attachment["duration"] = json!(duration);
            }
            if let Some(waveform) = item["waveform"].as_str() {
                attachment["waveform"] = json!(waveform);
            }
            if let Ok(picture) = image::load_from_memory(&file.bytes) {
                attachment["width"] = json!(picture.width());
                attachment["height"] = json!(picture.height());
                mutable
                    .chat
                    .sizes
                    .insert(attachment_id, (picture.width(), picture.height()));
            }
            if file.content_type == "image/gif" {
                attachment["flags"] =
                    json!(attachment["flags"].as_u64().unwrap_or(0) | IS_ANIMATED);
            }
            mutable.chat.files.insert(
                attachment_id,
                (file.content_type.clone(), Arc::clone(&file.bytes)),
            );
            attachments.push(attachment);
        }
        if let Some(meme) = meme {
            let mut attachment = json!({
                "id": meme["attachment_id"],
                "filename": meme["filename"],
                "title": null,
                "description": meme["alt_text"],
                "content_type": meme["content_type"],
                "content_hash": meme["content_hash"],
                "size": meme["size"],
                "url": meme["url"],
                "proxy_url": meme["url"],
                "flags": 0,
                "nsfw": false,
                "expires_at": null,
            });
            for key in ["width", "height", "placeholder", "duration"] {
                if !meme[key].is_null() {
                    attachment[key] = meme[key].clone();
                }
            }
            attachments.push(attachment);
        }
        message["attachments"] = json!(attachments);

        let unfurl = (flags & SUPPRESS_EMBEDS == 0)
            .then(|| first_link(&content))
            .flatten()
            .map(|link| (link, self.chat.unfurl_delay));
        self.store_and_announce(&mut mutable, guild, message.clone());
        Ok(Sent { message, unfurl })
    }

    /// The unfurl of a sent link: the link embed, then `MESSAGE_UPDATE` with the whole message,
    /// as the unfurler does (`MESSAGE_UPDATE` is always the full message, spec §3.1).
    pub(crate) fn unfurl(&self, channel: Snowflake, id: Snowflake, link: &str) {
        let guild = self.guild_of(channel).flatten();
        let mut mutable = self.lock();
        let Some(message) = Self::find_mut(&mut mutable, channel, id) else {
            return;
        };
        if message["flags"].as_u64().unwrap_or(0) & SUPPRESS_EMBEDS != 0 {
            return;
        }
        let host = url::Url::parse(link)
            .ok()
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_default();
        let thumbnail = format!("{}media/external/unfurl/{host}/preview.png", self.instance);
        message["embeds"] = json!([{
            "type": "link",
            "url": link,
            "title": format!("{host}: a page"),
            "description": "A link preview from the devserver's unfurler.",
            "provider": {"name": host, "url": format!("https://{host}")},
            "thumbnail": {
                "url": link,
                "proxy_url": thumbnail,
                "content_type": "image/png",
                "width": 1200,
                "height": 630,
                "flags": 0,
            },
        }]);
        let d = self.event_of(guild, message);
        drop(mutable);
        self.dispatch("MESSAGE_UPDATE", d);
    }

    /// `PATCH /channels/{c}/messages/{m}` (`MessageEditService.ts`, `MessageProcessingService.ts:264-295`):
    /// the author changes anything; others only `flags` (suppress embeds, with MANAGE_MESSAGES).
    pub(crate) fn edit_message(
        &self,
        channel: Snowflake,
        id: Snowflake,
        body: &Value,
    ) -> Result<Value> {
        let guild = self.chat_channel(channel)?;
        let limits = self.chat.limits();
        let mut mutable = self.lock();
        let permissions = self.my_permissions(&mutable, channel);
        let me = json!(self.me_id);
        let message = Self::find_mut(&mut mutable, channel, id).ok_or_else(unknown_message)?;
        let r#type = message["type"].as_u64().unwrap_or(0);
        if r#type != DEFAULT && r#type != REPLY {
            return Err(system_message());
        }
        let mine = message["author"]["id"] == me;
        let changes_content = body.get("content").is_some_and(|c| !c.is_null())
            || body.get("attachments").is_some_and(|a| !a.is_null());
        if !mine
            && (changes_content
                || !permissions.is_some_and(|p| p.contains(Permissions::MANAGE_MESSAGES)))
        {
            return Err(Refused::new(
                403,
                "CANNOT_EDIT_OTHER_USER_MESSAGE",
                "Cannot edit a message authored by another user",
            ));
        }
        if let Some(content) = body["content"].as_str() {
            if utf16_len(content) > limits.max_message_length {
                return Err(Refused::form("content", "CONTENT_EXCEEDS_MAX_LENGTH"));
            }
            message["content"] = json!(content);
            message["edited_timestamp"] = json!(now_iso());
        }
        if let Some(flags) = body["flags"].as_u64() {
            let kept = message["flags"].as_u64().unwrap_or(0) & !SENDABLE_FLAGS;
            message["flags"] = json!(kept | (flags & SENDABLE_FLAGS));
            if flags & SUPPRESS_EMBEDS != 0 {
                message["embeds"] = json!([]);
            }
        }
        if let Some(keep) = body["attachments"].as_array() {
            let ids: HashSet<String> = keep
                .iter()
                .filter_map(|item| match &item["id"] {
                    Value::String(id) => Some(id.clone()),
                    Value::Number(id) => Some(id.to_string()),
                    _ => None,
                })
                .collect();
            if let Some(attachments) = message["attachments"].as_array_mut() {
                attachments.retain(|attachment| {
                    attachment["id"].as_str().is_some_and(|id| ids.contains(id))
                });
            }
        }
        let content_now = message["content"].as_str().unwrap_or_default().to_owned();
        let empty = content_now.is_empty()
            && message["attachments"].as_array().is_none_or(Vec::is_empty)
            && message["stickers"].as_array().is_none_or(Vec::is_empty);
        if empty {
            return Err(Refused::new(
                400,
                "CANNOT_SEND_EMPTY_MESSAGE",
                "Cannot send an empty message",
            ));
        }
        let answer = message.clone();
        let d = self.event_of(guild, &answer);
        drop(mutable);
        self.dispatch("MESSAGE_UPDATE", d);
        Ok(answer)
    }

    /// `DELETE /channels/{c}/messages/{m}` (`MessageDeleteService.ts`): the author, or
    /// MANAGE_MESSAGES in a guild.
    pub(crate) fn delete_message(&self, channel: Snowflake, id: Snowflake) -> Result<()> {
        let guild = self.chat_channel(channel)?;
        let mut mutable = self.lock();
        let permissions = self.my_permissions(&mutable, channel);
        let messages = mutable
            .history
            .get_mut(&channel)
            .ok_or_else(unknown_message)?;
        let at = messages
            .iter()
            .position(|(message, _)| *message == id)
            .ok_or_else(unknown_message)?;
        let mine = messages[at].1["author"]["id"] == json!(self.me_id);
        if !mine && !permissions.is_some_and(|p| p.contains(Permissions::MANAGE_MESSAGES)) {
            return Err(missing_permissions());
        }
        messages.remove(at);
        mutable.chat.reactions.remove(&id);
        let was_pinned = mutable
            .chat
            .pins
            .get_mut(&channel)
            .map(|pins| {
                let before = pins.len();
                pins.retain(|(pinned, _)| *pinned != id);
                before != pins.len()
            })
            .unwrap_or(false);
        let mut d = json!({"id": id, "channel_id": channel});
        if let Some(guild) = guild {
            d["guild_id"] = json!(guild);
        }
        let last_pin = mutable.chat.last_pin.get(&channel).cloned();
        drop(mutable);
        self.dispatch("MESSAGE_DELETE", d);
        if was_pinned {
            self.pins_update(guild, channel, last_pin);
        }
        Ok(())
    }

    /// `DELETE /channels/{c}/messages/{m}/attachments/{a}`: the author removes one file.
    pub(crate) fn delete_attachment(
        &self,
        channel: Snowflake,
        id: Snowflake,
        attachment: Snowflake,
    ) -> Result<()> {
        let guild = self.chat_channel(channel)?;
        let mut mutable = self.lock();
        let me = json!(self.me_id);
        let message = Self::find_mut(&mut mutable, channel, id).ok_or_else(unknown_message)?;
        if message["author"]["id"] != me {
            return Err(missing_permissions());
        }
        let attachments = message["attachments"]
            .as_array_mut()
            .ok_or_else(|| Refused::new(404, "UNKNOWN_ATTACHMENT", "Unknown Attachment"))?;
        let before = attachments.len();
        attachments.retain(|item| snowflake(&item["id"]) != Some(attachment));
        if attachments.len() == before {
            return Err(Refused::new(
                404,
                "UNKNOWN_ATTACHMENT",
                "Unknown Attachment",
            ));
        }
        let d = self.event_of(guild, message);
        drop(mutable);
        self.dispatch("MESSAGE_UPDATE", d);
        Ok(())
    }

    // ---- uploads ---------------------------------------------------------------------------

    /// `POST /channels/{id}/attachments` (`AttachmentUploadService.ts:180-288`).
    pub(crate) fn presign(&self, channel: Snowflake, body: &Value) -> Result<Value> {
        self.chat_channel(channel)?;
        if !self.chat.presigned {
            return Err(Refused::new(
                403,
                "FEATURE_TEMPORARILY_DISABLED",
                "This feature is temporarily disabled",
            ));
        }
        let limits = self.chat.limits();
        let mut mutable = self.lock();
        self.require(
            &mutable,
            channel,
            Permissions::SEND_MESSAGES | Permissions::ATTACH_FILES,
        )?;
        let items = body["attachments"]
            .as_array()
            .filter(|items| !items.is_empty() && items.len() <= limits.max_attachments)
            .ok_or_else(|| Refused::form("attachments", "INVALID_MESSAGE_DATA"))?;
        if items
            .iter()
            .any(|item| item["file_size"].as_u64().unwrap_or(u64::MAX) > limits.max_file_size)
        {
            return Err(Refused::new(
                400,
                "FILE_SIZE_TOO_LARGE",
                "The file is too large",
            ));
        }
        // The security tests' step can name another world's origin (`http::Elsewhere`).
        let uploads_at = self
            .elsewhere
            .uploads()
            .unwrap_or_else(|| self.instance.clone());
        let mut answers = Vec::new();
        for item in items {
            let filename = item["filename"].as_str().unwrap_or("file");
            let size = item["file_size"].as_u64().unwrap_or(0);
            let content_type = crate::uploads::content_type_of(filename);
            let mut answer = json!({
                "id": item["id"],
                "filename": filename,
                "file_size": size,
                "content_type": content_type,
            });
            match mutable.chat.bucket.presign(&uploads_at, size, content_type) {
                Presigned::Single { key, url } => {
                    answer["upload_mode"] = json!("singlepart");
                    answer["upload_filename"] = json!(key);
                    answer["upload_url"] = json!(url);
                }
                Presigned::Multipart {
                    key,
                    upload_id,
                    part_size,
                    urls,
                } => {
                    answer["upload_mode"] = json!("multipart");
                    answer["upload_filename"] = json!(key);
                    answer["upload_id"] = json!(upload_id);
                    answer["part_size"] = json!(part_size);
                    answer["parts"] = urls
                        .into_iter()
                        .enumerate()
                        .map(|(index, url)| json!({"part_number": index + 1, "upload_url": url}))
                        .collect();
                }
            }
            answers.push(answer);
        }
        Ok(json!({"attachments": answers}))
    }

    /// Whether this presigned `PUT` (`put`) or multipart send is one of the first ones the
    /// scenario refuses (`[textchat] upload_failures`): counts it down.
    /// How long a presigned `PUT` takes to answer (`[textchat] upload_delay_ms`).
    pub(crate) fn upload_delay(&self) -> Duration {
        self.chat.upload_delay
    }

    pub(crate) fn take_upload_failure(&self, put: bool) -> bool {
        let counter = if put {
            &self.chat.put_failures
        } else {
            &self.chat.send_failures
        };
        counter
            .fetch_update(
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
                |left| left.checked_sub(1),
            )
            .is_ok()
    }

    /// `PUT <upload URL>`: no token, the URL is the credential.
    pub(crate) fn put_upload(&self, token: &str, body: &[u8]) -> Result<String, BucketError> {
        self.lock().chat.bucket.put(token, body)
    }

    /// `POST /channels/{id}/attachments/complete`.
    pub(crate) fn complete_uploads(&self, channel: Snowflake, body: &Value) -> Result<Value> {
        self.chat_channel(channel)?;
        if !self.chat.presigned {
            return Err(Refused::new(
                403,
                "FEATURE_TEMPORARILY_DISABLED",
                "This feature is temporarily disabled",
            ));
        }
        let mut mutable = self.lock();
        let mut done = Vec::new();
        for upload in body["uploads"].as_array().into_iter().flatten() {
            let key = upload["upload_filename"].as_str().unwrap_or_default();
            let upload_id = upload["upload_id"].as_str().unwrap_or_default();
            mutable
                .chat
                .bucket
                .complete(key, upload_id)
                .map_err(|_| Refused::form("uploads", "UPLOAD_NOT_FOUND"))?;
            done.push(json!({"upload_filename": key}));
        }
        Ok(json!({"uploads": done}))
    }

    /// `POST /attachments/refresh-urls`: every attachment URL of this instance comes back
    /// re-signed (a fresh `ex` and `is`; the media route checks only `ex`), the others as they
    /// are.
    pub(crate) fn refresh_urls(&self, body: &Value) -> Result<Value> {
        let urls = body["attachment_urls"]
            .as_array()
            .filter(|urls| !urls.is_empty() && urls.len() <= 50)
            .ok_or_else(|| Refused::form("attachment_urls", "INVALID_MESSAGE_DATA"))?;
        let refreshed: Vec<Value> = urls
            .iter()
            .filter_map(Value::as_str)
            .map(|original| json!({"original": original, "refreshed": self.re_sign(original)}))
            .collect();
        Ok(json!({"refreshed_urls": refreshed}))
    }

    /// `original` with a fresh signature when it is one of this instance's attachment URLs.
    fn re_sign(&self, original: &str) -> String {
        let Ok(mut url) = url::Url::parse(original) else {
            return original.to_owned();
        };
        let ours = url.host_str() == self.instance.host_str()
            && url.port_or_known_default() == self.instance.port_or_known_default()
            && url.path().starts_with("/media/attachments/");
        if !ours {
            return original.to_owned();
        }
        let now = unix_now();
        let kept: Vec<(String, String)> = url
            .query_pairs()
            .filter(|(key, _)| !matches!(key.as_ref(), "ex" | "is" | "hm"))
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        url.query_pairs_mut()
            .clear()
            .extend_pairs(kept)
            .append_pair("ex", &format!("{:08x}", now + SIGNED_URL_TTL_SECS))
            .append_pair("is", &format!("{now:08x}"))
            .append_pair("hm", "devserver");
        url.into()
    }

    /// The bytes of `/media/attachments/{channel}/{attachment}/{name}`: an uploaded file, or
    /// `None` (then a picture or clip is drawn).
    pub(crate) fn attachment_file(&self, attachment: Snowflake) -> Option<(String, Arc<[u8]>)> {
        self.lock().chat.files.get(&attachment).cloned()
    }

    /// The width and height of a known attachment.
    pub(crate) fn attachment_size(&self, attachment: Snowflake) -> Option<(u32, u32)> {
        self.lock().chat.sizes.get(&attachment).copied()
    }

    // ---- reactions -------------------------------------------------------------------------

    /// Parses a reaction path's emoji: `name:id` of a known custom emoji, or a Unicode emoji
    /// (`MessageReactionService.ts`, `parseAndValidateEmoji`).
    fn parse_emoji(&self, raw: &str) -> Result<Value> {
        if let Some((name, id)) = raw.rsplit_once(':') {
            let id: Snowflake = id
                .parse()
                .map_err(|_| Refused::form("emoji", "NOT_A_VALID_UNICODE_EMOJI"))?;
            let animated = self
                .chat
                .emojis
                .get(&id)
                .copied()
                .ok_or_else(|| Refused::new(400, "UNKNOWN_EMOJI", "Unknown Emoji"))?;
            let mut emoji = json!({"id": id, "name": name});
            if animated {
                emoji["animated"] = json!(true);
            }
            return Ok(emoji);
        }
        if plausible_unicode_emoji(raw) {
            Ok(json!({"name": raw}))
        } else {
            Err(Refused::form("emoji", "NOT_A_VALID_UNICODE_EMOJI"))
        }
    }

    fn rewrite_reactions(mutable: &mut Mutable, channel: Snowflake, id: Snowflake, me: Snowflake) {
        let reactions: Vec<Value> = mutable
            .chat
            .reactions
            .get(&id)
            .into_iter()
            .flatten()
            .filter(|reaction| reaction.count() > 0)
            .map(|reaction| {
                let mut value = json!({"emoji": reaction.emoji, "count": reaction.count()});
                if reaction.users.contains(&me) {
                    value["me"] = json!(true);
                }
                value
            })
            .collect();
        if let Some(states) = mutable.chat.reactions.get_mut(&id) {
            states.retain(|reaction| reaction.count() > 0);
        }
        if let Some(message) = Self::find_mut(mutable, channel, id)
            && let Some(object) = message.as_object_mut()
        {
            if reactions.is_empty() {
                object.remove("reactions");
            } else {
                object.insert("reactions".to_owned(), Value::Array(reactions));
            }
        }
    }

    /// Adds `users`' reactions; returns the users that were not reacting yet.
    fn add_reactions(
        &self,
        mutable: &mut Mutable,
        channel: Snowflake,
        id: Snowflake,
        emoji: &Value,
        users: &[Snowflake],
        check: bool,
    ) -> Result<Vec<Snowflake>> {
        if Self::find_mut(mutable, channel, id).is_none() {
            return Err(unknown_message());
        }
        let key = emoji_key(emoji);
        let limits = self.chat.limits();
        let permissions = self.my_permissions(mutable, channel);
        let states = mutable.chat.reactions.entry(id).or_default();
        let existing = states.iter().position(|reaction| reaction.key() == key);
        if check && existing.is_none() {
            if permissions.is_some_and(|p| !p.contains(Permissions::ADD_REACTIONS)) {
                return Err(missing_permissions());
            }
            if states.len() >= limits.max_reactions {
                return Err(Refused::new(
                    400,
                    "MAX_REACTIONS",
                    "Maximum number of reactions reached",
                ));
            }
        }
        let at = match existing {
            Some(at) => at,
            None => {
                states.push(ReactionState {
                    emoji: emoji.clone(),
                    users: Vec::new(),
                    anonymous: 0,
                });
                states.len() - 1
            }
        };
        let mut added = Vec::new();
        for user in users {
            if !states[at].users.contains(user) {
                states[at].users.push(*user);
                added.push(*user);
            }
        }
        Self::rewrite_reactions(mutable, channel, id, self.me_id);
        Ok(added)
    }

    fn reaction_event(
        &self,
        guild: Option<Snowflake>,
        channel: Snowflake,
        id: Snowflake,
        user: Snowflake,
        emoji: &Value,
    ) -> Value {
        let mut d = json!({
            "channel_id": channel,
            "message_id": id,
            "user_id": user,
            "emoji": emoji,
        });
        if let Some(guild) = guild {
            d["guild_id"] = json!(guild);
            if let Some(member) = self
                .members
                .member(guild, user)
                .and_then(|member| serde_json::to_value(member).ok())
            {
                d["member"] = member;
            }
        }
        d
    }

    /// `PUT .../reactions/{emoji}/@me` (`MessageReactionService.ts:165-252`): echoed as
    /// `MESSAGE_REACTION_ADD`, the gateway's batch of one.
    pub(crate) fn react(&self, channel: Snowflake, id: Snowflake, raw: &str) -> Result<()> {
        let guild = self.chat_channel(channel)?;
        let emoji = self.parse_emoji(raw)?;
        let mut mutable = self.lock();
        self.require(&mutable, channel, Permissions::READ_MESSAGE_HISTORY)?;
        let added = self.add_reactions(&mut mutable, channel, id, &emoji, &[self.me_id], true)?;
        drop(mutable);
        if !added.is_empty() {
            self.dispatch(
                "MESSAGE_REACTION_ADD",
                self.reaction_event(guild, channel, id, self.me_id, &emoji),
            );
        }
        Ok(())
    }

    /// `DELETE .../reactions/{emoji}/@me` and `.../{emoji}/{user}` (the latter needs
    /// MANAGE_MESSAGES in a guild).
    pub(crate) fn unreact(
        &self,
        channel: Snowflake,
        id: Snowflake,
        raw: &str,
        user: Snowflake,
    ) -> Result<()> {
        let guild = self.chat_channel(channel)?;
        let emoji = self.parse_emoji(raw)?;
        let key = emoji_key(&emoji);
        let mut mutable = self.lock();
        if user != self.me_id {
            self.require(&mutable, channel, Permissions::MANAGE_MESSAGES)?;
        }
        if Self::find_mut(&mut mutable, channel, id).is_none() {
            return Err(unknown_message());
        }
        let mut removed = false;
        if let Some(state) = mutable
            .chat
            .reactions
            .get_mut(&id)
            .and_then(|states| states.iter_mut().find(|reaction| reaction.key() == key))
        {
            let before = state.users.len();
            state.users.retain(|reactor| *reactor != user);
            removed = before != state.users.len();
        }
        Self::rewrite_reactions(&mut mutable, channel, id, self.me_id);
        drop(mutable);
        if removed {
            self.dispatch(
                "MESSAGE_REACTION_REMOVE",
                self.reaction_event(guild, channel, id, user, &emoji),
            );
        }
        Ok(())
    }

    /// `DELETE .../reactions/{emoji}` and `DELETE .../reactions` (MANAGE_MESSAGES).
    pub(crate) fn clear_reactions(
        &self,
        channel: Snowflake,
        id: Snowflake,
        raw: Option<&str>,
    ) -> Result<()> {
        let guild = self.chat_channel(channel)?;
        let emoji = raw.map(|raw| self.parse_emoji(raw)).transpose()?;
        let mut mutable = self.lock();
        self.require(&mutable, channel, Permissions::MANAGE_MESSAGES)?;
        if Self::find_mut(&mut mutable, channel, id).is_none() {
            return Err(unknown_message());
        }
        match &emoji {
            Some(emoji) => {
                let key = emoji_key(emoji);
                if let Some(states) = mutable.chat.reactions.get_mut(&id) {
                    states.retain(|reaction| reaction.key() != key);
                }
            }
            None => {
                mutable.chat.reactions.remove(&id);
            }
        }
        Self::rewrite_reactions(&mut mutable, channel, id, self.me_id);
        drop(mutable);
        let mut d = json!({"channel_id": channel, "message_id": id});
        if let Some(guild) = guild {
            d["guild_id"] = json!(guild);
        }
        match emoji {
            Some(emoji) => {
                d["emoji"] = emoji;
                self.dispatch("MESSAGE_REACTION_REMOVE_EMOJI", d);
            }
            None => self.dispatch("MESSAGE_REACTION_REMOVE_ALL", d),
        }
        Ok(())
    }

    /// `GET .../reactions/{emoji}/users?limit=&after=` → `{items, has_more, next_after}`.
    pub(crate) fn reaction_users(
        &self,
        channel: Snowflake,
        id: Snowflake,
        raw: &str,
        limit: usize,
        after: Option<Snowflake>,
    ) -> Result<Value> {
        self.chat_channel(channel)?;
        let emoji = self.parse_emoji(raw)?;
        let key = emoji_key(&emoji);
        let mut mutable = self.lock();
        if Self::find_mut(&mut mutable, channel, id).is_none() {
            return Err(unknown_message());
        }
        let mut users: Vec<Snowflake> = mutable
            .chat
            .reactions
            .get(&id)
            .and_then(|states| states.iter().find(|reaction| reaction.key() == key))
            .map(|reaction| reaction.users.clone())
            .unwrap_or_default();
        drop(mutable);
        users.sort();
        users.retain(|user| after.is_none_or(|after| *user > after));
        let limit = limit.clamp(1, 100);
        let has_more = users.len() > limit;
        users.truncate(limit);
        let items: Vec<Value> = users
            .iter()
            .filter_map(|user| self.user_partial(*user))
            .collect();
        let next_after = if has_more {
            users.last().map(|user| json!(user))
        } else {
            None
        };
        Ok(json!({"items": items, "has_more": has_more, "next_after": next_after}))
    }

    // ---- pins ------------------------------------------------------------------------------

    fn pins_update(&self, guild: Option<Snowflake>, channel: Snowflake, last: Option<String>) {
        let mut d = json!({"channel_id": channel, "last_pin_timestamp": last});
        if let Some(guild) = guild {
            d["guild_id"] = json!(guild);
        }
        self.dispatch("CHANNEL_PINS_UPDATE", d);
    }

    /// `PUT|DELETE /channels/{c}/pins/{m}` (`MessagePinService.ts:123-180`): PIN_MESSAGES in a
    /// guild, only DEFAULT and REPLY messages. Pinning sends `CHANNEL_PINS_UPDATE`, the type 6
    /// system message and `MESSAGE_UPDATE`; unpinning the first and the last.
    pub(crate) fn pin(&self, channel: Snowflake, id: Snowflake, pinned: bool) -> Result<()> {
        let guild = self.chat_channel(channel)?;
        let mut mutable = self.lock();
        self.require(&mutable, channel, Permissions::PIN_MESSAGES)?;
        let message = Self::find_mut(&mut mutable, channel, id).ok_or_else(unknown_message)?;
        let r#type = message["type"].as_u64().unwrap_or(0);
        if r#type != DEFAULT && r#type != REPLY {
            return Err(system_message());
        }
        if message["pinned"].as_bool() == Some(pinned) {
            return Ok(());
        }
        message["pinned"] = json!(pinned);
        let update = self.event_of(guild, message);
        let now = now_iso();
        if pinned {
            mutable
                .chat
                .pins
                .entry(channel)
                .or_default()
                .insert(0, (id, now.clone()));
            mutable.chat.last_pin.insert(channel, now);
        } else if let Some(pins) = mutable.chat.pins.get_mut(&channel) {
            pins.retain(|(pinned, _)| *pinned != id);
        }
        let last = mutable.chat.last_pin.get(&channel).cloned();
        self.pins_update(guild, channel, last);
        if pinned {
            let reference = json!({"channel_id": channel, "message_id": id, "type": 0});
            self.system_message(
                &mut mutable,
                guild,
                channel,
                CHANNEL_PINNED_MESSAGE,
                Vec::new(),
                Some(reference),
            );
        }
        drop(mutable);
        self.dispatch("MESSAGE_UPDATE", update);
        Ok(())
    }

    /// `GET /channels/{id}/messages/pins?limit=&before=` (`MessagePinService.ts:60-120`): newest
    /// pin first, `before` an ISO pin time; the messages without `referenced_message` and
    /// `reactions`.
    pub(crate) fn pins(
        &self,
        channel: Snowflake,
        limit: usize,
        before: Option<&str>,
    ) -> Result<Value> {
        self.chat_channel(channel)?;
        let mut mutable = self.lock();
        self.require(&mutable, channel, Permissions::READ_MESSAGE_HISTORY)?;
        let pins = mutable.chat.pins.get(&channel).cloned().unwrap_or_default();
        let limit = limit.clamp(1, 50);
        let mut items = Vec::new();
        let mut has_more = false;
        for (id, at) in pins
            .iter()
            .filter(|(_, at)| before.is_none_or(|before| at.as_str() < before))
        {
            if items.len() == limit {
                has_more = true;
                break;
            }
            let Some(message) = Self::find_mut(&mut mutable, channel, *id) else {
                continue;
            };
            let mut message = message.clone();
            if let Some(object) = message.as_object_mut() {
                object.remove("referenced_message");
                object.remove("reactions");
            }
            items.push(json!({"message": message, "pinned_at": at}));
        }
        Ok(json!({"items": items, "has_more": has_more}))
    }

    /// `POST /channels/{id}/pins/ack`: `CHANNEL_PINS_ACK` to the user's sessions.
    pub(crate) fn ack_pins(&self, channel: Snowflake) -> Result<()> {
        self.chat_channel(channel)?;
        self.dispatch(
            "CHANNEL_PINS_ACK",
            json!({"channel_id": channel, "timestamp": now_iso()}),
        );
        Ok(())
    }

    // ---- bookmarks and mentions -------------------------------------------------------------

    /// `GET /users/@me/saved-messages` (`SavedMessageEntryResponse`).
    pub(crate) fn saved_messages(&self, limit: usize) -> Value {
        let mutable = self.lock();
        let entries: Vec<Value> = mutable
            .chat
            .saved
            .iter()
            .take(limit.clamp(1, 50))
            .map(|id| match Self::find_any(&mutable, *id) {
                Some((channel, message)) => json!({
                    "id": id,
                    "channel_id": channel,
                    "message_id": id,
                    "status": "available",
                    "message": message,
                }),
                None => json!({
                    "id": id,
                    "channel_id": id,
                    "message_id": id,
                    "status": "missing_permissions",
                    "message": null,
                }),
            })
            .collect();
        Value::Array(entries)
    }

    /// `GET /channels/{c}/messages/{m}`, with the user's bookmark when `with_saved`.
    pub(crate) fn message(
        &self,
        channel: Snowflake,
        id: Snowflake,
        with_saved: bool,
    ) -> Result<Value> {
        let mut mutable = self.lock();
        let mut message = Self::find_mut(&mut mutable, channel, id)
            .ok_or_else(unknown_message)?
            .clone();
        if with_saved {
            message["saved"] = json!(mutable.chat.saved.contains(&id));
        }
        Ok(message)
    }

    /// `POST /users/@me/saved-messages` (204; `SAVED_MESSAGE_CREATE` carries the message).
    pub(crate) fn save_message(&self, body: &Value) -> Result<()> {
        let id = snowflake(&body["message_id"]).ok_or_else(unknown_message)?;
        let channel = snowflake(&body["channel_id"]).ok_or_else(unknown_channel)?;
        let mut mutable = self.lock();
        let message = Self::find_mut(&mut mutable, channel, id)
            .ok_or_else(unknown_message)?
            .clone();
        if !mutable.chat.saved.contains(&id) {
            mutable.chat.saved.insert(0, id);
        }
        drop(mutable);
        self.dispatch("SAVED_MESSAGE_CREATE", message);
        Ok(())
    }

    /// `DELETE /users/@me/saved-messages/{id}` (204, `SAVED_MESSAGE_DELETE`).
    pub(crate) fn unsave_message(&self, id: Snowflake) -> Result<()> {
        let mut mutable = self.lock();
        let before = mutable.chat.saved.len();
        mutable.chat.saved.retain(|saved| *saved != id);
        if before == mutable.chat.saved.len() {
            return Err(unknown_message());
        }
        drop(mutable);
        self.dispatch("SAVED_MESSAGE_DELETE", json!({"message_id": id}));
        Ok(())
    }

    /// `GET /users/@me/mentions?limit=&before=&everyone=`: messages mentioning the user,
    /// newest first.
    pub(crate) fn mentions(
        &self,
        limit: usize,
        before: Option<Snowflake>,
        everyone: bool,
    ) -> Value {
        let mutable = self.lock();
        let me = json!(self.me_id);
        let mut found: Vec<&Value> = mutable
            .history
            .values()
            .flatten()
            .map(|(_, message)| message)
            .filter(|message| message["author"]["id"] != me)
            .filter(|message| {
                message["mentions"]
                    .as_array()
                    .is_some_and(|users| users.iter().any(|user| user["id"] == me))
                    || (everyone && message["mention_everyone"].as_bool() == Some(true))
            })
            .filter(|message| {
                snowflake(&message["id"]).is_some_and(|id| {
                    !mutable.chat.dismissed_mentions.contains(&id)
                        && before.is_none_or(|before| id < before)
                })
            })
            .collect();
        found.sort_by_key(|message| std::cmp::Reverse(snowflake(&message["id"])));
        found.truncate(limit.clamp(1, 100));
        Value::Array(found.into_iter().cloned().collect())
    }

    /// `DELETE /users/@me/mentions/{id}` (204, `RECENT_MENTION_DELETE`).
    pub(crate) fn dismiss_mention(&self, id: Snowflake) {
        self.lock().chat.dismissed_mentions.insert(id);
        self.dispatch("RECENT_MENTION_DELETE", json!({"message_id": id}));
    }

    // ---- DMs, group DMs and relationships ---------------------------------------------------

    /// `GET /users/@me/relationships`.
    pub(crate) fn relationships(&self) -> Value {
        Value::Array(self.lock().chat.relationships.clone())
    }

    fn is_friend(mutable: &Mutable, user: Snowflake) -> bool {
        mutable.chat.relationships.iter().any(|relationship| {
            snowflake(&relationship["id"]) == Some(user) && relationship["type"].as_u64() == Some(1)
        })
    }

    /// `POST /users/@me/channels {recipients}`: a new group DM owned by the user, announced
    /// with `CHANNEL_CREATE`. Every recipient must be a friend.
    pub(crate) fn create_group_dm(&self, body: &Value) -> Result<Value> {
        let recipients: Vec<Snowflake> = body["recipients"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(snowflake)
            .collect();
        if recipients.is_empty() || recipients.len() >= MAX_GROUP_DM_RECIPIENTS {
            return Err(Refused::new(
                400,
                "MAX_GROUP_DM_RECIPIENTS",
                "Too many recipients",
            ));
        }
        let mut mutable = self.lock();
        let mut users = Vec::new();
        for recipient in &recipients {
            if !Self::is_friend(&mutable, *recipient) {
                return Err(Refused::new(
                    400,
                    "NOT_FRIENDS_WITH_USER",
                    "You are not friends with this user",
                ));
            }
            users.push(
                self.user_partial(*recipient)
                    .ok_or_else(|| Refused::new(404, "UNKNOWN_USER", "Unknown User"))?,
            );
        }
        let id = Self::new_id(&mut mutable);
        let channel = json!({
            "id": id,
            "type": GROUP_DM,
            "name": null,
            "icon": null,
            "owner_id": self.me_id,
            "last_message_id": null,
            "last_pin_timestamp": null,
            "recipients": users,
            "nicks": {},
        });
        mutable.chat.private_channels.insert(id, channel.clone());
        mutable.extra_channels.insert(id, None);
        drop(mutable);
        self.dispatch("CHANNEL_CREATE", channel.clone());
        Ok(channel)
    }

    fn group_dm(mutable: &mut Mutable, channel: Snowflake) -> Result<&mut Value> {
        let value = mutable
            .chat
            .private_channels
            .get_mut(&channel)
            .ok_or_else(unknown_channel)?;
        if value["type"].as_u64() != Some(GROUP_DM) {
            return Err(Refused::new(
                400,
                "INVALID_CHANNEL_TYPE",
                "Invalid channel type",
            ));
        }
        Ok(value)
    }

    /// `PUT /channels/{id}/recipients/{user}` (`GroupDmOperationsService.ts:65-230`): friends
    /// only; `CHANNEL_RECIPIENT_ADD`, then the RECIPIENT_ADD system message.
    pub(crate) fn add_recipient(&self, channel: Snowflake, user: Snowflake) -> Result<()> {
        let mut mutable = self.lock();
        let count = Self::group_dm(&mut mutable, channel)?["recipients"]
            .as_array()
            .map_or(0, Vec::len);
        if !Self::is_friend(&mutable, user) {
            return Err(Refused::new(
                400,
                "NOT_FRIENDS_WITH_USER",
                "You are not friends with this user",
            ));
        }
        if count + 1 >= MAX_GROUP_DM_RECIPIENTS {
            return Err(Refused::new(
                400,
                "MAX_GROUP_DM_RECIPIENTS",
                "Too many recipients",
            ));
        }
        let partial = self
            .user_partial(user)
            .ok_or_else(|| Refused::new(404, "UNKNOWN_USER", "Unknown User"))?;
        let dm = Self::group_dm(&mut mutable, channel)?;
        let recipients = dm["recipients"]
            .as_array_mut()
            .ok_or_else(unknown_channel)?;
        if recipients
            .iter()
            .any(|recipient| recipient["id"] == partial["id"])
        {
            return Ok(());
        }
        recipients.push(partial.clone());
        self.dispatch(
            "CHANNEL_RECIPIENT_ADD",
            json!({"channel_id": channel, "user": partial}),
        );
        self.system_message(
            &mut mutable,
            None,
            channel,
            RECIPIENT_ADD,
            vec![partial],
            None,
        );
        Ok(())
    }

    /// `DELETE /channels/{id}/recipients/{user}`: the owner removes anyone, others only
    /// themselves; `CHANNEL_RECIPIENT_REMOVE`, the RECIPIENT_REMOVE system message, and for the
    /// user themself `CHANNEL_DELETE`.
    pub(crate) fn remove_recipient(&self, channel: Snowflake, user: Snowflake) -> Result<()> {
        let mut mutable = self.lock();
        let me = json!(self.me_id);
        let dm = Self::group_dm(&mut mutable, channel)?;
        if user != self.me_id && dm["owner_id"] != me {
            return Err(missing_permissions());
        }
        let partial = if user == self.me_id {
            self.author.clone()
        } else {
            let recipients = dm["recipients"]
                .as_array_mut()
                .ok_or_else(unknown_channel)?;
            let at = recipients
                .iter()
                .position(|recipient| snowflake(&recipient["id"]) == Some(user))
                .ok_or_else(|| Refused::form("user_id", "USER_NOT_IN_CHANNEL"))?;
            let removed = recipients.remove(at);
            if let Some(nicks) = dm["nicks"].as_object_mut() {
                nicks.remove(&user.to_string());
            }
            removed
        };
        if user == self.me_id {
            let removed = mutable.chat.private_channels.remove(&channel);
            drop(mutable);
            if let Some(removed) = removed {
                self.dispatch("CHANNEL_DELETE", removed);
            }
            return Ok(());
        }
        self.dispatch(
            "CHANNEL_RECIPIENT_REMOVE",
            json!({"channel_id": channel, "user": partial}),
        );
        self.system_message(
            &mut mutable,
            None,
            channel,
            RECIPIENT_REMOVE,
            vec![partial],
            None,
        );
        Ok(())
    }

    /// `PATCH /channels/{id}` for a group DM: `name` (`null` clears it) and `icon` (a `data:`
    /// URI, or `null`); `CHANNEL_UPDATE` and the system message of each change.
    pub(crate) fn edit_channel(&self, channel: Snowflake, body: &Value) -> Result<Value> {
        let guild = self.chat_channel(channel)?;
        let mut mutable = self.lock();
        if guild.is_some() || !mutable.chat.private_channels.contains_key(&channel) {
            // Guild channel settings are not modelled.
            return Err(missing_permissions());
        }
        let dm = Self::group_dm(&mut mutable, channel)?;
        let mut changes = Vec::new();
        if let Some(name) = body.get("name") {
            if name.as_str().is_some_and(|name| name.chars().count() > 100) {
                return Err(Refused::form("name", "STRING_LENGTH_INVALID"));
            }
            dm["name"] = name.clone();
            changes.push(CHANNEL_NAME_CHANGE);
        }
        if let Some(icon) = body.get("icon") {
            dm["icon"] = match icon {
                Value::Null => Value::Null,
                Value::String(uri) if uri.starts_with("data:image/") => {
                    json!(format!("{:016x}", uri.len().wrapping_mul(0x9e37_79b9)))
                }
                _ => return Err(Refused::form("icon", "INVALID_IMAGE")),
            };
            changes.push(CHANNEL_ICON_CHANGE);
        }
        let answer = dm.clone();
        self.dispatch("CHANNEL_UPDATE", answer.clone());
        for change in changes {
            let mut message =
                self.new_message(&mut mutable, channel, &self.author.clone(), change, "");
            if change == CHANNEL_NAME_CHANGE {
                message["content"] = answer["name"].clone();
                if message["content"].is_null() {
                    message["content"] = json!("");
                }
            }
            self.store_and_announce(&mut mutable, None, message);
        }
        Ok(answer)
    }

    /// `DELETE /channels/{id}`: closes a DM or leaves a group DM (`CHANNEL_DELETE`).
    pub(crate) fn close_channel(&self, channel: Snowflake) -> Result<()> {
        let kind = self
            .lock()
            .chat
            .private_channels
            .get(&channel)
            .map(|dm| dm["type"].as_u64());
        match kind {
            Some(Some(GROUP_DM)) => self.remove_recipient(channel, self.me_id),
            Some(_) => {
                let removed = self.lock().chat.private_channels.remove(&channel);
                if let Some(removed) = removed {
                    self.dispatch("CHANNEL_DELETE", removed);
                }
                Ok(())
            }
            None => {
                self.chat_channel(channel)?;
                Err(missing_permissions())
            }
        }
    }

    // ---- settings, saved media, expressions, GIFs --------------------------------------------

    /// `PATCH /users/@me/settings`: the fields sent replace the stored ones; the full settings
    /// come back and go out as `USER_SETTINGS_UPDATE`.
    pub(crate) fn patch_settings(&self, body: &Value) -> Result<Value> {
        let Some(changes) = body.as_object() else {
            return Err(Refused::form("settings", "INVALID_MESSAGE_DATA"));
        };
        crate::shell::check_settings_patch(changes)?;
        let mut mutable = self.lock();
        if !mutable.chat.settings.is_object() {
            mutable.chat.settings = json!({});
        }
        for (key, value) in changes {
            if key == "synced_preferences_base_hash" {
                continue;
            }
            mutable.chat.settings[key] = value.clone();
        }
        let settings = mutable.chat.settings.clone();
        drop(mutable);
        self.dispatch("USER_SETTINGS_UPDATE", settings.clone());
        // The gateway republishes the presence from the settings (`presence.erl`).
        self.presence.settings_changed(changes);
        Ok(settings)
    }

    /// `GET /users/@me/memes`.
    pub(crate) fn memes(&self) -> Value {
        Value::Array(self.lock().chat.memes.clone())
    }

    /// `POST /channels/{c}/messages/{m}/memes` (201, `FAVORITE_MEME_CREATE`): an attachment
    /// (`attachment_id`) or an embed's media (`embed_index`) of a message, saved.
    pub(crate) fn save_meme(
        &self,
        channel: Snowflake,
        id: Snowflake,
        body: &Value,
    ) -> Result<Value> {
        self.chat_channel(channel)?;
        let name = body["name"]
            .as_str()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| Refused::form("name", "STRING_LENGTH_INVALID"))?;
        let mut mutable = self.lock();
        let message = Self::find_mut(&mut mutable, channel, id)
            .ok_or_else(unknown_message)?
            .clone();
        let media = if let Some(attachment) = snowflake(&body["attachment_id"]) {
            message["attachments"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|item| snowflake(&item["id"]) == Some(attachment))
                .cloned()
                .ok_or_else(|| Refused::new(404, "UNKNOWN_ATTACHMENT", "Unknown Attachment"))?
        } else if let Some(index) = body["embed_index"].as_u64() {
            let embed = message["embeds"]
                .get(usize::try_from(index).unwrap_or(usize::MAX))
                .cloned()
                .ok_or_else(|| Refused::form("embed_index", "INVALID_EMBED_INDEX"))?;
            let picture = ["video", "image", "thumbnail"]
                .iter()
                .map(|key| embed[*key].clone())
                .find(|media| !media.is_null())
                .ok_or_else(|| Refused::form("embed_index", "INVALID_EMBED_INDEX"))?;
            let url = picture["proxy_url"]
                .as_str()
                .or(picture["url"].as_str())
                .unwrap_or_default();
            json!({
                "id": id,
                "filename": url.rsplit('/').next().unwrap_or("media"),
                "content_type": picture["content_type"],
                "size": 0,
                "url": url,
                "width": picture["width"],
                "height": picture["height"],
            })
        } else {
            return Err(Refused::form("attachment_id", "INVALID_MESSAGE_DATA"));
        };
        let meme_id = Self::new_id(&mut mutable);
        let meme = json!({
            "id": meme_id,
            "user_id": self.me_id,
            "name": name,
            "alt_text": body["alt_text"],
            "tags": body["tags"].as_array().cloned().unwrap_or_default(),
            "attachment_id": media["id"],
            "filename": media["filename"],
            "content_type": media["content_type"],
            "content_hash": media["content_hash"],
            "size": media["size"].as_u64().unwrap_or(0),
            "width": media["width"],
            "height": media["height"],
            "duration": media["duration"],
            "url": media["url"],
            "is_gifv": false,
        });
        mutable.chat.memes.insert(0, meme.clone());
        drop(mutable);
        self.dispatch("FAVORITE_MEME_CREATE", meme.clone());
        Ok(meme)
    }

    /// `DELETE /users/@me/memes/{id}` (204, `FAVORITE_MEME_DELETE`).
    pub(crate) fn delete_meme(&self, id: Snowflake) -> Result<()> {
        let mut mutable = self.lock();
        let before = mutable.chat.memes.len();
        mutable
            .chat
            .memes
            .retain(|meme| snowflake(&meme["id"]) != Some(id));
        if before == mutable.chat.memes.len() {
            return Err(Refused::new(
                404,
                "UNKNOWN_FAVORITE_MEME",
                "Unknown saved media",
            ));
        }
        drop(mutable);
        self.dispatch("FAVORITE_MEME_DELETE", json!({"meme_id": id}));
        Ok(())
    }

    /// `GET /guilds/{id}/emojis` and `/stickers`.
    pub(crate) fn expressions(&self, guild: Snowflake, stickers: bool) -> Option<Value> {
        let lists = if stickers {
            &self.chat.guild_stickers
        } else {
            &self.chat.guild_emojis
        };
        lists.get(&guild).cloned().map(Value::Array)
    }

    // ---- threads ---------------------------------------------------------------------------

    pub(crate) fn thread_json(
        &self,
        id: Snowflake,
        guild: Snowflake,
        parent: Snowflake,
        name: &str,
        auto_archive: u64,
    ) -> Value {
        let now = id.timestamp().to_string();
        json!({
            "id": id,
            "type": PUBLIC_THREAD,
            "guild_id": guild,
            "parent_id": parent,
            "owner_id": self.me_id,
            "name": name,
            "last_message_id": null,
            "last_pin_timestamp": null,
            "rate_limit_per_user": 0,
            "flags": 0,
            "thread_metadata": {
                "archived": false,
                "auto_archive_duration": auto_archive,
                "archive_timestamp": now,
                "locked": false,
                "create_timestamp": now,
            },
            "message_count": 0,
            "total_message_sent": 0,
            "member_count": 1,
            "member": {
                "id": id,
                "user_id": self.me_id,
                "join_timestamp": now,
                "flags": 0,
                "muted": false,
                "mute_config": null,
            },
        })
    }

    pub(crate) fn thread_request(body: &Value) -> Result<(String, u64)> {
        let name = body["name"]
            .as_str()
            .filter(|name| (1..=100).contains(&name.chars().count()))
            .ok_or_else(|| Refused::form("name", "STRING_LENGTH_INVALID"))?
            .to_owned();
        let auto_archive = body["auto_archive_duration"].as_u64().unwrap_or(4320);
        if ![60, 1440, 4320, 10080].contains(&auto_archive) {
            return Err(Refused::form(
                "auto_archive_duration",
                "INVALID_AUTO_ARCHIVE_DURATION",
            ));
        }
        Ok((name, auto_archive))
    }

    /// `POST /channels/{c}/messages/{m}/threads` (201): the thread takes the message's id;
    /// `THREAD_CREATE`, the message's `MESSAGE_UPDATE` (with `thread`) and the THREAD_CREATED
    /// system message.
    pub(crate) fn thread_from_message(
        &self,
        channel: Snowflake,
        id: Snowflake,
        body: &Value,
    ) -> Result<Value> {
        let guild = self
            .chat_channel(channel)?
            .ok_or_else(|| Refused::new(400, "INVALID_CHANNEL_TYPE", "Invalid channel type"))?;
        let (name, auto_archive) = Self::thread_request(body)?;
        let mut mutable = self.lock();
        self.require(&mutable, channel, Permissions::CREATE_PUBLIC_THREADS)?;
        if mutable.chat.threads.contains_key(&channel) {
            return Err(Refused::new(
                400,
                "INVALID_CHANNEL_TYPE",
                "Invalid channel type",
            ));
        }
        let thread = self.thread_json(id, guild, channel, &name, auto_archive);
        let message = Self::find_mut(&mut mutable, channel, id).ok_or_else(unknown_message)?;
        if !message["thread"].is_null() {
            return Err(Refused::new(
                400,
                "THREAD_ALREADY_CREATED_FOR_MESSAGE",
                "A thread has already been created for this message",
            ));
        }
        let mut summary = thread.clone();
        if let Some(object) = summary.as_object_mut() {
            object.remove("member");
        }
        message["thread"] = summary;
        message["flags"] = json!(message["flags"].as_u64().unwrap_or(0) | HAS_THREAD);
        let update = self.event_of(Some(guild), message);
        mutable.chat.threads.insert(id, thread.clone());
        mutable
            .chat
            .thread_members
            .insert(id, vec![thread["member"].clone()]);
        mutable.extra_channels.insert(id, Some(guild));
        let mut created = thread.clone();
        created["newly_created"] = json!(true);
        self.dispatch("THREAD_CREATE", created);
        self.dispatch("MESSAGE_UPDATE", update);
        let mut system = self.new_message(
            &mut mutable,
            channel,
            &self.author.clone(),
            THREAD_CREATED,
            &name,
        );
        system["message_reference"] = json!({"channel_id": id, "guild_id": guild, "type": 0});
        self.store_and_announce(&mut mutable, Some(guild), system);
        Ok(thread)
    }

    /// `POST /channels/{c}/threads` (201): a thread without a starter message.
    pub(crate) fn create_thread(&self, channel: Snowflake, body: &Value) -> Result<Value> {
        let guild = self
            .chat_channel(channel)?
            .ok_or_else(|| Refused::new(400, "INVALID_CHANNEL_TYPE", "Invalid channel type"))?;
        let (name, auto_archive) = Self::thread_request(body)?;
        let mut mutable = self.lock();
        self.require(&mutable, channel, Permissions::CREATE_PUBLIC_THREADS)?;
        let id = Self::new_id(&mut mutable);
        let thread = self.thread_json(id, guild, channel, &name, auto_archive);
        mutable.chat.threads.insert(id, thread.clone());
        mutable
            .chat
            .thread_members
            .insert(id, vec![thread["member"].clone()]);
        mutable.extra_channels.insert(id, Some(guild));
        drop(mutable);
        let mut created = thread.clone();
        created["newly_created"] = json!(true);
        self.dispatch("THREAD_CREATE", created);
        Ok(thread)
    }

    /// `GET /guilds/{id}/threads/active` → `{threads, members}`.
    pub(crate) fn active_threads(&self, guild: Snowflake) -> Value {
        let mutable = self.lock();
        let threads: Vec<Value> = mutable
            .chat
            .threads
            .values()
            .filter(|thread| snowflake(&thread["guild_id"]) == Some(guild))
            .filter(|thread| thread["thread_metadata"]["archived"].as_bool() != Some(true))
            .cloned()
            .collect();
        let members: Vec<Value> = threads
            .iter()
            .filter_map(|thread| thread.get("member").cloned())
            .collect();
        json!({"threads": threads, "members": members})
    }

    /// `PUT|DELETE /channels/{id}/thread-members/@me` (204): `THREAD_MEMBER_UPDATE` on joining,
    /// `THREAD_MEMBERS_UPDATE` with the user removed on leaving.
    pub(crate) fn thread_membership(&self, thread: Snowflake, join: bool) -> Result<()> {
        let mut mutable = self.lock();
        let value = mutable
            .chat
            .threads
            .get_mut(&thread)
            .ok_or_else(unknown_channel)?;
        let guild = value["guild_id"].clone();
        let count = value["member_count"].as_u64().unwrap_or(0);
        let member = json!({
            "id": thread,
            "user_id": self.me_id,
            "join_timestamp": now_iso(),
            "flags": 0,
            "muted": false,
            "mute_config": null,
        });
        let was_member = value.get("member").is_some_and(|member| !member.is_null());
        if join == was_member {
            return Ok(());
        }
        if join {
            value["member"] = member.clone();
            value["member_count"] = json!(count + 1);
            mutable
                .chat
                .thread_members
                .entry(thread)
                .or_default()
                .push(member.clone());
            let mut d = member;
            d["guild_id"] = guild;
            drop(mutable);
            self.dispatch("THREAD_MEMBER_UPDATE", d);
        } else {
            if let Some(object) = value.as_object_mut() {
                object.remove("member");
            }
            value["member_count"] = json!(count.saturating_sub(1));
            let me = json!(self.me_id);
            if let Some(members) = mutable.chat.thread_members.get_mut(&thread) {
                members.retain(|member| member["user_id"] != me);
            }
            let d = json!({
                "id": thread,
                "guild_id": guild,
                "member_count": count.saturating_sub(1),
                "removed_member_ids": [self.me_id],
            });
            drop(mutable);
            self.dispatch("THREAD_MEMBERS_UPDATE", d);
        }
        Ok(())
    }

    // ---- scripted steps ---------------------------------------------------------------------

    /// The names of the scenario's chat steps, in file order.
    pub(crate) fn chat_step_names(&self) -> Vec<String> {
        self.chat
            .steps
            .iter()
            .filter_map(|step| step.name.clone())
            .collect()
    }

    /// The step called `name`.
    pub(crate) fn chat_step(&self, name: &str) -> Option<ChatStep> {
        self.chat
            .steps
            .iter()
            .find(|step| step.name.as_deref() == Some(name))
            .map(|step| step.step.clone())
    }

    /// Plays one chat step.
    pub(crate) fn run_chat_step(&self, step: &ChatStep) -> Result<(), ChatScriptError> {
        let invalid = |what: &str| ChatScriptError::Invalid(what.to_owned());
        match step {
            ChatStep::Reactions {
                channel_id,
                message_id,
                user_ids,
                emoji,
            } => {
                let guild = self
                    .guild_of(*channel_id)
                    .ok_or_else(|| invalid("unknown channel"))?;
                let emoji = self
                    .parse_emoji(emoji)
                    .map_err(|refused| invalid(&refused.message))?;
                let mut mutable = self.lock();
                let added = self
                    .add_reactions(
                        &mut mutable,
                        *channel_id,
                        *message_id,
                        &emoji,
                        user_ids,
                        false,
                    )
                    .map_err(|refused| invalid(&refused.message))?;
                drop(mutable);
                match added.as_slice() {
                    [] => {}
                    [user] => self.dispatch(
                        "MESSAGE_REACTION_ADD",
                        self.reaction_event(guild, *channel_id, *message_id, *user, &emoji),
                    ),
                    users => {
                        let reactions: Vec<Value> = users
                            .iter()
                            .map(|user| {
                                let mut entry = self.reaction_event(
                                    guild,
                                    *channel_id,
                                    *message_id,
                                    *user,
                                    &emoji,
                                );
                                let mut kept =
                                    json!({"user_id": entry["user_id"], "emoji": entry["emoji"]});
                                if let Some(member) = entry.get_mut("member") {
                                    kept["member"] = member.take();
                                }
                                kept
                            })
                            .collect();
                        let mut d = json!({
                            "channel_id": channel_id,
                            "message_id": message_id,
                            "reactions": reactions,
                        });
                        if let Some(guild) = guild {
                            d["guild_id"] = json!(guild);
                        }
                        self.dispatch("MESSAGE_REACTION_ADD_MANY", d);
                    }
                }
                Ok(())
            }
            ChatStep::Message {
                channel_id,
                user_id,
                content,
            } => {
                let guild = self
                    .guild_of(*channel_id)
                    .ok_or_else(|| invalid("unknown channel"))?;
                let author = self
                    .user_partial(*user_id)
                    .ok_or_else(|| invalid("unknown user"))?;
                let mut mutable = self.lock();
                let message =
                    self.new_message(&mut mutable, *channel_id, &author, DEFAULT, content);
                self.store_and_announce(&mut mutable, guild, message);
                Ok(())
            }
            ChatStep::TtsMessage {
                channel_id,
                user_id,
                content,
            } => {
                let guild = self
                    .guild_of(*channel_id)
                    .ok_or_else(|| invalid("unknown channel"))?;
                let author = self
                    .user_partial(*user_id)
                    .ok_or_else(|| invalid("unknown user"))?;
                let mut mutable = self.lock();
                let mut message =
                    self.new_message(&mut mutable, *channel_id, &author, DEFAULT, content);
                message["tts"] = json!(true);
                self.store_and_announce(&mut mutable, guild, message);
                Ok(())
            }
        }
    }

    /// Starts the timed chat steps, once per server, relative to the first `READY`.
    pub(crate) fn start_chat_timeline(world: &Arc<World>) {
        use std::sync::atomic::Ordering;
        if world.chat.timeline_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut timed: Vec<(Duration, ChatStep)> = world
            .chat
            .steps
            .iter()
            .filter_map(|step| Some((Duration::from_millis(step.after_ms?), step.step.clone())))
            .collect();
        if timed.is_empty() {
            return;
        }
        timed.sort_by_key(|(after, _)| *after);
        let world = Arc::clone(world);
        let mut shutdown = world.shutdown.clone();
        let started = tokio::time::Instant::now();
        tokio::spawn(async move {
            let play = async {
                for (after, step) in timed {
                    tokio::time::sleep_until(started + after).await;
                    if let Err(error) = world.run_chat_step(&step) {
                        tracing::warn!(%error, ?step, "a timed chat step could not be played");
                    }
                }
            };
            tokio::select! {
                () = play => {}
                _ = shutdown.changed() => {}
            }
        });
    }
}

/// Splits a multipart message body into its JSON payload and its files by index, as
/// `parseMultipartMessageData` does (`MessageRequestParser.ts:33-200`).
pub(crate) fn multipart_message(
    parts: Vec<FormPart>,
    max_attachments: usize,
) -> Result<(Value, Vec<(u32, NewFile)>)> {
    let mut payload = json!({});
    let mut files: Vec<(u32, NewFile)> = Vec::new();
    let mut next_legacy = 0;
    let mut scalars: Vec<(String, String)> = Vec::new();
    for part in parts {
        if part.name == "payload_json" {
            payload = serde_json::from_slice(&part.data)
                .map_err(|_| Refused::form("payload_json", "INVALID_JSON_IN_PAYLOAD_JSON"))?;
            continue;
        }
        let index = crate::uploads::file_index(&part.name, next_legacy)
            .map_err(|()| Refused::form("files", "INVALID_FILE_FIELD_NAME"))?;
        let Some((index, legacy)) = index else {
            if part.filename.is_none() {
                scalars.push((part.name, String::from_utf8_lossy(&part.data).into_owned()));
            }
            continue;
        };
        if legacy {
            next_legacy = next_legacy.max(index + 1);
        }
        if usize::try_from(index).unwrap_or(usize::MAX) >= max_attachments {
            return Err(Refused::form("files", "FILE_INDEX_EXCEEDS_MAXIMUM"));
        }
        if files.iter().any(|(at, _)| *at == index) {
            return Err(Refused::form("files", "DUPLICATE_FILE_INDEX"));
        }
        let filename = part.filename.unwrap_or_else(|| format!("file{index}"));
        let content_type = crate::uploads::content_type_of(&filename).to_owned();
        files.push((
            index,
            NewFile {
                filename,
                content_type,
                bytes: part.data.into(),
            },
        ));
    }
    if !payload.is_object() {
        return Err(Refused::form(
            "payload_json",
            "INVALID_JSON_IN_PAYLOAD_JSON",
        ));
    }
    for (name, value) in scalars {
        match name.as_str() {
            "content" | "nonce" | "favorite_meme_id" => payload[name.as_str()] = json!(value),
            "tts" => payload["tts"] = json!(value.trim().eq_ignore_ascii_case("true")),
            "flags" => {
                if let Ok(flags) = value.trim().parse::<u64>() {
                    payload["flags"] = json!(flags);
                }
            }
            _ => {}
        }
    }
    files.sort_by_key(|(index, _)| *index);
    Ok((payload, files))
}

impl World {
    /// The limits the HTTP side needs before calling in.
    pub(crate) fn max_attachments(&self) -> usize {
        self.chat.limits().max_attachments
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mentions_are_read_from_the_text() {
        assert_eq!(
            mention_ids("hi <@1> and <@!2>, <@&3> <#4> <@1>", "<@"),
            [Snowflake(1), Snowflake(2)]
        );
        assert_eq!(mention_ids("<@&3> <@4>", "<@&"), [Snowflake(3)]);
    }

    #[test]
    fn links_are_found_and_unicode_emoji_told_apart() {
        assert_eq!(
            first_link("see https://example.com/a. ok").as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(first_link("no link"), None);
        assert!(plausible_unicode_emoji("👍"));
        assert!(plausible_unicode_emoji("👩\u{200d}💻"));
        assert!(!plausible_unicode_emoji("abc"));
        assert!(!plausible_unicode_emoji(""));
        assert_eq!(utf16_len("é😀"), 3);
    }

    #[test]
    fn limits_read_the_default_rule() {
        let limits = Limits::from_well_known(&json!({"limits": {"rules": [
            {"id": "default", "overrides": {"max_message_length": 4000}},
        ]}}));
        assert_eq!(limits.max_message_length, 4000);
        assert_eq!(limits.max_attachments, 10);
        assert_eq!(limits.max_file_size, 25 * MIB);
    }

    #[test]
    fn fixture_hosts_point_at_the_server() {
        let mut value =
            json!({"a": ["https://fluxer.forked.io/media/x.png", "https://example.com/y"]});
        rewrite_hosts(&mut value, "http://127.0.0.1:9/");
        assert_eq!(
            value,
            json!({"a": ["http://127.0.0.1:9/media/x.png", "https://example.com/y"]})
        );
    }
}

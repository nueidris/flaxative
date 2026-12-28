//! `settings.toml`: the machine-local settings ([`LocalSettings`]) on disk.
//!
//! ```toml
//! instance_url = "https://fluxer.example/"
//! installation_id = "0b0e6f0e-6a53-4c0e-9d0a-3f1f8f1d2c3b"
//! sidebar_width = 320
//! notifications_enabled = true
//!
//! [window]
//! w = 1280
//! h = 720
//! maximized = false
//!
//! [status_api]
//! enabled = false
//! token = "…"
//!
//! [voice]
//! self_mute = false
//! self_deaf = false
//! local_mutes = ["1554240000000000002"]
//!
//! [voice.volumes]
//! 1554240000000000003 = 150
//!
//! [voice.settings]
//! input_device = "default"
//! output_volume = 100
//! processing_mode = "voice"
//! transmit_mode = "voice_activity"
//! # … one entry per voice setting, named by `VoiceSettings::stored`
//!
//! [voice.entrance]
//! mutes = ["1554240000000000004"]
//!
//! [voice.entrance.volumes]
//! 1554240000000000003 = 150
//!
//! [voice.stream_audio]
//! clock_secs = 3600
//!
//! [voice.stream_audio.entries."1554245914976059392:1554245927860961280:quiet-otter"]
//! volume = 50
//! muted = false
//! last_used_secs = 3000
//!
//! [media]
//! volume = 0.5
//! muted = false
//!
//! [update]
//! channel = "stable"   # absent: the build's channel
//! automatic = true
//!
//! [chat]
//! hide_crosspost_nudge = false
//! trusted_domains = ["example.org"]
//!
//! [chat.drafts]
//! 1554245923565993984 = "half a thought"
//!
//! [chat.settings]
//! show_send_button = true
//! # … one entry per chat setting, named by `ChatSettings::stored`
//!
//! [[chat.recent_searches."guild:1554245914976059392"]]
//! query = "from:ada"
//! ts = 1763100000000
//!
//! [[chat.forum_filters]]   # most recent first; forums on "active" are not listed
//! channel_id = "1569950000000000001"
//! filter = "archived"
//!
//! [navigation]
//! recent_visits = [{ channel_id = "1554245923565993984", guild_id = "1554245914976059392", ts = 1763100000000 }]
//!
//! [navigation.selected_channels]
//! "@me" = "1554246065299914752"
//! 1554245914976059392 = "1554245923565993984"
//!
//! [navigation.last_location]
//! guild_id = "1554245914976059392"
//! channel_id = "1554245923565993984"
//!
//! # Only between the updater's restart and the next start's READY (#784).
//! [rejoin_voice]
//! user_id = "1554240000000000001"
//! guild_id = "1554245914976059392"   # "@me": a DM call
//! channel_id = "1554245927860961280"
//! self_mute = false
//! self_deaf = false
//! at_ms = 1763100000000
//! account = 2                          # the account in the call; left out: the first
//!
//! [shell]
//! close_to_tray = true
//! input_hook = "auto"
//! # … one entry per shell setting, named by `ShellSettings::stored`
//!
//! [overlay]
//! enabled = false
//! corner = "top_left"
//! # … one entry per overlay setting, named by `OverlaySettings::stored`
//!
//! [games]
//! detect = false
//! # … one entry per switch, named by `GamesSettings::stored`
//! hidden = ["steam:4242420", "exe:quest.exe"]   # `GameKey` texts
//! added = [{ exe = "quest.exe", name = "Example Quest" }]
//!
//! [appearance]   # the user settings' local tables (Settings spec §5.4)
//! zoom = 100
//! # … one entry per key, named by `AppearanceLocal::stored`; [accessibility] and [streamer]
//! # likewise (`AccessibilityLocal`, `StreamerLocal`, `ReadAloudLocal`: only keys off their
//! # defaults); `ChatLocal`'s `hide_blocked_messages`
//! # is a key of [chat]
//!
//! [keybinds]   # the original's action ids; an empty list: unbound, no entry: the defaults
//! voice_push_to_talk = []
//!
//! [[keybinds.voice_toggle_mute]]   # one table per combo, in order
//! code = "KeyM"   # absent for a mouse button: `mouse = 4`
//! key = "m"
//! ctrl = true
//! alt = false
//! shift = true
//! meta = false
//! modifier_only = false
//! both_sides = false
//! global = true
//!
//! [notifications.sounds]
//! master_volume = 100
//! disabled = false
//! # … one switch per sound
//! ```
//!
//! Reading never fails: a missing file gives the defaults, a file that is not valid TOML (or
//! has a value of the wrong type) is renamed to `settings.toml.bad` and gives the defaults, a
//! file that cannot be read at all (an I/O error) gives the defaults and is neither renamed nor
//! written over, and a missing or unusable single value gives that value's default. Unknown keys are
//! ignored, so a file written by a newer version still loads, and kept when the file is
//! written (#882): a top-level key, a key of `[notifications]` beside `sounds`, an unreadable
//! value in `[notifications.sounds]`, a `[shell]` name and a `[keybinds]` entry that is not a
//! list survive this version's save as they were. In `[voice.settings]`,
//! `[media]` and `[update]` a value of the wrong type costs only that setting; an unknown
//! update channel loads as the build's channel. `[chat]` and `[navigation]` are read value by
//! value too: a draft, a recent search, a forum filter, a visit or a setting that cannot be
//! read is dropped, and either table that is not a table at all loads as the defaults. A
//! `[rejoin_voice]` with a value missing or unreadable is no rejoin, except `account`: one
//! that is missing or unreadable is the first account's.
//!
//! `[shell]` and `[notifications.sounds]` are read value by value too (a wrong type costs that
//! value). In `[keybinds]` the unit is the combo: one with a value of the wrong type is
//! dropped whole (read as "no Ctrl" it would bind a different, bare key), an action whose
//! entry is not a list keeps its defaults, and unknown action ids are kept. A file from
//! before `[keybinds]` gets `[voice.settings].ptt_key` as its push-to-talk binding, once.
//! Bindings are never logged: a file the parser refuses is reported by line, not by text.
//!
//! The system's UTC offset is read at load ([`LocalSettings::utc_offset_minutes`], the offset
//! every time is shown in) and never written; the runtime reads it again on its clock tick.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use flaxative_core::chat::search::{
    RecentSearch, RecentSearchScope, RecentSearches, normalized_recent_searches,
};
use flaxative_core::chat::{
    ArchivedFilter, ChatSettings, ForumFilters, LocalChatSettings, MediaVolume, PlaybackRates,
};
use flaxative_core::client::AccountKey;
use flaxative_core::desktop_tabs::{DesktopTab, DesktopTabGroup, DesktopTabSplit, DesktopTabs};
use flaxative_core::games::GamesSettings;
use flaxative_core::machine::settings::{
    AccountLocal, AccountRecord, AccountsStored, ChatMachineLocal, MachineSettings,
};
use flaxative_core::overlay::OverlaySettings;
use flaxative_core::persist::{
    ChannelVisit, LastLocation, LocalSettings, NavigationStored, StatusApiSettings, VoiceRejoin,
    WindowSettings,
};
use flaxative_core::settings::{
    AccessibilityLocal, AppearanceLocal, ChatLocal, ReadAloudLocal, StreamerLocal,
};
use flaxative_core::shell::KeyCombo;
use flaxative_core::shell::settings::{
    ShellSettingKey, ShellSettings, StoredKeybinds, StoredNotificationSounds,
};
use flaxative_core::ui::{SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN};
use flaxative_core::update::UpdateSettings;
use flaxative_core::voice::stream::{StreamAudioPref, StreamAudioPrefs};
use flaxative_core::voice::{
    EntranceListenerPrefs, LocalVoiceState, MAX_VOLUME_PERCENT, ParticipantVolumes,
    SoundboardPrefs, StoredValue, VoiceSettings,
};
use fluxer_proto::Snowflake;
use fluxer_proto::stream::StreamKey;
use fluxer_proto::update::Channel;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use crate::accounts::AccountIdentity;
use crate::paths::Paths;

const FILE_NAME: &str = "settings.toml";
/// The Electron client's `STATUS_API_TOKEN_MIN_LENGTH`: a shorter token is replaced.
const STATUS_TOKEN_MIN_LENGTH: usize = 16;

/// Why the settings could not be written.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("cannot write {}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("cannot encode the settings: {0}")]
    Encode(#[from] toml::ser::Error),
}

/// The settings file inside `paths.config_dir`.
#[must_use]
pub fn file(paths: &Paths) -> PathBuf {
    paths.config_dir.join(FILE_NAME)
}

/// Reads the settings; see the module documentation for what happens to a missing or
/// invalid file. Whenever a value had to be generated (first start, a replaced file, a file
/// without an installation id or status token) the result is written back at once, so the
/// next start reads the same values. A file that cannot be read (an I/O error, not bad
/// content) gives the defaults and is neither set aside nor written over (review of #1278,
/// F1).
#[must_use]
pub fn load(paths: &Paths) -> LocalSettings {
    let (mut settings, complete) = match read_file::<SettingsFile>(&file(paths)) {
        Read::Parsed(parsed) => {
            // Generic reads also serve diagnostics and failed-upgrade fallback. Never
            // rewrite a per-account file with the single-account writer.
            let per_account = parsed.accounts.is_some() || parsed.next_account_key.is_some();
            let (settings, complete) = parsed.into_settings();
            (settings, complete || per_account)
        }
        Read::Missing | Read::Invalid => (defaults(), false),
        Read::Unreadable => (defaults(), true),
    };
    if !complete && let Err(error) = save(paths, &settings) {
        tracing::warn!(%error, "cannot write the settings file");
    }
    settings.utc_offset_minutes = i16::try_from(local_utc_offset_minutes()).unwrap_or(0);
    settings
}

/// What reading a TOML file gave.
pub(crate) enum Read<T> {
    /// No file.
    Missing,
    Parsed(T),
    /// Not TOML, a wrong type, not UTF-8: renamed to `<name>.bad`, kept for the user.
    Invalid,
    /// The file is there but could not be read (permissions, a sharing violation, a disk
    /// error): nothing is renamed, and the caller must not write over it this run.
    Unreadable,
}

/// The TOML file at `path` (see [`Read`]). Only bad content sets the file aside: an I/O
/// error may pass (an antivirus or backup tool holding the file), and the file is kept as it
/// is for the next start. Its text is never logged.
fn read_file<T: DeserializeOwned>(path: &Path) -> Read<T> {
    match fs::read_to_string(path) {
        Ok(text) => match toml::from_str::<T>(&text) {
            Ok(parsed) => Read::Parsed(parsed),
            Err(error) => {
                // The error's message and line number only: its display quotes the line,
                // which may hold a key binding or a draft (spec §12).
                let line = error.span().map(|span| line_number(&text, span.start));
                tracing::warn!(path = %path.display(), line, reason = error.message(), "invalid settings file; using defaults");
                set_aside(path);
                Read::Invalid
            }
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Read::Missing,
        // Not UTF-8: bad content, as a parse error.
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            tracing::warn!(path = %path.display(), %error, "invalid settings file; using defaults");
            set_aside(path);
            Read::Invalid
        }
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "cannot read the settings file; it is kept as it is and not written this run");
            Read::Unreadable
        }
    }
}

/// The 1-based line of the byte at `offset` in `text`.
fn line_number(text: &str, offset: usize) -> usize {
    text.as_bytes()
        .iter()
        .take(offset)
        .filter(|byte| **byte == b'\n')
        .count()
        + 1
}

/// The system's offset from UTC now, in minutes, east positive (the local time zone, with its
/// daylight saving time).
#[must_use]
pub fn local_utc_offset_minutes() -> i32 {
    chrono::Local::now().offset().local_minus_utc() / 60
}

/// Writes the `[navigation]` table ([`PersistOp::Navigation`](flaxative_core::PersistOp)) and
/// keeps the rest of the file as it is.
///
/// # Errors
///
/// As [`save`].
pub fn save_navigation(paths: &Paths, navigation: &NavigationStored) -> Result<(), SettingsError> {
    let mut settings = load(paths);
    *settings.navigation = navigation.clone().normalized();
    save(paths, &settings)
}

/// Writes the settings, replacing the file atomically (a crash leaves the old file or the
/// new one, never half of one). On Unix the file is readable by the user only: it holds the
/// status API token.
///
/// # Errors
///
/// The directory cannot be created or the file cannot be written.
pub fn save(paths: &Paths, settings: &LocalSettings) -> Result<(), SettingsError> {
    let path = file(paths);
    let text = toml::to_string(&SettingsFile::from_settings(settings))?;
    let text = with_unknown_kept(&path, text);
    write_atomically(&path, text.as_bytes()).map_err(|source| SettingsError::Io { path, source })
}

/// The top-level keys [`SettingsFile`] reads (its fields); keep in step with it. Any other
/// key of the file on disk is a newer version's and is kept by [`with_unknown_kept`].
const KNOWN_KEYS: [&str; 27] = [
    "instance_url",
    "installation_id",
    "sidebar_width",
    "notifications_enabled",
    "age_block_until",
    "next_account_key",
    "front",
    "removed_accounts",
    "window",
    "desktop_tabs",
    "status_api",
    "voice",
    "media",
    "update",
    "chat",
    "navigation",
    "rejoin_voice",
    "shell",
    "keybinds",
    "notifications",
    "overlay",
    "games",
    "appearance",
    "accessibility",
    "streamer",
    "read_aloud",
    "accounts",
];

/// `text` (the file about to be written) with what the file on `path` holds that this
/// version does not read (#882), so a file written by a newer version survives this one's
/// save in every part this one does not know:
///
/// - a top-level key that is not one of [`KNOWN_KEYS`];
/// - in `[notifications]`, every key but `sounds`, and in `[notifications.sounds]` a value
///   that is not a boolean, an integer or a string (a float, an array, a table, a date);
/// - in `[shell]`, a name this version does not write (a newer version's switch), but the
///   retired `colored_tray_icon`;
/// - in `[keybinds]`, an entry that is not a list of combos (which [`keybinds_from_file`]
///   cannot read; a list is read and written back, unknown action ids included).
///
/// What this version writes wins. A file on disk that is missing or not valid TOML gives
/// nothing to keep (an invalid one was set aside at load); so does a `text` that cannot be
/// read back, which is written as it is.
fn with_unknown_kept(path: &Path, text: String) -> String {
    let Ok(old) = fs::read_to_string(path) else {
        return text;
    };
    let Ok(old) = old.parse::<toml::Table>() else {
        return text;
    };
    let Ok(mut new) = text.parse::<toml::Table>() else {
        return text;
    };
    if !keep_unknown(old, &mut new) {
        return text;
    }
    toml::to_string(&new).unwrap_or(text)
}

/// Copies into `new` what `old` holds that this version does not read ([`with_unknown_kept`]);
/// whether anything was copied.
fn keep_unknown(old: toml::Table, new: &mut toml::Table) -> bool {
    let mut kept = false;
    for (key, value) in old {
        match key.as_str() {
            "notifications" => {
                let toml::Value::Table(old) = value else {
                    continue;
                };
                kept |= keep_in_table(new, "notifications", old, |name, value| {
                    if name == "sounds" {
                        // The readable sounds are this version's; the rest is kept.
                        return Some(match value {
                            toml::Value::Table(sounds) => toml::Value::Table(
                                sounds
                                    .into_iter()
                                    .filter(|(_, value)| toml_to_stored(value).is_none())
                                    .collect(),
                            ),
                            _ => return None,
                        });
                    }
                    Some(value)
                });
            }
            "shell" => {
                let toml::Value::Table(old) = value else {
                    continue;
                };
                kept |= keep_in_table(new, "shell", old, |name, value| {
                    // `colored_tray_icon` is this version's retired name (#1538), dropped.
                    (name != "colored_tray_icon"
                        && !ShellSettingKey::ALL.iter().any(|key| key.as_str() == name))
                    .then_some(value)
                });
            }
            "keybinds" => {
                let toml::Value::Table(old) = value else {
                    continue;
                };
                kept |= keep_in_table(new, "keybinds", old, |_, value| {
                    (!value.is_array()).then_some(value)
                });
            }
            key if !KNOWN_KEYS.contains(&key) && !new.contains_key(key) => {
                new.insert(key.to_owned(), value);
                kept = true;
            }
            _ => {}
        }
    }
    kept
}

/// Merges the entries of the old table `name` that `keep` keeps (as it returns them) into
/// the new file's table of that name: an entry the new table has wins, two tables merge one
/// level down (`[notifications.sounds]`). Whether anything was added.
fn keep_in_table(
    new: &mut toml::Table,
    name: &str,
    old: toml::Table,
    keep: impl Fn(&str, toml::Value) -> Option<toml::Value>,
) -> bool {
    let mut kept = false;
    for (key, value) in old {
        let Some(value) = keep(&key, value) else {
            continue;
        };
        if value.as_table().is_some_and(toml::Table::is_empty) {
            continue;
        }
        let toml::Value::Table(target) = new
            .entry(name.to_owned())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        else {
            continue;
        };
        match (target.get_mut(&key), value) {
            (None, value) => {
                target.insert(key, value);
                kept = true;
            }
            (Some(toml::Value::Table(present)), toml::Value::Table(value)) => {
                for (inner, value) in value {
                    if !present.contains_key(&inner) {
                        present.insert(inner, value);
                        kept = true;
                    }
                }
            }
            (Some(_), _) => {}
        }
    }
    kept
}

/// Fresh defaults: a new installation id and status API token.
fn defaults() -> LocalSettings {
    LocalSettings::new(Uuid::new_v4(), new_status_token())
}

/// The Electron client's `token.length >= 16`: JavaScript counts UTF-16 code units, not bytes.
fn status_token_long_enough(token: &str) -> bool {
    token.encode_utf16().count() >= STATUS_TOKEN_MIN_LENGTH
}

/// 24 random bytes as unpadded base64url, like the Electron client's
/// `crypto.randomBytes(24).toString('base64url')`.
#[must_use]
pub fn new_status_token() -> String {
    let mut bytes = [0_u8; 24];
    if let Err(error) = getrandom::fill(&mut bytes) {
        // No OS randomness: v4 UUIDs draw from their own fallback source. Two of them carry
        // 244 random bits, more than the 192 asked for.
        tracing::warn!(%error, "OS randomness unavailable for the status API token");
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        bytes[..16].copy_from_slice(a.as_bytes());
        bytes[16..].copy_from_slice(&b.as_bytes()[8..]);
    }
    URL_SAFE_NO_PAD.encode(bytes)
}

fn set_aside(path: &Path) {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    if let Err(error) = fs::rename(path, &bad) {
        tracing::warn!(path = %path.display(), %error, "cannot rename the invalid settings file");
    }
}

pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);

    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let result = (|| {
        let mut out = options.open(&temporary)?;
        out.write_all(bytes)?;
        out.sync_all()?;
        drop(out);
        fs::rename(&temporary, path)?;
        sync_folder(path);
        Ok(())
    })();
    if result.is_err() {
        // Best effort: the error that matters is the one being returned.
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Flushes the folder holding `path`, so a rename into it survives a power cut (Unix; Windows
/// has no such call for a folder and journals the rename). Best effort: the file itself is
/// already on disk.
pub(crate) fn sync_folder(path: &Path) {
    #[cfg(unix)]
    if let Some(dir) = path.parent()
        && let Err(error) = fs::File::open(dir).and_then(|dir| dir.sync_all())
    {
        tracing::debug!(%error, "cannot flush a settings folder");
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// The file's shape. Every key is optional so that one missing value does not cost the
/// user the rest; URLs and ids are strings here and validated in [`Self::into_settings`].
/// No `Debug`: it holds the key bindings, which are never printed (spec §12).
#[derive(Default, Serialize, Deserialize)]
struct SettingsFile {
    instance_url: Option<String>,
    installation_id: Option<String>,
    sidebar_width: Option<u32>,
    notifications_enabled: Option<bool>,
    /// Until when registration is blocked here (#1352), in Unix milliseconds, as the
    /// original's `fluxer.age_block_until`. Absent almost always; a value that is not an
    /// instant loads as no block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    age_block_until: Option<i64>,
    /// The per-account layout (multi-instance spec §10.1): the next account key to hand
    /// out. Absent in today's one-account file. Read value by value
    /// ([`accounts_from_file`]), like `front` and `accounts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    next_account_key: Option<toml::Value>,
    /// The per-account layout: the key of the account in front.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    front: Option<toml::Value>,
    /// The per-account layout: the keys of the accounts removed whose folders may still be
    /// on disk (a deletion that failed); the list is never rebuilt with them (review of
    /// PR #1412, N3). Written with the list, atomically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    removed_accounts: Option<toml::Value>,
    #[serde(default)]
    window: WindowFile,
    /// The machine-wide native desktop location tabs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    desktop_tabs: Option<toml::Value>,
    #[serde(default)]
    status_api: StatusApiFile,
    /// Absent in files written before voice existed.
    #[serde(default)]
    voice: VoiceFile,
    /// The video players' volume and mute. Absent in files written before video playback.
    #[serde(default)]
    media: MediaFile,
    /// The update channel and "Install updates automatically when quitting". Absent in
    /// files written before the updater.
    #[serde(default)]
    update: UpdateFile,
    /// The local chat settings, drafts, recent searches and trusted domains (Daily use 7,
    /// #371). Absent in files written before it. Kept as a plain value and read entry by
    /// entry ([`chat_from_file`]), so nothing in it can cost the user the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chat: Option<toml::Value>,
    /// The last channel per guild and the recent visits (Daily use 7). Read like `chat`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    navigation: Option<toml::Value>,
    /// The voice channel to join again after the updater's restart (#784). Read like
    /// `chat`; absent almost always.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rejoin_voice: Option<toml::Value>,
    /// The desktop shell's switches (Desktop shell 7), by the names `ShellSettings::stored`
    /// gives them. Read like `chat` ([`shell_from_file`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shell: Option<toml::Value>,
    /// The shortcut bindings (Desktop shell 7). Read like `chat` ([`keybinds_from_file`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    keybinds: Option<toml::Value>,
    /// The notification sound settings in `[notifications.sounds]` (Desktop shell 7). Read
    /// like `chat` ([`notifications_from_file`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notifications: Option<toml::Value>,
    /// The in-game overlay's settings (Overlay plan Task 3), by the names
    /// `OverlaySettings::stored` gives them. Read like `shell` ([`overlay_from_file`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    overlay: Option<toml::Value>,
    /// Game activity's settings (Game activity plan Task 5): the switches by the names
    /// `GamesSettings::stored` gives them, and the `hidden` and `added` lists. Read like
    /// `overlay` ([`games_from_file`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    games: Option<toml::Value>,
    /// The user settings' `[appearance]` table (Settings plan Task 5, written since Task 14),
    /// by the names `AppearanceLocal::stored` gives them. Read like `overlay`
    /// ([`local_table_from_file`]); the `[chat]` key of `ChatLocal` is in `chat`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    appearance: Option<toml::Value>,
    /// `[accessibility]`, by `AccessibilityLocal::stored`. Read like `appearance`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    accessibility: Option<toml::Value>,
    /// `[streamer]`, by `StreamerLocal::stored`. Read like `appearance`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    streamer: Option<toml::Value>,
    /// `[read_aloud]` (read aloud spec §5.3), by `ReadAloudLocal::stored`; left out while every
    /// key is at its default. Read like `appearance`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    read_aloud: Option<toml::Value>,
    /// The per-account layout: `[[accounts]]`, one table per account in rail order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    accounts: Option<toml::Value>,
}

/// The `[chat]` table as written. In the per-account layout the machine's `settings.toml`
/// has `hide_crosspost_nudge` and `[chat.settings]` and an account's `account.toml` the rest.
#[derive(Default, Serialize)]
struct ChatFileOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    hide_crosspost_nudge: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    trusted_domains: Vec<String>,
    /// Channel id → text.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    drafts: BTreeMap<String, String>,
    /// By the names `ChatSettings::stored` gives them.
    #[serde(skip_serializing_if = "Option::is_none")]
    settings: Option<BTreeMap<String, toml::Value>>,
    /// `"guild:<id>"` or `"channel:<id>"` → newest first.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    recent_searches: BTreeMap<String, Vec<RecentSearchOut>>,
    /// The forums' archived-post filters (#780), most recent first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    forum_filters: Vec<ForumFilterOut>,
}

#[derive(Serialize)]
struct ForumFilterOut {
    channel_id: String,
    filter: &'static str,
}

#[derive(Serialize)]
struct RecentSearchOut {
    query: String,
    ts: i64,
}

/// The `[rejoin_voice]` table as written.
#[derive(Serialize)]
struct RejoinVoiceOut {
    user_id: String,
    /// `"@me"` or a guild id.
    guild_id: String,
    channel_id: String,
    self_mute: bool,
    self_deaf: bool,
    at_ms: i64,
    /// The account whose call it was (multi-instance spec §8); left out without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<u32>,
}

fn rejoin_voice_to_file(rejoin: Option<&VoiceRejoin>) -> Option<toml::Value> {
    let rejoin = rejoin?;
    let out = RejoinVoiceOut {
        user_id: rejoin.user_id.0.to_string(),
        guild_id: guild_key(rejoin.guild_id),
        channel_id: rejoin.channel_id.0.to_string(),
        self_mute: rejoin.self_mute,
        self_deaf: rejoin.self_deaf,
        at_ms: millis_out(rejoin.at_ms),
        account: rejoin.account.map(AccountKey::get),
    };
    toml::Value::try_from(out)
        .inspect_err(|error| tracing::warn!(%error, "cannot encode the voice rejoin"))
        .ok()
}

/// The `[rejoin_voice]` table; one that cannot be read whole is none.
fn rejoin_voice_from_file(value: Option<&toml::Value>) -> Option<Box<VoiceRejoin>> {
    let table = value?.as_table()?;
    let text = |key: &str| table.get(key).and_then(toml::Value::as_str);
    let flag = |key: &str| table.get(key).and_then(toml::Value::as_bool);
    Some(Box::new(VoiceRejoin {
        user_id: snowflake(text("user_id")?)?,
        guild_id: parse_guild_key(text("guild_id")?)?,
        channel_id: snowflake(text("channel_id")?)?,
        self_mute: flag("self_mute")?,
        self_deaf: flag("self_deaf")?,
        at_ms: u64::try_from(table.get("at_ms")?.as_integer()?).ok()?,
        // An account that cannot be read is none: the first account's, as in a file from
        // before there were several.
        account: table
            .get("account")
            .and_then(toml::Value::as_integer)
            .and_then(|n| u32::try_from(n).ok())
            .and_then(AccountKey::from_stored),
    }))
}

/// The `[navigation]` table as written.
#[derive(Serialize)]
struct NavigationFileOut {
    /// `"@me"` or a guild id → channel id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    selected_channels: BTreeMap<String, String>,
    /// Newest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    recent_visits: Vec<ChannelVisitOut>,
    /// The place on screen at the last quit (#615).
    #[serde(skip_serializing_if = "Option::is_none")]
    last_location: Option<LastLocationOut>,
}

#[derive(Serialize)]
struct LastLocationOut {
    /// `"@me"` or a guild id.
    guild_id: String,
    /// Absent: no channel open.
    #[serde(skip_serializing_if = "Option::is_none")]
    channel_id: Option<String>,
}

#[derive(Serialize)]
struct ChannelVisitOut {
    channel_id: String,
    /// `"@me"` or a guild id.
    guild_id: String,
    ts: i64,
}

/// The original's key for the DM list (`ME`).
const ME: &str = "@me";

fn guild_key(guild: Option<Snowflake>) -> String {
    guild.map_or_else(|| ME.to_owned(), |guild| guild.0.to_string())
}

fn parse_guild_key(text: &str) -> Option<Option<Snowflake>> {
    if text == ME {
        Some(None)
    } else {
        snowflake(text).map(Some)
    }
}

fn snowflake(text: &str) -> Option<Snowflake> {
    text.parse::<u64>().ok().map(Snowflake)
}

fn scope_key(scope: RecentSearchScope) -> String {
    match scope {
        RecentSearchScope::Guild(id) => format!("guild:{}", id.0),
        RecentSearchScope::Channel(id) => format!("channel:{}", id.0),
    }
}

fn parse_scope_key(text: &str) -> Option<RecentSearchScope> {
    let (kind, id) = text.split_once(':')?;
    let id = snowflake(id)?;
    match kind {
        "guild" => Some(RecentSearchScope::Guild(id)),
        "channel" => Some(RecentSearchScope::Channel(id)),
        _ => None,
    }
}

fn millis_out(ts: u64) -> i64 {
    i64::try_from(ts).unwrap_or(i64::MAX)
}

fn chat_to_file(chat: &LocalChatSettings) -> Option<toml::Value> {
    encode_chat(ChatFileOut {
        hide_crosspost_nudge: Some(chat.hide_crosspost_nudge),
        settings: Some(chat_settings_to_file(&chat.settings)),
        ..ChatFileOut::account(
            &chat.drafts,
            &chat.recent_searches,
            &chat.trusted_domains,
            &chat.forum_filters,
        )
    })
}

/// The machine's `[chat]` in the per-account layout (the `ChatLocal` keys are added by the
/// caller, as for [`chat_to_file`]).
fn machine_chat_to_file(chat: &ChatMachineLocal) -> Option<toml::Value> {
    encode_chat(ChatFileOut {
        hide_crosspost_nudge: Some(chat.hide_crosspost_nudge),
        settings: Some(chat_settings_to_file(&chat.settings)),
        ..ChatFileOut::default()
    })
}

/// An account's `[chat]`: drafts, recent searches, trusted domains and forum filters;
/// `None` when it has none of them.
fn account_chat_to_file(local: &AccountLocal) -> Option<toml::Value> {
    let out = ChatFileOut::account(
        &local.drafts,
        &local.recent_searches,
        &local.trusted_domains,
        &local.forum_filters,
    );
    let empty = out.trusted_domains.is_empty()
        && out.drafts.is_empty()
        && out.recent_searches.is_empty()
        && out.forum_filters.is_empty();
    if empty { None } else { encode_chat(out) }
}

fn chat_settings_to_file(settings: &ChatSettings) -> BTreeMap<String, toml::Value> {
    settings
        .stored()
        .into_iter()
        .map(|(name, value)| (name.to_owned(), stored_to_toml(value)))
        .collect()
}

fn encode_chat(out: ChatFileOut) -> Option<toml::Value> {
    toml::Value::try_from(out)
        .inspect_err(|error| tracing::warn!(%error, "cannot encode the chat settings"))
        .ok()
}

impl ChatFileOut {
    /// The account's keys of `[chat]`, none of the machine's.
    fn account(
        drafts: &BTreeMap<Snowflake, String>,
        recent_searches: &RecentSearches,
        trusted_domains: &[String],
        forum_filters: &ForumFilters,
    ) -> Self {
        Self {
            hide_crosspost_nudge: None,
            trusted_domains: trusted_domains.to_vec(),
            drafts: drafts
                .iter()
                .map(|(channel, text)| (channel.0.to_string(), text.clone()))
                .collect(),
            settings: None,
            recent_searches: recent_searches
                .iter()
                .map(|(scope, list)| {
                    let list = list
                        .iter()
                        .map(|entry| RecentSearchOut {
                            query: entry.query.clone(),
                            ts: millis_out(entry.ts),
                        })
                        .collect();
                    (scope_key(*scope), list)
                })
                .collect(),
            forum_filters: forum_filters
                .entries()
                .iter()
                .map(|(forum, filter)| ForumFilterOut {
                    channel_id: forum.0.to_string(),
                    filter: filter.stored(),
                })
                .collect(),
        }
    }
}

/// The `[chat]` table; see the module documentation for what is dropped.
fn chat_from_file(value: Option<&toml::Value>) -> LocalChatSettings {
    let Some(table) = value.and_then(toml::Value::as_table) else {
        if value.is_some() {
            tracing::warn!("[chat] in the settings is not a table; using the defaults");
        }
        return LocalChatSettings::default();
    };
    let sub_table = |key: &str| table.get(key).and_then(toml::Value::as_table);
    let settings = sub_table("settings").map_or_else(ChatSettings::default, |entries| {
        ChatSettings::from_stored(
            entries
                .iter()
                .filter_map(|(name, value)| Some((name.as_str(), toml_to_stored(value)?))),
        )
    });
    let drafts = sub_table("drafts")
        .into_iter()
        .flatten()
        .filter_map(|(channel, text)| Some((snowflake(channel)?, text.as_str()?.to_owned())))
        .filter(|(_, text)| !text.is_empty())
        .collect();
    let recent_searches: RecentSearches = sub_table("recent_searches")
        .into_iter()
        .flatten()
        .filter_map(|(scope, list)| {
            let list = list
                .as_array()?
                .iter()
                .filter_map(|entry| {
                    let entry = entry.as_table()?;
                    let query = entry.get("query")?.as_str()?.to_owned();
                    let ts = match entry.get("ts") {
                        None => 0,
                        Some(ts) => u64::try_from(ts.as_integer()?).ok()?,
                    };
                    Some(RecentSearch { query, ts })
                })
                .collect();
            Some((parse_scope_key(scope)?, list))
        })
        .collect();
    let trusted_domains = table
        .get("trusted_domains")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|domain| domain.as_str().map(str::to_owned))
        .collect();
    let forum_filters = ForumFilters::from_entries(
        table
            .get("forum_filters")
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let entry = entry.as_table()?;
                let text = |key: &str| entry.get(key).and_then(toml::Value::as_str);
                Some((
                    snowflake(text("channel_id")?)?,
                    ArchivedFilter::from_stored(text("filter")?)?,
                ))
            }),
    );
    LocalChatSettings {
        settings,
        drafts,
        forum_filters,
        recent_searches: normalized_recent_searches(recent_searches),
        trusted_domains,
        hide_crosspost_nudge: table
            .get("hide_crosspost_nudge")
            .and_then(toml::Value::as_bool)
            .unwrap_or(false),
    }
}

fn navigation_to_file(navigation: &NavigationStored) -> Option<toml::Value> {
    let out = NavigationFileOut {
        selected_channels: navigation
            .selected_channels
            .iter()
            .map(|(guild, channel)| (guild_key(*guild), channel.0.to_string()))
            .collect(),
        recent_visits: navigation
            .recent_visits
            .iter()
            .map(|visit| ChannelVisitOut {
                channel_id: visit.channel_id.0.to_string(),
                guild_id: guild_key(visit.guild_id),
                ts: millis_out(visit.ts),
            })
            .collect(),
        last_location: navigation.last_location.map(|place| LastLocationOut {
            guild_id: guild_key(place.guild_id),
            channel_id: place.channel_id.map(|channel| channel.0.to_string()),
        }),
    };
    toml::Value::try_from(out)
        .inspect_err(|error| tracing::warn!(%error, "cannot encode the navigation"))
        .ok()
}

/// The `[navigation]` table; an entry that cannot be read is dropped.
fn navigation_from_file(value: Option<&toml::Value>) -> NavigationStored {
    let Some(table) = value.and_then(toml::Value::as_table) else {
        if value.is_some() {
            tracing::warn!("[navigation] in the settings is not a table; using the defaults");
        }
        return NavigationStored::default();
    };
    let selected_channels = table
        .get("selected_channels")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flatten()
        .filter_map(|(guild, channel)| {
            Some((parse_guild_key(guild)?, snowflake(channel.as_str()?)?))
        })
        .collect();
    let recent_visits = table
        .get("recent_visits")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|visit| {
            let visit = visit.as_table()?;
            let text = |key: &str| visit.get(key).and_then(toml::Value::as_str);
            Some(ChannelVisit {
                channel_id: snowflake(text("channel_id")?)?,
                guild_id: parse_guild_key(text("guild_id")?)?,
                ts: u64::try_from(visit.get("ts")?.as_integer()?).ok()?,
            })
        })
        .collect();
    // A place that cannot be read is no place: the start shows the home.
    let last_location = table
        .get("last_location")
        .and_then(toml::Value::as_table)
        .and_then(|place| {
            let text = |key: &str| place.get(key).and_then(toml::Value::as_str);
            Some(LastLocation {
                guild_id: parse_guild_key(text("guild_id")?)?,
                channel_id: match place.get("channel_id") {
                    None => None,
                    Some(channel) => Some(snowflake(channel.as_str()?)?),
                },
            })
        });
    NavigationStored {
        selected_channels,
        recent_visits,
        last_location,
    }
    .normalized()
}

fn stored_to_toml(value: StoredValue) -> toml::Value {
    match value {
        StoredValue::Bool(value) => toml::Value::Boolean(value),
        StoredValue::Int(value) => toml::Value::Integer(value),
        StoredValue::Text(value) => toml::Value::String(value),
    }
}

/// A boolean, an integer or a string; anything else is not a stored value.
fn toml_to_stored(value: &toml::Value) -> Option<StoredValue> {
    Some(match value {
        toml::Value::Boolean(value) => StoredValue::Bool(*value),
        toml::Value::Integer(value) => StoredValue::Int(*value),
        toml::Value::String(value) => StoredValue::Text(value.clone()),
        _ => return None,
    })
}

/// `[voice.settings]`: the voice settings by the names `VoiceSettings::stored` gives them.
fn voice_settings_to_file(settings: &VoiceSettings) -> BTreeMap<String, toml::Value> {
    settings
        .stored()
        .into_iter()
        .map(|(name, value)| (name.to_owned(), stored_to_toml(value)))
        .collect()
}

/// `[update]`. Read value by value, like `[media]`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct UpdateFile {
    /// `"nightly"` or `"stable"`; absent follows the build's channel.
    #[serde(skip_serializing_if = "Option::is_none")]
    channel: Option<toml::Value>,
    automatic: Option<toml::Value>,
}

impl UpdateFile {
    fn from_settings(update: UpdateSettings) -> Self {
        Self {
            channel: update
                .channel
                .map(|channel| toml::Value::String(channel.as_str().to_owned())),
            automatic: Some(toml::Value::Boolean(update.automatic)),
        }
    }

    /// The settings; an unknown channel is the build's (logged), a value of the wrong type
    /// the default.
    fn update(&self) -> UpdateSettings {
        let defaults = UpdateSettings::default();
        let channel = match &self.channel {
            None => None,
            Some(toml::Value::String(text)) => {
                let channel = Channel::ALL
                    .into_iter()
                    .find(|channel| channel.as_str() == text);
                if channel.is_none() {
                    tracing::warn!(channel = %text, "unknown update channel in the settings; following the build's");
                }
                channel
            }
            Some(_) => {
                tracing::warn!(
                    "the update channel in the settings is not a string; following the build's"
                );
                None
            }
        };
        let automatic = match &self.automatic {
            Some(toml::Value::Boolean(automatic)) => *automatic,
            _ => defaults.automatic,
        };
        UpdateSettings { channel, automatic }
    }
}

/// `[media]`. The values are read one by one (an integer volume is a volume too), so that
/// one of the wrong type does not cost the user the file.
#[derive(Debug, Default, Serialize, Deserialize)]
struct MediaFile {
    volume: Option<toml::Value>,
    muted: Option<toml::Value>,
    /// The playback rate of audio files and of voice messages (#575).
    audio_rate: Option<toml::Value>,
    voice_message_rate: Option<toml::Value>,
}

/// Six places: an `f32` such as 0.3 would otherwise be written as 0.30000001192….
fn six_places(value: f32) -> toml::Value {
    toml::Value::Float((f64::from(value) * 1e6).round() / 1e6)
}

impl MediaFile {
    fn from_settings(media: MediaVolume, rates: PlaybackRates) -> Self {
        Self {
            volume: Some(six_places(media.volume)),
            muted: Some(toml::Value::Boolean(media.muted)),
            audio_rate: Some(six_places(rates.audio)),
            voice_message_rate: Some(six_places(rates.voice_message)),
        }
    }

    /// The two rates; a missing or unusable one (not a number within 0.25–4) is 1.
    fn rates(&self) -> PlaybackRates {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_precision_loss,
            reason = "a rate out of 0.25–4 is dropped by `normalized`"
        )]
        let rate = |value: &Option<toml::Value>| match value {
            Some(toml::Value::Float(value)) if value.is_finite() => *value as f32,
            Some(toml::Value::Integer(value)) => *value as f32,
            _ => 1.0,
        };
        PlaybackRates {
            audio: rate(&self.audio_rate),
            voice_message: rate(&self.voice_message_rate),
        }
        .normalized()
    }

    /// The volume within 0–1 and the mute; a missing or unusable value is the default.
    fn media(&self) -> MediaVolume {
        let defaults = MediaVolume::default();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_precision_loss,
            reason = "clamped to 0–1 first"
        )]
        let volume = match &self.volume {
            Some(toml::Value::Float(value)) if value.is_finite() => value.clamp(0.0, 1.0) as f32,
            Some(toml::Value::Integer(value)) => (*value).clamp(0, 1) as f32,
            _ => defaults.volume,
        };
        let muted = match &self.muted {
            Some(toml::Value::Boolean(muted)) => *muted,
            _ => defaults.muted,
        };
        MediaVolume { volume, muted }.normalized()
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct WindowFile {
    x: Option<i32>,
    y: Option<i32>,
    w: Option<u32>,
    h: Option<u32>,
    maximized: Option<bool>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StatusApiFile {
    enabled: Option<bool>,
    token: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct VoiceFile {
    /// Per-file marker. Missing means linear microphone and exponential playback.
    #[serde(default)]
    cubic_volume_curve: bool,
    self_mute: Option<bool>,
    self_deaf: Option<bool>,
    /// User ids the listener muted for themselves, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    local_mutes: Vec<String>,
    /// Volume in percent by user id; only users that are not at 100 %. A table, so it
    /// comes after the plain values of `[voice]`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    volumes: BTreeMap<String, i64>,
    /// The voice settings by the names `VoiceSettings::stored` gives them. Absent in files
    /// written before they existed. The values are read one by one, so that one of the
    /// wrong type does not cost the user the file.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    settings: BTreeMap<String, toml::Value>,
    /// The soundboard's favourites and muted senders (`[voice.soundboard]`). Absent in
    /// files written before the soundboard existed, and in the machine's `settings.toml` of
    /// the per-account layout (it is the account's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    soundboard: Option<SoundboardFile>,
    /// The entrance-sound volumes and mutes (`[voice.entrance]`). Absent in files written
    /// before them, and when nothing is set.
    #[serde(default, skip_serializing_if = "EntranceFile::is_empty")]
    entrance: EntranceFile,
    /// The stream volumes (`[voice.stream_audio]`). Absent in files written before screen
    /// share existed, and in the machine's `settings.toml` of the per-account layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stream_audio: Option<StreamAudioFile>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StreamAudioFile {
    /// Store time, in seconds (`StreamAudioPrefs::clock`).
    clock_secs: Option<u64>,
    /// By stream key; an entry whose key does not parse is dropped.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    entries: BTreeMap<String, StreamAudioEntryFile>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StreamAudioEntryFile {
    volume: Option<i64>,
    muted: Option<bool>,
    last_used_secs: Option<u64>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct EntranceFile {
    /// User ids whose entrance sounds the listener does not want to hear, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    mutes: Vec<String>,
    /// Entrance volume in percent by user id; only users that are not at 100 %.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    volumes: BTreeMap<String, i64>,
}

impl EntranceFile {
    fn is_empty(&self) -> bool {
        self.mutes.is_empty() && self.volumes.is_empty()
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SoundboardFile {
    /// Favourite keys (`"<guild id|default>:<sound id>"`), in the order they were starred.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    favourites: Vec<String>,
    /// User ids whose sounds the listener does not want to hear, sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    listener_mutes: Vec<String>,
    /// The favourites have been in step with the account's synced preferences
    /// (`SoundboardPrefs::synced`). Absent (false) in files written before that.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    synced: bool,
}

impl VoiceFile {
    /// Migrate each file independently, preserving microphone and voice playback gain.
    /// Entrance and soundboard controls retain their linear formulas and stored values;
    /// the shared output slider is migrated for voice, so a linear consumer's effective
    /// gain may change (old output 50 becomes 63). One shared slider cannot preserve
    /// both the previous linear and exponential output gains simultaneously.
    fn migrate_volume_curve(&mut self) {
        use flaxative_core::voice::volumes::{
            migrate_legacy_input_percent, migrate_legacy_volume_percent,
        };

        if self.cubic_volume_curve {
            return;
        }
        let slider = |value: i64| {
            u8::try_from(value.max(0))
                .unwrap_or(MAX_VOLUME_PERCENT)
                .min(MAX_VOLUME_PERCENT)
        };
        let migrate = |value: &mut i64| {
            *value = i64::from(migrate_legacy_volume_percent(slider(*value)));
        };
        if let Some(toml::Value::Integer(percent)) = self.settings.get_mut("input_volume") {
            *percent = i64::from(migrate_legacy_input_percent(slider(*percent)));
        }
        for percent in self.volumes.values_mut() {
            migrate(percent);
        }
        if let Some(streams) = &mut self.stream_audio {
            for entry in streams.entries.values_mut() {
                if let Some(percent) = &mut entry.volume {
                    migrate(percent);
                }
            }
        }
        if let Some(toml::Value::Integer(percent)) = self.settings.get_mut("output_volume") {
            migrate(percent);
        }
        self.cubic_volume_curve = true;
    }

    fn from_settings(settings: &LocalSettings) -> Self {
        Self {
            cubic_volume_curve: true,
            self_mute: Some(settings.voice.self_mute),
            self_deaf: Some(settings.voice.self_deaf),
            settings: voice_settings_to_file(&settings.voice_settings),
            ..Self::account(
                &settings.participant_volumes,
                &settings.soundboard,
                &settings.entrance,
                &settings.stream_audio,
            )
        }
    }

    /// The machine's `[voice]` in the per-account layout: the switches and
    /// `[voice.settings]`, none of the account's tables.
    fn from_machine(machine: &MachineSettings) -> Self {
        Self {
            cubic_volume_curve: true,
            self_mute: Some(machine.voice.self_mute),
            self_deaf: Some(machine.voice.self_deaf),
            settings: voice_settings_to_file(&machine.voice_settings),
            ..Self::default()
        }
    }

    /// An account's `[voice]`: the volumes, local mutes, soundboard, entrance sounds and
    /// stream volumes, none of the machine's values.
    fn from_account(local: &AccountLocal) -> Self {
        Self::account(
            &local.participant_volumes,
            &local.soundboard,
            &local.entrance,
            &local.stream_audio,
        )
    }

    fn account(
        volumes: &ParticipantVolumes,
        soundboard: &SoundboardPrefs,
        entrance: &EntranceListenerPrefs,
        stream_audio: &StreamAudioPrefs,
    ) -> Self {
        let mut local_mutes: Vec<u64> = volumes.local_mutes.iter().map(|user| user.0).collect();
        local_mutes.sort_unstable();
        Self {
            cubic_volume_curve: true,
            self_mute: None,
            self_deaf: None,
            local_mutes: local_mutes.iter().map(u64::to_string).collect(),
            volumes: volumes
                .volumes
                .iter()
                .map(|(user, percent)| (user.0.to_string(), i64::from(*percent)))
                .collect(),
            settings: BTreeMap::new(),
            soundboard: Some({
                let mut mutes: Vec<u64> = soundboard
                    .listener_mutes
                    .iter()
                    .map(|user| user.0)
                    .collect();
                mutes.sort_unstable();
                SoundboardFile {
                    favourites: soundboard.favourites.clone(),
                    listener_mutes: mutes.iter().map(u64::to_string).collect(),
                    synced: soundboard.synced,
                }
            }),
            entrance: EntranceFile {
                mutes: entrance
                    .mutes
                    .iter()
                    .map(|user| user.0.to_string())
                    .collect(),
                volumes: entrance
                    .volumes
                    .iter()
                    .map(|(user, percent)| (user.0.to_string(), i64::from(*percent)))
                    .collect(),
            },
            stream_audio: Some(StreamAudioFile {
                clock_secs: Some(stream_audio.clock.as_secs()),
                entries: stream_audio
                    .entries
                    .iter()
                    .map(|(key, pref)| {
                        (
                            key.to_string(),
                            StreamAudioEntryFile {
                                volume: Some(i64::from(pref.volume)),
                                muted: Some(pref.muted),
                                last_used_secs: Some(pref.last_used.as_secs()),
                            },
                        )
                    })
                    .collect(),
            }),
        }
    }

    /// The account's half of `[voice]`: what [`Self::from_account`] writes.
    fn account_local(mut self, instance_url: Url) -> AccountLocal {
        self.migrate_volume_curve();
        let mut local = AccountLocal::new(instance_url);
        *local.participant_volumes = self.participant_volumes();
        *local.soundboard = self.soundboard();
        *local.stream_audio = self.stream_audio();
        *local.entrance = self.entrance();
        local
    }

    /// The stream volumes; an entry whose key is not a stream key is dropped, a volume
    /// outside 0–200 % is brought into it, and `StreamAudioPrefs::normalized` (at load)
    /// deals with the times.
    fn stream_audio(&self) -> StreamAudioPrefs {
        let empty = StreamAudioFile::default();
        let file = self.stream_audio.as_ref().unwrap_or(&empty);
        StreamAudioPrefs {
            entries: file
                .entries
                .iter()
                .filter_map(|(key, entry)| {
                    let key: StreamKey = key.parse().ok()?;
                    let volume = entry
                        .volume
                        .unwrap_or(100)
                        .clamp(0, i64::from(MAX_VOLUME_PERCENT));
                    let pref = StreamAudioPref {
                        volume: u8::try_from(volume).ok()?,
                        muted: entry.muted.unwrap_or(false),
                        last_used: Duration::from_secs(entry.last_used_secs.unwrap_or(0)),
                    };
                    Some((key, pref))
                })
                .collect(),
            clock: Duration::from_secs(file.clock_secs.unwrap_or(0)),
        }
        .normalized()
    }

    /// The soundboard preferences; a muted sender that is not a user id is dropped, and
    /// `SoundboardPrefs::normalized` (at load) deals with the favourites.
    fn soundboard(&self) -> SoundboardPrefs {
        let empty = SoundboardFile::default();
        let soundboard = self.soundboard.as_ref().unwrap_or(&empty);
        SoundboardPrefs {
            favourites: soundboard.favourites.clone(),
            listener_mutes: soundboard
                .listener_mutes
                .iter()
                .filter_map(|text| text.parse::<u64>().ok().map(Snowflake))
                .collect(),
            synced: soundboard.synced,
        }
        .normalized()
    }

    /// The entrance-sound prefs; an entry whose key is not a user id is dropped, a volume
    /// outside 0–200 % is brought into it.
    fn entrance(&self) -> EntranceListenerPrefs {
        let user = |text: &String| text.parse::<u64>().ok().map(Snowflake);
        EntranceListenerPrefs {
            volumes: self
                .entrance
                .volumes
                .iter()
                .filter_map(|(key, percent)| {
                    let percent = (*percent).clamp(0, i64::from(MAX_VOLUME_PERCENT));
                    Some((user(key)?, u8::try_from(percent).ok()?))
                })
                .collect(),
            mutes: self.entrance.mutes.iter().filter_map(user).collect(),
        }
    }

    /// The voice settings; an entry that is not a boolean, an integer or a string is
    /// dropped, and `VoiceSettings::from_stored` deals with the rest.
    fn voice_settings(&self) -> VoiceSettings {
        VoiceSettings::from_stored(
            self.settings
                .iter()
                .filter_map(|(name, value)| Some((name.as_str(), toml_to_stored(value)?))),
        )
    }

    /// The volumes and local mutes; an entry whose key is not a user id is dropped, a
    /// volume outside 0–200 % is brought into it.
    fn participant_volumes(&self) -> ParticipantVolumes {
        let user = |text: &String| text.parse::<u64>().ok().map(Snowflake);
        ParticipantVolumes {
            volumes: self
                .volumes
                .iter()
                .filter_map(|(key, percent)| {
                    let percent = (*percent).clamp(0, i64::from(MAX_VOLUME_PERCENT));
                    Some((user(key)?, u8::try_from(percent).ok()?))
                })
                .collect(),
            local_mutes: self.local_mutes.iter().filter_map(user).collect(),
        }
    }
}

impl SettingsFile {
    /// Today's one-account file: the machine's values and the account's tables in one.
    fn from_settings(settings: &LocalSettings) -> Self {
        let (machine, _) = settings.clone().split();
        Self {
            // No instance named yet (#1556) is not stored: the next start asks again.
            instance_url: (!flaxative_core::is_no_instance(&settings.instance_url))
                .then(|| settings.instance_url.to_string()),
            voice: VoiceFile::from_settings(settings),
            chat: chat_to_file(&settings.chat)
                .map(|chat| with_stored(chat, settings.chat_local.stored())),
            navigation: navigation_to_file(&settings.navigation),
            ..Self::machine(&machine)
        }
    }

    /// The machine's `settings.toml` of the per-account layout (spec §10.1): the machine's
    /// values and the account list, none of an account's tables.
    fn from_machine(
        machine: &MachineSettings,
        accounts: &AccountsStored,
        removed: &BTreeSet<AccountKey>,
    ) -> Self {
        // While no account is listed, `instance_url` is the instance of the last one signed
        // out of: the next start's login screen is on it (multi-instance plan Task 16, S1).
        let last_instance = accounts
            .accounts
            .is_empty()
            .then(|| {
                accounts
                    .last_instance
                    .as_ref()
                    .filter(|instance| !flaxative_core::is_no_instance(instance))
                    .map(ToString::to_string)
            })
            .flatten();
        let (next_account_key, front, accounts) = accounts_to_file(accounts);
        let removed_accounts = (!removed.is_empty()).then(|| {
            toml::Value::Array(
                removed
                    .iter()
                    .map(|key| toml::Value::Integer(i64::from(key.get())))
                    .collect(),
            )
        });
        Self {
            instance_url: last_instance,
            next_account_key,
            front,
            removed_accounts,
            accounts,
            ..Self::machine(machine)
        }
    }

    /// The machine's values, in either layout.
    fn machine(machine: &MachineSettings) -> Self {
        Self {
            instance_url: None,
            installation_id: Some(machine.installation_id.to_string()),
            sidebar_width: Some(u32::from(machine.sidebar_width)),
            notifications_enabled: Some(machine.notifications_enabled),
            age_block_until: machine.age_block_until.map(|until| until.unix_millis()),
            next_account_key: None,
            front: None,
            removed_accounts: None,
            window: WindowFile {
                x: machine.window.x,
                y: machine.window.y,
                w: Some(machine.window.w),
                h: Some(machine.window.h),
                maximized: Some(machine.window.maximized),
            },
            desktop_tabs: desktop_tabs_to_file(&machine.desktop_tabs),
            status_api: StatusApiFile {
                enabled: Some(machine.status_api.enabled),
                token: Some(machine.status_api.token.clone()),
            },
            voice: VoiceFile::from_machine(machine),
            media: MediaFile::from_settings(machine.media, machine.media_rates),
            update: UpdateFile::from_settings(machine.update),
            chat: machine_chat_to_file(&machine.chat)
                .map(|chat| with_stored(chat, machine.chat_local.stored())),
            navigation: None,
            rejoin_voice: rejoin_voice_to_file(machine.rejoin_voice.as_deref()),
            shell: Some(shell_to_file(&machine.shell)),
            keybinds: Some(keybinds_to_file(&machine.keybinds)),
            notifications: Some(notifications_to_file(&machine.notification_sounds)),
            overlay: Some(overlay_to_file(&machine.overlay)),
            games: Some(games_to_file(&machine.games)),
            appearance: Some(stored_table(machine.appearance.stored())),
            accessibility: Some(stored_table(machine.accessibility.stored())),
            streamer: Some(stored_table(machine.streamer.stored())),
            read_aloud: Some(machine.read_aloud.stored())
                .filter(|entries| !entries.is_empty())
                .map(stored_table),
            accounts: None,
        }
    }

    /// The account list of the per-account layout, taken out of the file; `None` when the
    /// file has neither `[[accounts]]` nor `next_account_key` (today's one-account layout).
    fn take_accounts(&mut self) -> Option<AccountsStored> {
        if self.accounts.is_none() && self.next_account_key.is_none() {
            return None;
        }

        let mut accounts = accounts_from_file(
            self.next_account_key.take().as_ref(),
            self.front.take().as_ref(),
            self.accounts.take().as_ref(),
        );
        if accounts.accounts.is_empty() {
            accounts.last_instance = self.instance_url.as_deref().and_then(instance_url);
        }
        Some(accounts)
    }

    /// The removed keys (`removed_accounts`), taken out of the file; a value that is not a
    /// usable key is dropped.
    fn take_removed(&mut self) -> BTreeSet<AccountKey> {
        self.removed_accounts
            .take()
            .as_ref()
            .and_then(toml::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|value| {
                value
                    .as_integer()
                    .and_then(|n| u32::try_from(n).ok())
                    .and_then(usable_stored_key)
            })
            .collect()
    }

    /// The settings, and whether the file had both generated values (if not, the caller
    /// writes the result back so they stay the same from now on).
    fn into_settings(mut self) -> (LocalSettings, bool) {
        self.voice.migrate_volume_curve();
        let installation_id = self
            .installation_id
            .as_deref()
            .and_then(|text| Uuid::parse_str(text).ok());
        let token = self
            .status_api
            .token
            .filter(|token| status_token_long_enough(token));
        let complete = installation_id.is_some() && token.is_some();

        let mut settings = LocalSettings::new(
            installation_id.unwrap_or_else(Uuid::new_v4),
            token.unwrap_or_else(new_status_token),
        );
        if let Some(url) = self.instance_url.as_deref().and_then(instance_url) {
            settings.instance_url = url;
        }
        if let Some(width) = self.sidebar_width {
            let max = u32::from(SIDEBAR_WIDTH_MAX);
            let clamped = width.clamp(u32::from(SIDEBAR_WIDTH_MIN), max);
            settings.sidebar_width = u16::try_from(clamped).unwrap_or(SIDEBAR_WIDTH_MAX);
        }
        if let Some(enabled) = self.notifications_enabled {
            settings.notifications_enabled = enabled;
        }
        settings.age_block_until = self
            .age_block_until
            .and_then(fluxer_proto::Timestamp::from_unix_millis);
        let defaults = WindowSettings::default();
        settings.window = WindowSettings {
            x: self.window.x,
            y: self.window.y,
            // A zero-sized window could not be found again.
            w: self.window.w.filter(|w| *w > 0).unwrap_or(defaults.w),
            h: self.window.h.filter(|h| *h > 0).unwrap_or(defaults.h),
            maximized: self.window.maximized.unwrap_or(defaults.maximized),
        };
        *settings.desktop_tabs = desktop_tabs_from_file(self.desktop_tabs.as_ref());
        settings.desktop_tabs.split_is_narrow = settings.desktop_tabs.split.is_some()
            && settings
                .window
                .w
                .saturating_sub(u32::from(settings.sidebar_width))
                .saturating_sub(120)
                < 560;
        settings.desktop_tabs.split_narrow_right = settings.desktop_tabs.split_is_narrow
            && settings.desktop_tabs.split_focus == flaxative_core::desktop_tabs::DesktopTabSide::Right;
        settings.status_api = StatusApiSettings {
            enabled: self.status_api.enabled.unwrap_or(false),
            token: settings.status_api.token,
        };
        // Deafened implies muted, whatever the file says.
        settings.voice = LocalVoiceState {
            self_mute: self.voice.self_mute.unwrap_or(false),
            self_deaf: self.voice.self_deaf.unwrap_or(false),
        }
        .normalized();
        *settings.participant_volumes = self.voice.participant_volumes();
        *settings.voice_settings = self.voice.voice_settings();
        *settings.soundboard = self.voice.soundboard();
        *settings.stream_audio = self.voice.stream_audio();
        settings.media = self.media.media();
        settings.media_rates = self.media.rates();
        *settings.entrance = self.voice.entrance();
        settings.update = self.update.update();
        *settings.chat = chat_from_file(self.chat.as_ref());
        if let Some(entries) = local_table_from_file(self.chat.as_ref(), ChatLocal::TABLE) {
            settings.chat_local.apply_stored(entries);
        }
        if let Some(entries) =
            local_table_from_file(self.appearance.as_ref(), AppearanceLocal::TABLE)
        {
            settings.appearance.apply_stored(entries);
        }
        if let Some(entries) =
            local_table_from_file(self.accessibility.as_ref(), AccessibilityLocal::TABLE)
        {
            settings.accessibility.apply_stored(entries);
        }
        if let Some(entries) = local_table_from_file(self.streamer.as_ref(), StreamerLocal::TABLE) {
            settings.streamer.apply_stored(entries);
        }
        if let Some(entries) =
            local_table_from_file(self.read_aloud.as_ref(), ReadAloudLocal::TABLE)
        {
            settings.read_aloud.apply_stored(entries);
        }
        *settings.navigation = navigation_from_file(self.navigation.as_ref());
        settings.rejoin_voice = rejoin_voice_from_file(self.rejoin_voice.as_ref());
        *settings.shell = shell_from_file(self.shell.as_ref());
        *settings.keybinds = keybinds_from_file(self.keybinds.as_ref());
        *settings.notification_sounds = notifications_from_file(self.notifications.as_ref());
        *settings.overlay = overlay_from_file(self.overlay.as_ref());
        *settings.games = games_from_file(self.games.as_ref());
        // Written back at once, so that the copy is made once.
        let migrated = migrate_ptt_key(&mut settings);
        (settings, complete && !migrated)
    }
}

/// The `[shell]` table.
fn shell_to_file(shell: &ShellSettings) -> toml::Value {
    toml::Value::Table(
        shell
            .stored()
            .into_iter()
            .map(|(name, value)| (name.to_owned(), stored_to_toml(value)))
            .collect(),
    )
}

/// The `[desktop_tabs]` table, kept machine-wide so account switches do not lose locations.
fn desktop_tabs_to_file(tabs: &DesktopTabs) -> Option<toml::Value> {
    if !tabs.enabled && tabs.tabs.is_empty() && tabs.groups.is_empty() {
        return None;
    }
    let mut table = toml::Table::new();
    table.insert("enabled".to_owned(), toml::Value::Boolean(tabs.enabled));
    table.insert(
        "next_id".to_owned(),
        toml::Value::String(tabs.next_id.to_string()),
    );
    if let Some(active) = tabs.active {
        table.insert("active".to_owned(), toml::Value::String(active.to_string()));
    }
    table.insert(
        "tabs".to_owned(),
        toml::Value::Array(
            tabs.tabs
                .iter()
                .map(|tab| {
                    let mut entry = toml::Table::new();
                    entry.insert("id".to_owned(), toml::Value::String(tab.id.to_string()));
                    entry.insert(
                        "account".to_owned(),
                        toml::Value::Integer(i64::from(tab.account.get())),
                    );
                    entry.insert(
                        "channel".to_owned(),
                        toml::Value::String(tab.channel.0.to_string()),
                    );
                    if let Some(group) = tab.group {
                        entry.insert("group".to_owned(), toml::Value::String(group.to_string()));
                    }
                    entry.insert("pinned".to_owned(), toml::Value::Boolean(tab.pinned));
                    toml::Value::Table(entry)
                })
                .collect(),
        ),
    );
    table.insert(
        "groups".to_owned(),
        toml::Value::Array(
            tabs.groups
                .iter()
                .map(|group| {
                    let mut entry = toml::Table::new();
                    entry.insert("id".to_owned(), toml::Value::String(group.id.to_string()));
                    entry.insert("name".to_owned(), toml::Value::String(group.name.clone()));
                    entry.insert("color".to_owned(), toml::Value::String(group.color.clone()));
                    entry.insert("collapsed".to_owned(), toml::Value::Boolean(group.collapsed));
                    toml::Value::Table(entry)
                })
                .collect(),
        ),
    );
    if let Some(split) = tabs.split {
        let mut entry = toml::Table::new();
        entry.insert("left".to_owned(), toml::Value::String(split.left.to_string()));
        entry.insert("right".to_owned(), toml::Value::String(split.right.to_string()));
        entry.insert("ratio".to_owned(), toml::Value::Integer(i64::from(split.ratio)));
        table.insert("split".to_owned(), toml::Value::Table(entry));
    }
    Some(toml::Value::Table(table))
}

/// Reads the desktop tab table entry by entry; malformed entries cannot invalidate settings.
fn desktop_tabs_from_file(value: Option<&toml::Value>) -> DesktopTabs {
    let Some(table) = value.and_then(toml::Value::as_table) else {
        return DesktopTabs::default();
    };
    let number = |value: Option<&toml::Value>| {
        value
            .and_then(toml::Value::as_str)
            .and_then(|value| value.parse::<u64>().ok())
            .or_else(|| value.and_then(toml::Value::as_integer).and_then(|n| u64::try_from(n).ok()))
    };
    let tabs = table
        .get("tabs")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|value| {
            let entry = value.as_table()?;
            Some(DesktopTab {
                id: number(entry.get("id"))?,
                account: AccountKey::from_stored(
                    u32::try_from(entry.get("account")?.as_integer()?).ok()?,
                )?,
                channel: fluxer_proto::Snowflake(number(entry.get("channel"))?),
                group: entry.get("group").and_then(|value| number(Some(value))),
                pinned: entry.get("pinned").and_then(toml::Value::as_bool).unwrap_or(false),
            })
        })
        .collect();
    let groups = table
        .get("groups")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|value| {
            let entry = value.as_table()?;
            Some(DesktopTabGroup {
                id: number(entry.get("id"))?,
                name: entry.get("name")?.as_str()?.to_owned(),
                color: entry.get("color")?.as_str()?.to_owned(),
                collapsed: entry
                    .get("collapsed")
                    .and_then(toml::Value::as_bool)
                    .unwrap_or(false),
            })
        })
        .collect();
    let split = table.get("split").and_then(toml::Value::as_table).and_then(|entry| {
        Some(DesktopTabSplit {
            left: number(entry.get("left"))?,
            right: number(entry.get("right"))?,
            ratio: u16::try_from(entry.get("ratio")?.as_integer()?).ok()?,
        })
    });
    let mut tabs = DesktopTabs {
        enabled: table.get("enabled").and_then(toml::Value::as_bool).unwrap_or(false),
        tabs,
        groups,
        active: number(table.get("active")),
        next_id: number(table.get("next_id")).unwrap_or(1),
        split,
        pending_new_tab: false,
        ..DesktopTabs::default()
    };
    tabs.normalize();
    tabs
}

/// The `[shell]` table, value by value; one that is not a table is the defaults.
fn shell_from_file(value: Option<&toml::Value>) -> ShellSettings {
    let mut shell = ShellSettings::default();
    if let Some(table) = table_or_warn(value, "shell") {
        shell.apply_stored(
            table
                .iter()
                .filter_map(|(name, value)| Some((name.as_str(), toml_to_stored(value)?))),
        );
    }
    shell
}

/// A table of `stored()` entries.
fn stored_table(entries: Vec<(&'static str, StoredValue)>) -> toml::Value {
    with_stored(toml::Value::Table(toml::Table::new()), entries)
}

/// `table` with the `stored()` entries added (the `[chat]` keys of `ChatLocal` beside those
/// of `LocalChatSettings`).
fn with_stored(mut table: toml::Value, entries: Vec<(&'static str, StoredValue)>) -> toml::Value {
    if let Some(map) = table.as_table_mut() {
        for (name, value) in entries {
            map.insert(name.to_owned(), stored_to_toml(value));
        }
    }
    table
}

/// The values of a user settings' local table (Settings spec §5.4) for its `apply_stored`,
/// which takes them value by value; `None` when the file has no such table (the defaults)
/// or it is not a table.
fn local_table_from_file<'a>(
    value: Option<&'a toml::Value>,
    name: &str,
) -> Option<impl Iterator<Item = (&'a str, StoredValue)>> {
    let table = table_or_warn(value, name)?;
    Some(
        table
            .iter()
            .filter_map(|(name, value)| Some((name.as_str(), toml_to_stored(value)?))),
    )
}

/// The `[overlay]` table.
fn overlay_to_file(overlay: &OverlaySettings) -> toml::Value {
    toml::Value::Table(
        overlay
            .stored()
            .into_iter()
            .map(|(name, value)| (name.to_owned(), stored_to_toml(value)))
            .collect(),
    )
}

/// The `[overlay]` table, value by value; one that is not a table is the defaults.
fn overlay_from_file(value: Option<&toml::Value>) -> OverlaySettings {
    let mut overlay = OverlaySettings::default();
    if let Some(table) = table_or_warn(value, "overlay") {
        overlay.apply_stored(
            table
                .iter()
                .filter_map(|(name, value)| Some((name.as_str(), toml_to_stored(value)?))),
        );
    }
    overlay
}

/// The `[games]` table: the switches, then `hidden` and `added`.
fn games_to_file(games: &GamesSettings) -> toml::Value {
    let mut table: toml::Table = games
        .stored()
        .into_iter()
        .map(|(name, value)| (name.to_owned(), stored_to_toml(value)))
        .collect();
    table.insert(
        "hidden".to_owned(),
        toml::Value::Array(
            games
                .hidden_stored()
                .into_iter()
                .map(toml::Value::String)
                .collect(),
        ),
    );
    table.insert(
        "added".to_owned(),
        toml::Value::Array(
            games
                .added
                .iter()
                .map(|game| {
                    let mut entry = toml::Table::new();
                    entry.insert("exe".to_owned(), toml::Value::String(game.exe.clone()));
                    entry.insert("name".to_owned(), toml::Value::String(game.name.clone()));
                    toml::Value::Table(entry)
                })
                .collect(),
        ),
    );
    toml::Value::Table(table)
}

/// The `[games]` table, value by value; one that is not a table is the defaults, a list
/// that is not a list is empty, and an entry that cannot be read is skipped (never named in
/// the log).
fn games_from_file(value: Option<&toml::Value>) -> GamesSettings {
    let mut games = GamesSettings::default();
    let Some(table) = table_or_warn(value, "games") else {
        return games;
    };
    games.apply_stored(
        table
            .iter()
            .filter_map(|(name, value)| Some((name.as_str(), toml_to_stored(value)?))),
    );
    let list = |name: &str| {
        table
            .get(name)
            .and_then(toml::Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default()
    };
    games.apply_hidden_stored(list("hidden").iter().map(|key| key.as_str().unwrap_or("")));
    games.apply_added_stored(list("added").iter().map(|entry| {
        let text = |key: &str| entry.get(key).and_then(toml::Value::as_str).unwrap_or("");
        (text("exe"), text("name"))
    }));
    games
}

/// The table `value` holds; `None` (with a warning when it is something else) for none.
fn table_or_warn<'a>(value: Option<&'a toml::Value>, name: &str) -> Option<&'a toml::Table> {
    let table = value.and_then(toml::Value::as_table);
    if table.is_none() && value.is_some() {
        tracing::warn!(
            table = name,
            "a settings table is not a table; using the defaults"
        );
    }
    table
}

/// The id of push-to-talk in `[keybinds]` (the original's).
const PUSH_TO_TALK: &str = "voice_push_to_talk";
/// The longest key name or code a stored combo keeps, in bytes (as
/// `flaxative_core::voice::MAX_PTT_KEY_BYTES`).
const MAX_KEY_BYTES: usize = 64;

/// The `[keybinds]` table: per action id, its combos as inline tables.
fn keybinds_to_file(keybinds: &StoredKeybinds) -> toml::Value {
    toml::Value::Table(
        keybinds
            .stored()
            .into_iter()
            .map(|(id, combos)| {
                let combos = combos.iter().map(combo_to_file).collect();
                (id.to_owned(), toml::Value::Array(combos))
            })
            .collect(),
    )
}

/// One combo, in the shape of spec §5.4.
fn combo_to_file(combo: &KeyCombo) -> toml::Value {
    let mut table = toml::Table::new();
    if let Some(code) = &combo.code {
        table.insert("code".to_owned(), toml::Value::String(code.clone()));
    }
    table.insert("key".to_owned(), toml::Value::String(combo.key.clone()));
    for (name, on) in [
        ("ctrl", combo.ctrl),
        ("alt", combo.alt),
        ("shift", combo.shift),
        ("meta", combo.meta),
    ] {
        table.insert(name.to_owned(), toml::Value::Boolean(on));
    }
    if let Some(button) = combo.mouse_button {
        table.insert("mouse".to_owned(), toml::Value::Integer(i64::from(button)));
    }
    for (name, on) in [
        ("modifier_only", combo.modifier_only),
        ("both_sides", combo.both_sides),
        ("global", combo.global),
    ] {
        table.insert(name.to_owned(), toml::Value::Boolean(on));
    }
    toml::Value::Table(table)
}

/// The `[keybinds]` table; see the module documentation for what is dropped. Nothing about
/// a binding is logged.
fn keybinds_from_file(value: Option<&toml::Value>) -> StoredKeybinds {
    let mut keybinds = StoredKeybinds::default();
    let Some(table) = table_or_warn(value, "keybinds") else {
        return keybinds;
    };
    keybinds.apply_stored(table.iter().filter_map(|(id, combos)| {
        let combos = combos
            .as_array()?
            .iter()
            .filter_map(combo_from_file)
            .collect();
        Some((id.as_str(), combos))
    }));
    keybinds
}

/// One combo; `None` when a value has the wrong type or the combo binds nothing. Missing
/// values are their defaults, unknown ones are ignored.
fn combo_from_file(value: &toml::Value) -> Option<KeyCombo> {
    let table = value.as_table()?;
    let text = |name: &str| -> Option<Option<String>> {
        match table.get(name) {
            None => Some(None),
            Some(toml::Value::String(text)) if text.len() <= MAX_KEY_BYTES => {
                Some(Some(text.clone()))
            }
            Some(_) => None,
        }
    };
    let flag = |name: &str| -> Option<bool> {
        match table.get(name) {
            None => Some(false),
            Some(value) => value.as_bool(),
        }
    };
    let mouse_button = match table.get("mouse") {
        None => None,
        Some(value) => Some(u8::try_from(value.as_integer()?).ok()?),
    };
    let combo = KeyCombo {
        code: text("code")?,
        key: text("key")?.unwrap_or_default(),
        ctrl: flag("ctrl")?,
        alt: flag("alt")?,
        shift: flag("shift")?,
        meta: flag("meta")?,
        mouse_button,
        modifier_only: flag("modifier_only")?,
        both_sides: flag("both_sides")?,
        global: flag("global")?,
    };
    let binds_something = combo.code.is_some()
        || !combo.key.is_empty()
        || combo.mouse_button.is_some()
        || combo.modifier_only;
    binds_something.then_some(combo)
}

/// The one-time copy of `[voice.settings].ptt_key` into `[keybinds].voice_push_to_talk`
/// (spec §5.1) when the latter is absent; whether it was made. The binding stays in-window
/// (not global), as the key was.
fn migrate_ptt_key(settings: &mut LocalSettings) -> bool {
    if settings.keybinds.get(PUSH_TO_TALK).is_some() {
        return false;
    }
    let Some(code) = settings.voice_settings.ptt_key.clone() else {
        return false;
    };
    let combo = KeyCombo {
        key: key_for_code(&code),
        code: Some(code),
        ..KeyCombo::default()
    };
    settings.keybinds.set(PUSH_TO_TALK, vec![combo]);
    true
}

/// The `KeyboardEvent.key` a US layout gives for a `KeyboardEvent.code` (the stored
/// push-to-talk key is a code): `KeyF` → `f`, `Digit4` → `4`, anything else its code.
fn key_for_code(code: &str) -> String {
    if let Some(letter) = code.strip_prefix("Key").filter(|rest| rest.len() == 1) {
        return letter.to_ascii_lowercase();
    }
    if let Some(digit) = code.strip_prefix("Digit").filter(|rest| rest.len() == 1) {
        return digit.to_owned();
    }
    code.to_owned()
}

/// The `[notifications]` table: the sound settings in `[notifications.sounds]`.
fn notifications_to_file(sounds: &StoredNotificationSounds) -> toml::Value {
    let sounds = sounds
        .stored()
        .into_iter()
        .map(|(name, value)| (name.to_owned(), stored_to_toml(value)))
        .collect();
    let mut table = toml::Table::new();
    table.insert("sounds".to_owned(), toml::Value::Table(sounds));
    toml::Value::Table(table)
}

/// `[notifications.sounds]`, value by value; anything that is not a table is the defaults.
fn notifications_from_file(value: Option<&toml::Value>) -> StoredNotificationSounds {
    let mut sounds = StoredNotificationSounds::default();
    let table = table_or_warn(value, "notifications")
        .and_then(|table| table_or_warn(table.get("sounds"), "notifications.sounds"));
    if let Some(table) = table {
        sounds.apply_stored(
            table
                .iter()
                .filter_map(|(name, value)| Some((name.as_str(), toml_to_stored(value)?))),
        );
    }
    sounds
}

/// An instance is reached over HTTP(S) and has a host; anything else is not one, nor is
/// [`flaxative_core::NO_INSTANCE`] (#1556).
fn instance_url(text: &str) -> Option<Url> {
    Url::parse(text).ok().filter(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some()
            && !flaxative_core::is_no_instance(url)
    })
}

// The per-account layout (multi-instance spec §10.1; `crate::accounts`).

/// The account file's name inside `accounts/<key>/` of the config dir.
pub(crate) const ACCOUNT_FILE_NAME: &str = "account.toml";

/// What `settings.toml` gave the per-account layout's load.
pub(crate) enum MachineRead {
    /// The machine's half, the account list and the removed keys.
    Layout(Box<(MachineSettings, AccountsStored, BTreeSet<AccountKey>)>),
    /// No `[[accounts]]` and no `next_account_key`: today's one-account file, or no file
    /// (none, or one set aside as invalid).
    NotLayout,
    /// The file is there but could not be read: nothing is set aside or written.
    Unreadable,
}

/// The machine's half and the account list from `settings.toml` (see [`MachineRead`]). An
/// invalid file is set aside as [`load`] does. As [`load`], generated values (installation
/// id, status token) and migrated voice sliders are written back only by the instance owner.
pub(crate) fn load_machine(paths: &Paths, exclusive: bool) -> MachineRead {
    let mut parsed = match read_file::<SettingsFile>(&file(paths)) {
        Read::Parsed(parsed) => parsed,
        Read::Missing | Read::Invalid => return MachineRead::NotLayout,
        Read::Unreadable => return MachineRead::Unreadable,
    };
    let Some(accounts) = parsed.take_accounts() else {
        return MachineRead::NotLayout;
    };
    let removed = parsed.take_removed();
    let needs_volume_migration = !parsed.voice.cubic_volume_curve;
    let (settings, complete) = parsed.into_settings();
    let (mut machine, _) = settings.split();
    // The layout-aware writer preserves the account list. Only the instance owner
    // persists the migration or generated values; other readers use them in memory.
    if exclusive && (!complete || needs_volume_migration)
        && let Err(error) = save_machine(paths, &machine, &accounts, &removed)
    {
        tracing::warn!(%error, "cannot write the settings file");
    }
    machine.utc_offset_minutes = i16::try_from(local_utc_offset_minutes()).unwrap_or(0);
    MachineRead::Layout(Box::new((machine, accounts, removed)))
}

/// What `settings.toml` holds, for the upgrade to the per-account layout (`crate::upgrade`).
pub(crate) enum OnDisk {
    /// No file, or an invalid one (set aside as [`load`] does).
    Nothing,
    /// The file is there but could not be read: not known, nothing is done.
    Unreadable,
    /// The per-account layout: `[[accounts]]` or `next_account_key`.
    PerAccount,
    /// Today's one-account file, read as [`load`] reads it (generated values that it lacks
    /// are generated, not written).
    OneAccount(Box<LocalSettings>),
}

/// Which layout `settings.toml` is in. Nothing is written, but an invalid file is set aside
/// as [`load`] does.
pub(crate) fn on_disk(paths: &Paths) -> OnDisk {
    let mut parsed = match read_file::<SettingsFile>(&file(paths)) {
        Read::Parsed(parsed) => parsed,
        Read::Missing | Read::Invalid => return OnDisk::Nothing,
        Read::Unreadable => return OnDisk::Unreadable,
    };
    if parsed.take_accounts().is_some() {
        return OnDisk::PerAccount;
    }
    OnDisk::OneAccount(Box::new(parsed.into_settings().0))
}

/// Writes `settings.toml` of the per-account layout: the machine's values and the account
/// list, none of an account's tables. Atomic and, on Unix, readable by the user only, as
/// [`save`].
///
/// # Errors
///
/// As [`save`].
pub(crate) fn save_machine(
    paths: &Paths,
    machine: &MachineSettings,
    accounts: &AccountsStored,
    removed: &BTreeSet<AccountKey>,
) -> Result<(), SettingsError> {
    let path = file(paths);
    let text = toml::to_string(&SettingsFile::from_machine(machine, accounts, removed))?;
    let text = with_unknown_kept(&path, text);
    write_atomically(&path, text.as_bytes()).map_err(|source| SettingsError::Io { path, source })
}

/// What an account's `account.toml` holds: its half, and who the folder belongs to.
pub(crate) struct AccountRead {
    /// The account's half, on the instance given to [`read_account`].
    pub(crate) local: AccountLocal,
    /// Persist migrated listener preferences on the normal guarded account rewrite.
    pub(crate) volume_curve_stale: bool,
    /// The `[account]` table: who the folder belongs to (review of #1278, F1). `None` in a
    /// file written before it was kept, in a missing file and in one that cannot be read.
    pub(crate) identity: Option<AccountIdentity>,
    /// The file is there but could not be read (an I/O error): it is not to be written over
    /// this run.
    pub(crate) unreadable: bool,
    /// When the user last changed the account's own data (`[account] changed_at`, Unix
    /// seconds): settings the user set, not an identity, right or navigation rewrite.
    /// Decides which half is newer in a merge (review of PR #1412, round 2, S3).
    pub(crate) changed_at: Option<u64>,
}

/// An account's half from its `account.toml` at `path`, on `instance_url` (the account
/// list's), and the identity the file names. A missing file is the empty half; one that cannot
/// be read is set aside (`account.toml.bad`) and is the empty half too; inside it an entry
/// that cannot be read is dropped and unknown keys are ignored, as in `settings.toml`.
pub(crate) fn read_account(path: &Path, instance_url: Url) -> AccountRead {
    match read_file::<AccountFile>(path) {
        Read::Parsed(parsed) => {
            let identity = identity_from_file(parsed.account.as_ref());
            let changed_at = parsed
                .account
                .as_ref()
                .and_then(|account| account.get("changed_at"))
                .and_then(toml::Value::as_integer)
                .and_then(|secs| u64::try_from(secs).ok());
            AccountRead {
                volume_curve_stale: !parsed.voice.cubic_volume_curve
                    && (!parsed.voice.volumes.is_empty()
                        || parsed.voice.stream_audio.as_ref().is_some_and(|streams| {
                            streams.entries.values().any(|entry| entry.volume.is_some())
                        })),
                local: parsed.into_local(instance_url),
                identity,
                unreadable: false,
                changed_at,
            }
        }
        read => AccountRead {
            local: AccountLocal::new(instance_url),
            volume_curve_stale: false,
            identity: None,
            unreadable: matches!(read, Read::Unreadable),
            changed_at: None,
        },
    }
}

/// Now, in Unix seconds.
pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Writes an account's `account.toml` at `path`, its identity with its half, atomically
/// and, on Unix, readable by the user only (it holds drafts).
///
/// # Errors
///
/// As [`save`].
pub(crate) fn save_account(
    path: &Path,
    identity: &AccountIdentity,
    local: &AccountLocal,
    changed_at: Option<u64>,
) -> Result<(), SettingsError> {
    let mut file = AccountFile::from_local(local);
    let mut account = identity_to_file(identity);
    if let toml::Value::Table(table) = &mut account
        && let Some(changed_at) = changed_at
    {
        table.insert(
            "changed_at".to_owned(),
            toml::Value::Integer(i64::try_from(changed_at).unwrap_or(i64::MAX)),
        );
    }
    file.account = Some(account);
    let text = toml::to_string(&file)?;
    write_atomically(path, text.as_bytes()).map_err(|source| SettingsError::Io {
        path: path.to_owned(),
        source,
    })
}

/// `accounts/<key>/account.toml`: the account's identity (`[account]`: `key`,
/// `instance_url`, and when known `user_id`, `username`, `avatar`; `released_token = true`
/// while its token may still be under the instance's entry a released build used), then the
/// account's tables of today's `settings.toml`, under the same names (`[voice]` with
/// `local_mutes`, `[voice.volumes]`, `[voice.soundboard]`, `[voice.entrance]`,
/// `[voice.stream_audio]`; `[chat]` with `trusted_domains`, `forum_filters`,
/// `[chat.drafts]`, `[chat.recent_searches]`; `[navigation]`), read the same way. No
/// `Debug`: it holds drafts.
#[derive(Default, Serialize, Deserialize)]
struct AccountFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account: Option<toml::Value>,
    #[serde(default)]
    voice: VoiceFile,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chat: Option<toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    navigation: Option<toml::Value>,
}

impl AccountFile {
    fn from_local(local: &AccountLocal) -> Self {
        Self {
            account: None,
            voice: VoiceFile::from_account(local),
            chat: account_chat_to_file(local),
            navigation: navigation_to_file(&local.navigation),
        }
    }

    fn into_local(self, instance_url: Url) -> AccountLocal {
        let mut local = self.voice.account_local(instance_url);
        let chat = chat_from_file(self.chat.as_ref());
        local.drafts = chat.drafts;
        local.recent_searches = chat.recent_searches;
        local.trusted_domains = chat.trusted_domains;
        local.forum_filters = chat.forum_filters;
        *local.navigation = navigation_from_file(self.navigation.as_ref());
        local
    }
}

/// `[account]` as written.
fn identity_to_file(identity: &AccountIdentity) -> toml::Value {
    let record = &identity.record;
    let mut table = toml::Table::new();
    table.insert(
        "key".to_owned(),
        toml::Value::Integer(i64::from(record.key.get())),
    );
    table.insert(
        "instance_url".to_owned(),
        toml::Value::String(record.instance.to_string()),
    );
    let mut text = |name: &str, value: Option<String>| {
        if let Some(value) = value {
            table.insert(name.to_owned(), toml::Value::String(value));
        }
    };
    text("user_id", record.user_id.map(|id| id.0.to_string()));
    text("username", record.username.clone());
    text("avatar", record.avatar.clone());
    if identity.released_token {
        table.insert("released_token".to_owned(), toml::Value::Boolean(true));
    }
    toml::Value::Table(table)
}

/// `[account]` as read: `None` without a usable key or instance URL; a user id, username
/// or avatar that cannot be read is unknown, as in `[[accounts]]`.
fn identity_from_file(value: Option<&toml::Value>) -> Option<AccountIdentity> {
    let table = value?.as_table()?;
    let text = |name: &str| table.get(name).and_then(toml::Value::as_str);
    let key = table
        .get("key")?
        .as_integer()
        .and_then(|n| u32::try_from(n).ok())
        .and_then(usable_stored_key)?;
    Some(AccountIdentity {
        record: AccountRecord {
            key,
            instance: instance_url(text("instance_url")?)?,
            user_id: text("user_id").and_then(snowflake),
            username: text("username").map(str::to_owned),
            avatar: text("avatar").map(str::to_owned),
            // Kept in `[[accounts]]`, the machine's (#1576), not in the account's file.
            collapsed: false,
        },
        released_token: table
            .get("released_token")
            .and_then(toml::Value::as_bool)
            .unwrap_or(false),
    })
}

/// `next_account_key`, `front` and `[[accounts]]` as written.
fn accounts_to_file(
    accounts: &AccountsStored,
) -> (
    Option<toml::Value>,
    Option<toml::Value>,
    Option<toml::Value>,
) {
    let next = toml::Value::Integer(i64::from(accounts.next_key));
    let front = accounts
        .front
        .map(|key| toml::Value::Integer(i64::from(key.get())));
    let list = (!accounts.accounts.is_empty()).then(|| {
        toml::Value::Array(
            accounts
                .accounts
                .iter()
                .map(|record| {
                    let mut entry = toml::Table::new();
                    entry.insert(
                        "key".to_owned(),
                        toml::Value::Integer(i64::from(record.key.get())),
                    );
                    entry.insert(
                        "instance_url".to_owned(),
                        toml::Value::String(record.instance.to_string()),
                    );
                    let mut text = |name: &str, value: Option<String>| {
                        if let Some(value) = value {
                            entry.insert(name.to_owned(), toml::Value::String(value));
                        }
                    };
                    text("user_id", record.user_id.map(|id| id.0.to_string()));
                    text("username", record.username.clone());
                    text("avatar", record.avatar.clone());
                    if record.collapsed {
                        entry.insert("collapsed".to_owned(), toml::Value::Boolean(true));
                    }
                    toml::Value::Table(entry)
                })
                .collect(),
        )
    });
    (Some(next), front, list)
}

/// The machine's half with fresh generated values, for a per-account layout whose
/// `settings.toml` is gone (missing, or set aside as unreadable) while account folders remain
/// (`crate::accounts::load_client`). Written back by the caller.
pub(crate) fn default_machine() -> MachineSettings {
    let (mut machine, _) = defaults().split();
    machine.utc_offset_minutes = i16::try_from(local_utc_offset_minutes()).unwrap_or(0);
    machine
}

/// The key a stored number names, when a key can follow it: `0` is never a key, and
/// `u32::MAX` would leave no next key to hand out.
pub(crate) fn usable_stored_key(n: u32) -> Option<AccountKey> {
    n.checked_add(1)?;
    AccountKey::from_stored(n)
}

/// The account list, value by value: an entry without a usable key (a number from 1, below
/// `u32::MAX`) or instance URL, or with the key of an earlier entry, is dropped; a user id,
/// username or avatar that cannot be read is unknown, a `collapsed` that is not `true` is
/// expanded (#1576). `front` must name a listed account (else none), and the next key is
/// past every key in the list, the dropped entries' too (their folders may hold that
/// account's files), whatever the file says, so a key is never handed out twice. Nothing in
/// it is logged but counts.
fn accounts_from_file(
    next: Option<&toml::Value>,
    front: Option<&toml::Value>,
    list: Option<&toml::Value>,
) -> AccountsStored {
    let stored_key = |value: &toml::Value| {
        value
            .as_integer()
            .and_then(|n| u32::try_from(n).ok())
            .and_then(usable_stored_key)
    };
    let entries = list.and_then(toml::Value::as_array);
    if list.is_some() && entries.is_none() {
        tracing::warn!("[[accounts]] in the settings is not a list; no accounts");
    }
    let mut accounts: Vec<AccountRecord> = Vec::new();
    let mut dropped = 0_usize;
    // Past every usable key the list names, kept or dropped.
    let mut past_listed = AccountKey::FIRST.get();
    for entry in entries.into_iter().flatten() {
        if let Some(key) = entry
            .as_table()
            .and_then(|entry| entry.get("key"))
            .and_then(stored_key)
        {
            past_listed = past_listed.max(key.get() + 1);
        }
        let record = entry.as_table().and_then(|entry| {
            let text = |name: &str| entry.get(name).and_then(toml::Value::as_str);
            Some(AccountRecord {
                key: stored_key(entry.get("key")?)?,
                instance: instance_url(text("instance_url")?)?,
                user_id: text("user_id").and_then(snowflake),
                username: text("username").map(str::to_owned),
                avatar: text("avatar").map(str::to_owned),
                collapsed: entry
                    .get("collapsed")
                    .and_then(toml::Value::as_bool)
                    .unwrap_or(false),
            })
        });
        match record {
            Some(record) if !accounts.iter().any(|seen| seen.key == record.key) => {
                accounts.push(record);
            }
            _ => dropped += 1,
        }
    }
    if dropped > 0 {
        tracing::warn!(
            dropped,
            "unreadable or repeated entries in [[accounts]] dropped"
        );
    }
    let front = front
        .and_then(stored_key)
        .filter(|key| accounts.iter().any(|record| record.key == *key));
    let next_key = next
        .and_then(stored_key)
        .map_or(0, AccountKey::get)
        .max(past_listed);
    AccountsStored {
        accounts,
        front,
        next_key,
        last_instance: None,
    }
}

#[cfg(test)]
mod volume_curve_migration_tests {
    use super::*;

    #[test]
    fn migrates_input_and_playback_once_and_preserves_linear_entrance() {
        let mut voice = VoiceFile {
            settings: BTreeMap::from([
                ("input_volume".to_owned(), toml::Value::Integer(50)),
                ("output_volume".to_owned(), toml::Value::Integer(50)),
            ]),
            volumes: BTreeMap::from([
                ("1".to_owned(), 50),
                ("2".to_owned(), 0),
                ("3".to_owned(), 150),
            ]),
            entrance: EntranceFile {
                volumes: BTreeMap::from([("1".to_owned(), 50)]),
                ..EntranceFile::default()
            },
            stream_audio: Some(StreamAudioFile {
                entries: BTreeMap::from([(
                    "stream".to_owned(),
                    StreamAudioEntryFile {
                        volume: Some(50),
                        ..StreamAudioEntryFile::default()
                    },
                )]),
                ..StreamAudioFile::default()
            }),
            ..VoiceFile::default()
        };

        voice.migrate_volume_curve();
        assert_eq!(voice.settings["input_volume"], toml::Value::Integer(79));
        assert_eq!(voice.settings["output_volume"], toml::Value::Integer(63));
        assert_eq!(voice.volumes["1"], 63);
        assert_eq!(voice.volumes["2"], 0);
        assert_eq!(voice.volumes["3"], 150);
        assert_eq!(voice.entrance.volumes["1"], 50);
        assert_eq!(
            voice.stream_audio.as_ref().unwrap().entries["stream"].volume,
            Some(63)
        );

        let encoded = toml::to_string(&voice).expect("encode");
        let mut voice: VoiceFile = toml::from_str(&encoded).expect("decode");
        assert!(voice.cubic_volume_curve);
        voice.migrate_volume_curve();
        assert_eq!(voice.settings["input_volume"], toml::Value::Integer(79));
        assert_eq!(voice.volumes["1"], 63);
        assert_eq!(voice.settings["output_volume"], toml::Value::Integer(63));
    }
}

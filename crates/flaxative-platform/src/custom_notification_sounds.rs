//! Device-local custom notification sounds, stored as bounded audio blobs in durable user data.
//!
//! The sound key is the canonical notification cue name, matching Fluxer's `soundType` key.
//! No source file path is retained: only the validated display filename and audio bytes are
//! stored. Callers should validate/decode the bytes with the playback decoder before `put`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use flaxative_core::shell::notif_prefs::NotificationSound;
use flaxative_ui::files::CustomNotificationSoundInfo;
use rusqlite::{Connection, OptionalExtension, params};

use crate::paths::Paths;

/// The largest custom notification sound accepted by the official client contract (2 MiB).
pub const MAX_CUSTOM_SOUND_BYTES: usize = 2 * 1024 * 1024;
const FILE_NAME: &str = "custom-notification-sounds.sqlite3";
const ACCEPTED_EXTENSIONS: &[&str] = &["mp3", "wav", "ogg", "m4a", "aac", "flac", "opus", "webm"];

/// A saved cue, including its user-facing filename and its raw audio bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomNotificationSound {
    pub file_name: String,
    pub uploaded_at_ms: i64,
    pub bytes: Vec<u8>,
}

/// A local sound operation failed or the selected file was not acceptable.
#[derive(Debug, thiserror::Error)]
pub enum CustomSoundError {
    #[error("custom notification sound database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("custom notification sound database is busy")]
    Busy,
    #[error("custom notification sound must not be empty")]
    Empty,
    #[error("custom notification sound exceeds the 2 MiB limit")]
    TooLarge,
    #[error("unsupported custom notification sound type")]
    UnsupportedType,
    #[error("custom notification sound filename is empty or invalid")]
    InvalidFileName,
    #[error("custom notification sound timestamp is out of range")]
    InvalidTimestamp,
    #[error("could not create custom notification sound data directory: {0}")]
    CreateDirectory(#[source] std::io::Error),
}

/// The durable, device-local custom notification sound database.
#[derive(Debug)]
pub struct CustomNotificationSounds {
    conn: Mutex<Connection>,
}

impl CustomNotificationSounds {
    /// The database file in durable app data, never the disposable cache.
    #[must_use]
    pub fn file(paths: &Paths) -> PathBuf {
        paths.data_dir.join(FILE_NAME)
    }

    /// Opens or creates the sound database under `paths.data_dir`.
    pub fn open(paths: &Paths) -> Result<Self, CustomSoundError> {
        fs::create_dir_all(&paths.data_dir).map_err(CustomSoundError::CreateDirectory)?;
        let conn = Connection::open(Self::file(paths))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS custom_notification_sounds (
                 sound_type TEXT PRIMARY KEY NOT NULL,
                 audio BLOB NOT NULL,
                 file_name TEXT NOT NULL,
                 uploaded_at_ms INTEGER NOT NULL
             ) WITHOUT ROWID;",
        )?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    /// Loads one cue's saved custom audio, if present.
    pub fn get(&self, sound: NotificationSound) -> Result<Option<CustomNotificationSound>, CustomSoundError> {
        let conn = self.conn.lock().map_err(|_| CustomSoundError::Busy)?;
        conn.query_row(
            "SELECT file_name, uploaded_at_ms, audio FROM custom_notification_sounds
             WHERE sound_type = ?1 AND length(audio) BETWEEN 1 AND ?2 AND length(file_name) <= 255",
            params![sound.as_str(), MAX_CUSTOM_SOUND_BYTES as i64],
            |row| Ok(CustomNotificationSound {
                file_name: row.get(0)?,
                uploaded_at_ms: row.get(1)?,
                bytes: row.get(2)?,
            }),
        )
        .optional()
        .map_err(Into::into)
    }

    /// Lists cue keys and sanitized display names without selecting or copying audio blobs.
    pub fn list(&self) -> Result<Vec<CustomNotificationSoundInfo>, CustomSoundError> {
        let conn = self.conn.lock().map_err(|_| CustomSoundError::Busy)?;
        let mut statement = conn.prepare(
            "SELECT sound_type, file_name FROM custom_notification_sounds
             WHERE length(audio) BETWEEN 1 AND ?1 AND length(file_name) <= 255
             ORDER BY sound_type",
        )?;
        let rows = statement.query_map([MAX_CUSTOM_SOUND_BYTES as i64], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut sounds = Vec::new();
        for row in rows {
            let (cue, file_name) = row?;
            if let (Some(sound), Some(file_name)) =
                (NotificationSound::parse(&cue), display_file_name(&file_name))
            {
                sounds.push(CustomNotificationSoundInfo {
                    sound,
                    file_name: file_name.to_owned(),
                });
            }
        }
        Ok(sounds)
    }

    /// Atomically replaces one cue after validating the full input. A failed validation or
    /// database write leaves the previous cue intact.
    pub fn put(
        &self,
        sound: NotificationSound,
        file_name: &str,
        content_type: Option<&str>,
        bytes: &[u8],
    ) -> Result<(), CustomSoundError> {
        validate_custom_sound(file_name, content_type, bytes)?;
        let display_name = display_file_name(file_name).ok_or(CustomSoundError::InvalidFileName)?;
        let uploaded_at_ms: i64 = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| CustomSoundError::InvalidTimestamp)?
            .as_millis()
            .try_into()
            .map_err(|_| CustomSoundError::InvalidTimestamp)?;
        let conn = self.conn.lock().map_err(|_| CustomSoundError::Busy)?;
        conn.execute(
            "INSERT INTO custom_notification_sounds (sound_type, audio, file_name, uploaded_at_ms)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(sound_type) DO UPDATE SET audio = excluded.audio,
                 file_name = excluded.file_name, uploaded_at_ms = excluded.uploaded_at_ms",
            params![sound.as_str(), bytes, display_name, uploaded_at_ms],
        )?;
        Ok(())
    }

    /// Removes one cue's custom audio. Removing a missing cue is successful and idempotent.
    pub fn delete(&self, sound: NotificationSound) -> Result<(), CustomSoundError> {
        let conn = self.conn.lock().map_err(|_| CustomSoundError::Busy)?;
        conn.execute(
            "DELETE FROM custom_notification_sounds WHERE sound_type = ?1",
            [sound.as_str()],
        )?;
        Ok(())
    }
}

/// Checks the size and the official supported extension/MIME contract without modifying any
/// existing record. Actual format decoding belongs at the import/playback boundary.
pub fn validate_custom_sound(
    file_name: &str,
    content_type: Option<&str>,
    bytes: &[u8],
) -> Result<(), CustomSoundError> {
    if bytes.is_empty() {
        return Err(CustomSoundError::Empty);
    }
    if bytes.len() > MAX_CUSTOM_SOUND_BYTES {
        return Err(CustomSoundError::TooLarge);
    }
    let display_name = display_file_name(file_name).ok_or(CustomSoundError::InvalidFileName)?;
    let extension_ok = Path::new(display_name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| ACCEPTED_EXTENSIONS.iter().any(|accepted| extension.eq_ignore_ascii_case(accepted)));
    let mime_ok = content_type
        .and_then(|mime| mime.split(';').next())
        .map(str::trim)
        .is_some_and(|mime| mime.to_ascii_lowercase().starts_with("audio/"));
    if !extension_ok && !mime_ok {
        return Err(CustomSoundError::UnsupportedType);
    }
    Ok(())
}

/// Keeps a display filename only; strips both platform path separators and control characters.
fn display_file_name(file_name: &str) -> Option<&str> {
    let name = file_name.rsplit(['/', '\\']).next()?.trim();
    (!name.is_empty()
        && name.len() <= 255
        && !name.chars().any(char::is_control))
    .then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn saves_and_reloads_audio_in_durable_data_directory() {
        let dir = tempdir().unwrap();
        let paths = Paths::under(dir.path());
        let sound = NotificationSound::IncomingCall;
        let bytes = b"synthetic-fixture-audio";
        let store = CustomNotificationSounds::open(&paths).unwrap();
        store.put(sound, "ring.OGG", None, bytes).unwrap();
        let loaded = CustomNotificationSounds::open(&paths).unwrap().get(sound).unwrap().unwrap();
        assert_eq!(loaded.file_name, "ring.OGG");
        assert_eq!(loaded.bytes, bytes);
        assert!(loaded.uploaded_at_ms > 0);
        assert_eq!(CustomNotificationSounds::file(&paths).parent(), Some(paths.data_dir.as_path()));
        assert!(!CustomNotificationSounds::file(&paths).starts_with(&paths.cache_dir));
        assert_eq!(
            CustomNotificationSounds::open(&paths).unwrap().list().unwrap(),
            vec![CustomNotificationSoundInfo {
                sound,
                file_name: "ring.OGG".to_owned(),
            }]
        );
    }

    #[test]
    fn invalid_replacement_keeps_previous_record() {
        let dir = tempdir().unwrap();
        let store = CustomNotificationSounds::open(&Paths::under(dir.path())).unwrap();
        let sound = NotificationSound::Mute;
        store.put(sound, "mute.wav", Some("audio/wav"), b"old-valid-fixture").unwrap();
        assert!(matches!(store.put(sound, "bad.exe", None, b"replacement"), Err(CustomSoundError::UnsupportedType)));
        assert_eq!(store.get(sound).unwrap().unwrap().bytes, b"old-valid-fixture");
    }

    #[test]
    fn delete_is_idempotent_and_only_removes_the_requested_cue() {
        let dir = tempdir().unwrap();
        let store = CustomNotificationSounds::open(&Paths::under(dir.path())).unwrap();
        store.put(NotificationSound::Mute, "mute.wav", None, b"mute fixture").unwrap();
        store.put(NotificationSound::Unmute, "unmute.wav", None, b"unmute fixture").unwrap();
        store.delete(NotificationSound::Mute).unwrap();
        store.delete(NotificationSound::Mute).unwrap();
        assert!(store.get(NotificationSound::Mute).unwrap().is_none());
        assert_eq!(store.get(NotificationSound::Unmute).unwrap().unwrap().bytes, b"unmute fixture");
    }

    #[test]
    fn validates_size_type_and_mime_without_retaining_source_path() {
        assert!(validate_custom_sound("/private/path/sound.MP3", None, b"fixture").is_ok());
        assert!(validate_custom_sound("sound.bin", Some("audio/ogg; codecs=opus"), b"fixture").is_ok());
        assert!(matches!(validate_custom_sound("sound.bin", None, b"fixture"), Err(CustomSoundError::UnsupportedType)));
        assert!(matches!(validate_custom_sound("sound.wav", None, &[]), Err(CustomSoundError::Empty)));
        let too_large = vec![0; MAX_CUSTOM_SOUND_BYTES + 1];
        assert!(matches!(validate_custom_sound("sound.wav", None, &too_large), Err(CustomSoundError::TooLarge)));
        let dir = tempdir().unwrap();
        let store = CustomNotificationSounds::open(&Paths::under(dir.path())).unwrap();
        store.put(NotificationSound::Mute, "/private/path/sound.MP3", None, b"fixture").unwrap();
        assert_eq!(store.get(NotificationSound::Mute).unwrap().unwrap().file_name, "sound.MP3");
    }
}

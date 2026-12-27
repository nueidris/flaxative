//! The sound files of the soundboard and entrance-sound dialogs: [`AppSoundFiles`] reads them
//! as `flaxative_platform::files::SoundFiles` does, and outlines and trims them with
//! `flaxative_audio::edit` on the blocking pool, for the trimmer.
//!
//! Nothing of a file, its bytes or its path is logged; errors carry no more than
//! [`FileError`] says.

use std::future::Future;
use std::ops::Range;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;

use flaxative_core::shell::notif_prefs::NotificationSound;
use flaxative_core::voice::SoundBytes;
use flaxative_platform::{CustomNotificationSounds, Paths, SoundFiles};
use flaxative_ui::files::{CustomNotificationSoundInfo, FileError, SoundFileReader, SoundOutline};
use tokio::runtime::Handle;

/// A future the reader returns, runnable on any executor.
type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// How many peaks the trimmer's waveform is drawn with (the original's `AudioWaveform`).
pub const OUTLINE_BUCKETS: usize = 300;

/// [`SoundFileReader`] of the client: reads through [`SoundFiles`], decodes and encodes on
/// the blocking pool of the tokio runtime it was created on.
#[derive(Clone, Debug)]
pub struct AppSoundFiles {
    files: SoundFiles,
    runtime: Option<Handle>,
    custom_sounds: Option<std::sync::Arc<CustomNotificationSounds>>,
}

impl AppSoundFiles {
    /// Create it inside the application's tokio runtime: the work runs on its blocking pool,
    /// whichever executor polls the futures (iced does not poll them on tokio).
    #[must_use]
    pub fn new() -> Self {
        Self {
            files: SoundFiles::new(),
            runtime: Handle::try_current().ok(),
            custom_sounds: None,
        }
    }

    /// Create the file service against this app instance's durable data directory.
    #[must_use]
    pub fn with_paths(paths: Paths) -> Self {
        let custom_sounds = CustomNotificationSounds::open(&paths)
            .map(std::sync::Arc::new)
            .map_err(|error| tracing::warn!(%error, "custom notification sounds are unavailable"))
            .ok();
        Self { custom_sounds, ..Self::new() }
    }

    /// Runs `work` on the blocking pool; decoding a long file takes a while.
    fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> Result<T, FileError> + Send + 'static,
    ) -> BoxFuture<Result<T, FileError>> {
        let runtime = self.runtime.clone();
        Box::pin(async move {
            let runtime = runtime
                .or_else(|| Handle::try_current().ok())
                .ok_or_else(|| FileError::Io("no tokio runtime to decode sounds on".to_owned()))?;
            runtime
                .spawn_blocking(work)
                .await
                .map_err(|error| FileError::Io(error.to_string()))?
        })
    }
}

impl Default for AppSoundFiles {
    fn default() -> Self {
        Self::new()
    }
}

impl SoundFileReader for AppSoundFiles {
    fn read(&self, path: PathBuf, max_bytes: usize) -> BoxFuture<Result<SoundBytes, FileError>> {
        self.files.read(path, max_bytes)
    }

    fn custom_notification_sounds(
        &self,
    ) -> Result<Vec<CustomNotificationSoundInfo>, FileError> {
        self.custom_sounds
            .as_ref()
            .ok_or(FileError::Unsupported)?
            .list()
            .map_err(|_| FileError::Unsupported)
    }

    fn save_custom_notification_sound(
        &self,
        sound: NotificationSound,
        file_name: String,
        content_type: String,
        bytes: SoundBytes,
    ) -> BoxFuture<Result<(), FileError>> {
        let Some(custom_sounds) = self.custom_sounds.clone() else {
            return Box::pin(async {
                Err(FileError::Io("custom notification sound storage is unavailable".to_owned()))
            });
        };
        self.blocking(move || {
            // Decode before the transaction: extension and MIME are hints only, and a failed
            // replacement must leave the prior cue intact.
            let content_type = content_type.starts_with("audio/").then_some(content_type.as_str());
            flaxative_audio::clip::decode(bytes.as_slice(), content_type)
                .map_err(|_| FileError::Unsupported)?;
            custom_sounds
                .put(sound, &file_name, content_type, bytes.as_slice())
                .map_err(|_| FileError::Unsupported)
        })
    }

    fn delete_custom_notification_sound(
        &self,
        sound: NotificationSound,
    ) -> BoxFuture<Result<(), FileError>> {
        let Some(custom_sounds) = self.custom_sounds.clone() else {
            return Box::pin(async {
                Err(FileError::Io("custom notification sound storage is unavailable".to_owned()))
            });
        };
        self.blocking(move || {
            custom_sounds.delete(sound).map_err(|_| FileError::Unsupported)
        })
    }

    fn outline(
        &self,
        bytes: SoundBytes,
        content_type: Option<String>,
    ) -> BoxFuture<Result<SoundOutline, FileError>> {
        self.blocking(move || {
            let outline = flaxative_audio::edit::outline(
                bytes.as_slice(),
                content_type.as_deref(),
                OUTLINE_BUCKETS,
            )
            .map_err(|_| FileError::Unsupported)?;
            Ok(SoundOutline {
                duration: outline.duration,
                channels: outline.channels,
                peaks: outline.peaks,
                truncated: outline.truncated,
            })
        })
    }

    fn trim(
        &self,
        bytes: SoundBytes,
        content_type: Option<String>,
        range: Range<Duration>,
        mono: bool,
    ) -> BoxFuture<Result<SoundBytes, FileError>> {
        self.blocking(move || {
            flaxative_audio::edit::trim_to_wav(
                bytes.as_slice(),
                content_type.as_deref(),
                range,
                mono,
            )
            .map(SoundBytes::from)
            .map_err(|_| FileError::Unsupported)
        })
    }
}

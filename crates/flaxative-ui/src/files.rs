//! Files the user picks and clipboard images: the interfaces the shell is handed.
//!
//! The crate opens no file, dialog or clipboard itself. Each is an injected trait whose
//! futures the shell runs through `iced::Task::perform`, like [`crate::images::ImageLoader`]:
//!
//! - [`SoundFileReader`] (`flaxative_platform::files::SoundFiles`) reads the sound file the
//!   soundboard's upload dialog asks for, and outlines and trims it for the trimmer;
//! - [`Dialogs`] (`flaxative_platform::dialogs::RfdDialogs`) shows the native open and save
//!   dialogs and answers with paths ([`PickedFile`]), never contents;
//! - [`ClipboardImages`] (`flaxative_platform::clipboard::ArboardClipboard`) reads and writes
//!   images on the system clipboard as PNG, and clears a copied secret once its time is up
//!   ([`ClipboardImages::clear_text_if`], #1469). Other text goes through iced's own
//!   clipboard task;
//! - [`LocalFiles`] (`apps/flaxative`'s `Desktop`) names what the window hands over (a dropped
//!   path, a pasted image) as the store's [`FileRef`]s: it reads a dropped file's size and
//!   type, keeps a pasted image in the runtime until its upload reads it, and decodes the
//!   upload tray's previews of image files.
//!
//! `apps/flaxative` creates them and passes them to [`crate::run`].

use std::fmt;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;

use flaxative_core::chat::FileRef;
use flaxative_core::shell::notif_prefs::NotificationSound;
use flaxative_core::voice::SoundBytes;
use iced::futures::future::BoxFuture;
use image::RgbaImage;

/// Why a file was not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileError {
    /// Larger than the limit asked for; nothing of it was kept.
    TooLarge,
    /// The file could not be opened or read: the system's message.
    Io(String),
    /// The reader cannot do this (the default body of [`SoundFileReader::outline`] and
    /// [`SoundFileReader::trim`]), or the sound could not be decoded.
    Unsupported,
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("the file is too large"),
            Self::Io(message) => f.write_str(message),
            Self::Unsupported => f.write_str("the sound cannot be read"),
        }
    }
}

impl std::error::Error for FileError {}

/// The shape of a sound, for the trimmer's waveform (`flaxative_audio::edit::SoundOutline`).
#[derive(Clone, Debug, PartialEq)]
pub struct SoundOutline {
    pub duration: Duration,
    pub channels: u16,
    /// The loudest sample of each slice of the sound, 0 to 1, as many as were asked for.
    pub peaks: Vec<f32>,
    /// Only the start of a longer sound was read (`flaxative_audio::edit::MAX_EDIT_DURATION`,
    /// 10 minutes): `duration` and `peaks` are those of that part.
    pub truncated: bool,
}

/// Reads a file the user picked, and outlines and trims sounds. Implemented outside this
/// crate (`flaxative_platform::files::SoundFiles`, over `flaxative_audio::edit`).
///
/// The returned futures must be runnable on any executor (iced does not poll them on a tokio
/// runtime) and must not block it.
pub trait SoundFileReader: Send + Sync {
    /// The bytes of the file at `path`, or [`FileError::TooLarge`] for one of more than
    /// `max_bytes`, which is then not read beyond that.
    fn read(
        &self,
        path: PathBuf,
        max_bytes: usize,
    ) -> BoxFuture<'static, Result<SoundBytes, FileError>>;

    /// Lists only cue keys and sanitized display filenames; never reads audio blobs.
    fn custom_notification_sounds(
        &self,
    ) -> Result<Vec<CustomNotificationSoundInfo>, FileError> {
        Ok(Vec::new())
    }

    /// Saves one validated, device-local custom notification sound. Implementations decode
    /// the bytes before replacing an existing cue; no source path is retained.
    fn save_custom_notification_sound(
        &self,
        sound: NotificationSound,
        file_name: String,
        content_type: String,
        bytes: SoundBytes,
    ) -> BoxFuture<'static, Result<(), FileError>> {
        let _ = (sound, file_name, content_type, bytes);
        Box::pin(async { Err(FileError::Unsupported) })
    }

    /// Removes one cue's custom notification sound. A missing cue is successful.
    fn delete_custom_notification_sound(
        &self,
        sound: NotificationSound,
    ) -> BoxFuture<'static, Result<(), FileError>> {
        let _ = sound;
        Box::pin(async { Err(FileError::Unsupported) })
    }

    /// The waveform of the sound `bytes` (its type, when known, helps the decoder), for the
    /// trimmer. [`FileError::Unsupported`] by default, and when it cannot be decoded.
    fn outline(
        &self,
        bytes: SoundBytes,
        content_type: Option<String>,
    ) -> BoxFuture<'static, Result<SoundOutline, FileError>> {
        let _ = (bytes, content_type);
        Box::pin(async { Err(FileError::Unsupported) })
    }

    /// The part `range` of the sound `bytes` as a WAV file (16-bit PCM, 48 kHz; one channel,
    /// the average of the source's, when `mono`). [`FileError::Unsupported`] by default, and
    /// when it cannot be decoded or the range is empty.
    fn trim(
        &self,
        bytes: SoundBytes,
        content_type: Option<String>,
        range: Range<Duration>,
        mono: bool,
    ) -> BoxFuture<'static, Result<SoundBytes, FileError>> {
        let _ = (bytes, content_type, range, mono);
        Box::pin(async { Err(FileError::Unsupported) })
    }
}

/// A file the user picked in the open dialog: where it is and what it is, not its contents.
///
/// `Debug` leaves the path out: paths are never logged.
#[derive(Clone, PartialEq, Eq)]
pub struct PickedFile {
    pub path: PathBuf,
    /// The file name, as the server is told it.
    pub name: String,
    /// Bytes, when the dialog answered.
    pub size: u64,
    /// MIME type from the extension, else from the first bytes; `application/octet-stream`
    /// when neither tells.
    pub content_type: String,
}

impl fmt::Debug for PickedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PickedFile")
            .field("size", &self.size)
            .field("content_type", &self.content_type)
            .finish_non_exhaustive()
    }
}

/// A filter of the open dialog ([`Dialogs::pick_filtered`]): its name and the extensions it
/// shows, without their dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileFilter {
    pub name: &'static str,
    pub extensions: &'static [&'static str],
}

/// The native file dialogs. Implemented outside this crate.
///
/// The returned futures must be runnable on any executor and must not block it; the dialog
/// stays open while they are pending.
pub trait Dialogs: Send + Sync {
    /// The open dialog: the files picked (one at most unless `multiple`), none when it was
    /// cancelled or could not be shown.
    fn pick_files(&self, multiple: bool) -> BoxFuture<'static, Vec<PickedFile>>;

    /// [`Dialogs::pick_files`] showing only the files `filter` names (the banner upload's
    /// images, UI review finding 8). By default the dialog is not filtered: an
    /// implementation that can filter overrides it.
    fn pick_filtered(
        &self,
        multiple: bool,
        filter: FileFilter,
    ) -> BoxFuture<'static, Vec<PickedFile>> {
        let _ = filter;
        self.pick_files(multiple)
    }

    /// The save dialog, proposing the file name `suggested`: where to write, whether the
    /// user cancelled it, or whether no dialog could be shown at all.
    fn save_file(&self, suggested: String) -> BoxFuture<'static, SaveTarget>;
}

/// What the save dialog ([`Dialogs::save_file`]) answered.
///
/// `Debug` leaves the path out: paths are never logged.
#[derive(Clone, PartialEq, Eq)]
pub enum SaveTarget {
    /// The user chose where to write.
    Chosen(PathBuf),
    /// The user closed the dialog without choosing.
    Cancelled,
    /// No dialog could be shown (no portal and no fallback dialog, say): the caller decides
    /// where the file goes instead.
    Unavailable,
}

impl fmt::Debug for SaveTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Chosen(_) => "Chosen",
            Self::Cancelled => "Cancelled",
            Self::Unavailable => "Unavailable",
        })
    }
}

/// How long a copied secret (a recovery key, backup codes) stays on the clipboard before it
/// is cleared, if nothing else was copied since (#1469; a Flaxative addition, as password
/// managers do).
pub const SECRET_CLEAR_AFTER: Duration = Duration::from_secs(60);
/// The line beside a secret's "Copy" (new string, #1469).
pub const SECRET_CLEARED_NOTE: &str = "Copies are cleared from the clipboard after 60 seconds.";

/// An encoded PNG image.
pub type PngBytes = Vec<u8>;

/// The verified custom notification sound file limit (2 MiB).
pub const MAX_CUSTOM_NOTIFICATION_SOUND_BYTES: usize = 2 * 1024 * 1024;

/// Safe metadata for one persisted device-local sound. The original source path and audio
/// bytes are intentionally absent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomNotificationSoundInfo {
    pub sound: NotificationSound,
    pub file_name: String,
}

/// Images on the system clipboard. Implemented outside this crate.
///
/// The returned futures must be runnable on any executor and must not block it.
pub trait ClipboardImages: Send + Sync {
    /// The image on the clipboard as PNG, or `None` when there is none (or no clipboard).
    fn read_image(&self) -> BoxFuture<'static, Option<PngBytes>>;

    /// Puts the image `png` (PNG, or any format the platform's decoder reads) on the
    /// clipboard.
    fn write_image(&self, png: Vec<u8>) -> BoxFuture<'static, Result<(), FileError>>;

    /// Empties the clipboard if it still holds the text `secret` (a recovery key or backup
    /// codes copied a while ago, #1469), as password managers do; leaves anything else
    /// copied since. Answers whether it cleared. Without a clipboard to read, nothing.
    fn clear_text_if(&self, secret: secrecy::SecretString) -> BoxFuture<'static, bool> {
        drop(secret);
        Box::pin(async { false })
    }
}

/// Turns what the window hands over into the files the store names. Implemented outside
/// this crate.
///
/// The returned future must be runnable on any executor and must not block it.
pub trait LocalFiles: Send + Sync {
    /// The files at `paths` (dropped on the window), with their size and media type read
    /// from disk; a path that is not a readable file is left out.
    fn describe(&self, paths: Vec<PathBuf>) -> BoxFuture<'static, Vec<FileRef>>;

    /// Keeps the pasted image `png` for the upload that sends it, and names it
    /// (`FileSource::Clipboard`).
    fn keep_pasted(&self, png: PngBytes) -> FileRef;

    /// Keeps `bytes` downloaded for an upload (a GIF chosen from the GIF picker as a community
    /// icon or banner, #1568) as the file `name` of type `content_type`, as a pasted image is
    /// kept, and names it. `None` when this host keeps nothing (the default).
    fn keep_downloaded(
        &self,
        bytes: Vec<u8>,
        name: String,
        content_type: String,
    ) -> Option<FileRef> {
        let _ = (bytes, name, content_type);
        None
    }

    /// The picture of the image `file` (a picked or dropped file, or a pasted image) for
    /// the upload tray's tile (#782): its first frame, scaled down to the smallest size that
    /// still covers `cover` (width, height). `None` when it is not an image that decodes, or
    /// is larger than `max_bytes` (and is then not read beyond that); `None` by default.
    fn preview(
        &self,
        file: FileRef,
        max_bytes: u64,
        cover: (u32, u32),
    ) -> BoxFuture<'static, Option<RgbaImage>> {
        let _ = (file, max_bytes, cover);
        Box::pin(async { None })
    }
}

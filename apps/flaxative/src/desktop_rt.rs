//! The desktop services text chat and daily use ask the runtime for (Text chat spec §8,
//! §12; Daily use spec §9): `Effect::Clipboard`, `Effect::OpenFileDialog` and
//! `Effect::Window`.
//!
//! | Effect | Carried out with |
//! |---|---|
//! | `Clipboard(Text)` | the [`TextClipboard`]: in the application, the window's own (iced's) clipboard, through [`window_clipboard`] |
//! | `Clipboard(Image)` | the image downloaded (`fetch_media`) from its URL, else from each fallback in order (the proxy as PNG, the proxy, the original: `MediaMenuData.tsx:415-505`), converted to PNG, then `ClipboardImages::write_image` (`flaxative_platform::ArboardClipboard`); when none can be copied, the original's URL is copied as text, as the original does |
//! | `Window(Raise)` | the [`WindowControl`]: in the application, the window's own (iced's) un-minimise and focus, through [`window_commands`] |
//! | `OpenFileDialog(Attach \| GroupIcon)` | `Dialogs::pick_files` (`flaxative_platform::RfdDialogs`); the files picked come back as `CoreEvent::Files`, as [`FileRef`]s with ids from [`Desktop::file_id`] |
//! | `OpenFileDialog(SaveAttachment)` | `Dialogs::save_file`, then the attachment streamed (`download_media`, any size) into a temporary file beside it and moved there once whole; when no dialog can be shown, written into the Downloads folder given ([`Desktop::with_downloads_dir`]) under a name no file there has yet. The outcome comes back as `CoreEvent::MediaSave` (a toast); a cancelled dialog sends nothing (#1211) |
//! | `OpenUrl` | the [`LinkOpener`] given (in the application [`SystemLinkOpener`]), else nothing |
//! | `Settings(CollectDiagnostics)` | the [`DiagnosticsSource`] given ([`Desktop::with_diagnostics`]; in the application `--debug-info`'s report, `debug_info::ReportSource`) on a thread of its own; its text comes back as `ApiResult::DiagnosticsCollected`, `None` without a source ("Copy voice diagnostics", #1226) |
//!
//! [`Desktop`] holds the services; a service that is missing (tests, a session without a
//! display) turns its effects into a debug line. No path, URL or clipboard content is logged.
//!
//! [`Desktop`] is also the window's `flaxative_ui::files::LocalFiles`: it names the files
//! dropped on the window (size and type read from disk) and keeps a pasted image in
//! [`PastedImages`] under a [`FileSource::Clipboard`] handle. It decodes the upload tray's
//! previews of image files, dropped, picked or pasted (#782), on a thread of their own.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use flaxative_core::chat::{
    ClipboardWrite, FileDialog, FilePurpose, FileRef, FileSource, FilesPicked, MediaRef, MediaSaved,
};
use flaxative_core::{CoreEvent, WindowCommand};
use flaxative_ui::files::{ClipboardImages, Dialogs, LocalFiles, PickedFile, PngBytes, SaveTarget};
use fluxer_api::{ApiClient, ApiError};
use futures_util::future::BoxFuture;
use tempfile::{NamedTempFile, TempPath};
use tokio::io::AsyncWriteExt as _;
use tokio::sync::mpsc;

use crate::audio_rt::Sink;
use crate::upload_rt::PastedImages;

pub use crate::runtime::SystemLinkOpener;

/// Puts text on the system clipboard. Must not block.
pub trait TextClipboard: Send + Sync {
    fn write_text(&self, text: String);
}

/// Opens a web link in a browser. Must not block. The application gives
/// [`SystemLinkOpener`] (`xdg-open`, `open`, `rundll32`); without one no link is opened, so no
/// test starts a browser.
pub trait LinkOpener: Send + Sync {
    fn open(&self, url: &url::Url);
}

/// Does what the store asks of the window (`Effect::Window`). Must not block.
pub trait WindowControl: Send + Sync {
    fn command(&self, command: WindowCommand);
}

/// The [`WindowControl`] of the application: hands the command to the window, which carries
/// it out with iced's window tasks (`flaxative_ui::run` takes the receiver of
/// [`window_commands`]).
#[derive(Clone, Debug)]
pub struct WindowCommands(mpsc::UnboundedSender<WindowCommand>);

impl WindowControl for WindowCommands {
    fn command(&self, command: WindowCommand) {
        // The command comes back with the error (`WindowCommand` is not `Copy` since the
        // desktop shell's `Activate`).
        if let Err(mpsc::error::SendError(command)) = self.0.send(command) {
            tracing::debug!(?command, "the window is gone; nothing to do");
        }
    }
}

/// The window's controls: the [`WindowControl`] for the runtime, and the receiver the window
/// carries out what arrives from.
#[must_use]
pub fn window_commands() -> (WindowCommands, mpsc::UnboundedReceiver<WindowCommand>) {
    let (sender, receiver) = mpsc::unbounded_channel();
    (WindowCommands(sender), receiver)
}

/// The [`TextClipboard`] of the application: hands the text to the window, which writes it
/// with iced's clipboard (`flaxative_ui::run` takes the receiver of [`window_clipboard`]).
#[derive(Clone, Debug)]
pub struct WindowClipboard(mpsc::UnboundedSender<String>);

impl TextClipboard for WindowClipboard {
    fn write_text(&self, text: String) {
        if self.0.send(text).is_err() {
            tracing::debug!("the window is gone; nothing was copied");
        }
    }
}

/// The window's clipboard: the [`TextClipboard`] for the runtime, and the receiver the window
/// writes what arrives from.
#[must_use]
pub fn window_clipboard() -> (WindowClipboard, mpsc::UnboundedReceiver<String>) {
    let (sender, receiver) = mpsc::unbounded_channel();
    (WindowClipboard(sender), receiver)
}

/// Writes the text "Copy voice diagnostics" copies (#1226): in the application, what
/// `--debug-info` prints (`debug_info::ReportSource::report`). It may take a moment (the GPU
/// drivers, the codecs); it is called on a thread of its own, never on the runtime's.
pub type DiagnosticsSource = Arc<dyn Fn() -> String + Send + Sync>;

/// The desktop services the runtime carries text chat's effects out with. Cheap to clone.
#[derive(Clone, Default)]
pub struct Desktop {
    dialogs: Option<Arc<dyn Dialogs>>,
    images: Option<Arc<dyn ClipboardImages>>,
    text: Option<Arc<dyn TextClipboard>>,
    links: Option<Arc<dyn LinkOpener>>,
    window: Option<Arc<dyn WindowControl>>,
    pasted: PastedImages,
    next_file: Arc<AtomicU64>,
    downloads: Option<PathBuf>,
    diagnostics: Option<DiagnosticsSource>,
}

impl Desktop {
    /// No service: every effect is dropped with a debug line.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens and saves files with `dialogs` (`flaxative_platform::RfdDialogs`).
    #[must_use]
    pub fn with_dialogs(mut self, dialogs: Arc<dyn Dialogs>) -> Self {
        self.dialogs = Some(dialogs);
        self
    }

    /// Puts images on the clipboard with `images` (`flaxative_platform::ArboardClipboard`).
    #[must_use]
    pub fn with_clipboard_images(mut self, images: Arc<dyn ClipboardImages>) -> Self {
        self.images = Some(images);
        self
    }

    /// Puts text on the clipboard with `text` (the window's: [`window_clipboard`]).
    #[must_use]
    pub fn with_text_clipboard(mut self, text: Arc<dyn TextClipboard>) -> Self {
        self.text = Some(text);
        self
    }

    /// Opens web links (`Effect::OpenUrl`) with `links` ([`SystemLinkOpener`] in the
    /// application). Without it, links are not opened.
    #[must_use]
    pub fn with_link_opener(mut self, links: Arc<dyn LinkOpener>) -> Self {
        self.links = Some(links);
        self
    }

    /// Raises the window with `window` (the application's: [`window_commands`]) when the
    /// store asks (`Effect::Window`, a notification click).
    #[must_use]
    pub fn with_window(mut self, window: Arc<dyn WindowControl>) -> Self {
        self.window = Some(window);
        self
    }

    /// Saves an attachment into `dir` (the user's Downloads folder,
    /// `flaxative_platform::paths::downloads_dir`) when no save dialog can be shown. Without
    /// it such a save fails, with its toast.
    #[must_use]
    pub fn with_downloads_dir(mut self, dir: PathBuf) -> Self {
        self.downloads = Some(dir);
        self
    }

    /// Writes the text of "Copy voice diagnostics" with `source` (#1226). Without it the
    /// runtime answers that it has none, and nothing is copied.
    #[must_use]
    pub fn with_diagnostics(mut self, source: DiagnosticsSource) -> Self {
        self.diagnostics = Some(source);
        self
    }

    /// Gathers the diagnostics text on a thread of its own and hands it to `reply`: `None`
    /// without a source, or when the source panicked or no thread could be made. The text is
    /// never logged.
    pub fn collect_diagnostics(&self, reply: impl FnOnce(Option<String>) + Send + 'static) {
        let Some(source) = self.diagnostics.clone() else {
            tracing::debug!("no diagnostics source; nothing to copy");
            reply(None);
            return;
        };
        // Taken by the thread, or by this function when no thread can be made.
        let reply = Arc::new(std::sync::Mutex::new(Some(reply)));
        let answer = Arc::clone(&reply);
        // The report probes the codecs and the hardware decoders (GPU drivers): `main` waits
        // for it before the process exits (#1389).
        let running = crate::runtime::GpuThreadRunning::start();
        let spawned = std::thread::Builder::new()
            .name("diagnostics".to_owned())
            .spawn(move || {
                let _running = running;
                // Not a tokio thread: the report starts a runtime of its own to probe the
                // codecs, which a runtime's thread may not.
                let text = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| source()))
                    .inspect_err(|_| tracing::warn!("the diagnostics could not be gathered"))
                    .ok();
                let reply = answer
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take();
                if let Some(reply) = reply {
                    reply(text);
                }
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "the diagnostics cannot be gathered");
            let reply = reply
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some(reply) = reply {
                reply(None);
            }
        }
    }

    /// The images pasted into the composer, which uploads read
    /// ([`FileSource::Clipboard`](flaxative_core::chat::FileSource::Clipboard)).
    #[must_use]
    pub fn pasted_images(&self) -> &PastedImages {
        &self.pasted
    }

    /// A new [`FileRef::id`], unique in this run.
    #[must_use]
    pub fn file_id(&self) -> u64 {
        self.next_file.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// `picked` as the store names files.
    fn file_ref(&self, picked: PickedFile) -> FileRef {
        FileRef {
            id: self.file_id(),
            source: FileSource::Path(picked.path),
            name: picked.name,
            size: picked.size,
            content_type: picked.content_type,
        }
    }
}

/// The name a pasted image is sent with, as a browser names a pasted image.
pub const PASTED_IMAGE_NAME: &str = "image.png";

impl LocalFiles for Desktop {
    fn describe(&self, paths: Vec<std::path::PathBuf>) -> BoxFuture<'static, Vec<FileRef>> {
        let desktop = self.clone();
        let (answer, answered) = tokio::sync::oneshot::channel();
        // Not on the runtime's pool: the window calls this from its own thread.
        let spawned = std::thread::Builder::new()
            .name("dropped-files".to_owned())
            .spawn(move || {
                let files: Vec<FileRef> = paths
                    .into_iter()
                    .filter_map(|path| {
                        let (size, content_type, _) = flaxative_platform::upload_files::open(&path)
                            .inspect_err(|error| {
                                tracing::debug!(%error, "a dropped file cannot be read");
                            })
                            .ok()?;
                        let name = path.file_name()?.to_string_lossy().into_owned();
                        Some(desktop.file_ref(PickedFile {
                            path,
                            name,
                            size,
                            content_type,
                        }))
                    })
                    .collect();
                let _ = answer.send(files);
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "the dropped files cannot be read");
        }
        Box::pin(async move { answered.await.unwrap_or_default() })
    }

    fn keep_pasted(&self, png: PngBytes) -> FileRef {
        let size = png.len() as u64;
        let handle = self.pasted.keep(bytes::Bytes::from(png));
        FileRef {
            id: self.file_id(),
            source: FileSource::Clipboard(handle),
            name: PASTED_IMAGE_NAME.to_owned(),
            size,
            content_type: "image/png".to_owned(),
        }
    }

    fn keep_downloaded(
        &self,
        bytes: Vec<u8>,
        name: String,
        content_type: String,
    ) -> Option<FileRef> {
        let size = bytes.len() as u64;
        let handle = self.pasted.keep(bytes::Bytes::from(bytes));
        Some(FileRef {
            id: self.file_id(),
            source: FileSource::Clipboard(handle),
            name,
            size,
            content_type,
        })
    }

    fn preview(
        &self,
        file: FileRef,
        max_bytes: u64,
        cover: (u32, u32),
    ) -> BoxFuture<'static, Option<image::RgbaImage>> {
        let pasted = self.pasted.clone();
        let (answer, answered) = tokio::sync::oneshot::channel();
        // Not on the runtime's pool: the window calls this from its own thread.
        let spawned = std::thread::Builder::new()
            .name("upload-preview".to_owned())
            .spawn(move || {
                let picture = preview_bytes(&file.source, &pasted, max_bytes).and_then(|bytes| {
                    flaxative_platform::images::thumbnail(&bytes, cover)
                        .inspect_err(|error| {
                            tracing::debug!(%error, "an attachment's preview cannot be decoded");
                        })
                        .ok()
                });
                let _ = answer.send(picture);
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "an attachment's preview cannot be read");
        }
        Box::pin(async move { answered.await.ok().flatten() })
    }
}

/// The bytes of the file `source` names for its preview: a file on disk of at most
/// `max_bytes` (not read beyond that), or a pasted image; `None` for anything else.
fn preview_bytes(
    source: &FileSource,
    pasted: &PastedImages,
    max_bytes: u64,
) -> Option<bytes::Bytes> {
    use std::io::Read as _;
    match source {
        FileSource::Path(path) => {
            let file = std::fs::File::open(path)
                .inspect_err(|error| {
                    tracing::debug!(%error, "an attachment cannot be read for its preview");
                })
                .ok()?;
            let mut bytes = Vec::new();
            file.take(max_bytes.saturating_add(1))
                .read_to_end(&mut bytes)
                .ok()?;
            (bytes.len() as u64 <= max_bytes).then(|| bytes::Bytes::from(bytes))
        }
        FileSource::Clipboard(handle) => pasted.get(*handle),
        FileSource::Text(_) => None,
    }
}

impl fmt::Debug for Desktop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Desktop")
            .field("dialogs", &self.dialogs.is_some())
            .field("images", &self.images.is_some())
            .field("text", &self.text.is_some())
            .field("links", &self.links.is_some())
            .field("window", &self.window.is_some())
            .field("downloads", &self.downloads.is_some())
            .field("diagnostics", &self.diagnostics.is_some())
            .field("pasted", &self.pasted)
            .finish_non_exhaustive()
    }
}

/// Carries out `Clipboard` and `OpenFileDialog` effects.
pub(crate) struct DesktopRuntime {
    desktop: Desktop,
    sink: Sink,
}

impl DesktopRuntime {
    pub(crate) fn new(desktop: Desktop, sink: Sink) -> Self {
        Self { desktop, sink }
    }

    /// `Effect::OpenUrl`: to the [`LinkOpener`] given, if any (`main` gives
    /// [`SystemLinkOpener`]); without one nothing opens.
    pub(crate) fn open_link(&self, url: &url::Url) {
        match &self.desktop.links {
            Some(links) => links.open(url),
            None => tracing::debug!("no link opener; the link is not opened"),
        }
    }

    /// `SettingsCommand::CollectDiagnostics`: [`Desktop::collect_diagnostics`].
    pub(crate) fn collect_diagnostics(&self, reply: impl FnOnce(Option<String>) + Send + 'static) {
        self.desktop.collect_diagnostics(reply);
    }

    /// `Effect::Window`: to the [`WindowControl`] given, if any.
    pub(crate) fn window(&self, command: WindowCommand) {
        match &self.desktop.window {
            Some(window) => window.command(command),
            None => tracing::debug!(?command, "no window; nothing to do"),
        }
    }

    /// `client` downloads an image to copy.
    pub(crate) fn clipboard(&self, write: ClipboardWrite, client: ApiClient) {
        match write {
            ClipboardWrite::Text(text) => match &self.desktop.text {
                Some(clipboard) => clipboard.write_text(text),
                None => tracing::debug!("no clipboard; nothing was copied"),
            },
            ClipboardWrite::Image(media) => {
                let Some(images) = self.desktop.images.clone() else {
                    tracing::debug!("no clipboard for images; nothing was copied");
                    return;
                };
                let text = self.desktop.text.clone();
                tokio::spawn(copy_image(client, images, text, media));
            }
        }
    }

    /// `client` downloads an attachment to save.
    pub(crate) fn dialog(&self, dialog: FileDialog, client: ApiClient) {
        let Some(dialogs) = self.desktop.dialogs.clone() else {
            tracing::debug!("no file dialogs; nothing was opened");
            return;
        };
        let desktop = self.desktop.clone();
        let sink = Arc::clone(&self.sink);
        match dialog {
            FileDialog::Attach { channel_id } => {
                tokio::spawn(async move {
                    let picked = dialogs.pick_files(true).await;
                    report_picked(&desktop, &sink, FilePurpose::Attach { channel_id }, picked);
                });
            }
            FileDialog::GroupIcon { channel_id } => {
                tokio::spawn(async move {
                    let picked = dialogs.pick_files(false).await;
                    report_picked(
                        &desktop,
                        &sink,
                        FilePurpose::GroupIcon { channel_id },
                        picked,
                    );
                });
            }
            FileDialog::ThreadStarter { parent } => {
                tokio::spawn(async move {
                    let picked = dialogs.pick_files(true).await;
                    report_picked(
                        &desktop,
                        &sink,
                        FilePurpose::ThreadStarter { parent },
                        picked,
                    );
                });
            }
            FileDialog::SaveAttachment { url, filename } => {
                let downloads = desktop.downloads.clone();
                tokio::spawn(async move {
                    let saved = save_attachment(
                        dialogs.as_ref(),
                        &client,
                        downloads.as_deref(),
                        &url,
                        &filename,
                    )
                    .await;
                    if let Some(saved) = saved {
                        sink(CoreEvent::MediaSave(saved));
                    }
                });
            }
        }
    }
}

/// "Download" (#1211): the save dialog proposing `filename` (made a plain file name), then
/// `url` downloaded and written where the user chose; when no dialog can be shown, written
/// into `downloads` under a name no file there has yet. `None` when the user cancelled.
/// Neither the path nor the URL is logged (`tests/save_media_log.rs`).
pub async fn save_attachment(
    dialogs: &dyn Dialogs,
    client: &ApiClient,
    downloads: Option<&Path>,
    url: &str,
    filename: &str,
) -> Option<MediaSaved> {
    let name = plain_file_name(filename);
    let failed = |name: String| Some(MediaSaved::Failed { name });
    match dialogs.save_file(name.clone()).await {
        SaveTarget::Cancelled => {
            tracing::debug!("the save dialog was cancelled; nothing saved");
            None
        }
        SaveTarget::Chosen(path) => {
            // The name the user gave in the dialog, which the toast shows.
            let written = path
                .file_name()
                .map_or(name, |file| file.to_string_lossy().into_owned());
            match save_as(client, url, path).await {
                Ok(bytes) => {
                    tracing::info!(bytes, "attachment saved");
                    Some(MediaSaved::Saved { name: written })
                }
                Err(error) => {
                    error.log();
                    failed(written)
                }
            }
        }
        SaveTarget::Unavailable => {
            tracing::warn!("no save dialog could be shown; saving into the Downloads folder");
            let Some(dir) = downloads.map(Path::to_path_buf) else {
                tracing::warn!("no Downloads folder; the attachment is not saved");
                return failed(name);
            };
            match save_new(client, url, dir, name.clone()).await {
                Ok(written) => {
                    tracing::info!("attachment saved into the Downloads folder");
                    Some(MediaSaved::SavedToDownloads { name: written })
                }
                Err(error) => {
                    error.log();
                    failed(name)
                }
            }
        }
    }
}

/// Why an attachment was not saved.
enum SaveError {
    Download(ApiError),
    Write(std::io::Error),
}

impl From<ApiError> for SaveError {
    fn from(error: ApiError) -> Self {
        Self::Download(error)
    }
}

impl From<std::io::Error> for SaveError {
    fn from(error: std::io::Error) -> Self {
        Self::Write(error)
    }
}

impl SaveError {
    fn log(self) {
        match self {
            Self::Download(error) => {
                let error = loggable(error);
                tracing::warn!(%error, "the attachment could not be downloaded");
            }
            // Only the kind: the text of a `tempfile` error names the path.
            Self::Write(error) => {
                tracing::warn!(error = %error.kind(), "the attachment could not be saved");
            }
        }
    }
}

/// Downloads `url` to `path`, replacing a file that is there only once the download is whole.
/// Returns its size.
async fn save_as(client: &ApiClient, url: &str, path: PathBuf) -> Result<u64, SaveError> {
    // Moving a file over a symbolic link would replace the link instead of the file it names.
    let path = tokio::fs::canonicalize(&path).await.unwrap_or(path);
    let dir = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let (partial, bytes) = download_into(client, url, dir).await?;
    blocking(move || partial.persist(&path).map_err(|error| error.error)).await?;
    Ok(bytes)
}

/// Downloads `url` into `dir` under a name no file there has yet ([`keep_as_new`]), which it
/// returns.
async fn save_new(
    client: &ApiClient,
    url: &str,
    dir: PathBuf,
    name: String,
) -> Result<String, SaveError> {
    tokio::fs::create_dir_all(&dir).await?;
    let (partial, _) = download_into(client, url, dir.clone()).await?;
    Ok(blocking(move || keep_as_new(partial, &dir, &name)).await?)
}

/// Streams `url` into a new temporary file in `dir` (the folder it stays in, so that moving it
/// into place is one rename) and returns it with its size. The file is deleted when the
/// returned path, or this future, is dropped.
async fn download_into(
    client: &ApiClient,
    url: &str,
    dir: PathBuf,
) -> Result<(TempPath, u64), SaveError> {
    let mut download = client.download_media(url).await?;
    let (file, partial) = blocking(move || partial_file(&dir)).await?.into_parts();
    let mut file = tokio::fs::File::from_std(file);
    let mut bytes = 0;
    while let Some(chunk) = download.chunk().await? {
        file.write_all(&chunk).await?;
        bytes += chunk.len() as u64;
    }
    // `sync_all` alone does not report a failure of the last write.
    file.flush().await?;
    file.sync_all().await?;
    Ok((partial, bytes))
}

fn partial_file(dir: &Path) -> std::io::Result<NamedTempFile> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".flaxative-").suffix(".part");
    // The permissions of any new file (the umask applies), not a temporary file's 0600.
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    builder.tempfile_in(dir)
}

/// Runs file work off the runtime's threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> std::io::Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(std::io::Error::other)?
}

/// `filename` (server data) as the name of a file in a folder: its last path component,
/// without control characters or the characters Windows refuses; `download` when nothing
/// is left, or for `.` and `..`.
#[must_use]
pub fn plain_file_name(filename: &str) -> String {
    let last = filename.rsplit(['/', '\\']).next().unwrap_or_default();
    let name: String = last
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| {
            if matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim().trim_end_matches('.').to_owned();
    if name.is_empty() || name == "." || name == ".." {
        "download".to_owned()
    } else {
        name
    }
}

/// How many other names [`keep_as_new`] tries (`name (1).png` …).
const MAX_RENAMES: u32 = 999;

/// Moves `partial` to `name` in `dir`, else `name (1)`, `name (2)` … before its extension,
/// never over a file that is there (nor over one that appears meanwhile). Returns the name
/// taken.
fn keep_as_new(mut partial: TempPath, dir: &Path, name: &str) -> std::io::Result<String> {
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };
    for attempt in 0..=MAX_RENAMES {
        let candidate = if attempt == 0 {
            name.to_owned()
        } else {
            format!("{stem} ({attempt}){extension}")
        };
        match partial.persist_noclobber(dir.join(&candidate)) {
            Ok(()) => return Ok(candidate),
            Err(taken) if taken.error.kind() == std::io::ErrorKind::AlreadyExists => {
                partial = taken.path;
            }
            Err(failed) => return Err(failed.error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "every name is taken",
    ))
}

/// "Copy media to clipboard" of an image (`MediaMenuData.tsx:415-505`): the first of its URLs
/// that downloads and decodes, as PNG; when none does (or the clipboard refuses), the
/// original's URL (the last one) as text, as the original falls back. No URL is logged.
async fn copy_image(
    client: ApiClient,
    images: Arc<dyn ClipboardImages>,
    text: Option<Arc<dyn TextClipboard>>,
    media: MediaRef,
) {
    let urls: Vec<&String> = std::iter::once(&media.url)
        .chain(&media.fallbacks)
        .collect();
    for (attempt, url) in urls.iter().enumerate() {
        let bytes = match client.fetch_media(url).await {
            Ok(bytes) => bytes,
            Err(error) => {
                let error = loggable(error);
                tracing::debug!(attempt, %error, "the image to copy could not be downloaded");
                continue;
            }
        };
        let png = tokio::task::spawn_blocking(move || to_png(&bytes))
            .await
            .ok()
            .flatten();
        let Some(png) = png else {
            tracing::debug!(attempt, "the image to copy could not be decoded");
            continue;
        };
        match images.write_image(png).await {
            Ok(()) => return,
            Err(error) => {
                tracing::warn!(%error, "an image could not be copied");
                break;
            }
        }
    }
    let original = urls.last().map_or_else(String::new, |url| (*url).clone());
    match text {
        Some(clipboard) if !original.is_empty() => clipboard.write_text(original),
        _ => tracing::debug!("the image could not be copied, nor its link"),
    }
}

/// `bytes` (any format the `image` crate reads: PNG, JPEG, WebP, GIF's first frame) as PNG;
/// `None` when it is not an image of a sane size. The bytes come from the server, so they are
/// decoded as every server image is (`flaxative_platform::images::decode_server_still`: a WebP
/// walked first and only its walked bytes decoded, an original's canvas (16384 px edges,
/// `DecodeKind::Original`), its cost reserved from the decode pool), not with limits of
/// their own.
#[must_use]
pub fn to_png(bytes: &[u8]) -> Option<PngBytes> {
    let image = flaxative_platform::images::decode_server_still(bytes).ok()?;
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// `error` without the URL a transport error carries: a media URL is signed (`ex`, `is`,
/// `hm`) and must not reach the log.
fn loggable(error: ApiError) -> ApiError {
    match error {
        ApiError::Transport(error) => ApiError::Transport(error.without_url()),
        other => other,
    }
}

/// Tells the store which files were picked; nothing when the dialog was cancelled.
fn report_picked(desktop: &Desktop, sink: &Sink, purpose: FilePurpose, picked: Vec<PickedFile>) {
    if picked.is_empty() {
        return;
    }
    let files = picked
        .into_iter()
        .map(|picked| desktop.file_ref(picked))
        .collect();
    sink(CoreEvent::Files(FilesPicked { purpose, files }));
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use flaxative_ui::files::{FileError, PngBytes};
    use fluxer_proto::Snowflake;
    use futures_util::future::BoxFuture;

    use super::*;

    fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
        out.extend_from_slice(tag);
        out.extend_from_slice(&u32::try_from(payload.len()).expect("size").to_le_bytes());
        out.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            out.push(0);
        }
    }

    /// A 4 x 4 WebP still the decoder reads (it decodes the first VP8L chunk, which is
    /// honest), with a second VP8L chunk declaring 16383 x 16383 that the loader's walk
    /// refuses.
    fn webp_with_a_lying_second_bitstream() -> Vec<u8> {
        let mut honest = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut honest, image::ImageFormat::WebP)
            .expect("encode");
        let honest = honest.into_inner();
        let size = u32::from_le_bytes(honest[16..20].try_into().expect("size")) as usize;
        let mut chunks = Vec::new();
        chunk(&mut chunks, b"VP8X", &[0, 0, 0, 0, 3, 0, 0, 3, 0, 0]);
        chunk(&mut chunks, b"VP8L", &honest[20..20 + size]);
        let mut lying = vec![0x2f];
        lying.extend_from_slice(&(16382u32 | 16382 << 14).to_le_bytes());
        lying.resize(64, 0);
        chunk(&mut chunks, b"VP8L", &lying);
        let mut file = b"RIFF".to_vec();
        file.extend_from_slice(&u32::try_from(chunks.len() + 4).expect("size").to_le_bytes());
        file.extend_from_slice(b"WEBP");
        file.extend_from_slice(&chunks);
        file
    }

    #[test]
    fn copying_an_image_decodes_it_as_the_loader_does() {
        // "Copy image" decodes server bytes: the same walk and limits as every server image
        // (cosmetics re-check 2, nit), not a decoder of its own with a 512 MiB limit.
        assert!(to_png(&webp_with_a_lying_second_bitstream()).is_none());
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(3, 2, image::Rgba([9, 8, 7, 255]))
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("encode");
        let copied = to_png(png.get_ref()).expect("a PNG copies");
        let decoded = image::load_from_memory(&copied).expect("a PNG");
        assert_eq!((decoded.width(), decoded.height()), (3, 2));
    }

    #[test]
    fn the_default_link_opener_opens_nothing() {
        let runtime = DesktopRuntime::new(Desktop::new(), Arc::new(|_| {}));
        let before = crate::runtime::system_opener_calls();
        runtime.open_link(&url::Url::parse("https://example.com/").expect("url"));
        assert_eq!(
            crate::runtime::system_opener_calls(),
            before,
            "Desktop::new handed a link to the system's opener"
        );
    }

    /// Dialogs that answer at once: `picked` for an open dialog, `save` for a save one (the
    /// names proposed kept in `suggested`).
    struct FakeDialogs {
        picked: Vec<PickedFile>,
        save: SaveTarget,
        multiple: Mutex<Vec<bool>>,
        suggested: Mutex<Vec<String>>,
    }

    impl FakeDialogs {
        fn saving(save: SaveTarget) -> Arc<Self> {
            Arc::new(Self {
                picked: Vec::new(),
                save,
                multiple: Mutex::new(Vec::new()),
                suggested: Mutex::new(Vec::new()),
            })
        }
    }

    impl Dialogs for FakeDialogs {
        fn pick_files(&self, multiple: bool) -> BoxFuture<'static, Vec<PickedFile>> {
            self.multiple.lock().expect("lock").push(multiple);
            let picked = self.picked.clone();
            Box::pin(async move { picked })
        }

        fn save_file(&self, suggested: String) -> BoxFuture<'static, SaveTarget> {
            self.suggested.lock().expect("lock").push(suggested);
            let save = self.save.clone();
            Box::pin(async move { save })
        }
    }

    struct NoImages;

    impl ClipboardImages for NoImages {
        fn read_image(&self) -> BoxFuture<'static, Option<PngBytes>> {
            Box::pin(async { None })
        }

        fn write_image(&self, _png: Vec<u8>) -> BoxFuture<'static, Result<(), FileError>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn picked(name: &str) -> PickedFile {
        PickedFile {
            path: PathBuf::from("/home/someone/private").join(name),
            name: name.to_owned(),
            size: 42,
            content_type: "image/png".to_owned(),
        }
    }

    fn collecting() -> (Sink, Arc<Mutex<Vec<CoreEvent>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink: Sink = {
            let seen = Arc::clone(&seen);
            Arc::new(move |event| seen.lock().expect("lock").push(event))
        };
        (sink, seen)
    }

    fn client() -> ApiClient {
        ApiClient::new(
            url::Url::parse("http://127.0.0.1/").expect("a URL"),
            uuid::Uuid::nil(),
        )
    }

    async fn settle(seen: &Arc<Mutex<Vec<CoreEvent>>>, count: usize) {
        for _ in 0..200 {
            if seen.lock().expect("lock").len() >= count {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    #[tokio::test]
    async fn picked_files_come_back_as_file_refs_with_new_ids() {
        let dialogs = Arc::new(FakeDialogs {
            picked: vec![picked("a.png"), picked("b.png")],
            save: SaveTarget::Cancelled,
            multiple: Mutex::new(Vec::new()),
            suggested: Mutex::new(Vec::new()),
        });
        let desktop = Desktop::new()
            .with_dialogs(Arc::clone(&dialogs) as _)
            .with_clipboard_images(Arc::new(NoImages));
        let (sink, seen) = collecting();
        let runtime = DesktopRuntime::new(desktop, sink);
        let channel_id = Snowflake(7);
        runtime.dialog(FileDialog::Attach { channel_id }, client());
        runtime.dialog(FileDialog::GroupIcon { channel_id }, client());
        settle(&seen, 2).await;

        let seen = seen.lock().expect("lock");
        assert_eq!(seen.len(), 2);
        let mut ids = Vec::new();
        for event in seen.iter() {
            let CoreEvent::Files(FilesPicked { files, purpose }) = event else {
                panic!("{event:?}");
            };
            assert!(matches!(
                purpose,
                FilePurpose::Attach { .. } | FilePurpose::GroupIcon { .. }
            ));
            assert_eq!(files[0].name, "a.png");
            assert!(
                !format!("{event:?}").contains("private"),
                "no path in the event's Debug"
            );
            ids.extend(files.iter().map(|file| file.id));
        }
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 4, "every file has an id of its own");
        let mut multiple = dialogs.multiple.lock().expect("lock").clone();
        multiple.sort_unstable();
        assert_eq!(multiple, [false, true], "one icon, several attachments");
    }

    #[tokio::test]
    async fn a_cancelled_dialog_reports_nothing() {
        let desktop = Desktop::new().with_dialogs(Arc::new(FakeDialogs {
            picked: Vec::new(),
            save: SaveTarget::Cancelled,
            multiple: Mutex::new(Vec::new()),
            suggested: Mutex::new(Vec::new()),
        }));
        let (sink, seen) = collecting();
        DesktopRuntime::new(desktop, sink).dialog(
            FileDialog::Attach {
                channel_id: Snowflake(1),
            },
            client(),
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(seen.lock().expect("lock").is_empty());
    }

    #[tokio::test]
    async fn the_window_clipboard_hands_text_to_the_window() {
        let (clipboard, mut receiver) = window_clipboard();
        let desktop = Desktop::new().with_text_clipboard(Arc::new(clipboard));
        let (sink, _) = collecting();
        DesktopRuntime::new(desktop, sink)
            .clipboard(ClipboardWrite::Text("copied".to_owned()), client());
        assert_eq!(receiver.recv().await.as_deref(), Some("copied"));
    }

    #[tokio::test]
    async fn a_failed_media_download_logs_no_signed_url() {
        // Port 1 refuses the connection: a transport error, which carries the URL.
        let url = "http://127.0.0.1:1/attachments/1/2/a.png?ex=6a&is=6b&hm=signature";
        let error = client()
            .fetch_media(url)
            .await
            .expect_err("nothing listens");
        assert!(
            matches!(error, fluxer_api::ApiError::Transport(_)),
            "{error:?}"
        );
        let logged = loggable(error).to_string();
        assert!(!logged.contains("hm="), "{logged}");
        assert!(!logged.contains("signature"), "{logged}");
        assert!(!logged.contains("/attachments/"), "{logged}");
    }

    #[test]
    fn without_services_effects_are_dropped() {
        let (sink, seen) = collecting();
        let runtime = DesktopRuntime::new(Desktop::new(), sink);
        runtime.clipboard(ClipboardWrite::Text("x".to_owned()), client());
        assert!(seen.lock().expect("lock").is_empty());
    }

    fn encoded(image: &image::RgbaImage, format: image::ImageFormat) -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        if format == image::ImageFormat::Jpeg {
            image::DynamicImage::ImageRgba8(image.clone())
                .into_rgb8()
                .write_to(&mut bytes, format)
                .expect("encode");
        } else {
            image.write_to(&mut bytes, format).expect("encode");
        }
        bytes.into_inner()
    }

    /// The upload tray's previews (#782): a pasted image and image files on disk (PNG,
    /// JPEG, WebP, GIF) decode, scaled to cover the box; a file over the limit, a file that
    /// is not an image and text made a file have none.
    #[tokio::test]
    async fn previews_of_pasted_dropped_and_picked_images() {
        let desktop = Desktop::new();
        let picture = image::RgbaImage::from_pixel(800, 600, image::Rgba([200, 30, 30, 255]));
        let cover = (368, 272);

        let pasted = desktop.keep_pasted(encoded(&picture, image::ImageFormat::Png));
        let preview = desktop.preview(pasted, 10 << 20, cover).await;
        assert_eq!(
            preview.map(|preview| preview.dimensions()),
            Some((368, 276)),
            "a pasted image"
        );

        let dir = std::env::temp_dir().join(format!("fluxer-previews-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        for (name, format) in [
            ("a.png", image::ImageFormat::Png),
            ("b.jpg", image::ImageFormat::Jpeg),
            ("c.webp", image::ImageFormat::WebP),
            ("d.gif", image::ImageFormat::Gif),
        ] {
            let path = dir.join(name);
            std::fs::write(&path, encoded(&picture, format)).expect("write");
            let file = desktop.file_ref(PickedFile {
                path,
                name: name.to_owned(),
                size: 0,
                content_type: String::new(),
            });
            let preview = desktop.preview(file.clone(), 10 << 20, cover).await;
            assert_eq!(
                preview.map(|preview| preview.dimensions()),
                Some((368, 276)),
                "{name}"
            );
            // Larger than the limit: not read.
            assert!(desktop.preview(file, 100, cover).await.is_none(), "{name}");
        }
        let path = dir.join("notes.png");
        std::fs::write(&path, b"not a picture").expect("write");
        let not_image = desktop.file_ref(PickedFile {
            path,
            name: "notes.png".to_owned(),
            size: 13,
            content_type: "image/png".to_owned(),
        });
        assert!(desktop.preview(not_image, 10 << 20, cover).await.is_none());
        let text = FileRef {
            id: 99,
            source: FileSource::Text("hello".to_owned()),
            name: "message.txt".to_owned(),
            size: 5,
            content_type: "text/plain".to_owned(),
        };
        assert!(desktop.preview(text, 10 << 20, cover).await.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A one-request-at-a-time HTTP server on 127.0.0.1 answering every request with
    /// `status` and `body`; its URL for `path`.
    async fn media_server(status: u16, body: &'static [u8]) -> String {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = [0_u8; 4096];
                let _ = stream.read(&mut request).await;
                let head = format!(
                    "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(body).await;
                let _ = stream.shutdown().await;
            }
        });
        format!("http://{address}/attachments/1/2/cat.png?ex=6a&is=6b&hm=signature")
    }

    const PICTURE: &[u8] = b"\x89PNG not really";

    /// Saves `filename` from `url` with the dialog answering `save`, into the Downloads
    /// folder `downloads` when there is no dialog: the events sent, and the names proposed.
    async fn saving(
        save: SaveTarget,
        downloads: Option<&Path>,
        url: &str,
        filename: &str,
    ) -> (Vec<CoreEvent>, Vec<String>) {
        let cancelled = matches!(save, SaveTarget::Cancelled);
        let dialogs = FakeDialogs::saving(save);
        let mut desktop = Desktop::new().with_dialogs(Arc::clone(&dialogs) as _);
        if let Some(dir) = downloads {
            desktop = desktop.with_downloads_dir(dir.to_path_buf());
        }
        let (sink, seen) = collecting();
        DesktopRuntime::new(desktop, sink).dialog(
            FileDialog::SaveAttachment {
                url: url.to_owned(),
                filename: filename.to_owned(),
            },
            client(),
        );
        // A cancel sends nothing: give it the time it would take to send something. Anything
        // else sends one event, after a download that may take seconds to fail (Windows
        // answers a refused connection only after its retries, run 461).
        if cancelled {
            settle(&seen, 1).await;
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        } else {
            for _ in 0..3000 {
                if !seen.lock().expect("lock").is_empty() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        }
        let events = seen.lock().expect("lock").clone();
        let suggested = dialogs.suggested.lock().expect("lock").clone();
        (events, suggested)
    }

    fn saved(events: &[CoreEvent]) -> Option<&MediaSaved> {
        match events {
            [CoreEvent::MediaSave(saved)] => Some(saved),
            _ => None,
        }
    }

    #[tokio::test]
    async fn a_save_writes_where_the_user_chose_and_says_so() {
        let dir = tempfile::tempdir().expect("temp dir");
        let url = media_server(200, PICTURE).await;
        let path = dir.path().join("my cat.png");
        let (events, suggested) =
            saving(SaveTarget::Chosen(path.clone()), None, &url, "cat.png").await;
        assert_eq!(suggested, ["cat.png"]);
        assert_eq!(
            saved(&events),
            Some(&MediaSaved::Saved {
                name: "my cat.png".to_owned()
            }),
            "the name given in the dialog: {events:?}"
        );
        assert_eq!(std::fs::read(&path).expect("written"), PICTURE);
    }

    #[tokio::test]
    async fn a_cancelled_save_dialog_sends_nothing_and_writes_nothing() {
        let downloads = tempfile::tempdir().expect("temp dir");
        let url = media_server(200, PICTURE).await;
        let (events, _) = saving(
            SaveTarget::Cancelled,
            Some(downloads.path()),
            &url,
            "cat.png",
        )
        .await;
        assert!(events.is_empty(), "{events:?}");
        assert_eq!(
            std::fs::read_dir(downloads.path()).expect("dir").count(),
            0,
            "nothing goes into Downloads on a cancel"
        );
    }

    #[tokio::test]
    async fn without_a_dialog_the_file_goes_into_downloads_under_a_new_name() {
        let downloads = tempfile::tempdir().expect("temp dir");
        std::fs::write(downloads.path().join("cat.png"), b"mine").expect("an older file");
        let url = media_server(200, PICTURE).await;
        let (events, _) = saving(
            SaveTarget::Unavailable,
            Some(downloads.path()),
            &url,
            "cat.png",
        )
        .await;
        assert_eq!(
            saved(&events),
            Some(&MediaSaved::SavedToDownloads {
                name: "cat (1).png".to_owned()
            }),
            "{events:?}"
        );
        assert_eq!(
            std::fs::read(downloads.path().join("cat.png")).expect("kept"),
            b"mine",
            "the older file is not overwritten"
        );
        assert_eq!(
            std::fs::read(downloads.path().join("cat (1).png")).expect("written"),
            PICTURE
        );
    }

    #[tokio::test]
    async fn a_name_from_the_server_cannot_leave_the_downloads_folder() {
        let root = tempfile::tempdir().expect("temp dir");
        let downloads = root.path().join("Downloads");
        let url = media_server(200, PICTURE).await;
        let (events, suggested) = saving(
            SaveTarget::Unavailable,
            Some(&downloads),
            &url,
            "../../evil.png",
        )
        .await;
        assert_eq!(
            suggested,
            ["evil.png"],
            "the dialog is offered the plain name"
        );
        assert_eq!(
            saved(&events),
            Some(&MediaSaved::SavedToDownloads {
                name: "evil.png".to_owned()
            })
        );
        assert!(downloads.join("evil.png").is_file());
        assert!(!root.path().join("evil.png").exists());
    }

    #[tokio::test]
    async fn without_a_dialog_or_a_downloads_folder_the_save_fails_with_its_toast() {
        let url = media_server(200, PICTURE).await;
        let (events, _) = saving(SaveTarget::Unavailable, None, &url, "cat.png").await;
        assert_eq!(
            saved(&events),
            Some(&MediaSaved::Failed {
                name: "cat.png".to_owned()
            })
        );
    }

    #[tokio::test]
    async fn a_failed_download_says_so_and_writes_nothing() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("cat.png");
        for url in [
            media_server(404, b"gone").await,
            // Nothing listens on port 1.
            "http://127.0.0.1:1/attachments/1/2/cat.png?hm=signature".to_owned(),
        ] {
            let (events, _) = saving(SaveTarget::Chosen(path.clone()), None, &url, "cat.png").await;
            assert_eq!(
                saved(&events),
                Some(&MediaSaved::Failed {
                    name: "cat.png".to_owned()
                }),
                "{events:?}"
            );
            assert!(!path.exists());
            let (events, _) =
                saving(SaveTarget::Unavailable, Some(dir.path()), &url, "cat.png").await;
            assert!(
                matches!(saved(&events), Some(MediaSaved::Failed { .. })),
                "{events:?}"
            );
            assert_eq!(std::fs::read_dir(dir.path()).expect("dir").count(), 0);
        }
    }

    #[tokio::test]
    async fn a_failed_write_says_so() {
        let dir = tempfile::tempdir().expect("temp dir");
        let url = media_server(200, PICTURE).await;
        // A folder that does not exist.
        let path = dir.path().join("gone").join("cat.png");
        let (events, _) = saving(SaveTarget::Chosen(path), None, &url, "cat.png").await;
        assert_eq!(
            saved(&events),
            Some(&MediaSaved::Failed {
                name: "cat.png".to_owned()
            })
        );
        // Downloads is a file, not a folder.
        let not_a_folder = dir.path().join("Downloads");
        std::fs::write(&not_a_folder, b"x").expect("a file");
        let (events, _) = saving(
            SaveTarget::Unavailable,
            Some(&not_a_folder),
            &url,
            "cat.png",
        )
        .await;
        assert!(matches!(saved(&events), Some(MediaSaved::Failed { .. })));
    }

    #[test]
    fn plain_file_names() {
        for (given, plain) in [
            ("cat.png", "cat.png"),
            ("../../evil.png", "evil.png"),
            ("C:\\Windows\\evil.png", "evil.png"),
            ("a:b*c?.png", "a_b_c_.png"),
            ("bell\u{7}.png", "bell.png"),
            ("..", "download"),
            ("", "download"),
            ("dir/", "download"),
            ("name. ", "name"),
        ] {
            assert_eq!(plain_file_name(given), plain, "{given:?}");
        }
    }

    #[test]
    fn new_files_never_overwrite() {
        let dir = tempfile::tempdir().expect("temp dir");
        for (name, body, written) in [
            ("a.tar.gz", b"1", "a.tar.gz"),
            ("a.tar.gz", b"2", "a.tar (1).gz"),
            ("README", b"3", "README"),
            ("README", b"4", "README (1)"),
            (".hidden", b"5", ".hidden"),
            (".hidden", b"6", ".hidden (1)"),
        ] {
            let partial = partial_file(dir.path()).expect("partial").into_temp_path();
            std::fs::write(&partial, body).expect("write");
            assert_eq!(
                keep_as_new(partial, dir.path(), name).expect("kept"),
                written
            );
            assert_eq!(std::fs::read(dir.path().join(written)).expect(name), body);
        }
        assert_eq!(
            std::fs::read(dir.path().join("a.tar.gz")).expect("kept"),
            b"1"
        );
        assert_eq!(names(dir.path()).len(), 6, "no partial file is left");
    }

    /// The names of the files in `dir`.
    fn names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .expect("dir")
            .map(|entry| {
                let name = entry.expect("entry").file_name();
                name.to_string_lossy().into_owned()
            })
            .collect()
    }

    /// A server that announces more than it sends, then hangs up, or stays silent (`stall`).
    async fn unfinished_server(stall: bool) -> String {
        use tokio::io::AsyncReadExt as _;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let _ = stream.read(&mut [0_u8; 4096]).await;
                let _ = stream
                    .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 1000\r\n\r\npart")
                    .await;
                if stall {
                    std::future::pending::<()>().await;
                }
            }
        });
        format!("http://{address}/attachments/1/2/cat.png?hm=signature")
    }

    #[tokio::test]
    async fn an_attachment_over_the_in_memory_cap_is_saved_whole() {
        let body: &'static [u8] = vec![7_u8; fluxer_api::MAX_MEDIA_BYTES + 1].leak();
        let dir = tempfile::tempdir().expect("temp dir");
        let url = media_server(200, body).await;
        let path = dir.path().join("big.zip");
        let (events, _) = saving(SaveTarget::Chosen(path.clone()), None, &url, "big.zip").await;
        assert!(
            matches!(saved(&events), Some(MediaSaved::Saved { .. })),
            "{events:?}"
        );
        assert!(std::fs::read(&path).expect("written") == body);
        assert_eq!(names(dir.path()), ["big.zip"]);
    }

    #[tokio::test]
    async fn a_whole_download_replaces_the_chosen_file_and_a_broken_one_keeps_it() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("cat.png");
        std::fs::write(&path, b"mine").expect("an older file");

        let broken = unfinished_server(false).await;
        let (events, _) = saving(SaveTarget::Chosen(path.clone()), None, &broken, "cat.png").await;
        assert!(
            matches!(saved(&events), Some(MediaSaved::Failed { .. })),
            "{events:?}"
        );
        assert_eq!(std::fs::read(&path).expect("kept"), b"mine");
        assert_eq!(names(dir.path()), ["cat.png"], "no partial file is left");

        let whole = media_server(200, PICTURE).await;
        let (events, _) = saving(SaveTarget::Chosen(path.clone()), None, &whole, "cat.png").await;
        assert!(
            matches!(saved(&events), Some(MediaSaved::Saved { .. })),
            "{events:?}"
        );
        assert_eq!(std::fs::read(&path).expect("replaced"), PICTURE);
        assert_eq!(names(dir.path()), ["cat.png"]);
    }

    /// What quitting the application does to a download under way.
    #[tokio::test]
    async fn a_cancelled_download_leaves_no_partial_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let url = unfinished_server(true).await;
        let path = dir.path().join("cat.png");
        let client = client();
        let save = tokio::spawn(async move { save_as(&client, &url, path).await.is_ok() });
        let wait_for = async |count: usize| {
            for _ in 0..1000 {
                if names(dir.path()).len() == count {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            panic!("expected {count} files, found {:?}", names(dir.path()));
        };
        wait_for(1).await;
        assert!(names(dir.path())[0].ends_with(".part"));
        save.abort();
        assert!(save.await.expect_err("aborted").is_cancelled());
        wait_for(0).await;
    }
}

//! Reading the files the user picks: [`SoundFiles`] implements
//! `flaxative_ui::files::SoundFileReader` for the soundboard's upload dialog.

use std::fs::File;
use std::future::Future;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use flaxative_core::voice::SoundBytes;
use flaxative_ui::files::{FileError, SoundFileReader};
use tokio::runtime::Handle;

/// Reads files on the blocking pool of the tokio runtime it was created on.
#[derive(Clone, Debug)]
pub struct SoundFiles {
    runtime: Option<Handle>,
}

impl SoundFiles {
    /// Create it inside the application's tokio runtime: reads run on its blocking pool,
    /// whichever executor polls the future.
    #[must_use]
    pub fn new() -> Self {
        Self {
            runtime: Handle::try_current().ok(),
        }
    }
}

impl Default for SoundFiles {
    fn default() -> Self {
        Self::new()
    }
}

impl SoundFileReader for SoundFiles {
    fn read(
        &self,
        path: PathBuf,
        max_bytes: usize,
    ) -> Pin<Box<dyn Future<Output = Result<SoundBytes, FileError>> + Send + 'static>> {
        let runtime = self.runtime.clone();
        Box::pin(async move {
            let runtime = runtime
                .or_else(|| Handle::try_current().ok())
                .ok_or_else(|| FileError::Io("no tokio runtime to read files on".to_owned()))?;
            runtime
                .spawn_blocking(move || read_at_most(&path, max_bytes))
                .await
                .map_err(|error| FileError::Io(error.to_string()))?
        })
    }
}

/// The bytes of the file at `path`, or [`FileError::TooLarge`] as soon as it turns out to
/// hold more than `max_bytes`: its size is checked before reading, and the read stops one
/// byte past the limit in case the file grew in between.
pub(crate) fn read_at_most(path: &Path, max_bytes: usize) -> Result<SoundBytes, FileError> {
    let io = |error: std::io::Error| FileError::Io(error.to_string());
    let file = File::open(path).map_err(io)?;
    let size = file.metadata().map_err(io)?.len();
    let limit = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    if size > limit {
        return Err(FileError::TooLarge);
    }
    let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io)?;
    if bytes.len() > max_bytes {
        return Err(FileError::TooLarge);
    }
    Ok(bytes.into())
}

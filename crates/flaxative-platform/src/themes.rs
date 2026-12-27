//! The user's own CSS theme on disk: [`ThemeFiles`] implements
//! `flaxative_ui::user_theme::ThemeStore`.
//!
//! The folder holds copies, so the theme outlives the files it was imported from. `theme.toml`
//! says what the theme is called, whether it is on, the options set, and which of the other
//! files are its own: the CSS and one file per picture and font, each named by what it holds.
//! There is a theme when `theme.toml` is there. It is replaced in one step after the files it
//! names are written, so a save cut short leaves the theme there was, whole.
//!
//! While the client starts with a theme, `starting` is there too ([`ThemeFiles::start`]).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

use flaxative_core::theme_css::MAX_SOURCE;
use flaxative_core::voice::SoundBytes;
use flaxative_ui::files::FileError;
use flaxative_ui::theme::user_fonts;
use flaxative_ui::user_theme::{About, SavedTheme, Start, ThemeStore, Without};
use flaxative_ui::widgets::wallpaper;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::runtime::Handle;

use crate::files::read_at_most;
use crate::settings::write_atomically;

const MANIFEST: &str = "theme.toml";
/// Far more than a name, a switch, the options and the names of the files need.
const MAX_MANIFEST: usize = 64 * 1024;
/// There while it is not known whether the client works with the theme.
const STARTING: &str = "starting";

const CSS: &str = "css";
/// In the order of `wallpaper::Layer::ALL`.
const PICTURES: [&str; 2] = ["wallpaper", "overlay"];
const FONT: &str = "font";

#[derive(Serialize, Deserialize)]
struct Manifest {
    name: String,
    enabled: bool,
    css: String,
    wallpaper: Option<String>,
    overlay: Option<String>,
    #[serde(default)]
    fonts: Vec<String>,
    #[serde(default)]
    options: BTreeMap<String, String>,
    sidebar_width: Option<u16>,
    #[serde(default)]
    voice_chat_width: Option<u16>,
    #[serde(default)]
    preset: bool,
}

impl Manifest {
    fn read(dir: &Path) -> Result<Option<Self>, FileError> {
        let path = dir.join(MANIFEST);
        if !path.try_exists().map_err(failed)? {
            return Ok(None);
        }
        let manifest: Self = toml::from_str(&text(&path, MAX_MANIFEST)?)
            .map_err(|error| FileError::Io(error.message().to_owned()))?;
        if manifest.files().all(is_ours) {
            Ok(Some(manifest))
        } else {
            Err(FileError::Io("theme.toml names another file".to_owned()))
        }
    }

    fn write(&self, dir: &Path) -> io::Result<()> {
        let manifest = toml::to_string(self).map_err(io::Error::other)?;
        write_atomically(&dir.join(MANIFEST), manifest.as_bytes())
    }

    fn files(&self) -> impl Iterator<Item = &str> {
        let pictures = self.wallpaper.iter().chain(&self.overlay);
        std::iter::once(&self.css)
            .chain(pictures)
            .chain(&self.fonts)
            .map(String::as_str)
    }

    fn about(self) -> About {
        About {
            name: self.name,
            enabled: self.enabled,
            options: self.options,
            sidebar_width: self.sidebar_width,
            voice_chat_width: self.voice_chat_width,
            preset: self.preset,
        }
    }
}

/// The folder a theme is kept in. Writes run on the blocking pool of the tokio runtime it was
/// created on.
#[derive(Clone, Debug)]
pub struct ThemeFiles {
    dir: Arc<Path>,
    runtime: Option<Handle>,
}

impl ThemeFiles {
    /// Create it inside the application's tokio runtime. The folder is created by the first
    /// save.
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir: dir.into(),
            runtime: Handle::try_current().ok(),
        }
    }

    /// What the client starts with. Blocks.
    ///
    /// Without the theme when the user `asked` for that, or when the last start with it never
    /// got to [`ThemeFiles::works`]: one start later it is tried again.
    #[must_use]
    pub fn start(&self, asked: bool) -> Start {
        let crashed = self.dir.join(STARTING).exists();
        self.works();
        let why = match (asked, crashed) {
            (true, _) => Without::Asked,
            (false, true) => Without::Crashed,
            (false, false) => return Start::With(self.load_marked()),
        };
        Start::Without {
            why,
            about: Manifest::read(&self.dir).map(|manifest| manifest.map(Manifest::about)),
        }
    }

    /// On a brand-new profile only, initialize the built-in default using the same
    /// atomic manifest as every explicit choice. Never touch a prior theme or removed
    /// theme directory. `--no-custom-theme` remains an explicit opt-out.
    #[must_use]
    pub fn start_with_default(&self, asked: bool, fresh_profile: bool) -> Start {
        if fresh_profile && !asked && matches!(self.dir.try_exists(), Ok(false)) {
            if let Err(error) = write(&self.dir, SavedTheme::built_in()) {
                return Start::With(Err(failed(error)));
            }
        }
        self.start(asked)
    }

    /// The client works with the theme, or has ended as it should.
    pub fn works(&self) {
        if let Err(error) = remove_file(&self.dir.join(STARTING)) {
            tracing::warn!(%error, "the next start may go without the custom theme");
        }
    }

    fn load_marked(&self) -> Result<Option<SavedTheme>, FileError> {
        let Some(manifest) = Manifest::read(&self.dir)? else {
            return Ok(None);
        };
        if manifest.enabled
            && let Err(error) = write_atomically(&self.dir.join(STARTING), b"")
        {
            tracing::warn!(%error, "a crash with the custom theme will not be noticed");
        }
        self.load(manifest).map(Some)
    }

    /// The files `manifest` names. A picture or font that cannot be read is only left out.
    fn load(&self, manifest: Manifest) -> Result<SavedTheme, FileError> {
        let pictures = [&manifest.wallpaper, &manifest.overlay];
        let fonts = manifest.fonts.iter().take(user_fonts::MAX_FILES);
        Ok(SavedTheme {
            css: text(&self.dir.join(&manifest.css), MAX_SOURCE)?.into(),
            pictures: pictures.map(|name| self.chosen(name.as_ref()?, wallpaper::MAX_BYTES)),
            fonts: fonts
                .filter_map(|name| self.chosen(name, user_fonts::MAX_BYTES))
                .collect(),
            about: manifest.about(),
        })
    }

    /// The copy `name` of a file the user chose.
    fn chosen(&self, name: &str, limit: usize) -> Option<SoundBytes> {
        read_at_most(&self.dir.join(name), limit)
            .inspect_err(|error| tracing::warn!(?error, name, "cannot read a file of the theme"))
            .ok()
    }

    /// Runs `work` on the folder off the async threads.
    fn write(
        &self,
        work: impl FnOnce(&Path) -> io::Result<()> + Send + 'static,
    ) -> Pin<Box<dyn Future<Output = Result<(), FileError>> + Send + 'static>> {
        let Self { dir, runtime } = self.clone();
        Box::pin(async move {
            let runtime = runtime
                .or_else(|| Handle::try_current().ok())
                .ok_or_else(|| FileError::Io("no tokio runtime to write files on".to_owned()))?;
            runtime
                .spawn_blocking(move || work(&dir))
                .await
                .map_err(|error| FileError::Io(error.to_string()))?
                .map_err(failed)
        })
    }
}

impl ThemeStore for ThemeFiles {
    fn save(
        &self,
        theme: Option<SavedTheme>,
    ) -> Pin<Box<dyn Future<Output = Result<(), FileError>> + Send + 'static>> {
        self.write(move |dir| match theme {
            Some(theme) => write(dir, theme),
            None => {
                remove_file(&dir.join(MANIFEST))?;
                sweep(dir, None)
            }
        })
    }

    fn save_about(
        &self,
        about: About,
    ) -> Pin<Box<dyn Future<Output = Result<(), FileError>> + Send + 'static>> {
        self.write(move |dir| {
            let manifest = match Manifest::read(dir) {
                Ok(Some(manifest)) => manifest,
                Ok(None) => return Err(ErrorKind::NotFound.into()),
                Err(FileError::Io(message)) => return Err(io::Error::other(message)),
                Err(_) => return Err(ErrorKind::InvalidData.into()),
            };
            Manifest {
                name: about.name,
                enabled: about.enabled,
                options: about.options,
                sidebar_width: about.sidebar_width,
                voice_chat_width: about.voice_chat_width,
                preset: about.preset,
                ..manifest
            }
            .write(dir)
        })
    }
}

fn write(dir: &Path, theme: SavedTheme) -> io::Result<()> {
    let [wallpaper, overlay] = &theme.pictures;
    let picture = |kind, picture: &Option<SoundBytes>| {
        let picture = picture.as_ref();
        picture
            .map(|picture| keep(dir, kind, picture.as_slice()))
            .transpose()
    };
    let fonts = theme.fonts.iter();
    let manifest = Manifest {
        css: keep(dir, CSS, theme.css.as_bytes())?,
        wallpaper: picture(PICTURES[0], wallpaper)?,
        overlay: picture(PICTURES[1], overlay)?,
        fonts: fonts
            .map(|font| keep(dir, FONT, font.as_slice()))
            .collect::<io::Result<_>>()?,
        name: theme.about.name,
        enabled: theme.about.enabled,
        options: theme.about.options,
        sidebar_width: theme.about.sidebar_width,
        voice_chat_width: theme.about.voice_chat_width,
        preset: theme.about.preset,
    };
    manifest.write(dir)?;
    if let Err(error) = sweep(dir, Some(&manifest)) {
        tracing::warn!(%error, "files of an earlier theme were left behind");
    }
    Ok(())
}

/// Writes `bytes` under the name they have as a `kind` of file, unless they are there. A
/// damaged copy is replaced.
fn keep(dir: &Path, kind: &str, bytes: &[u8]) -> io::Result<String> {
    let mut name = format!("{kind}-");
    for byte in Sha256::digest(bytes) {
        let _ = write!(name, "{byte:02x}");
    }
    let path = dir.join(&name);
    if !read_at_most(&path, bytes.len()).is_ok_and(|kept| kept.as_slice() == bytes) {
        write_atomically(&path, bytes)?;
    }
    Ok(name)
}

/// Whether `name` is one [`keep`] gives, so that a manifest leads to nothing else.
fn is_ours(name: &str) -> bool {
    let kinds = [CSS, PICTURES[0], PICTURES[1], FONT];
    name.split_once('-').is_some_and(|(kind, digest)| {
        kinds.contains(&kind) && digest.bytes().all(|letter| letter.is_ascii_hexdigit())
    })
}

/// Removes the files `kept` does not name.
fn sweep(dir: &Path, kept: Option<&Manifest>) -> io::Result<()> {
    let files = match fs::read_dir(dir) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        files => files?,
    };
    for file in files {
        let file = file?;
        let name = file.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        // What a write that was cut short left has the ending of `write_atomically`.
        let ours = is_ours(name.strip_suffix(".tmp").unwrap_or(name));
        let named = kept.is_some_and(|kept| kept.files().any(|kept| kept == name));
        if ours && !named {
            remove_file(&file.path())?;
        }
    }
    Ok(())
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

fn text(path: &Path, limit: usize) -> Result<String, FileError> {
    let bytes = read_at_most(path, limit)?;
    match std::str::from_utf8(bytes.as_slice()) {
        Ok(text) => Ok(text.to_owned()),
        Err(error) => Err(FileError::Io(error.to_string())),
    }
}

#[expect(clippy::needless_pass_by_value, reason = "passed to `map_err`")]
fn failed(error: io::Error) -> FileError {
    FileError::Io(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> SavedTheme {
        SavedTheme {
            about: About {
                name: "Mine \"quoted\"".to_owned(),
                enabled: true,
                options: [("--panel-margin".to_owned(), "4px".to_owned())].into(),
                sidebar_width: Some(341),
                voice_chat_width: Some(512),
                preset: true,
            },
            css: "body { color: red }".into(),
            pictures: [Some(b"picture".to_vec().into()), None],
            fonts: vec![b"light".to_vec().into(), b"bold".to_vec().into()],
        }
    }

    /// What a start that goes well finds.
    fn load(files: &ThemeFiles) -> Result<Option<SavedTheme>, FileError> {
        let started = files.start(false);
        files.works();
        match started {
            Start::With(saved) => saved,
            Start::Without { why, .. } => panic!("{why:?}"),
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let files = fs::read_dir(dir).expect("folder");
        let names = files.map(|file| file.expect("file").file_name());
        let mut names: Vec<_> = names
            .map(|name| name.into_string().expect("name"))
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn a_saved_theme_is_loaded_until_it_is_removed() {
        let dir = tempfile::tempdir().expect("temp dir");
        let folder = dir.path().join("themes");
        let files = ThemeFiles::new(folder.clone());
        assert_eq!(load(&files), Ok(None));
        files.save(None).await.expect("nothing to remove");

        files.save(Some(theme())).await.expect("save");
        assert_eq!(load(&files), Ok(Some(theme())));
        assert_eq!(names(&folder).len(), 5);

        let other = SavedTheme {
            about: About {
                enabled: false,
                ..theme().about
            },
            pictures: [None, Some(b"texture".to_vec().into())],
            fonts: vec![b"bold".to_vec().into()],
            ..theme()
        };
        files.save(Some(other.clone())).await.expect("save again");
        assert_eq!(load(&files), Ok(Some(other)));
        assert_eq!(names(&folder).len(), 4);

        fs::write(folder.join(format!("{}.tmp", names(&folder)[0])), "").expect("write");
        files.save(None).await.expect("remove");
        assert_eq!(load(&files), Ok(None));
        assert_eq!(names(&folder), Vec::<String>::new());
    }

    #[tokio::test]
    async fn fresh_default_is_persisted_and_explicit_choices_win() {
        let dir = tempfile::tempdir().expect("temp dir");
        let folder = dir.path().join("themes");
        let files = ThemeFiles::new(folder.clone());
        let Start::With(Ok(Some(built_in))) = files.start_with_default(false, true) else {
            panic!("fresh profile has no default");
        };
        assert_eq!(built_in, SavedTheme::built_in());
        files.works();
        assert_eq!(load(&files), Ok(Some(built_in.clone())));

        let off = About { enabled: false, ..built_in.about.clone() };
        files.save_about(off.clone()).await.expect("disable");
        assert_eq!(load(&files).unwrap().unwrap().about, off);

        files.save(Some(theme())).await.expect("import");
        let Start::With(Ok(Some(imported))) = files.start_with_default(false, true) else {
            panic!("existing import missing");
        };
        assert_eq!(imported, theme());
        files.works();
        files.save(None).await.expect("remove");
        assert!(matches!(files.start_with_default(false, true), Start::With(Ok(None))));
        let existing = ThemeFiles::new(dir.path().join("existing"));
        assert!(matches!(existing.start_with_default(false, false), Start::With(Ok(None))));
        let asked = ThemeFiles::new(dir.path().join("asked"));
        assert!(matches!(asked.start_with_default(true, true), Start::Without { .. }));
        assert!(!dir.path().join("asked").exists());
    }

    #[tokio::test]
    async fn turning_a_theme_off_touches_none_of_its_files() {
        let dir = tempfile::tempdir().expect("temp dir");
        let files = ThemeFiles::new(dir.path().to_path_buf());
        let off = About {
            enabled: false,
            sidebar_width: None,
            voice_chat_width: None,
            ..theme().about
        };
        assert!(files.save_about(off.clone()).await.is_err());
        files.save(Some(theme())).await.expect("save");
        for name in names(dir.path()) {
            if name != MANIFEST {
                fs::write(dir.path().join(name), b"\xff\xfe").expect("write");
            }
        }
        files.save_about(off.clone()).await.expect("save");
        let Start::Without { why, about } = files.start(true) else {
            panic!("the theme was read");
        };
        assert_eq!((why, about), (Without::Asked, Ok(Some(off))));
        // Only now is what happened to its CSS noticed.
        assert!(matches!(load(&files), Err(FileError::Io(_))));
    }

    #[tokio::test]
    async fn a_save_cut_short_leaves_the_theme_there_was() {
        let dir = tempfile::tempdir().expect("temp dir");
        let files = ThemeFiles::new(dir.path().to_path_buf());
        files.save(Some(theme())).await.expect("save");
        // All but the last step of saving another one.
        keep(dir.path(), CSS, b"body { color: blue }").expect("write");
        keep(dir.path(), PICTURES[0], b"another").expect("write");
        assert_eq!(load(&files), Ok(Some(theme())));
        files.save(Some(theme())).await.expect("save");
        assert_eq!(names(dir.path()).len(), 5);
    }

    #[tokio::test]
    async fn a_start_that_did_not_get_far_is_followed_by_one_without_the_theme() {
        let dir = tempfile::tempdir().expect("temp dir");
        let files = ThemeFiles::new(dir.path().to_path_buf());
        files.save(Some(theme())).await.expect("save");
        let with = || matches!(files.start(false), Start::With(Ok(Some(_))));
        assert!(with());
        let Start::Without { why, about } = files.start(false) else {
            panic!("the theme was read");
        };
        assert_eq!((why, about), (Without::Crashed, Ok(Some(theme().about))));
        assert!(with());
        files.works();
        assert!(with());
        files.works();

        // One turned off cannot be the reason.
        let off = About {
            enabled: false,
            ..theme().about
        };
        files.save_about(off).await.expect("save");
        assert!(with() && with());
    }

    #[tokio::test]
    async fn a_damaged_theme_is_an_error_not_a_missing_one() {
        let dir = tempfile::tempdir().expect("temp dir");
        let files = ThemeFiles::new(dir.path().to_path_buf());
        files.save(Some(theme())).await.expect("save");
        let css = keep(dir.path(), CSS, theme().css.as_bytes()).expect("its name");
        fs::write(dir.path().join(&css), b"\xff\xfe").expect("write");
        assert!(matches!(load(&files), Err(FileError::Io(_))));
        fs::write(dir.path().join(&css), vec![b' '; MAX_SOURCE + 1]).expect("write");
        assert_eq!(load(&files), Err(FileError::TooLarge));
        // Importing it again repairs it, also when the damage left the length as it was.
        fs::write(dir.path().join(&css), vec![b' '; theme().css.len()]).expect("write");
        files.save(Some(theme())).await.expect("save");
        assert_eq!(load(&files), Ok(Some(theme())));

        let manifest = dir.path().join(MANIFEST);
        for elsewhere in ["../secret", "css-../secret", "theme.toml"] {
            let named = format!("name = \"\"\nenabled = true\ncss = \"{elsewhere}\"");
            fs::write(&manifest, named).expect("write");
            assert!(matches!(load(&files), Err(FileError::Io(_))), "{elsewhere}");
        }
        fs::write(&manifest, "enabled = 3").expect("write");
        assert!(matches!(load(&files), Err(FileError::Io(_))));
        files.save(None).await.expect("remove");
        assert_eq!(load(&files), Ok(None));
    }
}

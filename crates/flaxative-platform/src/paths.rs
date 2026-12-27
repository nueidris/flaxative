//! Where the client keeps its files on this OS, and the one-time move of the folders the
//! client used under its old name ([`migrate_legacy`]).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;

/// The directories the client reads and writes. Nothing is created here; each user of a
/// directory creates it when it first writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    /// `settings.toml`.
    pub config_dir: PathBuf,
    /// Data the user would miss.
    pub data_dir: PathBuf,
    /// The SQLite cache; safe to delete at any time.
    pub cache_dir: PathBuf,
    /// Rotated log files.
    pub log_dir: PathBuf,
}

impl Paths {
    /// The platform's directories for `app_name` (`"flaxative"`, [`crate::APP_NAME`]):
    /// `~/.config/flaxative`, `~/.local/share/flaxative`, `~/.cache/flaxative`
    /// and `~/.local/state/flaxative/logs` on Linux (or their `XDG_*` overrides);
    /// under `%APPDATA%\flaxative` and `%LOCALAPPDATA%\flaxative` on Windows.
    ///
    /// On a system without a home directory the client still has to start: everything then
    /// goes under the system's temporary directory.
    #[must_use]
    pub fn new(app_name: &str) -> Self {
        match ProjectDirs::from("", "", app_name) {
            Some(dirs) => Self {
                config_dir: dirs.config_dir().to_path_buf(),
                data_dir: dirs.data_dir().to_path_buf(),
                cache_dir: dirs.cache_dir().to_path_buf(),
                log_dir: dirs
                    .state_dir()
                    .unwrap_or_else(|| dirs.data_local_dir())
                    .join("logs"),
            },
            None => {
                let root = std::env::temp_dir().join(app_name);
                tracing::warn!(
                    root = %root.display(),
                    "no home directory; keeping settings and cache in the temporary directory"
                );
                Self::under(&root)
            }
        }
    }

    /// Where the natural voice's model and voice tables are kept (read aloud spec §7.4):
    /// `data_dir/natural-voice`, not the cache, so an OS cleaner does not cost the user 92 MB
    /// again.
    #[must_use]
    pub fn natural_voice_dir(&self) -> PathBuf {
        self.data_dir.join("natural-voice")
    }

    /// Where the user's own CSS theme is kept ([`crate::ThemeFiles`]): `config_dir/themes`.
    #[must_use]
    pub fn themes_dir(&self) -> PathBuf {
        self.config_dir.join("themes")
    }

    /// Everything under one directory (`root/config`, `root/data`, `root/cache`,
    /// `root/logs`): for tests and portable installs.
    #[must_use]
    pub fn under(root: &Path) -> Self {
        Self {
            config_dir: root.join("config"),
            data_dir: root.join("data"),
            cache_dir: root.join("cache"),
            log_dir: root.join("logs"),
        }
    }
}

/// The user's Downloads folder (`XDG_DOWNLOAD_DIR` on Linux, the known folder on Windows),
/// when the system names one. Where an attachment goes when no save dialog can be shown
/// (#1211).
#[must_use]
pub fn downloads_dir() -> Option<PathBuf> {
    directories::UserDirs::new().and_then(|dirs| dirs.download_dir().map(Path::to_path_buf))
}

/// What [`migrate_legacy`] did. Paths only: nothing of what the folders hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Migration {
    /// Folders moved (old place, new place).
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// Old folders left alone because the new one exists already.
    pub kept_both: Vec<PathBuf>,
    /// Old folders that could not be moved, with why. They are still there, whole; the next
    /// start tries again.
    pub failed: Vec<(PathBuf, String)>,
    /// Links left in place of a moved config folder (link, the new folder it points to), on
    /// Linux (#446).
    pub linked: Vec<(PathBuf, PathBuf)>,
    /// Moved config folders whose link could not be made (old place, why). Not retried.
    pub unlinked: Vec<(PathBuf, String)>,
}

impl Migration {
    /// Whether there was nothing to do.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.moved.is_empty()
            && self.kept_both.is_empty()
            && self.failed.is_empty()
            && self.linked.is_empty()
            && self.unlinked.is_empty()
    }
}

/// Moves the folders of `legacy` (the client's directories under its old name) to those of
/// `current`, once.
///
/// Each distinct folder is handled on its own, as the folder named after the app (for
/// `~/.local/state/fluxer-native/logs` that is `~/.local/state/fluxer-native`; where two
/// directories share one, as on Windows, it is moved once):
///
/// - the old one exists and the new one does not: renamed; when renaming fails (another
///   filesystem) it is copied, and the old tree is removed only once all of it was copied;
/// - both exist: nothing, listed in [`Migration::kept_both`];
/// - the old one is missing, or is a link to the new one: nothing.
///
/// On Linux the moved config folder is replaced by a symbolic link to the new one
/// (`~/.config/fluxer-native` → `~/.config/flaxative`, [`Migration::linked`]): companion
/// apps such as MiraboxMixer read `~/.config/fluxer-native/settings.toml` (its
/// `[status_api]` table) and keep working (#446).
///
/// Calling it again does nothing. Symbolic links are moved as links, never followed. Call it
/// before anything opens a file in either place.
#[must_use]
pub fn migrate_legacy(legacy: &Paths, current: &Paths) -> Migration {
    // Only the Linux link below changes it: on Windows the binding needs no `mut`.
    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut migration = migrate_with(legacy, current, &FsOps::REAL);
    #[cfg(target_os = "linux")]
    link_moved_config(legacy, &mut migration);
    migration
}

/// Leaves a link to the new folder where the config folder of `legacy` was moved from.
#[cfg(target_os = "linux")]
fn link_moved_config(legacy: &Paths, migration: &mut Migration) {
    let config = migration
        .moved
        .iter()
        .find(|(from, _)| legacy.config_dir.starts_with(from))
        .cloned();
    let Some((from, to)) = config else {
        return;
    };
    // A copy whose old tree could not be removed is still there: no room for the link.
    if fs::symlink_metadata(&from).is_ok() {
        return;
    }
    match std::os::unix::fs::symlink(&to, &from) {
        Ok(()) => migration.linked.push((from, to)),
        Err(error) => migration.unlinked.push((from, error.to_string())),
    }
}

/// Whether `from` is a symbolic link that leads to the folder `to`.
fn is_link_to(from: &Path, to: &Path) -> bool {
    fs::symlink_metadata(from).is_ok_and(|meta| meta.file_type().is_symlink())
        && matches!(
            (fs::canonicalize(from), fs::canonicalize(to)),
            (Ok(a), Ok(b)) if a == b
        )
}

/// The filesystem calls of the migration that tests make fail.
struct FsOps {
    rename: fn(&Path, &Path) -> io::Result<()>,
    copy_file: fn(&Path, &Path) -> io::Result<()>,
}

impl FsOps {
    const REAL: Self = Self {
        rename: |from, to| fs::rename(from, to),
        copy_file: |from, to| fs::copy(from, to).map(|_| ()),
    };
}

fn migrate_with(legacy: &Paths, current: &Paths, ops: &FsOps) -> Migration {
    let mut out = Migration::default();
    for (from, to) in folder_pairs(legacy, current) {
        if fs::symlink_metadata(&from).is_err() || is_link_to(&from, &to) {
            continue;
        }
        if fs::symlink_metadata(&to).is_ok() {
            out.kept_both.push(from);
            continue;
        }
        match move_folder(&from, &to, ops) {
            Ok(None) => out.moved.push((from, to)),
            Ok(Some(leftover)) => {
                out.failed.push((
                    from.clone(),
                    format!("copied, but the old folder could not be removed: {leftover}"),
                ));
                out.moved.push((from, to));
            }
            Err(error) => out.failed.push((from, error.to_string())),
        }
    }
    out
}

/// The (old, new) folders to move: each directory of `Paths` cut back to the folder that
/// differs between the two (the part after it is the same in both), without duplicates
/// and without folders inside another one of the list.
fn folder_pairs(legacy: &Paths, current: &Paths) -> Vec<(PathBuf, PathBuf)> {
    let dirs = |p: &Paths| {
        [
            p.config_dir.clone(),
            p.data_dir.clone(),
            p.cache_dir.clone(),
            p.log_dir.clone(),
        ]
    };
    let mut pairs: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (mut from, mut to) in dirs(legacy).into_iter().zip(dirs(current)) {
        if from == to {
            continue;
        }
        while from.file_name().is_some() && from.file_name() == to.file_name() {
            match (from.parent(), to.parent()) {
                (Some(f), Some(t)) => {
                    from = f.to_path_buf();
                    to = t.to_path_buf();
                }
                _ => break,
            }
        }
        if !pairs.iter().any(|(f, _)| from.starts_with(f)) {
            pairs.retain(|(f, _)| !f.starts_with(&from));
            pairs.push((from, to));
        }
    }
    pairs
}

/// Renames `from` to `to`, or copies it and removes `from`. `Ok(Some(error))`: copied, but
/// `from` could not be removed.
fn move_folder(from: &Path, to: &Path, ops: &FsOps) -> io::Result<Option<io::Error>> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    if (ops.rename)(from, to).is_ok() {
        return Ok(None);
    }
    if let Err(error) = copy_tree(from, to, ops) {
        // A partial copy would hide the old folder from the next attempt.
        let _ = fs::remove_dir_all(to).or_else(|_| fs::remove_file(to));
        return Err(error);
    }
    let removed = if fs::symlink_metadata(from)?.is_dir() {
        fs::remove_dir_all(from)
    } else {
        fs::remove_file(from)
    };
    Ok(removed.err())
}

/// Copies the tree at `from` to `to` (which does not exist), links as links.
fn copy_tree(from: &Path, to: &Path, ops: &FsOps) -> io::Result<()> {
    let kind = fs::symlink_metadata(from)?.file_type();
    if kind.is_symlink() {
        copy_link(from, to)
    } else if kind.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()), ops)?;
        }
        Ok(())
    } else if kind.is_file() {
        (ops.copy_file)(from, to)
    } else {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("{} is neither a file nor a folder", from.display()),
        ))
    }
}

#[cfg(unix)]
fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(from)?, to)
}

#[cfg(not(unix))]
fn copy_link(from: &Path, _to: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("{} is a link", from.display()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn platform_dirs_are_named_after_the_app_and_distinct() {
        let paths = Paths::new("flaxative");
        let all = [
            &paths.config_dir,
            &paths.data_dir,
            &paths.cache_dir,
            &paths.log_dir,
        ];
        for dir in all {
            assert!(dir.is_absolute(), "{}", dir.display());
            assert!(
                dir.components().any(|part| part.as_os_str() == "flaxative"),
                "{}",
                dir.display()
            );
        }
        assert_ne!(paths.config_dir, paths.cache_dir);
        assert_ne!(paths.cache_dir, paths.log_dir);
        assert_ne!(paths.config_dir, paths.log_dir);
    }

    #[test]
    fn under_keeps_everything_below_the_root() {
        let root = Path::new("some").join("root");
        let paths = Paths::under(&root);
        for dir in [
            paths.config_dir,
            paths.data_dir,
            paths.cache_dir,
            paths.log_dir,
        ] {
            assert!(dir.starts_with(&root));
        }
    }

    #[test]
    fn paths_use_the_flaxative_folders() {
        assert_eq!(crate::APP_NAME, "flaxative");
        assert_eq!(crate::LEGACY_APP_NAME, "fluxer-native");
        let paths = Paths::new(crate::APP_NAME);
        let legacy = Paths::new(crate::LEGACY_APP_NAME);
        for (dir, old) in [
            (&paths.config_dir, &legacy.config_dir),
            (&paths.data_dir, &legacy.data_dir),
            (&paths.cache_dir, &legacy.cache_dir),
            (&paths.log_dir, &legacy.log_dir),
        ] {
            assert!(
                dir.components().any(|part| part.as_os_str() == "flaxative"),
                "{}",
                dir.display()
            );
            assert!(
                !dir.components()
                    .any(|part| part.as_os_str() == "fluxer-native"),
                "{}",
                dir.display()
            );
            assert_ne!(dir, old);
        }
    }

    /// Old and new directories laid out as on Linux: four separate app folders, the logs one
    /// level below its app folder.
    fn linux_like(root: &Path, app: &str) -> Paths {
        Paths {
            config_dir: root.join("config").join(app),
            data_dir: root.join("share").join(app),
            cache_dir: root.join("cache").join(app),
            log_dir: root.join("state").join(app).join("logs"),
        }
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, text).expect("write");
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    /// An old installation: settings, a cache database, a log, a nested data file.
    fn legacy_install(root: &Path) -> Paths {
        let old = linux_like(root, "fluxer-native");
        write(
            &old.config_dir.join("settings.toml"),
            "sidebar_width = 240\n",
        );
        write(&old.cache_dir.join("cache.sqlite3"), "db");
        write(&old.cache_dir.join("images").join("ab").join("cd"), "png");
        write(&old.log_dir.join("fluxer.2026-11-12.log"), "log");
        write(&old.data_dir.join("sounds").join("a.ogg"), "ogg");
        old
    }

    fn assert_new_install(new: &Paths) {
        assert_eq!(
            read(&new.config_dir.join("settings.toml")),
            "sidebar_width = 240\n"
        );
        assert_eq!(read(&new.cache_dir.join("cache.sqlite3")), "db");
        assert_eq!(
            read(&new.cache_dir.join("images").join("ab").join("cd")),
            "png"
        );
        assert_eq!(read(&new.log_dir.join("fluxer.2026-11-12.log")), "log");
        assert_eq!(read(&new.data_dir.join("sounds").join("a.ogg")), "ogg");
    }

    #[test]
    fn legacy_folders_are_moved_once() {
        let dir = tempfile::tempdir().expect("temp dir");
        let old = legacy_install(dir.path());
        let new = linux_like(dir.path(), "flaxative");

        let migration = migrate_legacy(&old, &new);
        assert!(migration.failed.is_empty(), "{migration:?}");
        assert!(migration.kept_both.is_empty(), "{migration:?}");
        // The app folders, not the `logs` folder below one.
        let mut moved = migration.moved.clone();
        moved.sort();
        let root = dir.path();
        let mut expected = vec![
            (
                root.join("cache/fluxer-native"),
                root.join("cache/flaxative"),
            ),
            (
                root.join("config/fluxer-native"),
                root.join("config/flaxative"),
            ),
            (
                root.join("share/fluxer-native"),
                root.join("share/flaxative"),
            ),
            (
                root.join("state/fluxer-native"),
                root.join("state/flaxative"),
            ),
        ];
        expected.sort();
        assert_eq!(moved, expected);
        assert_new_install(&new);
        for (from, to) in &expected {
            // On Linux the old config folder is a link to the new one (#446).
            if cfg!(target_os = "linux") && from.ends_with("config/fluxer-native") {
                assert!(is_link_to(from, to), "{}", from.display());
                assert_eq!(migration.linked, vec![(from.clone(), to.clone())]);
            } else {
                assert!(fs::symlink_metadata(from).is_err(), "{}", from.display());
            }
        }
    }

    /// #446: companion apps (MiraboxMixer) read `~/.config/fluxer-native/settings.toml`;
    /// after the move they still find it, through the link, and see the client's changes.
    #[cfg(target_os = "linux")]
    #[test]
    fn legacy_config_folder_becomes_a_link_to_the_new_one() {
        let dir = tempfile::tempdir().expect("temp dir");
        let old = legacy_install(dir.path());
        write(
            &old.config_dir.join("settings.toml"),
            "[status_api]\nenabled = true\n",
        );
        let new = linux_like(dir.path(), "flaxative");

        let migration = migrate_legacy(&old, &new);
        assert!(migration.unlinked.is_empty(), "{migration:?}");
        assert_eq!(
            migration.linked,
            vec![(old.config_dir.clone(), new.config_dir.clone())]
        );
        let link = fs::symlink_metadata(&old.config_dir).expect("the old config path");
        assert!(link.file_type().is_symlink());
        assert_eq!(
            fs::read_link(&old.config_dir).expect("target"),
            new.config_dir
        );
        assert!(new.config_dir.is_dir());
        assert!(
            !fs::symlink_metadata(&new.config_dir)
                .expect("new config")
                .file_type()
                .is_symlink()
        );
        // The old path reads the new file, and later writes of the client.
        assert_eq!(
            read(&old.config_dir.join("settings.toml")),
            "[status_api]\nenabled = true\n"
        );
        write(
            &new.config_dir.join("settings.toml"),
            "[status_api]\nport = 1\n",
        );
        assert_eq!(
            read(&old.config_dir.join("settings.toml")),
            "[status_api]\nport = 1\n"
        );
        // Only the config folder gets a link.
        assert!(fs::symlink_metadata(&old.cache_dir).is_err());
        // The next start leaves the link alone and has nothing to say.
        let again = migrate_legacy(&old, &new);
        assert!(again.is_empty(), "{again:?}");
        assert!(is_link_to(&old.config_dir, &new.config_dir));
    }

    #[test]
    fn folders_sharing_a_root_are_moved_once() {
        // `Paths::under` (and Windows' roaming folder) puts several directories in one.
        let dir = tempfile::tempdir().expect("temp dir");
        let old = Paths::under(&dir.path().join("fluxer-native"));
        let new = Paths::under(&dir.path().join("flaxative"));
        write(&old.config_dir.join("settings.toml"), "x");
        write(&old.log_dir.join("a.log"), "y");
        let migration = migrate_legacy(&old, &new);
        assert_eq!(
            migration.moved,
            vec![(
                dir.path().join("fluxer-native"),
                dir.path().join("flaxative")
            )]
        );
        assert_eq!(read(&new.config_dir.join("settings.toml")), "x");
        assert_eq!(read(&new.log_dir.join("a.log")), "y");
    }

    #[test]
    fn migration_is_idempotent() {
        let dir = tempfile::tempdir().expect("temp dir");
        let old = legacy_install(dir.path());
        let new = linux_like(dir.path(), "flaxative");
        let first = migrate_legacy(&old, &new);
        assert_eq!(first.moved.len(), 4);
        let second = migrate_legacy(&old, &new);
        assert!(second.is_empty(), "{second:?}");
        assert_new_install(&new);
        // Nothing at all (a fresh install) is nothing to do either.
        let fresh = tempfile::tempdir().expect("temp dir");
        assert!(
            migrate_legacy(
                &linux_like(fresh.path(), "fluxer-native"),
                &linux_like(fresh.path(), "flaxative")
            )
            .is_empty()
        );
    }

    #[test]
    fn migration_keeps_both_when_the_new_folder_exists() {
        let dir = tempfile::tempdir().expect("temp dir");
        let old = legacy_install(dir.path());
        let new = linux_like(dir.path(), "flaxative");
        write(&new.config_dir.join("settings.toml"), "new");

        let migration = migrate_legacy(&old, &new);
        assert_eq!(
            migration.kept_both,
            vec![dir.path().join("config/fluxer-native")]
        );
        assert_eq!(migration.moved.len(), 3, "{migration:?}");
        assert_eq!(read(&new.config_dir.join("settings.toml")), "new");
        assert_eq!(
            read(&old.config_dir.join("settings.toml")),
            "sidebar_width = 240\n"
        );
    }

    fn cross_device(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::CrossesDevices))
    }

    #[test]
    fn migration_copies_when_rename_fails() {
        let dir = tempfile::tempdir().expect("temp dir");
        let old = legacy_install(dir.path());
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/hostname", old.data_dir.join("outside")).expect("symlink");
        let new = linux_like(dir.path(), "flaxative");
        let ops = FsOps {
            rename: cross_device,
            ..FsOps::REAL
        };

        let migration = migrate_with(&old, &new, &ops);
        assert!(migration.failed.is_empty(), "{migration:?}");
        assert_eq!(migration.moved.len(), 4);
        assert_new_install(&new);
        for (from, _) in &migration.moved {
            assert!(!from.exists(), "{}", from.display());
        }
        // A link is copied as a link, never followed.
        #[cfg(unix)]
        {
            let link = new.data_dir.join("outside");
            assert!(fs::symlink_metadata(&link).expect("link").is_symlink());
            assert_eq!(
                fs::read_link(&link).expect("target"),
                Path::new("/etc/hostname")
            );
        }
    }

    #[test]
    fn partial_copy_never_deletes_the_legacy_tree() {
        let dir = tempfile::tempdir().expect("temp dir");
        let old = legacy_install(dir.path());
        let new = linux_like(dir.path(), "flaxative");
        let ops = FsOps {
            rename: cross_device,
            copy_file: |from, to| {
                if from.file_name().is_some_and(|name| name == "cd") {
                    Err(io::Error::other("disk full"))
                } else {
                    fs::copy(from, to).map(|_| ())
                }
            },
        };

        let migration = migrate_with(&old, &new, &ops);
        assert_eq!(migration.failed.len(), 1, "{migration:?}");
        assert_eq!(
            migration.failed[0].0,
            dir.path().join("cache/fluxer-native")
        );
        assert!(migration.failed[0].1.contains("disk full"));
        assert_eq!(migration.moved.len(), 3);
        // The old cache is whole, and no half copy hides it from the next start.
        assert_eq!(read(&old.cache_dir.join("cache.sqlite3")), "db");
        assert_eq!(
            read(&old.cache_dir.join("images").join("ab").join("cd")),
            "png"
        );
        assert!(!dir.path().join("cache/flaxative").exists());
        let retry = migrate_legacy(&old, &new);
        assert_eq!(retry.moved.len(), 1, "{retry:?}");
        assert_new_install(&new);
    }
}

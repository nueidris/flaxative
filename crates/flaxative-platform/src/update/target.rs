//! What the running app is installed as, and what it can do with a release's asset
//! (update §5.2–5.3).
//!
//! Linux: an AppImage started by the AppImage runtime (`APPIMAGE` is an existing file and the
//! binary runs from inside `APPDIR`) replaces itself when its folder is writable. Windows: a
//! Velopack install updates through Velopack. Anything else gets the manual path: a verified
//! download to the Downloads folder.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use flaxative_core::update::{BuildInfo, InstallCapability, ManualReason};
use fluxer_proto::update::{Asset, AssetKind, Manifest, ReleaseVersion};

use crate::{APP_NAME, Paths};

/// How the running app is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallTarget {
    /// Linux: the AppImage file at `path` (`$APPIMAGE`).
    AppImage { path: PathBuf },
    /// Windows: installed by the Velopack Setup.exe.
    Velopack,
    /// Nothing that can update in place (`cargo run`, an extracted image, a portable exe).
    Unsupported,
}

/// The operating system [`detect_install_as`] applies the rules of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetOs {
    Linux,
    Windows,
    /// Every other OS: no installer, manual downloads only.
    Other,
}

impl TargetOs {
    /// The OS this build runs on.
    #[must_use]
    pub const fn current() -> Self {
        if cfg!(target_os = "linux") {
            Self::Linux
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Other
        }
    }
}

/// The process environment, injectable for tests.
pub trait EnvSource {
    /// The variable `key`, if set.
    fn var_os(&self, key: &str) -> Option<OsString>;
}

/// The real environment (`std::env::var_os`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessEnv;

impl EnvSource for ProcessEnv {
    fn var_os(&self, key: &str) -> Option<OsString> {
        std::env::var_os(key)
    }
}

/// Whether the running app is a Velopack install, injectable for tests. The real one is
/// `velopack::VelopackInstallProbe` on Windows.
pub trait VelopackProbe {
    /// `true` when read-only evidence identifies this process as a Velopack install.
    fn is_installed(&self) -> bool;
}

/// A probe for systems without Velopack: never installed.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoVelopack;

impl VelopackProbe for NoVelopack {
    fn is_installed(&self) -> bool {
        false
    }
}

/// [`detect_install_as`] for the OS this build runs on.
#[must_use]
pub fn detect_install(
    env: &impl EnvSource,
    current_exe: &Path,
    probe: &dyn VelopackProbe,
) -> (InstallTarget, InstallCapability) {
    detect_install_as(TargetOs::current(), env, current_exe, probe)
}

/// How the app at `current_exe` is installed and whether it can replace itself, by the rules
/// of `os`:
///
/// - Linux: `APPIMAGE` an existing regular file and `current_exe` inside `APPDIR` →
///   [`InstallTarget::AppImage`]; [`InstallCapability::Restart`] when its folder is writable
///   (a file is created and deleted there), else `Manual(ReadOnlyLocation)`. Otherwise
///   [`InstallTarget::Unsupported`] with `Manual(NotAnAppImage)`.
/// - Windows: `probe.is_installed()` → [`InstallTarget::Velopack`] with `Restart`, else
///   `Unsupported` with `Manual(PackageFormatChanged)` (install once with the Setup.exe).
/// - Other: `Unsupported` with `Manual(Unsupported)`.
#[must_use]
pub fn detect_install_as(
    os: TargetOs,
    env: &impl EnvSource,
    current_exe: &Path,
    probe: &dyn VelopackProbe,
) -> (InstallTarget, InstallCapability) {
    match os {
        TargetOs::Linux => match appimage_path(env, current_exe) {
            Some(path) => {
                let capability = if path.parent().is_some_and(dir_is_writable) {
                    InstallCapability::Restart
                } else {
                    InstallCapability::Manual(ManualReason::ReadOnlyLocation)
                };
                (InstallTarget::AppImage { path }, capability)
            }
            None => (
                InstallTarget::Unsupported,
                InstallCapability::Manual(ManualReason::NotAnAppImage),
            ),
        },
        TargetOs::Windows => {
            if probe.is_installed() {
                (InstallTarget::Velopack, InstallCapability::Restart)
            } else {
                (
                    InstallTarget::Unsupported,
                    InstallCapability::Manual(ManualReason::PackageFormatChanged),
                )
            }
        }
        TargetOs::Other => (
            InstallTarget::Unsupported,
            InstallCapability::Manual(ManualReason::Unsupported),
        ),
    }
}

/// The folder the app at `current_exe`, installed as `target`, lives in: what the settings
/// show as its install location and open in the file manager (#614).
///
/// - [`InstallTarget::AppImage`]: the folder of the AppImage file. `current_exe` is inside
///   the image's read-only mount (`/tmp/.mount_…/usr/bin`), which disappears when the app
///   quits and is not where the user put the app.
/// - [`InstallTarget::Velopack`]: the folder of the running executable, which Velopack runs
///   from `%LocalAppData%\Flaxative\current` (the Setup.exe the user downloaded is only the
///   installer; each update replaces `current`).
/// - [`InstallTarget::Unsupported`]: the folder of the running executable.
///
/// `None` when there is no such folder (an empty or relative path without a parent).
#[must_use]
pub fn install_location(target: &InstallTarget, current_exe: &Path) -> Option<PathBuf> {
    let file = match target {
        InstallTarget::AppImage { path } => path.as_path(),
        InstallTarget::Velopack | InstallTarget::Unsupported => current_exe,
    };
    file.parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

/// `$APPIMAGE` when the AppImage runtime started the binary at `current_exe` (Linux rules;
/// `None` elsewhere): the file an update replaces.
#[must_use]
pub fn running_appimage(env: &impl EnvSource, current_exe: &Path) -> Option<PathBuf> {
    if TargetOs::current() == TargetOs::Linux {
        appimage_path(env, current_exe)
    } else {
        None
    }
}

/// `$APPIMAGE` when the AppImage runtime started this binary.
fn appimage_path(env: &impl EnvSource, current_exe: &Path) -> Option<PathBuf> {
    let image = PathBuf::from(env.var_os("APPIMAGE")?);
    let appdir = PathBuf::from(env.var_os("APPDIR")?);
    let is_file = fs::metadata(&image).is_ok_and(|meta| meta.is_file());
    (is_file && image.is_absolute() && current_exe.starts_with(&appdir)).then_some(image)
}

/// Whether a file can be created (and removed) in `dir`.
fn dir_is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".{APP_NAME}-write-probe-{}", std::process::id()));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// The name of the staging folder of `version` next to an AppImage:
/// `.<APP_NAME>-update-<version>`.
#[must_use]
pub fn staging_dir_name(version: &ReleaseVersion) -> String {
    format!(".{APP_NAME}-update-{version}")
}

/// Where a download of `version` goes: next to the AppImage (same file system, so the swap
/// is an atomic rename) for [`InstallTarget::AppImage`]; otherwise — the manual path — the
/// user's Downloads folder, else the cache folder.
#[must_use]
pub fn staging_dir(target: &InstallTarget, version: &ReleaseVersion) -> PathBuf {
    if let InstallTarget::AppImage { path } = target
        && let Some(dir) = path.parent()
    {
        return dir.join(staging_dir_name(version));
    }
    directories::UserDirs::new()
        .and_then(|dirs| dirs.download_dir().map(Path::to_path_buf))
        .unwrap_or_else(|| Paths::new(APP_NAME).cache_dir.join("updates"))
}

/// What `target` can do with `asset` of the release `manifest`, for `build`:
///
/// | asset kind | `AppImage` | `Velopack` | `Unsupported` |
/// | --- | --- | --- | --- |
/// | `appimage` | `Restart` | `PackageFormatChanged` | `NotAnAppImage` |
/// | `velopack` | `UnknownKind` | `Restart` | `PackageFormatChanged` |
/// | `exe` | `UnknownKind` | `PackageFormatChanged` | `Unsupported` |
/// | `zip` | `UnknownKind` | `PackageFormatChanged` | `Unsupported` |
/// | unknown | `UnknownKind` | `UnknownKind` | `UnknownKind` |
///
/// A release whose `minimum_version` is above the build is `Manual(BelowMinimumVersion)`
/// whatever the pair. This answers for the asset only: when [`detect_install`] already said
/// `Manual` (a read-only folder), that answer stands.
#[must_use]
pub fn capability_for(
    target: &InstallTarget,
    asset: &Asset,
    build: &BuildInfo,
    manifest: &Manifest,
) -> InstallCapability {
    use InstallCapability::{Manual, Restart};

    if let AssetKind::Unknown(_) = asset.kind {
        return Manual(ManualReason::UnknownKind);
    }
    if let (Some(minimum), Some(running)) = (manifest.minimum_version, build.version)
        && minimum > running
    {
        return Manual(ManualReason::BelowMinimumVersion);
    }
    match (target, &asset.kind) {
        (InstallTarget::AppImage { .. }, AssetKind::AppImage)
        | (InstallTarget::Velopack, AssetKind::Velopack) => Restart,
        (InstallTarget::AppImage { .. }, _) => Manual(ManualReason::UnknownKind),
        (InstallTarget::Velopack, _) | (InstallTarget::Unsupported, AssetKind::Velopack) => {
            Manual(ManualReason::PackageFormatChanged)
        }
        (InstallTarget::Unsupported, AssetKind::AppImage) => Manual(ManualReason::NotAnAppImage),
        (InstallTarget::Unsupported, _) => Manual(ManualReason::Unsupported),
    }
}

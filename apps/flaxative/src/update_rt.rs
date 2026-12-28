//! The updater runtime (Text chat 74, update §4–§5): carries out the store's
//! `Effect::Update(UpdateCommand)` and reports back with `CoreEvent::Update(UpdateEvent)`.
//!
//! - At start it tells the store what this build is and whether it can replace itself
//!   ([`UpdateEvent::Started`]): the build from `debug_info::RELEASE`, `GIT_SHA` and
//!   [`PlatformKey::current`], the capability from `flaxative_platform::update::detect_install`.
//!   Leftover staging folders of an AppImage are swept once.
//! - `Check`: the channel's manifest through [`UpdateHttp`] from the explicit environment
//!   override or devserver fake feed; with neither, the updater is disabled without a request.
//! - `Download`: on a task, through the [`Installer`] the install target calls for
//!   ([`choose_installer`]), or the manual one into Downloads; progress at most 4 times a
//!   second; `CancelDownload` stops it and its result is dropped.
//! - Each installer records a download only when it finished and was not cancelled, keyed by
//!   version. `Keep` (sent by the store once it has settled on the update to install) makes it
//!   forget every other download and frees their disk space (`sweep_except` next to the
//!   AppImage; Velopack removes its old packages itself).
//! - Downloads to the staging place and installs first take the [`UpdateLock`] in the
//!   installer's folder; when another process holds it, they answer [`UpdateError::Busy`]
//!   and the store leaves updating to that process, silently.
//! - `Apply { version, .. }`: [`Installer::prepare`] while the client still runs (a failure comes back as
//!   [`UpdateEvent::ApplyFailed`]); then the runtime shuts down as for a closed window and
//!   [`Installer::apply`] runs after it (`runtime.rs`). `--devserver`'s [`DryRunInstaller`]
//!   only logs what it would install.
//! - `RevealDownload`: shows the manual download in the file manager.
//! - `OpenInstallLocation`: opens the folder the app is installed in
//!   ([`flaxative_platform::update::install_location`], sent with `Started` for the settings).
//!
//! Nothing here logs a URL or a path; errors are the platform's plain words.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use flaxative_core::CoreEvent;
use flaxative_core::update::{
    BuildInfo, DownloadTo, DownloadedFile, InstallCapability, ManualReason, OfferedRelease,
    UpdateCommand, UpdateError, UpdateEvent,
};
use flaxative_platform::update::{
    CancelToken, DownloadError, Downloader, FEED_BASE, FeedError, InstallTarget, ProcessEnv,
    UpdateHttp, UpdateLock, appimage, detect_install, install_location, staging_dir, sweep_except,
    sweep_leftovers,
};
use fluxer_proto::update::{Channel, PlatformKey, ReleaseVersion};
use futures_util::future::BoxFuture;
use url::Url;

use crate::debug_info::{GIT_SHA, RELEASE};

/// Where the updater reports to: the runtime's event queue.
pub(crate) type Sink = Arc<dyn Fn(CoreEvent) + Send + Sync>;

/// Download progress `(received, total)` as an installer reports it.
pub type Progress = Arc<dyn Fn(u64, u64) + Send + Sync>;

/// The shortest time between two `UpdateEvent::Progress` (4 per second).
pub const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// The environment variable that points the updater at another feed (update §4.6).
pub const ENV_FEED_BASE: &str = crate::config::ENV_UPDATE_FEED_BASE;

/// The release version `--devserver` fakes for this build (the devserver's
/// `FAKE_BUILD_VERSION`).
pub const DEVSERVER_BUILD_VERSION: &str = "2026.0101.1";

/// Where the feed base came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeedSource {
    /// [`ENV_FEED_BASE`].
    Environment,
    /// The devserver's fake feed (`--devserver`).
    Devserver,
    /// No Aurora feed is configured; the loopback sentinel must never be requested.
    Unavailable,
}

/// The base URL of the channel feeds (`<base>/<channel>.json`; Velopack's
/// `releases.<channel>.json` too).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FeedBase {
    pub url: Url,
    pub source: FeedSource,
}

impl FeedBase {
    /// The devserver's feed wins (`--devserver`), then the environment's override. No
    /// inherited upstream feed is used for an Aurora default build.
    #[must_use]
    pub fn resolve(environment: Option<&Url>, devserver: Option<&Url>) -> FeedBase {
        match (devserver, environment) {
            (Some(url), _) => FeedBase {
                url: url.clone(),
                source: FeedSource::Devserver,
            },
            (None, Some(url)) => FeedBase {
                url: url.clone(),
                source: FeedSource::Environment,
            },
            (None, None) => FeedBase {
                url: Url::parse(FEED_BASE).expect("FEED_BASE is a URL"),
                source: FeedSource::Unavailable,
            },
        }
    }
}

/// What this binary is, from its baked-in variables: a release version and channel only in a
/// release build (`None` in a development build, whose updater stays off).
#[must_use]
pub fn build_info() -> BuildInfo {
    BuildInfo {
        version: RELEASE.and_then(|release| release.version.parse().ok()),
        channel: RELEASE
            .and_then(|release| parse_channel(release.channel))
            .unwrap_or(Channel::Nightly),
        commit: GIT_SHA.to_owned(),
        platform: PlatformKey::current(),
    }
}

/// The build `--devserver` pretends to be: [`DEVSERVER_BUILD_VERSION`] on `nightly`.
#[must_use]
pub fn devserver_build() -> BuildInfo {
    BuildInfo {
        version: DEVSERVER_BUILD_VERSION.parse().ok(),
        channel: Channel::Nightly,
        commit: GIT_SHA.to_owned(),
        platform: PlatformKey::current(),
    }
}

fn parse_channel(name: &str) -> Option<Channel> {
    Channel::ALL
        .into_iter()
        .find(|channel| channel.as_str() == name)
}

/// How the running app is installed and what it can do, as `--debug-info` and the runtime
/// see it.
#[must_use]
pub fn detect() -> (InstallTarget, InstallCapability) {
    let exe = std::env::current_exe().unwrap_or_default();
    manual_until_managed_update_is_safe(detect_install(
        &ProcessEnv,
        &exe,
        &flaxative_platform::update::velopack::VelopackInstallProbe,
    ))
}

/// Installed Windows copies are manual-only until a reviewed fail-closed staging/apply
/// design exists. Keep the detected target for diagnostics/install location, but do not
/// connect the SDK installer (including when an explicit feed is configured).
fn manual_until_managed_update_is_safe(
    (target, capability): (InstallTarget, InstallCapability),
) -> (InstallTarget, InstallCapability) {
    if target == InstallTarget::Velopack {
        (target, InstallCapability::Manual(ManualReason::Unsupported))
    } else {
        (target, capability)
    }
}

/// Which installer carries out downloads to the staging place and installs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallerKind {
    /// Linux: the own downloader next to the AppImage, the atomic swap, the relaunch.
    AppImage,
    /// Windows: Velopack downloads and applies.
    Velopack,
    /// Both: a verified download to the Downloads folder, for the user to install.
    Manual,
    /// `--devserver`: downloads for real into a scratch folder, installs nothing.
    DryRun,
}

/// The installer for `target` with `capability`; `devserver` always gets the dry run.
#[must_use]
pub fn choose_installer(
    target: &InstallTarget,
    capability: InstallCapability,
    devserver: bool,
) -> InstallerKind {
    if devserver {
        return InstallerKind::DryRun;
    }
    match (target, capability) {
        (InstallTarget::AppImage { .. }, InstallCapability::Restart) => InstallerKind::AppImage,
        // Even a stale Restart capability must not connect the unsafe managed installer.
        (InstallTarget::Velopack, _) => InstallerKind::Manual,
        _ => InstallerKind::Manual,
    }
}

/// What [`Installer::prepare`] decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prepared {
    /// Ready: shut down, then [`Installer::apply`].
    Exit,
    /// Nothing will be installed (`--devserver`); the client goes on and the update stays
    /// ready.
    DryRun,
}

/// Downloads a release and puts it in place. Implementations keep what they downloaded, by
/// version, and install exactly the version asked for (#744).
pub trait Installer: Send + Sync + 'static {
    fn kind(&self) -> InstallerKind;

    /// Downloads and verifies `release`'s update. `cancel` stops it; a cancelled download is
    /// never recorded, even when it finishes anyway.
    fn download(
        self: Arc<Self>,
        release: OfferedRelease,
        progress: Progress,
        cancel: CancelToken,
    ) -> BoxFuture<'static, Result<DownloadedFile, UpdateError>>;

    /// An update downloaded by an earlier run and not installed yet (Velopack keeps it); a
    /// download of that version then finishes at once.
    fn pending(self: Arc<Self>) -> BoxFuture<'static, Option<DownloadedFile>> {
        Box::pin(async { None })
    }

    /// Forgets every download but `version`'s (`None`: all) and removes their files. Called
    /// only while no download runs.
    fn keep(&self, version: Option<&ReleaseVersion>) {
        let _ = version;
    }

    /// The folder whose [`UpdateLock`] guards downloads and installs; `None`: no lock (a
    /// manual download, the devserver's dry run).
    fn lock_dir(&self) -> Option<PathBuf> {
        None
    }

    /// Checks, while the client still runs, that the downloaded update of `version` is there
    /// and can be installed.
    ///
    /// # Errors
    ///
    /// It cannot (for one, `version` was not downloaded); the store shows the error.
    fn prepare(&self, version: &ReleaseVersion, relaunch: bool) -> Result<Prepared, UpdateError>;

    /// Installs the update of `version`, exactly that one, after the clean shutdown and, with
    /// `relaunch`, starts the new version with `args`. The process exits right after.
    ///
    /// # Errors
    ///
    /// Installing failed (or `version` is not there); it is logged, the process exits anyway.
    fn apply(
        &self,
        version: &ReleaseVersion,
        relaunch: bool,
        args: &[OsString],
    ) -> Result<(), UpdateError>;
}

/// The error of an install whose download is not there.
fn missing() -> UpdateError {
    UpdateError::Apply("the downloaded update is missing".to_owned())
}

/// What a cancelled download answers (the runtime drops it).
fn cancelled() -> UpdateError {
    UpdateError::Download("cancelled".to_owned())
}

/// A download failure in the store's words: a size or SHA-256 mismatch is
/// [`UpdateError::Verify`].
fn download_error(error: &DownloadError) -> UpdateError {
    if error.is_verification() {
        UpdateError::Verify
    } else {
        UpdateError::Download(error.to_string())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Downloads `release`'s asset with `downloader` into `dir` and returns the staged file.
async fn download_to(
    downloader: &Downloader,
    release: &OfferedRelease,
    dir: &Path,
    progress: Progress,
    cancel: CancelToken,
) -> Result<PathBuf, UpdateError> {
    let mut downloader = downloader.clone();
    downloader.cancel = cancel;
    downloader
        .download(&release.asset, dir, move |received, total| {
            progress(received, total);
        })
        .await
        .map(|staged| staged.path)
        .map_err(|error| download_error(&error))
}

/// Linux in place: the own downloader into `.<app>-update-<version>` next to the AppImage,
/// the atomic swap, the relaunch.
pub struct AppImageInstaller {
    downloader: Downloader,
    path: PathBuf,
    /// Finished, not cancelled downloads, by version.
    downloads: Mutex<BTreeMap<ReleaseVersion, PathBuf>>,
}

impl AppImageInstaller {
    #[must_use]
    pub fn new(http: UpdateHttp, path: PathBuf) -> Self {
        Self {
            downloader: Downloader::new(http),
            path,
            downloads: Mutex::new(BTreeMap::new()),
        }
    }

    fn target(&self) -> InstallTarget {
        InstallTarget::AppImage {
            path: self.path.clone(),
        }
    }

    /// The downloaded file of `version`, if it is still there.
    fn file(&self, version: &ReleaseVersion) -> Option<PathBuf> {
        lock(&self.downloads)
            .get(version)
            .filter(|path| path.is_file())
            .cloned()
    }
}

impl Installer for AppImageInstaller {
    fn kind(&self) -> InstallerKind {
        InstallerKind::AppImage
    }

    fn download(
        self: Arc<Self>,
        release: OfferedRelease,
        progress: Progress,
        cancel: CancelToken,
    ) -> BoxFuture<'static, Result<DownloadedFile, UpdateError>> {
        Box::pin(async move {
            let dir = staging_dir(&self.target(), &release.version);
            let staged =
                download_to(&self.downloader, &release, &dir, progress, cancel.clone()).await?;
            if cancel.is_cancelled() {
                return Err(cancelled());
            }
            let location_display = staged.display().to_string();
            lock(&self.downloads).insert(release.version, staged);
            Ok(DownloadedFile {
                version: release.version,
                location_display,
            })
        })
    }

    fn keep(&self, version: Option<&ReleaseVersion>) {
        lock(&self.downloads).retain(|downloaded, _| Some(downloaded) == version);
        let removed = sweep_except(&self.target(), version);
        if !removed.is_empty() {
            tracing::info!(
                count = removed.len(),
                "removed update folders no longer wanted"
            );
        }
    }

    fn lock_dir(&self) -> Option<PathBuf> {
        self.path.parent().map(Path::to_path_buf)
    }

    fn prepare(&self, version: &ReleaseVersion, _relaunch: bool) -> Result<Prepared, UpdateError> {
        self.file(version)
            .map(|_| Prepared::Exit)
            .ok_or_else(missing)
    }

    fn apply(
        &self,
        version: &ReleaseVersion,
        relaunch: bool,
        args: &[OsString],
    ) -> Result<(), UpdateError> {
        let staged = self.file(version).ok_or_else(missing)?;
        let swapped = appimage::apply(&self.path, &staged)
            .map_err(|error| UpdateError::Apply(error.kind().to_string()));
        if relaunch {
            // The new image, or the old one if the swap failed: the user gets a client back.
            appimage::relaunch(&self.path, args)
                .map_err(|error| UpdateError::Apply(error.kind().to_string()))?;
        }
        swapped
    }
}

/// Both OSes: a verified download to the Downloads folder (else the cache folder), shown in
/// the file manager; it never installs.
pub struct ManualInstaller {
    downloader: Downloader,
    staged: Mutex<Option<PathBuf>>,
}

impl ManualInstaller {
    #[must_use]
    pub fn new(http: UpdateHttp) -> Self {
        Self {
            downloader: Downloader::new(http),
            staged: Mutex::new(None),
        }
    }

    /// The last finished download.
    #[must_use]
    pub fn last(&self) -> Option<PathBuf> {
        lock(&self.staged).clone()
    }
}

impl Installer for ManualInstaller {
    fn kind(&self) -> InstallerKind {
        InstallerKind::Manual
    }

    fn download(
        self: Arc<Self>,
        release: OfferedRelease,
        progress: Progress,
        cancel: CancelToken,
    ) -> BoxFuture<'static, Result<DownloadedFile, UpdateError>> {
        Box::pin(async move {
            let dir = staging_dir(&InstallTarget::Unsupported, &release.version);
            let staged =
                download_to(&self.downloader, &release, &dir, progress, cancel.clone()).await?;
            if cancel.is_cancelled() {
                return Err(cancelled());
            }
            let location_display = staged.display().to_string();
            *lock(&self.staged) = Some(staged);
            Ok(DownloadedFile {
                version: release.version,
                location_display,
            })
        })
    }

    fn prepare(&self, _version: &ReleaseVersion, _relaunch: bool) -> Result<Prepared, UpdateError> {
        Err(UpdateError::Apply(
            "this copy cannot install updates by itself".to_owned(),
        ))
    }

    fn apply(
        &self,
        _version: &ReleaseVersion,
        _relaunch: bool,
        _args: &[OsString],
    ) -> Result<(), UpdateError> {
        Err(UpdateError::Apply(
            "this copy cannot install updates by itself".to_owned(),
        ))
    }
}

/// `--devserver`: downloads and verifies for real, into a scratch folder of its own (removed
/// with it), and installs nothing: the install logs what it would do.
pub struct DryRunInstaller {
    downloader: Downloader,
    dir: PathBuf,
    /// Finished, not cancelled downloads.
    downloads: Mutex<BTreeMap<ReleaseVersion, PathBuf>>,
}

impl DryRunInstaller {
    #[must_use]
    pub fn new(http: UpdateHttp) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "flaxative-devserver-updates-{}",
            uuid::Uuid::new_v4().simple()
        ));
        Self {
            downloader: Downloader::new(http),
            dir,
            downloads: Mutex::new(BTreeMap::new()),
        }
    }
}

impl Drop for DryRunInstaller {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Installer for DryRunInstaller {
    fn kind(&self) -> InstallerKind {
        InstallerKind::DryRun
    }

    fn download(
        self: Arc<Self>,
        release: OfferedRelease,
        progress: Progress,
        cancel: CancelToken,
    ) -> BoxFuture<'static, Result<DownloadedFile, UpdateError>> {
        Box::pin(async move {
            let dir = self.dir.join(release.version.to_string());
            let staged =
                download_to(&self.downloader, &release, &dir, progress, cancel.clone()).await?;
            if cancel.is_cancelled() {
                return Err(cancelled());
            }
            let location_display = staged.display().to_string();
            lock(&self.downloads).insert(release.version, staged);
            Ok(DownloadedFile {
                version: release.version,
                location_display,
            })
        })
    }

    fn keep(&self, version: Option<&ReleaseVersion>) {
        lock(&self.downloads).retain(|downloaded, _| Some(downloaded) == version);
        remove_all_but(&self.dir, version);
    }

    fn prepare(&self, version: &ReleaseVersion, relaunch: bool) -> Result<Prepared, UpdateError> {
        if lock(&self.downloads)
            .get(version)
            .is_some_and(|path| path.is_file())
        {
            tracing::info!(
                %version,
                relaunch,
                "devserver: would install this update in place of the running build; dry run, nothing is touched"
            );
            Ok(Prepared::DryRun)
        } else {
            Err(missing())
        }
    }

    fn apply(
        &self,
        _version: &ReleaseVersion,
        _relaunch: bool,
        _args: &[OsString],
    ) -> Result<(), UpdateError> {
        Ok(())
    }
}

/// Removes the folders of `dir` named after a version, but `keep`'s.
fn remove_all_but(dir: &Path, keep: Option<&ReleaseVersion>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let other = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<ReleaseVersion>().ok())
            .is_some_and(|version| Some(&version) != keep);
        if other {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Windows: Velopack downloads into its own folder and applies after the process exits. A
/// newer package downloaded while one waits replaces it: `download_updates` deletes every
/// other `.nupkg` and `.partial` in its `packages` folder once the new package is verified and
/// in place (velopack 1.2.161 `UpdateManager::download_updates`), and keeps them when the
/// download fails. Velopack's download cannot be stopped; a cancelled one is never recorded,
/// and [`Installer::prepare`] reads again what Velopack actually holds, so an abandoned
/// download that ends later cannot make it install another version (#744): the install of a
/// version Velopack no longer holds fails instead.
#[cfg(windows)]
pub struct VelopackInstaller {
    feed_base: Url,
    /// The manager and the package to install, as last read from Velopack.
    state: Mutex<
        Option<(
            flaxative_platform::update::velopack::VelopackUpdater,
            flaxative_platform::update::velopack::PendingUpdate,
        )>,
    >,
}

#[cfg(windows)]
impl VelopackInstaller {
    #[must_use]
    pub fn new(feed_base: Url) -> Self {
        Self {
            feed_base,
            state: Mutex::new(None),
        }
    }
}

#[cfg(windows)]
impl Installer for VelopackInstaller {
    fn kind(&self) -> InstallerKind {
        InstallerKind::Velopack
    }

    fn download(
        self: Arc<Self>,
        release: OfferedRelease,
        progress: Progress,
        cancel: CancelToken,
    ) -> BoxFuture<'static, Result<DownloadedFile, UpdateError>> {
        use flaxative_platform::update::velopack::VelopackUpdater;

        Box::pin(async move {
            let this = Arc::clone(&self);
            tokio::task::spawn_blocking(move || {
                let updater = VelopackUpdater::open(&this.feed_base, release.channel)
                    .map_err(|error| UpdateError::Download(error.to_string()))?;
                let pending = updater
                    .download(
                        &release.version,
                        move |received, total| progress(received, total),
                        &cancel,
                    )
                    .map_err(|error| download_error(&error))?;
                if cancel.is_cancelled() {
                    return Err(cancelled());
                }
                *lock(&this.state) = Some((updater, pending));
                Ok(DownloadedFile {
                    version: release.version,
                    location_display: "Velopack".to_owned(),
                })
            })
            .await
            .unwrap_or_else(|_| Err(UpdateError::Download("the download stopped".to_owned())))
        })
    }

    fn pending(self: Arc<Self>) -> BoxFuture<'static, Option<DownloadedFile>> {
        use flaxative_platform::update::velopack::VelopackUpdater;

        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                // The channel only matters for checks; a pending package is the install's.
                let updater = VelopackUpdater::open(&self.feed_base, Channel::Nightly).ok()?;
                let pending = updater.pending()?;
                let version = pending.version()?;
                *lock(&self.state) = Some((updater, pending));
                Some(DownloadedFile {
                    version,
                    location_display: "Velopack".to_owned(),
                })
            })
            .await
            .ok()
            .flatten()
        })
    }

    fn lock_dir(&self) -> Option<PathBuf> {
        Some(
            flaxative_platform::Paths::new(flaxative_platform::APP_NAME)
                .cache_dir
                .join("updates"),
        )
    }

    fn prepare(&self, version: &ReleaseVersion, _relaunch: bool) -> Result<Prepared, UpdateError> {
        let updater = match lock(&self.state).as_ref() {
            Some((updater, _)) => updater.clone(),
            None => return Err(missing()),
        };
        // What Velopack holds now, not what a download said earlier. It reads the disk: off
        // the async workers (#744 m1).
        let pending = off_the_executor(|| updater.pending());
        match pending {
            Some(pending) if pending.version().as_ref() == Some(version) => {
                *lock(&self.state) = Some((updater, pending));
                Ok(Prepared::Exit)
            }
            other => {
                // #744 m2: a newer download (a withdrawn release, or one abandoned) replaced
                // the package; this install fails once and the next try downloads it again.
                tracing::info!(
                    %version,
                    holds = ?other.and_then(|pending| pending.version()).map(|held| held.to_string()),
                    "Velopack no longer holds the update to install; this install fails, the next try downloads it again"
                );
                Err(missing())
            }
        }
    }

    fn apply(
        &self,
        version: &ReleaseVersion,
        relaunch: bool,
        args: &[OsString],
    ) -> Result<(), UpdateError> {
        let state = lock(&self.state);
        let (updater, pending) = state.as_ref().ok_or_else(missing)?;
        if pending.version().as_ref() != Some(version) {
            return Err(missing());
        }
        if flaxative_platform::update::velopack::abandoned_download_running() {
            // #744 m3: should it finish before this process exits, Velopack deletes this
            // package and nothing is installed this run; the next start finds the newer one.
            tracing::info!(
                %version,
                "a newer update download stopped at quit is still running; if it finishes first, nothing is installed this time"
            );
        }
        updater
            .apply_on_exit(pending, relaunch, args)
            .map_err(|error| UpdateError::Apply(error.to_string()))
    }
}

/// Runs `work`, which blocks (disk, network), without stalling the async workers when called
/// from one: `block_in_place` on a multi-threaded runtime, else directly.
#[cfg_attr(not(windows), allow(dead_code))]
fn off_the_executor<T>(work: impl FnOnce() -> T) -> T {
    match tokio::runtime::Handle::try_current().map(|handle| handle.runtime_flavor()) {
        Ok(tokio::runtime::RuntimeFlavor::MultiThread) => tokio::task::block_in_place(work),
        _ => work(),
    }
}

/// What [`UpdateRuntime::start`] takes.
pub(crate) struct UpdateSetup {
    pub(crate) feed: FeedBase,
    pub(crate) devserver: bool,
    /// Replaces [`build_info`] / [`devserver_build`] (tests).
    pub(crate) build: Option<BuildInfo>,
    /// Replaces the chosen installer and the detected capability (tests).
    pub(crate) installer: Option<(Arc<dyn Installer>, InstallCapability)>,
}

/// The updater's part of the effect runtime.
pub(crate) struct UpdateRuntime {
    http: UpdateHttp,
    feed: FeedBase,
    installer: Arc<dyn Installer>,
    manual: Arc<ManualInstaller>,
    sink: Sink,
    /// Counts downloads; the progress and the result of an earlier one are dropped.
    generation: Arc<AtomicU64>,
    cancel: Option<CancelToken>,
    /// The folder the app is installed in (`OpenInstallLocation`).
    install_dir: Option<PathBuf>,
    /// The update lock, once taken; kept until the process ends.
    lock: Option<UpdateLock>,
}

impl UpdateRuntime {
    /// Chooses the installer and sends [`UpdateEvent::Started`] (through `sink`, so the store
    /// sees it after the startup load).
    pub(crate) fn start(setup: UpdateSetup, sink: Sink) -> Self {
        let UpdateSetup {
            feed,
            devserver,
            build,
            installer,
        } = setup;
        if feed.source == FeedSource::Environment {
            // The host and port only: no path or query of the URL is logged.
            tracing::info!(
                host = feed.url.host_str().unwrap_or(""),
                port = feed.url.port_or_known_default().unwrap_or(0),
                "the update feed is overridden by FLUXER_UPDATE_FEED_BASE"
            );
        }
        let http = UpdateHttp::new(fluxer_api::USER_AGENT);
        let build = build.unwrap_or_else(|| {
            if devserver {
                devserver_build()
            } else {
                build_info()
            }
        });
        let no_feed = feed.source == FeedSource::Unavailable
            && build.version.is_some()
            && build.platform.is_some();
        let (target, detected) = if devserver {
            (InstallTarget::Unsupported, InstallCapability::Restart)
        } else {
            detect()
        };
        let (installer, capability): (Arc<dyn Installer>, _) = match installer {
            Some(chosen) => chosen,
            // Never hand the unavailable-feed sentinel to a managed installer.
            None if feed.source == FeedSource::Unavailable => (
                Arc::new(ManualInstaller::new(http.clone())),
                detected,
            ),
            None => (
                make_installer(
                    choose_installer(&target, detected, devserver),
                    &target,
                    &http,
                    &feed.url,
                ),
                detected,
            ),
        };
        tracing::info!(
            installer = ?installer.kind(),
            ?capability,
            version = ?build.version.map(|version| version.to_string()),
            "updater ready"
        );
        let mut lock = None;
        if feed.source != FeedSource::Unavailable
            && let Some(running) = build.version
            && !devserver
            && take_lock(installer.as_ref(), &mut lock)
        {
            let removed = sweep_leftovers(&target, &running);
            if !removed.is_empty() {
                tracing::info!(count = removed.len(), "removed old update folders");
            }
        }
        let install_dir = std::env::current_exe()
            .ok()
            .and_then(|exe| install_location(&target, &exe));
        sink(CoreEvent::Update(UpdateEvent::Started {
            build,
            install: capability,
            install_location: install_dir.as_ref().map(|dir| dir.display().to_string()),
            now_ms: now_ms(),
        }));
        if no_feed {
            sink(CoreEvent::Update(UpdateEvent::FeedUnavailable));
        }
        Self {
            manual: Arc::new(ManualInstaller::new(http.clone())),
            http,
            feed,
            installer,
            sink,
            generation: Arc::new(AtomicU64::new(0)),
            cancel: None,
            install_dir,
            lock,
        }
    }

    /// Carries out `command`; `Apply` is [`UpdateRuntime::prepare`]'s, in `runtime.rs`.
    pub(crate) fn execute(&mut self, command: UpdateCommand) {
        match command {
            UpdateCommand::Check { channel } => self.check(channel),
            UpdateCommand::Download { release, to } => self.download(*release, to),
            UpdateCommand::CancelDownload => self.cancel_download(),
            UpdateCommand::Apply { .. } => {
                tracing::debug!("an install is carried out by the runtime, not here");
            }
            UpdateCommand::Keep { version } => {
                if self.feed.source != FeedSource::Unavailable {
                    self.installer.keep(version.as_ref());
                }
            }
            UpdateCommand::RevealDownload => match self.manual.last() {
                Some(path) => reveal(&path),
                None => tracing::debug!("no manual download to show"),
            },
            UpdateCommand::OpenInstallLocation => match &self.install_dir {
                Some(dir) => open_folder(dir),
                None => tracing::debug!("no install location to open"),
            },
        }
    }

    /// Stops the running download, if any; its result is dropped.
    pub(crate) fn cancel_download(&mut self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
    }

    /// The installer's check before the shutdown of an `Apply` of `version`; another process
    /// holding the update lock is [`UpdateError::Busy`].
    pub(crate) fn prepare(
        &mut self,
        version: &ReleaseVersion,
        relaunch: bool,
    ) -> Result<Prepared, UpdateError> {
        if self.feed.source == FeedSource::Unavailable {
            return Err(UpdateError::Feed("Aurora updates are not available yet".to_owned()));
        }
        if !take_lock(self.installer.as_ref(), &mut self.lock) {
            return Err(UpdateError::Busy);
        }
        self.installer.prepare(version, relaunch)
    }

    /// Releases the update lock now, before the install's relaunch starts the new process,
    /// which can then take it at once (#754).
    pub(crate) fn release_lock(&mut self) {
        if let Some(lock) = self.lock.take() {
            lock.release();
        }
    }

    /// The installer, for the install after the shutdown.
    pub(crate) fn installer(&self) -> Arc<dyn Installer> {
        Arc::clone(&self.installer)
    }

    fn check(&self, channel: Channel) {
        if self.feed.source == FeedSource::Unavailable {
            return;
        }
        let http = self.http.clone();
        let base = self.feed.url.clone();
        let sink = Arc::clone(&self.sink);
        tokio::spawn(async move {
            let result = match http.fetch_manifest(&base, channel).await {
                Ok(manifest) => Ok(Some(manifest)),
                Err(FeedError::NotPublished) => Ok(None),
                Err(error) => {
                    tracing::debug!(%channel, %error, "update check failed");
                    Err(UpdateError::Feed(error.to_string()))
                }
            };
            sink(CoreEvent::Update(UpdateEvent::Checked {
                channel,
                result,
                now_ms: now_ms(),
            }));
        });
    }

    fn download(&mut self, release: OfferedRelease, to: DownloadTo) {
        if self.feed.source == FeedSource::Unavailable {
            (self.sink)(CoreEvent::Update(UpdateEvent::Downloaded(Err(UpdateError::Feed(
                "Aurora updates are not available yet".to_owned(),
            )))));
            return;
        }
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
        if to == DownloadTo::Staging && !take_lock(self.installer.as_ref(), &mut self.lock) {
            self.generation.fetch_add(1, Ordering::SeqCst);
            (self.sink)(CoreEvent::Update(UpdateEvent::Downloaded(Err(
                UpdateError::Busy,
            ))));
            return;
        }
        let cancel = CancelToken::new();
        self.cancel = Some(cancel.clone());
        let generation = Arc::clone(&self.generation);
        let mine = generation.fetch_add(1, Ordering::SeqCst) + 1;
        let installer: Arc<dyn Installer> = match to {
            DownloadTo::Staging => Arc::clone(&self.installer),
            DownloadTo::Downloads => Arc::clone(&self.manual) as Arc<dyn Installer>,
        };
        let progress = throttled(Arc::clone(&self.sink), Arc::clone(&generation), mine);
        let sink = Arc::clone(&self.sink);
        tokio::spawn(async move {
            let version = release.version;
            let pending = if to == DownloadTo::Staging {
                Arc::clone(&installer)
                    .pending()
                    .await
                    .filter(|file| file.version == version)
            } else {
                None
            };
            let result = match pending {
                Some(file) => {
                    tracing::info!(%version, "the update was downloaded by an earlier run");
                    Ok(file)
                }
                None => installer.download(release, progress, cancel).await,
            };
            if generation.load(Ordering::SeqCst) != mine {
                tracing::debug!(%version, "dropping the end of a cancelled download");
                return;
            }
            if let Err(error) = &result {
                tracing::info!(%version, ?error, "update download failed");
            }
            sink(CoreEvent::Update(UpdateEvent::Downloaded(result)));
        });
    }
}

impl Drop for UpdateRuntime {
    /// A download still running when the runtime goes stops, so it cannot keep the process
    /// alive (#744 W1).
    fn drop(&mut self) {
        self.cancel_download();
    }
}

/// Takes the update lock of `installer` into `held` unless it is held already; `false` when
/// another process holds it (#744). An installer without a lock folder needs none; a lock
/// file that cannot be made (a read-only folder, where nothing can be installed either) does
/// not stop anything.
fn take_lock(installer: &dyn Installer, held: &mut Option<UpdateLock>) -> bool {
    if held.is_some() {
        return true;
    }
    let Some(dir) = installer.lock_dir() else {
        return true;
    };
    match UpdateLock::try_acquire(&dir) {
        Ok(Some(lock)) => {
            *held = Some(lock);
            true
        }
        Ok(None) => {
            tracing::info!("another copy of the app is updating; leaving it to it");
            false
        }
        Err(error) => {
            tracing::warn!(kind = %error.kind(), "cannot make the update lock");
            true
        }
    }
}

/// Builds the installer of `kind`.
fn make_installer(
    kind: InstallerKind,
    target: &InstallTarget,
    http: &UpdateHttp,
    feed_base: &Url,
) -> Arc<dyn Installer> {
    let _ = feed_base;
    match (kind, target) {
        (InstallerKind::DryRun, _) => Arc::new(DryRunInstaller::new(http.clone())),
        (InstallerKind::AppImage, InstallTarget::AppImage { path }) => {
            Arc::new(AppImageInstaller::new(http.clone(), path.clone()))
        }
        #[cfg(windows)]
        (InstallerKind::Velopack, _) => Arc::new(VelopackInstaller::new(feed_base.clone())),
        _ => Arc::new(ManualInstaller::new(http.clone())),
    }
}

/// Progress for the store at most every [`PROGRESS_EVERY`], and always the last report;
/// nothing once the download is superseded.
fn throttled(sink: Sink, generation: Arc<AtomicU64>, mine: u64) -> Progress {
    let last: Mutex<Option<Instant>> = Mutex::new(None);
    Arc::new(move |received, total| {
        if generation.load(Ordering::SeqCst) != mine {
            return;
        }
        {
            let mut last = lock(&last);
            let due = last.is_none_or(|at| at.elapsed() >= PROGRESS_EVERY);
            if !due && received < total {
                return;
            }
            *last = Some(Instant::now());
        }
        sink(CoreEvent::Update(UpdateEvent::Progress { received, total }));
    })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Shows `path` in the file manager (its folder on Linux), detached; the opener is reaped
/// off the async threads (#656).
fn reveal(path: &Path) {
    let command = if cfg!(windows) {
        let mut command = std::process::Command::new("explorer");
        let mut arg = OsString::from("/select,");
        arg.push(path.as_os_str());
        command.arg(arg);
        command
    } else if cfg!(target_os = "macos") {
        let mut command = std::process::Command::new("open");
        command.arg("-R").arg(path);
        command
    } else {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(path.parent().unwrap_or(path));
        command
    };
    spawn_reaped(command);
}

/// Opens the folder `dir` in the file manager, detached; the opener is reaped off the async
/// threads.
fn open_folder(dir: &Path) {
    spawn_reaped(folder_opener(dir));
}

/// Starts a file manager opener without its standard streams and waits for it on a thread
/// of its own, so it never lingers as a zombie until the app exits. The thread's handle
/// gives its exit status; `None` when it could not be started.
fn spawn_reaped(
    mut command: std::process::Command,
) -> Option<std::thread::JoinHandle<Option<std::process::ExitStatus>>> {
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    match command.spawn() {
        Ok(mut child) => Some(std::thread::spawn(move || child.wait().ok())),
        Err(error) => {
            tracing::warn!(kind = %error.kind(), "cannot open the file manager");
            None
        }
    }
}

/// The command that opens the folder `dir` in the system's file manager: `explorer <dir>`
/// on Windows, `open <dir>` on macOS, `xdg-open <dir>` elsewhere. The path is one argument
/// of a program started directly, never text for a shell.
fn folder_opener(dir: &Path) -> std::process::Command {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut command = std::process::Command::new(program);
    command.arg(dir);
    command
}

/// The capability in words, for `--debug-info`.
#[must_use]
pub fn capability_words(capability: InstallCapability) -> String {
    let reason = |reason| match reason {
        ManualReason::ReadOnlyLocation => "the AppImage's folder is read-only",
        ManualReason::NotAnAppImage => "not started from an AppImage",
        ManualReason::PackageFormatChanged => "not installed by the installer",
        ManualReason::BelowMinimumVersion => "this build is below the minimum version",
        ManualReason::UnknownKind => "the update is of an unknown kind",
        ManualReason::Unsupported => "nothing installs in place on this system",
    };
    match capability {
        InstallCapability::Restart => "restart in place".to_owned(),
        InstallCapability::Manual(why) => format!("manual ({})", reason(why)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct InstallerCalls {
        pending: std::sync::atomic::AtomicUsize,
        download: std::sync::atomic::AtomicUsize,
        prepare: std::sync::atomic::AtomicUsize,
        apply: std::sync::atomic::AtomicUsize,
    }

    impl Installer for InstallerCalls {
        fn kind(&self) -> InstallerKind {
            InstallerKind::Manual
        }

        fn download(
            self: Arc<Self>,
            _release: OfferedRelease,
            _progress: Progress,
            _cancel: CancelToken,
        ) -> BoxFuture<'static, Result<DownloadedFile, UpdateError>> {
            Box::pin(async move {
                self.download.fetch_add(1, Ordering::SeqCst);
                Err(UpdateError::Download("unexpected call".to_owned()))
            })
        }

        fn pending(self: Arc<Self>) -> BoxFuture<'static, Option<DownloadedFile>> {
            Box::pin(async move {
                self.pending.fetch_add(1, Ordering::SeqCst);
                None
            })
        }

        fn prepare(
            &self,
            _version: &ReleaseVersion,
            _relaunch: bool,
        ) -> Result<Prepared, UpdateError> {
            self.prepare.fetch_add(1, Ordering::SeqCst);
            Err(UpdateError::Apply("unexpected call".to_owned()))
        }

        fn apply(
            &self,
            _version: &ReleaseVersion,
            _relaunch: bool,
            _args: &[OsString],
        ) -> Result<(), UpdateError> {
            self.apply.fetch_add(1, Ordering::SeqCst);
            Err(UpdateError::Apply("unexpected call".to_owned()))
        }
    }

    #[cfg(unix)]
    #[test]
    fn openers_are_reaped() {
        // "Show in folder" and "Open folder" wait for their opener (#656): its exit status
        // is collected, so no zombie is left.
        let waiter = spawn_reaped(std::process::Command::new("true")).expect("started");
        let status = waiter.join().expect("the reaper").expect("an exit status");
        assert!(status.success());
        assert!(spawn_reaped(std::process::Command::new("/nonexistent/opener")).is_none());
    }

    #[test]
    fn detected_velo_install_stays_manual_until_safe_apply_is_reviewed() {
        let (target, capability) = manual_until_managed_update_is_safe((
            InstallTarget::Velopack,
            InstallCapability::Restart,
        ));
        assert_eq!(target, InstallTarget::Velopack);
        assert_eq!(
            capability,
            InstallCapability::Manual(ManualReason::Unsupported)
        );
        assert_eq!(
            choose_installer(&target, capability, false),
            InstallerKind::Manual
        );
        assert_eq!(
            choose_installer(&target, InstallCapability::Restart, false),
            InstallerKind::Manual
        );
        assert_eq!(
            choose_installer(&target, capability, true),
            InstallerKind::DryRun
        );
        let appimage = InstallTarget::AppImage {
            path: PathBuf::from("fixture.AppImage"),
        };
        assert_eq!(
            manual_until_managed_update_is_safe((appimage.clone(), InstallCapability::Restart)),
            (appimage.clone(), InstallCapability::Restart)
        );
        // Mirror the devserver-gated integration chooser matrix without starting a server.
        for (target, capability, devserver, expected) in [
            (
                &appimage,
                InstallCapability::Restart,
                false,
                InstallerKind::AppImage,
            ),
            (
                &appimage,
                InstallCapability::Manual(ManualReason::ReadOnlyLocation),
                false,
                InstallerKind::Manual,
            ),
            (
                &InstallTarget::Velopack,
                InstallCapability::Restart,
                false,
                InstallerKind::Manual,
            ),
            (
                &InstallTarget::Unsupported,
                InstallCapability::Manual(ManualReason::NotAnAppImage),
                false,
                InstallerKind::Manual,
            ),
            (
                &InstallTarget::Unsupported,
                InstallCapability::Manual(ManualReason::PackageFormatChanged),
                false,
                InstallerKind::Manual,
            ),
            (
                &appimage,
                InstallCapability::Restart,
                true,
                InstallerKind::DryRun,
            ),
            (
                &InstallTarget::Unsupported,
                InstallCapability::Manual(ManualReason::NotAnAppImage),
                true,
                InstallerKind::DryRun,
            ),
        ] {
            assert_eq!(choose_installer(target, capability, devserver), expected);
        }
    }

    #[test]
    fn debug_info_update_section_uses_isolated_paths() {
        // Exercise the real update diagnostic collector, not the full CLI report, which
        // resolves real Windows user directories and also probes camera/GPU hardware.
        let dir = tempfile::tempdir().expect("temporary diagnostic data root");
        let paths = flaxative_platform::Paths::under(dir.path());
        let info = crate::debug_info::UpdatesInfo::collect(&paths);
        assert_eq!(info.target, InstallTarget::Unsupported);
        assert!(info.install_root.is_none());
        assert!(matches!(info.capability, InstallCapability::Manual(_)));
        let text = info.render();
        assert!(text.contains("update channel: "));
        assert!(text.contains("install: Unsupported"));
        assert!(text.contains("update capability: manual"));
        assert!(!paths.config_dir.exists());
        assert!(!paths.data_dir.exists());
    }

    #[test]
    fn no_feed_default_is_unavailable_and_explicit_feeds_win() {
        let base = FeedBase::resolve(None, None);
        assert_eq!(base.url.as_str(), FEED_BASE);
        assert_eq!(base.source, FeedSource::Unavailable);
        let devserver = Url::parse("http://127.0.0.1:1/_update/feed").expect("url");
        let env = Url::parse("http://127.0.0.1:2/feed").expect("url");
        assert_eq!(
            FeedBase::resolve(Some(&env), Some(&devserver)),
            FeedBase {
                url: devserver,
                source: FeedSource::Devserver
            }
        );
        assert_eq!(
            FeedBase::resolve(Some(&env), None).source,
            FeedSource::Environment
        );
    }

    #[test]
    fn unavailable_feed_never_checks_downloads_or_prepares_an_installer() {
        use fluxer_proto::update::{Asset, AssetKind};

        // A missing guard reaches tokio::spawn synchronously and deterministically
        // panics here, before any queued request or mock installer could be overlooked.
        assert!(tokio::runtime::Handle::try_current().is_err());
        let server = std::net::TcpListener::bind("127.0.0.1:0").expect("loopback listener");
        server.set_nonblocking(true).expect("nonblocking listener");
        let url = Url::parse(&format!(
            "http://{}/feed",
            server.local_addr().expect("address")
        ))
        .expect("feed url");
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink: Sink = {
            let events = Arc::clone(&events);
            Arc::new(move |event| lock(&events).push(event))
        };
        let installer = Arc::new(InstallerCalls::default());
        let build = BuildInfo {
            version: Some("2026.1113.412".parse().expect("version")),
            channel: Channel::Nightly,
            commit: "0123456789ab".to_owned(),
            platform: Some(PlatformKey::LinuxX86_64),
        };
        let mut runtime = UpdateRuntime::start(
            UpdateSetup {
                feed: FeedBase {
                    url,
                    source: FeedSource::Unavailable,
                },
                devserver: true,
                build: Some(build),
                installer: Some((
                    Arc::clone(&installer) as Arc<dyn Installer>,
                    InstallCapability::Restart,
                )),
            },
            sink,
        );

        runtime.execute(UpdateCommand::Check { channel: Channel::Nightly });
        let release = OfferedRelease {
            version: "2026.1113.413".parse().expect("version"),
            channel: Channel::Nightly,
            commit: "abcdef012345".to_owned(),
            notes_url: None,
            asset: Asset {
                name: "Flaxative.AppImage".to_owned(),
                url: Url::parse("http://127.0.0.1:1/asset").expect("asset url"),
                sha256: [0; 32],
                size: 1,
                kind: AssetKind::AppImage,
                velopack: None,
            },
        };
        runtime.execute(UpdateCommand::Download {
            release: Box::new(release.clone()),
            to: DownloadTo::Staging,
        });
        assert!(matches!(
            runtime.prepare(&release.version, true),
            Err(UpdateError::Feed(_))
        ));

        assert_eq!(installer.pending.load(Ordering::SeqCst), 0);
        assert_eq!(installer.download.load(Ordering::SeqCst), 0);
        assert_eq!(installer.prepare.load(Ordering::SeqCst), 0);
        assert_eq!(installer.apply.load(Ordering::SeqCst), 0);
        assert!(matches!(
            server.accept(),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock
        ));
        let events = lock(&events);
        assert!(events.iter().any(|event| matches!(
            event,
            CoreEvent::Update(UpdateEvent::FeedUnavailable)
        )));
        assert!(!events.iter().any(|event| matches!(
            event,
            CoreEvent::Update(UpdateEvent::Checked { .. })
        )));
        assert!(events.iter().any(|event| matches!(
            event,
            CoreEvent::Update(UpdateEvent::Downloaded(Err(UpdateError::Feed(_))))
        )));
    }

    #[test]
    fn a_development_build_has_no_release_version() {
        let build = build_info();
        assert_eq!(build.version.is_some(), RELEASE.is_some());
        assert_eq!(build.commit, GIT_SHA);
        assert_eq!(build.platform, PlatformKey::current());
        assert_eq!(
            devserver_build().version,
            Some(DEVSERVER_BUILD_VERSION.parse().expect("version"))
        );
    }

    #[test]
    fn progress_is_throttled_but_the_end_always_arrives() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink: Sink = {
            let seen = Arc::clone(&seen);
            Arc::new(move |event| lock(&seen).push(event))
        };
        let generation = Arc::new(AtomicU64::new(1));
        let progress = throttled(sink, Arc::clone(&generation), 1);
        for received in 0..100 {
            progress(received, 100);
        }
        progress(100, 100);
        assert_eq!(lock(&seen).len(), 2, "the first and the last");
        generation.store(2, Ordering::SeqCst);
        progress(100, 100);
        assert_eq!(
            lock(&seen).len(),
            2,
            "a superseded download reports nothing"
        );
    }

    #[test]
    fn the_install_folder_is_one_argument_of_the_file_manager() {
        let dir = Path::new("/home/ada/My Apps; rm -rf ~");
        let command = folder_opener(dir);
        let program = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        assert_eq!(command.get_program(), program);
        let args: Vec<&std::ffi::OsStr> = command.get_args().collect();
        assert_eq!(args, [dir.as_os_str()]);
    }

    #[test]
    fn blocking_work_runs_off_the_executor_on_any_runtime() {
        assert_eq!(off_the_executor(|| 1), 1, "outside a runtime");
        let multi = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .build()
            .expect("runtime");
        assert_eq!(
            multi
                .block_on(async { tokio::spawn(async { off_the_executor(|| 2) }).await })
                .expect("task"),
            2
        );
        let single = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        assert_eq!(single.block_on(async { off_the_executor(|| 3) }), 3);
    }

    #[test]
    fn verification_failures_are_verify_errors() {
        assert_eq!(
            download_error(&DownloadError::Sha256Mismatch),
            UpdateError::Verify
        );
        assert_eq!(
            download_error(&DownloadError::SizeMismatch),
            UpdateError::Verify
        );
        assert!(matches!(
            download_error(&DownloadError::Network),
            UpdateError::Download(_)
        ));
    }
}

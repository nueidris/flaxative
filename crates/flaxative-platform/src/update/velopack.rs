//! Windows in-place updates through Velopack (update §5.3, decision 3).
//!
//! The Setup.exe of Text chat 63 installs the app per user under `%LocalAppData%\<packId>`;
//! from then on Velopack's own feed (`releases.<channel>.json` on the `update-feed` release,
//! [`FEED_BASE`](super::FEED_BASE)) brings updates, which Velopack downloads into its
//! `packages` folder and checks against that feed's size and hash. The feed scripts publish
//! that file only when it matches the manifest, and [`check_agrees`] refuses an offer whose
//! version is not the manifest's.
//!
//! The pure parts (options, version agreement, progress) build and are tested on every OS; the
//! parts that call the `velopack` crate exist on Windows only.

use fluxer_proto::update::{Channel, ReleaseVersion};

use super::download::DownloadError;
use super::target::VelopackProbe;

/// Velopack's `MaximumDeltasBeforeFallback`: its own default. The release job packs no deltas
/// today (`--delta None`); when it starts to, the client takes them without a change.
pub const MAX_DELTAS: i32 = 10;

/// The options the updater gives Velopack's `UpdateManager` (`velopack::UpdateOptions` on
/// Windows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VelopackOptions {
    /// `ExplicitChannel`: the channel selected in the settings, never the one the package was
    /// built with (every build is packed as `nightly`).
    pub explicit_channel: String,
    /// `AllowVersionDowngrade`: never; switching to an older stable offers nothing.
    pub allow_downgrade: bool,
    /// `MaximumDeltasBeforeFallback`.
    pub max_deltas: i32,
}

/// The options for following `channel`.
#[must_use]
pub fn update_options(channel: Channel) -> VelopackOptions {
    VelopackOptions {
        explicit_channel: channel.as_str().to_owned(),
        allow_downgrade: false,
        max_deltas: MAX_DELTAS,
    }
}

/// Checks that Velopack's offer (`TargetFullRelease.Version`) is the manifest's version in
/// Velopack's form ([`ReleaseVersion::velopack_version`]: `2026.105.412` for `2026.0105.412`).
///
/// # Errors
///
/// [`DownloadError::FeedsDisagree`] for any other string: the two feed files are swapped by
/// one script, so this only spans a few seconds and the next check retries.
pub fn check_agrees(offered: &str, expected: &ReleaseVersion) -> Result<(), DownloadError> {
    if offered == expected.velopack_version() {
        Ok(())
    } else {
        Err(DownloadError::FeedsDisagree)
    }
}

/// Velopack's progress (a percentage, 0–100, in steps of 5) as `(received, total)` bytes of a
/// package of `total` bytes, for `UpdateEvent::Progress`. The percentage is clamped to 0–100;
/// with an unknown size (`0`) the result is the percentage out of 100.
#[must_use]
pub fn progress_to_bytes(percent: i16, total: u64) -> (u64, u64) {
    let percent = u64::from(percent.clamp(0, 100).unsigned_abs());
    if total == 0 {
        return (percent, 100);
    }
    // `total` is at most `MAX_ASSET_SIZE` (1 GiB) in practice; widen anyway.
    let received = u128::from(total) * u128::from(percent) / 100;
    (u64::try_from(received).unwrap_or(total), total)
}

/// Why Velopack could not be opened or could not start applying. Plain words: no path, no
/// URL.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApplyError {
    /// The app is not a Velopack install (a portable exe, a `cargo run` binary).
    #[error("this copy was not installed by the installer")]
    NotInstalled,
    /// The downloaded package is gone from Velopack's folder.
    #[error("the downloaded update is missing")]
    PackageMissing,
    /// Velopack's updater could not be started.
    #[error("the updater could not be started: {0}")]
    Failed(String),
    /// Not on Windows.
    #[error("updates through the installer exist on Windows only")]
    Unsupported,
}

/// Whether the running app has the expected Velopack installation identity (Windows only).
/// Do not instantiate the SDK locator: its constructor can create or copy updater files.
#[derive(Debug, Clone, Default)]
pub struct VelopackInstallProbe;

impl VelopackProbe for VelopackInstallProbe {
    fn is_installed(&self) -> bool {
        #[cfg(windows)]
        {
            imp::is_installed()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }
}

/// Acknowledge only the pinned Velopack fast-callback protocol. No app callbacks are
/// registered. The SDK exits 0 for these requests before opening its locator (1.2.161
/// `app.rs::call_fast_hook`); preserve that existing inert contract, not an update operation.
/// Ordinary startup, diagnostics, first run and restart never enter SDK startup while
/// managed updating is disabled: even auto_apply=false still enumerates and deletes packages.
/// Return true on Windows for an acknowledged callback so main exits without starting UI.
#[must_use]
pub fn startup_hook(args: &[String]) -> bool {
    cfg!(windows) && fast_callback(args)
}

fn fast_callback(args: &[String]) -> bool {
    args.len() >= 2
        && matches!(
            args[0].to_ascii_lowercase().as_str(),
            "--veloapp-install"
                | "--veloapp-updated"
                | "--veloapp-obsolete"
                | "--veloapp-uninstall"
        )
}

#[cfg(windows)]
pub use imp::{PendingUpdate, VelopackUpdater, abandoned_download_running};

#[cfg(windows)]
mod imp {
    use std::ffi::OsString;
    use std::os::windows::fs::MetadataExt;
    use std::path::Path;
    use std::sync::{Mutex, PoisonError, mpsc};
    use std::time::Duration;

    use fluxer_proto::update::{Channel, ReleaseVersion};
    use url::Url;
    use velopack::sources::HttpSource;
    use velopack::{UpdateCheck, UpdateManager, UpdateOptions, VelopackAsset};

    use super::{ApplyError, VelopackOptions, check_agrees, progress_to_bytes, update_options};
    use crate::update::download::{CancelToken, DownloadError};

    /// The package id the installer is packed with (`xtask package`; a test there compares them).
    #[cfg(not(feature = "preview"))]
    pub(super) const PACK_ID: &str = "AuroraFluxer";
    #[cfg(feature = "preview")]
    pub(super) const PACK_ID: &str = "AuroraFluxerPreview";

    /// How often a running download looks at its cancel token.
    const POLL: Duration = Duration::from_millis(100);

    /// The end of a Velopack download abandoned by a cancellation (disconnected when its
    /// thread ends).
    static IN_FLIGHT: Mutex<Option<mpsc::Receiver<()>>> = Mutex::new(None);

    fn in_flight() -> std::sync::MutexGuard<'static, Option<mpsc::Receiver<()>>> {
        IN_FLIGHT.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A download abandoned by a cancellation is still running: if it finishes, Velopack
    /// deletes every other package, the waiting one included.
    #[must_use]
    pub fn abandoned_download_running() -> bool {
        in_flight()
            .as_ref()
            .is_some_and(|finished| matches!(finished.try_recv(), Err(mpsc::TryRecvError::Empty)))
    }

    impl From<&VelopackOptions> for UpdateOptions {
        fn from(options: &VelopackOptions) -> Self {
            UpdateOptions {
                AllowVersionDowngrade: options.allow_downgrade,
                ExplicitChannel: Some(options.explicit_channel.clone()),
                MaximumDeltasBeforeFallback: options.max_deltas,
            }
        }
    }

    pub(super) fn is_installed() -> bool {
        std::env::current_exe().is_ok_and(|exe| readonly_installed_at(&exe))
    }

    // FILE_ATTRIBUTE_REPARSE_POINT includes junctions as well as symbolic links.
    pub(super) const fn has_reparse_point(attributes: u32) -> bool {
        attributes & 0x400 != 0
    }

    fn plain_metadata(path: &Path) -> Option<std::fs::Metadata> {
        let metadata = std::fs::symlink_metadata(path).ok()?;
        (!has_reparse_point(metadata.file_attributes())).then_some(metadata)
    }

    /// Read-only evidence of the exact packaged current directory, not permission to use
    /// the updater. No ancestor search, packages enumeration or SDK locator construction.
    pub(super) fn readonly_installed_at(exe: &Path) -> bool {
        let (Some(current), Some(exe_name)) =
            (exe.parent(), exe.file_name().and_then(|s| s.to_str()))
        else {
            return false;
        };
        let Some(root) = current.parent() else {
            return false;
        };
        if !current
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("current"))
            || !plain_metadata(root).is_some_and(|m| m.is_dir())
            || !plain_metadata(current).is_some_and(|m| m.is_dir())
            || !plain_metadata(exe).is_some_and(|m| m.is_file())
            || !plain_metadata(&root.join("Update.exe")).is_some_and(|m| m.is_file())
        {
            return false;
        }
        let manifest_path = current.join("sq.version");
        if !plain_metadata(&manifest_path).is_some_and(|m| m.is_file() && m.len() <= 1024 * 1024) {
            return false;
        }
        // This method reads/parses only this one manifest, unlike constructing a locator.
        // Require this build's pack ID and also the packaged AUMID.
        let config = velopack::locator::VelopackLocatorConfig {
            ManifestPath: manifest_path,
            ..Default::default()
        };
        config.load_manifest().is_ok_and(|manifest| {
            manifest.id.eq_ignore_ascii_case(PACK_ID)
                && manifest.main_exe.eq_ignore_ascii_case(exe_name)
                && manifest.shortcut_aumid == crate::WINDOWS_APP_USER_MODEL_ID
        })
    }

    /// A downloaded package that waits to be applied.
    #[derive(Debug, Clone)]
    pub struct PendingUpdate {
        asset: VelopackAsset,
    }

    impl PendingUpdate {
        /// The version Velopack gives it, mapped back to a release version.
        #[must_use]
        pub fn version(&self) -> Option<ReleaseVersion> {
            ReleaseVersion::from_velopack_version(&self.asset.Version)
        }
    }

    /// Velopack's `UpdateManager` for the selected channel. Every call blocks (network and
    /// disk): run it on a blocking task.
    #[derive(Clone)]
    pub struct VelopackUpdater {
        manager: UpdateManager,
    }

    impl std::fmt::Debug for VelopackUpdater {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("VelopackUpdater").finish_non_exhaustive()
        }
    }

    impl VelopackUpdater {
        /// The manager reading `<feed_base>/releases.<channel>.json`. `HttpSource` is built
        /// without options: the crate offers only a timeout for the whole request (which would
        /// cut a large download short) and headers, and none is wanted (no auth).
        ///
        /// # Errors
        ///
        /// [`ApplyError::NotInstalled`] when the app is not a Velopack install.
        pub fn open(feed_base: &Url, channel: Channel) -> Result<Self, ApplyError> {
            let options = UpdateOptions::from(&update_options(channel));
            UpdateManager::new(HttpSource::new(feed_base.as_str()), Some(options), None)
                .map(|manager| Self { manager })
                .map_err(|error| match error {
                    velopack::Error::NotInstalled(_) => ApplyError::NotInstalled,
                    other => ApplyError::Failed(describe(&other)),
                })
        }

        /// Checks Velopack's feed, refuses an offer that is not `expected`, and downloads the
        /// package, reporting progress as bytes of the package. Velopack's download cannot be
        /// stopped: a cancellation returns [`DownloadError::Cancelled`] at once and drops
        /// whatever Velopack ends with, so a cancelled download never becomes the update to
        /// install (#744). Velopack holds its packages lock until it ends, so the next download
        /// first waits for an abandoned one (`IN_FLIGHT`); the process exiting is never held
        /// up by it.
        ///
        /// # Errors
        ///
        /// [`DownloadError::FeedsDisagree`] when Velopack offers nothing or another version;
        /// [`DownloadError::Cancelled`]; the rest as for the own downloader.
        pub fn download(
            &self,
            expected: &ReleaseVersion,
            progress: impl Fn(u64, u64) + Send,
            cancel: &CancelToken,
        ) -> Result<PendingUpdate, DownloadError> {
            // A download abandoned by a cancellation still holds Velopack's lock: wait for it,
            // but give up as soon as this one is cancelled too (Velopack's own HTTP requests
            // have no time limit, so that wait could be endless; #744 W1).
            let abandoned = in_flight().take();
            if let Some(abandoned) = abandoned {
                loop {
                    match abandoned.recv_timeout(POLL) {
                        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if cancel.is_cancelled() {
                                *in_flight() = Some(abandoned);
                                return Err(DownloadError::Cancelled);
                            }
                        }
                    }
                }
            }
            let info = match self.manager.check_for_updates().map_err(download_error)? {
                UpdateCheck::UpdateAvailable(info) => info,
                UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty => {
                    return Err(DownloadError::FeedsDisagree);
                }
            };
            check_agrees(&info.TargetFullRelease.Version, expected)?;
            let total = info.TargetFullRelease.Size;
            let asset = info.TargetFullRelease.clone();

            let (percent_tx, percent_rx) = mpsc::channel::<i16>();
            let (done_tx, done_rx) = mpsc::channel();
            // Disconnected once the thread has ended.
            let (finished_tx, finished_rx) = mpsc::channel::<()>();
            let manager = self.manager.clone();
            std::thread::Builder::new()
                .name("velopack-download".into())
                .spawn(move || {
                    let _ = done_tx.send(manager.download_updates(&info, Some(percent_tx)));
                    drop(finished_tx);
                })
                .map_err(DownloadError::from)?;
            loop {
                if cancel.is_cancelled() {
                    // Velopack keeps going; the next download waits for its end.
                    *in_flight() = Some(finished_rx);
                    return Err(DownloadError::Cancelled);
                }
                while let Ok(percent) = percent_rx.try_recv() {
                    let (received, total) = progress_to_bytes(percent, total);
                    progress(received, total);
                }
                match done_rx.recv_timeout(POLL) {
                    Ok(result) => {
                        result.map_err(download_error)?;
                        progress(total, total);
                        return Ok(PendingUpdate { asset });
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(DownloadError::Io("the download stopped".into()));
                    }
                }
            }
        }

        /// A package downloaded earlier and not applied yet (install on quit was off, or the
        /// apply gave up), newer than the running version.
        #[must_use]
        pub fn pending(&self) -> Option<PendingUpdate> {
            self.manager
                .get_update_pending_restart()
                .map(|asset| PendingUpdate { asset })
        }

        /// Starts Velopack's updater, which waits for this process to exit (up to 60 s),
        /// applies `pending` silently and, with `relaunch`, starts the app again with `args`.
        /// The caller exits right after.
        ///
        /// # Errors
        ///
        /// The package is gone, or the updater could not be started.
        pub fn apply_on_exit(
            &self,
            pending: &PendingUpdate,
            relaunch: bool,
            args: &[OsString],
        ) -> Result<(), ApplyError> {
            self.manager
                .wait_exit_then_apply_updates(&pending.asset, true, relaunch, args)
                .map_err(|error| match error {
                    velopack::Error::FileNotFound(_) => ApplyError::PackageMissing,
                    velopack::Error::NotInstalled(_) => ApplyError::NotInstalled,
                    other => ApplyError::Failed(describe(&other)),
                })
        }
    }

    /// Velopack's error as a [`DownloadError`], without its paths and URLs.
    fn download_error(error: velopack::Error) -> DownloadError {
        match error {
            velopack::Error::Network(_) => DownloadError::Network,
            velopack::Error::ChecksumInvalid(..) => DownloadError::Sha256Mismatch,
            velopack::Error::SizeInvalid(..) => DownloadError::SizeMismatch,
            velopack::Error::Io(error) => DownloadError::from(error),
            other => DownloadError::Io(describe(&other)),
        }
    }

    /// A word for each kind of Velopack error; their own messages carry paths and URLs.
    fn describe(error: &velopack::Error) -> String {
        match error {
            velopack::Error::FileNotFound(_) => "a file is missing",
            velopack::Error::Io(_) => "a file could not be read or written",
            velopack::Error::ChecksumInvalid(..) => "a checksum did not match",
            velopack::Error::SizeInvalid(..) => "a size did not match",
            velopack::Error::Zip(_) => "a package could not be unpacked",
            velopack::Error::Network(_) => "the update server could not be reached",
            velopack::Error::Json(_) => "the update feed could not be read",
            velopack::Error::Semver(_) => "a version could not be read",
            velopack::Error::InvalidPackage(_) => "the update package is invalid",
            velopack::Error::NotInstalled(_) => "this copy is not installed",
            velopack::Error::NotSupported(_) => "this is not supported",
            velopack::Error::Win32(_) => "Windows refused",
            velopack::Error::Other(_) => "something went wrong",
        }
        .to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> ReleaseVersion {
        text.parse().expect("version")
    }

    #[test]
    fn options_use_the_selected_channel_and_never_downgrade() {
        for channel in Channel::ALL {
            let options = update_options(channel);
            assert_eq!(options.explicit_channel, channel.as_str());
            assert!(!options.allow_downgrade);
            // Velopack treats 0 as "its default" and a negative number as "no deltas".
            assert!(options.max_deltas > 0);
        }
        assert_eq!(update_options(Channel::Stable).explicit_channel, "stable");
    }

    #[test]
    fn offered_version_must_equal_the_manifest_version() {
        let expected = version("2026.0105.412");
        assert_eq!(check_agrees("2026.105.412", &expected), Ok(()));
        // The padded form is not SemVer and not what Velopack writes.
        assert_eq!(
            check_agrees("2026.0105.412", &expected),
            Err(DownloadError::FeedsDisagree)
        );
        for other in [
            "2026.105.411",
            "2026.105.413",
            "2026.1105.412",
            "",
            "garbage",
        ] {
            assert_eq!(
                check_agrees(other, &expected),
                Err(DownloadError::FeedsDisagree),
                "{other}"
            );
        }
        assert_eq!(
            check_agrees("2026.1113.412", &version("2026.1113.412")),
            Ok(())
        );
    }

    #[test]
    fn progress_percent_maps_and_clamps() {
        assert_eq!(progress_to_bytes(0, 1000), (0, 1000));
        assert_eq!(progress_to_bytes(35, 1000), (350, 1000));
        assert_eq!(progress_to_bytes(100, 1000), (1000, 1000));
        assert_eq!(progress_to_bytes(150, 1000), (1000, 1000));
        assert_eq!(progress_to_bytes(-5, 1000), (0, 1000));
        assert_eq!(progress_to_bytes(i16::MIN, 1000), (0, 1000));
        assert_eq!(progress_to_bytes(50, 0), (50, 100));
        let big = 1_u64 << 30;
        assert_eq!(progress_to_bytes(50, big), (big / 2, big));
    }

    #[test]
    fn velopack_crate_version_matches_vpk_version() {
        // Runs on every OS: both are files in the repository.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let lock = std::fs::read_to_string(root.join("Cargo.lock")).expect("Cargo.lock");
        let locked = lock
            .split("[[package]]")
            .find(|package| package.contains("\nname = \"velopack\"\n"))
            .and_then(|package| {
                package
                    .lines()
                    .find_map(|line| line.strip_prefix("version = \""))
                    .and_then(|rest| rest.strip_suffix('"'))
            })
            .expect("velopack is in Cargo.lock");
        let xtask = std::fs::read_to_string(root.join("xtask/src/package/velopack.rs"))
            .expect("xtask velopack module");
        let vpk = xtask
            .lines()
            .find_map(|line| line.strip_prefix("pub const VPK_VERSION: &str = \""))
            .and_then(|rest| rest.strip_suffix("\";"))
            .expect("VPK_VERSION");
        assert_eq!(locked, vpk);
    }

    #[test]
    fn startup_acknowledges_only_pinned_fast_callback_protocol() {
        // The SDK exits 0 even without a registered callback or parsable version; the
        // app itself performs no install/update. VELOPACK_DEBUG cannot bypass our guard.
        for flag in [
            "--veloapp-install",
            "--VELOAPP-UPDATED",
            "--veloapp-obsolete",
            "--veloapp-uninstall",
        ] {
            for value in ["2026.1227.1", "not-a-version"] {
                let args = vec![flag.to_owned(), value.to_owned()];
                assert!(fast_callback(&args));
                assert_eq!(startup_hook(&args), cfg!(windows));
            }
            assert!(!fast_callback(&[flag.to_owned()]));
        }
        for args in [
            vec![],
            vec!["--debug-info".to_owned()],
            vec!["--help".to_owned()],
            vec!["--veloapp-unknown".to_owned(), "1.0.0".to_owned()],
            vec!["--version".to_owned(), "--veloapp-install".to_owned()],
        ] {
            assert!(!startup_hook(&args));
            assert!(!fast_callback(&args));
        }
    }

    #[cfg(windows)]
    fn installed_fixture(
        root: &std::path::Path,
        id: &str,
        main_exe: &str,
        aumid: &str,
    ) -> std::path::PathBuf {
        let current = root.join("current");
        std::fs::create_dir_all(&current).expect("fixture current");
        let exe = current.join("flaxative.exe");
        std::fs::write(&exe, b"fixture exe").unwrap();
        std::fs::write(root.join("Update.exe"), b"fixture updater").unwrap();
        std::fs::write(current.join("sq.version"), format!(
            "<package><metadata><id>{id}</id><version>2026.1227.1</version><title>Fixture</title><authors>Fixture</authors><description>Fixture</description><mainExe>{main_exe}</mainExe><shortcutAumid>{aumid}</shortcutAumid></metadata></package>"
        )).unwrap();
        exe
    }

    #[cfg(windows)]
    #[test]
    fn disabled_managed_detection_leaves_missing_and_foreign_packages_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let exe = installed_fixture(
            root,
            imp::PACK_ID,
            "flaxative.exe",
            crate::WINDOWS_APP_USER_MODEL_ID,
        );
        assert!(!startup_hook(&[]));
        assert!(!startup_hook(&["--debug-info".to_owned()]));
        assert!(imp::readonly_installed_at(&exe));
        assert!(!root.join("packages").exists());
        assert!(!root.join(".velopack_dir_test").exists());
        let packages = root.join("packages");
        std::fs::create_dir(&packages).unwrap();
        let unrelated = packages.join("Foreign-1.0.0-full.nupkg");
        std::fs::write(&unrelated, b"foreign package sentinel").unwrap();
        std::fs::write(root.join(".velopack_dir_test"), b"probe sentinel").unwrap();
        assert!(imp::readonly_installed_at(&exe));
        assert_eq!(
            std::fs::read(&unrelated).unwrap(),
            b"foreign package sentinel"
        );
        assert_eq!(
            std::fs::read(root.join(".velopack_dir_test")).unwrap(),
            b"probe sentinel"
        );
        assert_eq!(std::fs::read_dir(&packages).unwrap().count(), 1);
        for (bad_id, bad_exe, bad_aumid) in [
            ("Foreign", "flaxative.exe", crate::WINDOWS_APP_USER_MODEL_ID),
            (imp::PACK_ID, "other.exe", crate::WINDOWS_APP_USER_MODEL_ID),
            (imp::PACK_ID, "flaxative.exe", "foreign.AUMID"),
        ] {
            let foreign = installed_fixture(root, bad_id, bad_exe, bad_aumid);
            assert!(!imp::readonly_installed_at(&foreign));
            assert_eq!(
                std::fs::read(&unrelated).unwrap(),
                b"foreign package sentinel"
            );
        }
        std::fs::remove_file(root.join("current").join("sq.version")).unwrap();
        assert!(!imp::readonly_installed_at(&exe));
        let loose = root.join("loose.exe");
        std::fs::write(&loose, b"fixture").unwrap();
        assert!(!imp::readonly_installed_at(&loose));
    }

    #[cfg(windows)]
    #[test]
    fn read_only_install_probe_rejects_reparse_metadata() {
        assert!(imp::has_reparse_point(0x400));
        assert!(imp::has_reparse_point(0x410));
        assert!(!imp::has_reparse_point(0x20));
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("real");
        let exe = installed_fixture(
            &root,
            imp::PACK_ID,
            "flaxative.exe",
            crate::WINDOWS_APP_USER_MODEL_ID,
        );
        assert!(imp::readonly_installed_at(&exe));
        let alias = dir.path().join("alias");
        match std::os::windows::fs::symlink_dir(&root, &alias) {
            Ok(()) => assert!(!imp::readonly_installed_at(
                &alias.join("current").join("flaxative.exe")
            )),
            Err(error)
                if error.raw_os_error() == Some(1314)
                    || error.kind() == std::io::ErrorKind::PermissionDenied => {}
            Err(error) => panic!("fixture symlink failed: {error}"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn not_installed_exe_probe_is_false() {
        // The test binary was not installed by a Setup.exe.
        assert!(!VelopackInstallProbe.is_installed());
        assert!(matches!(
            VelopackUpdater::open(
                &url::Url::parse(crate::update::FEED_BASE).expect("url"),
                Channel::Nightly
            ),
            Err(ApplyError::NotInstalled | ApplyError::Failed(_))
        ));
    }
}

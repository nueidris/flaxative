//! The updater runtime (Text chat 74, update §4–§7) against the devserver's fake update feed:
//! checks, background downloads with the real downloader, verification, the dry-run install
//! of `--devserver`, install on quit and the button's install with a fake installer. Nothing
//! here needs a display, the network beyond the loopback interface, or touches the binary.

#![cfg(feature = "devserver")]

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use flaxative::update_rt::{
    FeedBase, FeedSource, Installer, InstallerKind, Prepared, Progress, choose_installer,
    devserver_build,
};
use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::update::{
    BuildInfo, DisabledReason, DownloadedFile, InstallCapability, ManualReason, OfferedRelease,
    UpdateAction, UpdateError, UpdateEvent, UpdatePhase, UpdateStatus,
};
use flaxative_core::{App, CoreEvent, UserAction, selectors};
use flaxative_platform::Paths;
use flaxative_platform::update::{CancelToken, InstallTarget};
use flaxative_voice::FakeRoom;
use fluxer_devserver::{
    DevServer, FAKE_BUILD_VERSION, NEWER_VERSION, NEWEST_VERSION, UpdateFeed, UpdateScenario,
};
use fluxer_proto::update::{Channel, PlatformKey, ReleaseVersion};
use futures_util::future::BoxFuture;
use tokio::sync::mpsc;

const STEP: Duration = Duration::from_secs(30);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn version(text: &str) -> ReleaseVersion {
    text.parse().expect("version")
}

/// Everything logged by any test of this binary at `info` (`debug` for the app), the
/// devserver's own lines left out.
fn logs() -> Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::clone(&buffer);
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::new(
                "info,flaxative=debug,flaxative_platform=debug,fluxer_devserver=off",
            ))
            .with_ansi(false)
            .with_writer(move || LogWriter(Arc::clone(&writer)))
            .finish();
        let _ = tracing::subscriber::set_global_default(subscriber);
        buffer
    })
    .clone()
}

struct LogWriter(Arc<Mutex<Vec<u8>>>);

impl Write for LogWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("log buffer").extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn logged() -> String {
    String::from_utf8_lossy(&logs().lock().expect("log buffer")).into_owned()
}

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    applied: mpsc::Receiver<CoreEvent>,
    handle: Handle,
    _dir: tempfile::TempDir,
}

impl Rig {
    fn start(config: Config, runtime: impl FnOnce(Runtime) -> Runtime) -> Rig {
        logs();
        let dir = tempfile::tempdir().expect("temp dir");
        // A fake room and virtual devices: no WebRTC runtime, no sound system.
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let backend = VoiceBackend::paced_null(room, host, audio);
        let (events, applied, handle) = runtime(
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(backend),
        )
        .start();
        Rig {
            events,
            applied,
            handle,
            _dir: dir,
        }
    }

    fn devserver(runtime: impl FnOnce(Runtime) -> Runtime) -> Rig {
        Rig::start(
            Config {
                devserver: Some("basic".to_owned()),
                ..Config::default()
            },
            runtime,
        )
    }

    /// The devserver's update feed, once the runtime has started it.
    async fn feed(&self) -> UpdateFeed {
        tokio::time::timeout(STEP, async {
            loop {
                if let Some(feed) = self.handle.update_feed() {
                    return feed;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the devserver starts")
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    async fn applied(&mut self, what: &str, matches: impl Fn(&CoreEvent) -> bool) -> CoreEvent {
        tokio::time::timeout(STEP, async {
            loop {
                let event = self.applied.recv().await.expect("the runtime is running");
                if matches(&event) {
                    return event;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
    }

    async fn send(&self, event: CoreEvent) {
        self.events
            .send(event)
            .await
            .expect("the runtime is running");
    }

    async fn act(&self, action: UpdateAction) {
        self.send(CoreEvent::User(UserAction::Update(action))).await;
    }

    /// Waits for `UpdateEvent::Started` to have been reduced.
    async fn started(&self) -> AppSnapshot {
        self.wait_for("the updater to start", |app| {
            app.machine.update.build().is_some()
        })
        .await
    }

    /// Fires the scheduled check now instead of in two hours.
    async fn fire_check(&self) {
        let app = self.handle.snapshots().borrow().clone();
        let timer = app.machine.update.next_check.expect("a check is scheduled");
        self.send(CoreEvent::Timer(timer)).await;
    }

    /// Waits for `version` to be downloaded, verified and ready.
    async fn ready_with(&self, wanted: &str) -> AppSnapshot {
        self.wait_for(&format!("{wanted} ready"), |app| {
            matches!(&app.machine.update.status, UpdateStatus::Ready { release, .. }
                if release.version == version(wanted))
        })
        .await
    }

    /// A manual check, then the newer release downloaded and verified.
    async fn ready(&self) -> AppSnapshot {
        self.started().await;
        self.act(UpdateAction::CheckNow).await;
        self.wait_for("a verified update", |app| {
            matches!(&app.machine.update.status, UpdateStatus::Ready { release, .. }
                if release.version == version(NEWER_VERSION))
        })
        .await
    }
}

/// What the fake installer was asked.
#[derive(Debug, Default)]
struct Calls {
    downloads: AtomicUsize,
    prepared: Mutex<Vec<bool>>,
    applied: Mutex<Vec<bool>>,
    /// The versions downloaded (finished, not cancelled) and not dropped by a `Keep`.
    downloaded: Mutex<BTreeSet<ReleaseVersion>>,
    /// The version each install put in place.
    installed: Mutex<Vec<ReleaseVersion>>,
    /// Every `Keep`.
    kept: Mutex<Vec<Option<ReleaseVersion>>>,
}

/// An installer that downloads nothing and installs nothing; it records the calls. It keeps
/// the contract of the real ones (#744): downloads by version, a cancelled one never recorded
/// even when it ends anyway, an install of exactly the version asked for or an error.
struct FakeInstaller {
    calls: Arc<Calls>,
    prepare_fails: bool,
    pending: Option<ReleaseVersion>,
    /// Downloads of this version wait for `go` (or end, unrecorded, once cancelled).
    held: Option<ReleaseVersion>,
    go: Arc<tokio::sync::Notify>,
    /// The folder of its update lock.
    lock_dir: Option<PathBuf>,
}

impl FakeInstaller {
    fn new() -> (Arc<FakeInstaller>, Arc<Calls>) {
        Self::with(false, None)
    }

    fn with(
        prepare_fails: bool,
        pending: Option<ReleaseVersion>,
    ) -> (Arc<FakeInstaller>, Arc<Calls>) {
        let fake = Self::plain();
        let calls = Arc::clone(&fake.calls);
        (
            Arc::new(FakeInstaller {
                prepare_fails,
                pending,
                ..fake
            }),
            calls,
        )
    }

    fn plain() -> FakeInstaller {
        FakeInstaller {
            calls: Arc::new(Calls::default()),
            prepare_fails: false,
            pending: None,
            held: None,
            go: Arc::new(tokio::sync::Notify::new()),
            lock_dir: None,
        }
    }

    fn has(&self, version: &ReleaseVersion) -> bool {
        self.calls
            .downloaded
            .lock()
            .expect("calls")
            .contains(version)
    }
}

impl Installer for FakeInstaller {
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
            self.calls.downloads.fetch_add(1, Ordering::SeqCst);
            if self.held == Some(release.version) {
                let cancelled = async {
                    while !cancel.is_cancelled() {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                };
                tokio::select! {
                    () = self.go.notified() => {}
                    () = cancelled => {
                        // Ends anyway a little later, as Velopack's download does.
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
            progress(release.asset.size, release.asset.size);
            if cancel.is_cancelled() {
                return Err(UpdateError::Download("cancelled".to_owned()));
            }
            self.calls
                .downloaded
                .lock()
                .expect("calls")
                .insert(release.version);
            Ok(DownloadedFile {
                version: release.version,
                location_display: "fake".to_owned(),
            })
        })
    }

    fn pending(self: Arc<Self>) -> BoxFuture<'static, Option<DownloadedFile>> {
        Box::pin(async move {
            let version = self.pending?;
            self.calls.downloaded.lock().expect("calls").insert(version);
            Some(DownloadedFile {
                version,
                location_display: "fake pending".to_owned(),
            })
        })
    }

    fn keep(&self, version: Option<&ReleaseVersion>) {
        self.calls
            .kept
            .lock()
            .expect("calls")
            .push(version.copied());
        self.calls
            .downloaded
            .lock()
            .expect("calls")
            .retain(|downloaded| Some(downloaded) == version);
    }

    fn lock_dir(&self) -> Option<PathBuf> {
        self.lock_dir.clone()
    }

    fn prepare(&self, version: &ReleaseVersion, relaunch: bool) -> Result<Prepared, UpdateError> {
        self.calls.prepared.lock().expect("calls").push(relaunch);
        if self.prepare_fails {
            Err(UpdateError::Apply("the fake installer refuses".to_owned()))
        } else if !self.has(version) {
            Err(UpdateError::Apply(
                "the downloaded update is missing".to_owned(),
            ))
        } else {
            Ok(Prepared::Exit)
        }
    }

    fn apply(
        &self,
        version: &ReleaseVersion,
        relaunch: bool,
        _args: &[OsString],
    ) -> Result<(), UpdateError> {
        self.calls.applied.lock().expect("calls").push(relaunch);
        if !self.has(version) {
            return Err(UpdateError::Apply(
                "the downloaded update is missing".to_owned(),
            ));
        }
        self.calls.installed.lock().expect("calls").push(*version);
        Ok(())
    }
}

fn with_fake(installer: Arc<FakeInstaller>) -> impl FnOnce(Runtime) -> Runtime {
    move |runtime| runtime.with_installer(installer, InstallCapability::Restart)
}

#[tokio::test(flavor = "multi_thread")]
async fn devserver_update_flows_from_check_to_ready() {
    let mut rig = Rig::devserver(|runtime| runtime);
    let started = rig.started().await;
    assert_eq!(started.machine.update.build(), Some(&devserver_build()));
    // #614: the settings show where the app is installed: here, the test binary's folder
    // (`--devserver` is never an AppImage or a Velopack install).
    let exe = std::env::current_exe().expect("the test binary");
    assert_eq!(
        started.machine.update.install_location(),
        Some(
            exe.parent()
                .expect("a folder")
                .display()
                .to_string()
                .as_str()
        )
    );
    assert!(matches!(
        started.machine.update.status,
        UpdateStatus::Idle { .. }
    ));
    assert!(
        started.machine.update.next_check.is_some(),
        "the first check is scheduled"
    );

    let ready = rig.ready().await;
    // A background download: no button while it ran, the button once it is verified.
    let button = selectors::update_button(&ready).expect("the update button");
    assert!(button.enabled);
    let paths: Vec<String> = rig
        .feed()
        .await
        .requests()
        .into_iter()
        .map(|r| r.path)
        .collect();
    assert!(
        paths.contains(&"/_update/feed/nightly.json".to_owned()),
        "{paths:?}"
    );
    assert!(
        paths
            .iter()
            .any(|path| path.starts_with("/_update/assets/")),
        "{paths:?}"
    );

    // #740: a second version is published while the first waits. The periodic check goes on,
    // downloads it in the background (the button stays meanwhile) and it replaces the first.
    rig.feed().await.set_scenario(UpdateScenario::Newest);
    rig.fire_check().await;
    let replaced = rig.ready_with(NEWEST_VERSION).await;
    assert_eq!(
        replaced
            .machine
            .update
            .staged()
            .map(|release| release.version),
        Some(version(NEWEST_VERSION))
    );
    assert!(selectors::update_button(&replaced).is_some());
    let newest_asset = format!("/_update/assets/Flaxative-{NEWEST_VERSION}-");
    assert!(
        rig.feed()
            .await
            .requests()
            .iter()
            .any(|request| request.path.starts_with(&newest_asset)),
        "the newest release was downloaded"
    );
    // Back to the older feed (a feed moved back): the newest stays. (The events seen so far,
    // up to the check that found the newest, are skipped first.)
    rig.applied("the check that found the newest", |event| {
        matches!(
            event,
            CoreEvent::Update(UpdateEvent::Checked { result: Ok(Some(manifest)), .. })
                if manifest.version == version(NEWEST_VERSION)
        )
    })
    .await;
    rig.feed().await.set_scenario(UpdateScenario::Newer);
    rig.fire_check().await;
    rig.applied("the check of the older feed", |event| {
        matches!(
            event,
            CoreEvent::Update(UpdateEvent::Checked { result: Ok(Some(manifest)), .. })
                if manifest.version == version(NEWER_VERSION)
        )
    })
    .await;
    let after = rig.ready_with(NEWEST_VERSION).await;
    assert_eq!(
        after.machine.update.staged().map(|release| release.version),
        Some(version(NEWEST_VERSION))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn apply_installs_a_version_published_after_the_ready_one() {
    // #740: A is ready; B is published; the click checks again and installs B.
    let (installer, calls) = FakeInstaller::new();
    let rig = Rig::devserver(with_fake(installer));
    rig.ready().await;
    rig.feed().await.set_scenario(UpdateScenario::Newest);
    rig.act(UpdateAction::ButtonClicked).await;
    let mut snapshots = rig.handle.snapshots();
    tokio::time::timeout(STEP, async { while snapshots.changed().await.is_ok() {} })
        .await
        .expect("the runtime stops for the update");
    assert!(rig.handle.stopped_for_update());
    assert_eq!(*calls.applied.lock().expect("calls"), vec![true]);
    assert_eq!(
        *calls.installed.lock().expect("calls"),
        vec![version(NEWEST_VERSION)]
    );
    // B was settled on before A was dropped.
    assert_eq!(
        calls.kept.lock().expect("calls").last(),
        Some(&Some(version(NEWEST_VERSION)))
    );
}

/// The nightly feed requests seen so far.
fn feed_checks(feed: &UpdateFeed) -> usize {
    feed.requests()
        .iter()
        .filter(|request| request.path == "/_update/feed/nightly.json")
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn quit_with_a_newer_release_published_installs_the_ready_one_at_once() {
    // #744 B3: quitting fetches nothing and downloads nothing; the next run gets B.
    let (installer, calls) = FakeInstaller::new();
    let rig = Rig::devserver(with_fake(installer));
    rig.ready().await;
    let feed = rig.feed().await;
    feed.set_scenario(UpdateScenario::Newest);
    let checks = feed_checks(&feed);
    let downloads = calls.downloads.load(Ordering::SeqCst);
    let began = std::time::Instant::now();
    rig.handle.shutdown().await;
    // Well under the 30 s quit limit, generous for a loaded or parallel CI runner.
    assert!(
        began.elapsed() < Duration::from_secs(20),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(*calls.applied.lock().expect("calls"), vec![false]);
    assert_eq!(
        *calls.installed.lock().expect("calls"),
        vec![version(NEWER_VERSION)]
    );
    assert_eq!(feed_checks(&feed), checks, "no check at quit");
    assert_eq!(
        calls.downloads.load(Ordering::SeqCst),
        downloads,
        "no download at quit"
    );
}

/// A ready with `fake`, then B published, found and held mid-download.
async fn downloading_newest(
    fake: FakeInstaller,
    limit: Option<Duration>,
) -> (Rig, Arc<Calls>, Arc<tokio::sync::Notify>) {
    let calls = Arc::clone(&fake.calls);
    let go = Arc::clone(&fake.go);
    let installer = Arc::new(FakeInstaller {
        held: Some(version(NEWEST_VERSION)),
        ..fake
    });
    let rig = Rig::devserver(|runtime| {
        let runtime = with_fake(installer)(runtime);
        match limit {
            Some(limit) => runtime.with_quit_install_limit(limit),
            None => runtime,
        }
    });
    rig.ready().await;
    rig.feed().await.set_scenario(UpdateScenario::Newest);
    rig.fire_check().await;
    rig.wait_for("the newest downloading", |app| {
        matches!(&app.machine.update.status, UpdateStatus::Downloading { release, .. }
            if release.version == version(NEWEST_VERSION))
    })
    .await;
    (rig, calls, go)
}

#[tokio::test(flavor = "multi_thread")]
async fn quit_waits_for_a_running_newer_download_and_installs_it() {
    let (rig, calls, go) = downloading_newest(FakeInstaller::plain(), None).await;
    let release = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        go.notify_one();
    });
    rig.handle.shutdown().await;
    release.await.expect("released");
    assert_eq!(
        *calls.installed.lock().expect("calls"),
        vec![version(NEWEST_VERSION)]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn quit_installs_the_ready_version_when_the_newer_one_does_not_come_in_time() {
    // #744 B3: the wait is bounded (here 500 ms instead of 30 s); the cancelled download,
    // ending anyway, is not what gets installed.
    let (rig, calls, _go) =
        downloading_newest(FakeInstaller::plain(), Some(Duration::from_millis(500))).await;
    let began = std::time::Instant::now();
    rig.handle.shutdown().await;
    // Well under the 30 s quit limit, generous for a loaded or parallel CI runner.
    assert!(
        began.elapsed() < Duration::from_secs(20),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(*calls.applied.lock().expect("calls"), vec![false]);
    assert_eq!(
        *calls.installed.lock().expect("calls"),
        vec![version(NEWER_VERSION)]
    );
    assert_eq!(
        flaxative::runtime::QUIT_INSTALL_LIMIT,
        Duration::from_secs(30)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn insisting_on_quitting_ends_the_wait_at_once() {
    // #744 B3: a second Ctrl-C or SIGTERM does what this does.
    let (rig, calls, _go) = downloading_newest(FakeInstaller::plain(), None).await;
    let interrupter = rig.handle.quit_interrupter();
    let insist = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        interrupter.interrupt();
    });
    let began = std::time::Instant::now();
    rig.handle.shutdown().await;
    insist.await.expect("insisted");
    // Well under the 30 s quit limit, generous for a loaded or parallel CI runner.
    assert!(
        began.elapsed() < Duration::from_secs(20),
        "not the 30 s limit: {:?}",
        began.elapsed()
    );
    assert_eq!(
        *calls.installed.lock().expect("calls"),
        vec![version(NEWER_VERSION)]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_release_withdrawn_while_it_downloads_is_never_installed() {
    // #744 B2: B downloads; the feed goes back to A; B finishes anyway.
    let (mut rig, calls, go) = downloading_newest(FakeInstaller::plain(), None).await;
    let checked = |wanted: &'static str| {
        move |event: &CoreEvent| {
            matches!(
                event,
                CoreEvent::Update(UpdateEvent::Checked { result: Ok(Some(manifest)), .. })
                    if manifest.version == version(wanted)
            )
        }
    };
    // Skip the events up to the check that found B.
    rig.applied("the check that found B", checked(NEWEST_VERSION))
        .await;
    rig.feed().await.set_scenario(UpdateScenario::Newer);
    rig.fire_check().await;
    rig.applied("the check of the older feed", checked(NEWER_VERSION))
        .await;
    go.notify_one();
    let app = rig
        .wait_for("back to A", |app| {
            matches!(&app.machine.update.status, UpdateStatus::Ready { release, .. }
                if release.version == version(NEWER_VERSION))
                && app.machine.update.staged().map(|staged| staged.version)
                    == Some(version(NEWER_VERSION))
                && !app.machine.update.waiting_to_install()
        })
        .await;
    assert!(selectors::update_button(&app).is_some());
    tokio::time::sleep(Duration::from_millis(200)).await;
    rig.handle.shutdown().await;
    assert_eq!(
        *calls.installed.lock().expect("calls"),
        vec![version(NEWER_VERSION)]
    );
    assert_eq!(
        calls.kept.lock().expect("calls").last(),
        Some(&Some(version(NEWER_VERSION))),
        "B was dropped"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_runtime_on_the_same_staging_folder_leaves_updating_to_the_first() {
    // #744 B3: two processes, one update lock. The second downloads and installs nothing and
    // shows nothing.
    let staging = tempfile::tempdir().expect("temp dir");
    let first = Arc::new(FakeInstaller {
        lock_dir: Some(staging.path().to_path_buf()),
        ..FakeInstaller::plain()
    });
    let first_calls = Arc::clone(&first.calls);
    let second = Arc::new(FakeInstaller {
        lock_dir: Some(staging.path().to_path_buf()),
        ..FakeInstaller::plain()
    });
    let second_calls = Arc::clone(&second.calls);
    let one = Rig::devserver(with_fake(first));
    one.ready().await;
    let two = Rig::devserver(with_fake(second));
    two.started().await;
    two.act(UpdateAction::CheckNow).await;
    let app = two
        .wait_for("the second copy to give up quietly", |app| {
            matches!(app.machine.update.status, UpdateStatus::Idle { .. })
        })
        .await;
    assert!(selectors::update_button(&app).is_none());
    assert!(!app.machine.update.error_open);
    assert_eq!(second_calls.downloads.load(Ordering::SeqCst), 0);
    two.handle.shutdown().await;
    assert!(second_calls.applied.lock().expect("calls").is_empty());
    one.handle.shutdown().await;
    assert_eq!(
        *first_calls.installed.lock().expect("calls"),
        vec![version(NEWER_VERSION)]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_download_finishing_late_is_never_installed() {
    // #744 B1/B2 with the real downloader: the download is cancelled after its last byte
    // (while it hashes); it is not recorded, and an install of it fails.
    use flaxative::update_rt::DryRunInstaller;
    use flaxative_platform::update::UpdateHttp;

    let rig = Rig::devserver(|runtime| runtime);
    let feed = rig.feed().await;
    let http = UpdateHttp::new("Flaxative/test");
    let manifest = http
        .fetch_manifest(&feed.feed_base(), Channel::Nightly)
        .await
        .expect("the devserver's manifest");
    let platform = PlatformKey::current().unwrap_or(PlatformKey::LinuxX86_64);
    let release = OfferedRelease {
        version: manifest.version,
        channel: Channel::Nightly,
        commit: manifest.commit.clone(),
        notes_url: None,
        asset: manifest.asset_for(&platform).expect("an asset").clone(),
    };
    let installer = Arc::new(DryRunInstaller::new(http));
    let cancel = CancelToken::new();
    let progress: Progress = {
        let cancel = cancel.clone();
        Arc::new(move |received, total| {
            if received == total {
                cancel.cancel();
            }
        })
    };
    let result = Arc::clone(&installer)
        .download(release.clone(), progress, cancel)
        .await;
    assert!(result.is_err(), "{result:?}");
    assert!(installer.prepare(&release.version, true).is_err());

    // Downloaded for real, it installs; another version (only this one is there) does not.
    let done = Arc::clone(&installer)
        .download(release.clone(), Arc::new(|_, _| {}), CancelToken::new())
        .await
        .expect("downloaded");
    assert_eq!(done.version, release.version);
    assert_eq!(
        installer.prepare(&release.version, true),
        Ok(Prepared::DryRun)
    );
    let other = version(NEWEST_VERSION);
    assert!(
        installer.prepare(&other, true).is_err(),
        "never another version"
    );
    installer.keep(None);
    assert!(
        installer.prepare(&release.version, true).is_err(),
        "dropped by Keep"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn dry_run_apply_does_not_touch_the_binary() {
    let exe = std::env::current_exe().expect("the test binary");
    let before = std::fs::metadata(&exe).expect("metadata");
    let mut rig = Rig::devserver(|runtime| runtime);
    rig.ready().await;

    rig.act(UpdateAction::ButtonClicked).await;
    rig.applied("the click", |event| {
        matches!(
            event,
            CoreEvent::User(UserAction::Update(UpdateAction::ButtonClicked))
        )
    })
    .await;
    // The dry run logs what it would install and leaves the update ready.
    let after = rig
        .wait_for("the dry run to finish", |app| {
            matches!(app.machine.update.status, UpdateStatus::Ready { .. })
        })
        .await;
    assert!(matches!(
        after.machine.update.status,
        UpdateStatus::Ready { .. }
    ));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        rig.handle.is_running(),
        "a dry run does not stop the client"
    );
    assert!(!rig.handle.stopped_for_update());
    let now = std::fs::metadata(&exe).expect("metadata");
    assert_eq!(now.len(), before.len());
    assert_eq!(now.modified().ok(), before.modified().ok());
    assert!(logged().contains("would install"), "the dry run says so");
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_sha_scenario_fails_verification_and_retries_later() {
    let rig = Rig::devserver(|runtime| runtime);
    rig.feed().await.set_scenario(UpdateScenario::BadSha);
    rig.started().await;
    rig.act(UpdateAction::CheckNow).await;
    let app = rig
        .wait_for("a failed verification", |app| {
            app.machine
                .update
                .failures_by_version
                .get(&version(NEWER_VERSION))
                == Some(&1)
        })
        .await;
    // A background download: back to idle, nothing shown, the next check scheduled.
    assert!(
        matches!(app.machine.update.status, UpdateStatus::Idle { .. }),
        "{:?}",
        app.machine.update.status
    );
    assert!(selectors::update_button(&app).is_none());
    assert!(app.machine.update.next_check.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn malformed_feed_is_silent() {
    let mut rig = Rig::devserver(|runtime| runtime);
    rig.feed().await.set_scenario(UpdateScenario::Malformed);
    let started = rig.started().await;
    // The background check, now rather than in ten seconds.
    let timer = started
        .machine
        .update
        .next_check
        .expect("the first check is scheduled");
    rig.send(CoreEvent::Timer(timer)).await;
    rig.applied("the failed check", |event| {
        matches!(
            event,
            CoreEvent::Update(UpdateEvent::Checked {
                result: Err(UpdateError::Feed(_)),
                ..
            })
        )
    })
    .await;
    let app = rig
        .wait_for("the check to be over", |app| {
            !matches!(app.machine.update.status, UpdateStatus::Checking { .. })
        })
        .await;
    assert!(
        matches!(app.machine.update.status, UpdateStatus::Idle { .. }),
        "{:?}",
        app.machine.update.status
    );
    assert!(selectors::update_button(&app).is_none());
    assert!(!app.machine.update.error_open);
}

#[tokio::test(flavor = "multi_thread")]
async fn manual_check_reports_up_to_date_with_same_scenario() {
    let rig = Rig::devserver(|runtime| runtime);
    rig.feed().await.set_scenario(UpdateScenario::Same);
    rig.started().await;
    rig.act(UpdateAction::CheckNow).await;
    let app = rig
        .wait_for("up to date", |app| {
            matches!(app.machine.update.status, UpdateStatus::UpToDate { .. })
        })
        .await;
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::UpToDate { latest: Some(latest), .. } if latest == version(FAKE_BUILD_VERSION)
    ));
    let settings = selectors::update_settings(&app);
    assert!(settings.status_line.is_some(), "the settings say so");
}

#[tokio::test(flavor = "multi_thread")]
async fn channel_switch_rechecks() {
    let rig = Rig::devserver(|runtime| runtime);
    rig.started().await;
    rig.act(UpdateAction::SetChannel(Channel::Stable)).await;
    let app = rig
        .wait_for("the stable check", |app| {
            app.machine.update.stable_published.is_some()
        })
        .await;
    assert_eq!(app.machine.update.stable_published, Some(false));
    assert_eq!(app.machine.update.channel(), Channel::Stable);
    let app = rig
        .wait_for("up to date on stable", |app| {
            matches!(
                app.machine.update.status,
                UpdateStatus::UpToDate { latest: None, .. }
            )
        })
        .await;
    assert!(selectors::update_button(&app).is_none());
    let paths: Vec<String> = rig
        .feed()
        .await
        .requests()
        .into_iter()
        .map(|r| r.path)
        .collect();
    assert!(
        paths.contains(&"/_update/feed/stable.json".to_owned()),
        "{paths:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn dev_build_without_devserver_never_requests_the_feed() {
    if flaxative::debug_info::RELEASE.is_some() {
        // A release build checks; this is about development builds.
        return;
    }
    let server = DevServer::spawn(&fixtures(), "basic");
    let feed = server.update_feed();
    let rig = Rig::start(
        Config {
            instance: Some(server.instance_url.clone()),
            update_feed_base: Some(feed.feed_base()),
            ..Config::default()
        },
        |runtime| runtime,
    );
    let app = rig.started().await;
    assert_eq!(
        app.machine.update.status,
        UpdateStatus::Disabled(DisabledReason::DevBuild)
    );
    assert!(app.machine.update.next_check.is_none());
    rig.act(UpdateAction::CheckNow).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(feed.requests().is_empty(), "{:?}", feed.requests());
}

#[tokio::test(flavor = "multi_thread")]
async fn feed_base_override_is_used_and_logged_once() {
    let server = DevServer::spawn(&fixtures(), "basic");
    let feed = server.update_feed();
    let (installer, _calls) = FakeInstaller::new();
    let rig = Rig::start(
        Config {
            instance: Some(server.instance_url.clone()),
            update_feed_base: Some(feed.feed_base()),
            ..Config::default()
        },
        |runtime| {
            with_fake(installer)(runtime).with_update_build(BuildInfo {
                version: Some(version(FAKE_BUILD_VERSION)),
                channel: Channel::Nightly,
                commit: "0123456789ab".to_owned(),
                platform: Some(PlatformKey::LinuxX86_64),
            })
        },
    );
    rig.ready().await;
    assert!(
        feed.requests()
            .iter()
            .any(|request| request.path == "/_update/feed/nightly.json")
    );
    // Once for this runtime (other tests of this binary override the feed too).
    let port = format!("port={}", server.instance_url.port().expect("a port"));
    let logs = logged();
    let lines = logs
        .lines()
        .filter(|line| {
            line.contains("the update feed is overridden by FLUXER_UPDATE_FEED_BASE")
                && line.contains(&port)
        })
        .count();
    assert_eq!(lines, 1, "{logs}");
    assert_eq!(
        FeedBase::resolve(Some(&feed.feed_base()), None).source,
        FeedSource::Environment
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn quit_with_ready_applies_without_relaunch() {
    let (installer, calls) = FakeInstaller::new();
    let rig = Rig::devserver(with_fake(installer));
    rig.ready().await;
    rig.handle.shutdown().await;
    assert_eq!(*calls.applied.lock().expect("calls"), vec![false]);
}

#[tokio::test(flavor = "multi_thread")]
async fn quit_with_install_on_quit_off_applies_nothing() {
    let (installer, calls) = FakeInstaller::new();
    let rig = Rig::devserver(with_fake(installer));
    rig.ready().await;
    rig.act(UpdateAction::SetAutomatic(false)).await;
    rig.wait_for("install on quit off", |app| {
        !app.machine.update.settings_view.automatic
    })
    .await;
    rig.handle.shutdown().await;
    assert!(calls.prepared.lock().expect("calls").is_empty());
    assert!(calls.applied.lock().expect("calls").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn button_apply_relaunches() {
    let (installer, calls) = FakeInstaller::new();
    let rig = Rig::devserver(with_fake(installer));
    rig.ready().await;
    rig.act(UpdateAction::ButtonClicked).await;
    // The runtime shuts down by itself, then installs and relaunches.
    let mut snapshots = rig.handle.snapshots();
    tokio::time::timeout(STEP, async { while snapshots.changed().await.is_ok() {} })
        .await
        .expect("the runtime stops for the update");
    assert!(rig.handle.stopped_for_update());
    assert_eq!(*calls.prepared.lock().expect("calls"), vec![true]);
    assert_eq!(*calls.applied.lock().expect("calls"), vec![true]);
}

#[tokio::test(flavor = "multi_thread")]
async fn apply_failure_reports_apply_failed() {
    let (installer, calls) = FakeInstaller::with(true, None);
    let rig = Rig::devserver(with_fake(installer));
    rig.ready().await;
    rig.act(UpdateAction::ButtonClicked).await;
    let app = rig
        .wait_for("the failed install", |app| {
            matches!(
                app.machine.update.status,
                UpdateStatus::Failed {
                    during: UpdatePhase::Apply,
                    ..
                }
            )
        })
        .await;
    assert!(matches!(
        app.machine.update.status,
        UpdateStatus::Failed {
            user_started: true,
            ..
        }
    ));
    assert!(rig.handle.is_running());
    assert!(!rig.handle.stopped_for_update());
    assert!(calls.applied.lock().expect("calls").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn pending_velopack_package_starts_as_ready() {
    let (installer, calls) = FakeInstaller::with(false, Some(version(NEWER_VERSION)));
    let rig = Rig::devserver(with_fake(installer));
    rig.ready().await;
    assert_eq!(
        calls.downloads.load(Ordering::SeqCst),
        0,
        "the pending package is used as it is"
    );
}

#[test]
fn installer_is_chosen_from_the_install_target() {
    let appimage = InstallTarget::AppImage {
        path: PathBuf::from("/home/someone/Applications/Flaxative.AppImage"),
    };
    let table = [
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
            InstallerKind::Velopack,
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
    ];
    for (target, capability, devserver, expected) in table {
        assert_eq!(
            choose_installer(target, capability, devserver),
            expected,
            "{target:?} {capability:?} devserver={devserver}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn feed_requests_never_carry_auth_or_log_urls() {
    let rig = Rig::devserver(|runtime| runtime);
    rig.ready().await;
    let requests = rig.feed().await.requests();
    assert!(!requests.is_empty());
    for request in &requests {
        assert!(!request.authorization, "{request:?}");
        assert!(!request.cookie, "{request:?}");
    }
    let logs = logged();
    assert!(!logs.contains("_update/"), "{logs}");
    assert!(
        !logs.contains(&format!("Flaxative-{NEWER_VERSION}")),
        "{logs}"
    );
}

#[test]
fn debug_info_has_an_updates_section() {
    use flaxative::debug_info::UpdatesInfo;

    let info = UpdatesInfo {
        channel: Channel::Nightly,
        channel_from_settings: false,
        feed_base: FeedBase::resolve(None, None).url,
        target: InstallTarget::AppImage {
            path: PathBuf::from("/home/someone/Applications/Flaxative.AppImage"),
        },
        install_root: None,
        capability: InstallCapability::Restart,
    };
    let text = info.render();
    assert!(
        text.contains("update channel: nightly (the build's)"),
        "{text}"
    );
    assert!(
        text.contains("update feed: http://127.0.0.1:0/updates-unconfigured"),
        "{text}"
    );
    assert!(!text.contains("git.forked.io/charles/fluxer-native/releases/download/update-feed"), "{text}");
    assert!(
        text.contains("install: AppImage /home/someone/Applications/Flaxative.AppImage"),
        "{text}"
    );
    assert!(
        text.contains("update capability: restart in place"),
        "{text}"
    );

    let manual = UpdatesInfo {
        channel: Channel::Stable,
        channel_from_settings: true,
        target: InstallTarget::Unsupported,
        capability: InstallCapability::Manual(ManualReason::NotAnAppImage),
        ..info
    };
    let text = manual.render();
    assert!(text.contains("update channel: stable (settings)"), "{text}");
    assert!(text.contains("install: Unsupported"), "{text}");
    assert!(
        text.contains("update capability: manual (not started from an AppImage)"),
        "{text}"
    );

    // The full report has the section.
    let dir = tempfile::tempdir().expect("temp dir");
    let report = flaxative::debug_info::DebugInfo::collect(&Paths::under(dir.path())).render();
    assert!(report.contains("update channel: "), "{report}");
    assert!(report.contains("install: "), "{report}");
}

/// The release binary starts with Velopack's hook; a copy that is not installed goes on to
/// print the report. It starts on any Windows: `opengl32.dll`, which the window's renderer
/// needs and Server Core lacks, is delay-loaded (`.cargo/config.toml`, #93).
#[cfg(windows)]
#[test]
fn velopack_startup_hook_runs_first_and_returns_for_a_normal_start() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_flaxative"))
        .arg("--debug-info")
        .output()
        .expect("the binary starts");
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("install: Unsupported"), "{text}");
    assert!(text.contains("update capability: manual"), "{text}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_appimage_installer_installs_exactly_the_version_asked_for() {
    // #744 B2 with the real AppImage installer: only B is downloaded; installing A fails and
    // leaves the AppImage alone; installing B swaps it in. A cancelled download is not kept.
    use flaxative::update_rt::AppImageInstaller;
    use flaxative_platform::update::UpdateHttp;

    let rig = Rig::devserver(|runtime| runtime);
    let feed = rig.feed().await;
    feed.set_scenario(UpdateScenario::Newest);
    let http = UpdateHttp::new("Flaxative/test");
    let manifest = http
        .fetch_manifest(&feed.feed_base(), Channel::Nightly)
        .await
        .expect("the devserver's manifest");
    let b = OfferedRelease {
        version: manifest.version,
        channel: Channel::Nightly,
        commit: manifest.commit.clone(),
        notes_url: None,
        asset: manifest
            .asset_for(&PlatformKey::LinuxX86_64)
            .expect("an AppImage")
            .clone(),
    };
    assert_eq!(b.version, version(NEWEST_VERSION));
    let dir = tempfile::tempdir().expect("temp dir");
    let image = dir.path().join("Flaxative.AppImage");
    std::fs::write(&image, b"the running image").expect("write");
    let installer = Arc::new(AppImageInstaller::new(http, image.clone()));

    let a = version(NEWER_VERSION);
    let done = Arc::clone(&installer)
        .download(b.clone(), Arc::new(|_, _| {}), CancelToken::new())
        .await
        .expect("B downloaded");
    assert_eq!(done.version, b.version);
    assert!(installer.prepare(&a, false).is_err(), "A is not there");
    assert!(
        installer.apply(&a, false, &[]).is_err(),
        "never B in A's place"
    );
    assert_eq!(std::fs::read(&image).expect("read"), b"the running image");

    assert_eq!(installer.prepare(&b.version, false), Ok(Prepared::Exit));
    installer
        .apply(&b.version, false, &[])
        .expect("B installed");
    assert_ne!(std::fs::read(&image).expect("read"), b"the running image");
}

#[tokio::test(flavor = "multi_thread")]
async fn quitting_during_a_stalled_first_download_returns_at_once() {
    // #744 W1 with the real downloader: nothing is staged, the first update's download
    // stalls on the dev server; closing must not wait for it.
    let mut rig = Rig::devserver(|runtime| runtime);
    rig.feed().await.stall_assets(true);
    rig.started().await;
    rig.act(UpdateAction::CheckNow).await;
    rig.wait_for("the download to start", |app| {
        matches!(app.machine.update.status, UpdateStatus::Downloading { .. })
    })
    .await;
    let began = std::time::Instant::now();
    rig.handle.shutdown().await;
    // Well under the 30 s quit limit, generous for a loaded or parallel CI runner.
    assert!(
        began.elapsed() < Duration::from_secs(20),
        "{:?}",
        began.elapsed()
    );
    while let Ok(event) = rig.applied.try_recv() {
        assert!(
            !matches!(event, CoreEvent::Update(UpdateEvent::Downloaded(Ok(_)))),
            "nothing finished"
        );
    }
    assert!(logged().contains("quitting: stopping the update download"));
}

#[test]
fn the_process_end_never_waits_for_a_hung_blocking_task() {
    // #744 W1 (c): `main` ends its runtime with `shut_down_runtime`; a blocking task that
    // never ends (a Velopack download on a dead connection) does not keep the process.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .build()
        .expect("runtime");
    let (release, hung) = std::sync::mpsc::channel::<()>();
    let (started_tx, started) = std::sync::mpsc::channel::<()>();
    runtime.spawn_blocking(move || {
        let _ = started_tx.send(());
        let _ = hung.recv();
    });
    started.recv().expect("the blocking task runs");
    let began = std::time::Instant::now();
    flaxative::runtime::shut_down_runtime(runtime, Duration::from_millis(200));
    // A hang bound (the task never ends), generous for a loaded or parallel CI runner.
    assert!(
        began.elapsed() < Duration::from_secs(30),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(
        flaxative::runtime::RUNTIME_SHUTDOWN_LIMIT,
        Duration::from_secs(3)
    );
    drop(release);
}
